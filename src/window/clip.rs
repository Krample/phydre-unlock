//! Copies text for other programs, and says whether it arrived there.
//!
//! egui can copy too, but it only writes a failure into a log that nobody sees. Up to 0.8.4 it was
//! even built without the system's clipboard: then it keeps the text inside this program, on every
//! system, and nothing could be pasted although the window said "Copied".
use crate::Res;
use std::time::Duration;

/// The clipboard that other programs see.
pub(super) trait Board: Send {
    fn put(&mut self, text: &str) -> Res<()>;
    fn get(&mut self) -> Res<String>;
}

/// On Windows another program may hold the clipboard for a moment, and on Wayland the new text
/// shows up a little later. Together less than half a second, and that only if it fails.
const LOOKS: usize = 12;
const PAUSE: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 35 });

/// Done only when the same text was read back.
fn copy(board: &mut dyn Board, text: &str) -> Res<()> {
    // For Windows the text ends at the first of these.
    let text = text.replace('\0', "");
    if text.is_empty() {
        return Err("there is no text".into());
    }
    let plain = |t: &str| t.replace("\r\n", "\n");
    let (mut sent, mut why) = (false, String::new());
    for look in 0..LOOKS {
        if look > 0 {
            std::thread::sleep(PAUSE);
        }
        if !sent {
            if let Err(e) = board.put(&text) {
                why = e;
                continue;
            }
            sent = true;
        }
        match board.get() {
            Ok(now) if plain(&now) == plain(&text) => return Ok(()),
            Ok(_) => why = "the clipboard holds something else".into(),
            Err(e) => why = e,
        }
    }
    Err(why)
}

pub(super) struct Clip(Res<Box<dyn Board>>);

impl Clip {
    pub(super) fn new(board: Res<Box<dyn Board>>) -> Clip {
        Clip(board)
    }

    /// What to show beside the button.
    pub(super) fn copy(&mut self, text: &str) -> String {
        let done = match &mut self.0 {
            Ok(board) => copy(board.as_mut(), text),
            Err(e) => Err(e.clone()),
        };
        match done {
            Ok(()) => "Copied".into(),
            Err(e) => format!("Could not copy: {}", e.trim_end_matches('.')),
        }
    }
}

/// Its own sentence for the usual reason is too long for the place beside a button.
fn reason(e: arboard::Error) -> String {
    match e {
        arboard::Error::ClipboardOccupied => "another program is using the clipboard. Try again".into(),
        e => e.to_string(),
    }
}

struct Usual(arboard::Clipboard);
impl Board for Usual {
    fn put(&mut self, text: &str) -> Res<()> {
        self.0.set_text(text).map_err(reason)
    }
    fn get(&mut self) -> Res<String> {
        self.0.get_text().map_err(reason)
    }
}

fn usual() -> Res<Box<dyn Board>> {
    Ok(Box::new(Usual(arboard::Clipboard::new().map_err(|e| e.to_string())?)))
}

/// Wayland only takes a text from the window that somebody works in, so it has to go over the
/// window's own connection.
#[cfg(target_os = "linux")]
struct Wayland(smithay_clipboard::Clipboard);
#[cfg(target_os = "linux")]
impl Board for Wayland {
    fn put(&mut self, text: &str) -> Res<()> {
        self.0.store(text);
        Ok(())
    }
    fn get(&mut self) -> Res<String> {
        self.0.load().map_err(|e| e.to_string())
    }
}

/// For the window that is just being made.
#[cfg(target_os = "linux")]
pub(super) fn system(c: &eframe::CreationContext) -> Res<Box<dyn Board>> {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    match c.display_handle().map(|h| h.as_raw()) {
        // SAFETY: the connection is the event loop's, and that outlives the window that holds this.
        Ok(RawDisplayHandle::Wayland(d)) => Ok(Box::new(Wayland(unsafe { smithay_clipboard::Clipboard::new(d.display.as_ptr()) }))),
        _ => usual(),
    }
}
#[cfg(not(target_os = "linux"))]
pub(super) fn system(_: &eframe::CreationContext) -> Res<Box<dyn Board>> {
    usual()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// An imitation. Real ones cannot be had in a test: they belong to the person at the computer.
    #[derive(Clone, Default)]
    pub struct Paper(pub Arc<Mutex<Sheet>>);
    #[derive(Default)]
    pub struct Sheet {
        pub text: String,
        /// So often it is in use by another program.
        pub busy: usize,
        /// It says yes and keeps nothing.
        pub forgets: bool,
        /// The new text shows up only after so many looks.
        pub late: usize,
        coming: String,
        pub puts: usize,
    }
    impl Board for Paper {
        fn put(&mut self, text: &str) -> Res<()> {
            let mut s = self.0.lock().unwrap();
            s.puts += 1;
            if s.busy > 0 {
                s.busy -= 1;
                return Err("another program is using the clipboard".into());
            }
            if !s.forgets {
                s.coming = text.into();
            }
            Ok(())
        }
        fn get(&mut self) -> Res<String> {
            let mut s = self.0.lock().unwrap();
            if s.late > 0 {
                s.late -= 1;
            } else if !s.coming.is_empty() {
                s.text = std::mem::take(&mut s.coming);
            }
            Ok(s.text.clone())
        }
    }

    fn with(sheet: Sheet, text: &str) -> (String, Sheet) {
        let p = Paper(Arc::new(Mutex::new(sheet)));
        let said = Clip::new(Ok(Box::new(p.clone()))).copy(text);
        let sheet = std::mem::take(&mut *p.0.lock().unwrap());
        (said, sheet)
    }

    #[test]
    fn copied_means_that_it_was_read_back() {
        let (said, s) = with(Sheet::default(), "one\ntwo");
        assert_eq!((&*said, &*s.text, s.puts), ("Copied", "one\ntwo", 1));
        // In use for a moment, or slow to show it: that is no failure.
        let (said, s) = with(Sheet { busy: 3, ..Default::default() }, "x");
        assert_eq!((&*said, &*s.text), ("Copied", "x"));
        let (said, s) = with(Sheet { late: 4, text: "old".into(), ..Default::default() }, "x");
        assert_eq!((&*said, &*s.text, s.puts), ("Copied", "x", 1));
        // Windows would end the text there.
        assert_eq!(with(Sheet::default(), "a\0b").1.text, "ab");
    }

    #[test]
    fn a_failed_copy_is_never_called_copied() {
        let (said, s) = with(Sheet { busy: 1000, text: "old".into(), ..Default::default() }, "x");
        assert_eq!((&*said, &*s.text), ("Could not copy: another program is using the clipboard", "old"));
        let (said, _) = with(Sheet { forgets: true, text: "old".into(), ..Default::default() }, "x");
        assert_eq!(said, "Could not copy: the clipboard holds something else");
        assert_eq!(with(Sheet::default(), "").0, "Could not copy: there is no text");
        assert_eq!(Clip::new(Err("no clipboard.".into())).copy("x"), "Could not copy: no clipboard");
    }

    /// The fault of 0.8.4. A marked text goes through egui, with Ctrl+C, and so does pasting into a field.
    /// Without this feature egui keeps both inside the program and reports nothing.
    #[test]
    fn egui_is_built_with_the_clipboard_of_the_system() {
        let all = include_str!("../../Cargo.toml");
        let line = all.lines().find(|l| l.starts_with("eframe =")).unwrap();
        assert!(line.contains("default-features = false") && line.contains("\"clipboard\""), "{line}");
    }
}
