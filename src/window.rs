//! The window. It only shows what the worker does; what the headset does moves it along.
use crate::{
    about::{self, About},
    backup::{self, images::Extra, restore::What, Saved},
    collect,
    engine::{Need, Step, DO_NOT_START, STOPPED},
    files,
    lumin::{self, Cable, Lumin},
    release::{self, Release},
    table::Table,
    turn,
    usb::{Headset, Mode, Trouble, Usb},
    words,
    worker::{Open, Shown, Task, Worker},
};
use eframe::egui::{self, vec2, Align, Frame, Layout, Margin, RichText, ScrollArea, TextEdit, Ui};
use std::{collections::VecDeque, path::PathBuf, sync::{Arc, Mutex}};

mod clip;
mod slate;
use clip::Clip;
use slate::{callout, card, caution_button, chip, choice, danger_button, drop_zone, inline_note, keys, main_button, short_path, tabs, Badge, Glyph, ACCENT, BAD, BAD_TEXT, GOOD, WAIT, WAIT_TEXT};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BackupTab {
    BackUp,
    Restore,
    Saved,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Start,
    /// The way for somebody new, in order: a warning, the cable, (the work,) the headset's menu,
    /// and what to do with it.
    Before,
    Plug,
    Connect,
    /// "Back up your headset", once at the end of the setup.
    Keep,
    Ready,
    Apps,
    Backup,
    More,
}

pub struct Window {
    worker: Worker,
    home: PathBuf,
    pub page: Page,
    backup_tab: BackupTab,
    accepted: bool,
    /// A backup is recommended. Privileged access must be authorized separately.
    copy: bool,
    root_consent: bool,
    log_notice: String,
    clip: Clip,
    /// Which button of the developer tools copied something, and how that went.
    tools_notice: (&'static str, String),
    /// A web address that no browser opened, from the thread that tried. Then what the footer says.
    unopened: Arc<Mutex<Option<String>>>,
    web_notice: String,
    /// The list of saved apps that was copied, and whether that worked.
    apps_notice: (String, String),
    /// Optional user-started 15-second hold timer on button-hold screens.
    /// When the 15 seconds begin. A few seconds ahead of the click, see [`LEAD`].
    hold_timer: Option<f64>,
    /// Live under-the-hood console toggle during running tasks (default hidden).
    show_console: bool,
    /// Experimental community-testing toggle (Developer tools only; resets on exit).
    allow_untested: bool,
    /// Window close was requested while a task was running, and whether Stop was already clicked.
    close_blocked: bool,
    stopping: bool,
    /// Brief guard against double-clicks landing on the next screen's nav button in the same spot.
    nav_state: (u8, bool, bool),
    nav_changed_at: f64,
    /// Non-.mpk drop feedback, overwrite confirmation, and multi-file install queue on Apps.
    drop_notice: String,
    install_queue: VecDeque<PathBuf>,
    install_total: usize,
    current_install: Option<String>,
    pending_replace: Option<(PathBuf, String, String, String)>,
    apps_serial: Option<String>,
    /// Intended headset serial for Keep / Ready after setup.
    ready_serial: Option<String>,
    /// This headset should have a root shell, so a connection also proves it.
    root: bool,
    /// Since when it waits in the dark; right after a change it is just about to start.
    dark: Option<f64>,
    /// Serial of a headset with temporary auto-pair mode turned on (scoped per headset).
    help_serial: Option<String>,
    /// Undo also forbids changes again.
    strict: bool,
    /// Not the one on the desk, says the person: a headset with an open change.
    elsewhere: Option<String>,
    /// The miss that the taskbar blinked for.
    told: usize,
    /// The window for developers, its command, and the last command with its answer.
    tools: bool,
    command: String,
    output: Option<(String, Result<String, String>)>,
    /// Two presses for what cannot be taken back, with a 0.8 s guard against double clicks.
    /// The app whose removal is being asked about, and the tick that it may go.
    remove: Option<(String, bool)>,
    /// That question has just opened and may lie below the visible part.
    remove_opened: bool,
    delete: Option<(PathBuf, f64)>,
    note: String,
    /// On the way of somebody new: a backup is offered at its end, and leads on from there.
    fresh: bool,
    /// Backups: where they go, whether that is there and has room, which are there, and what is chosen.
    folder: PathBuf,
    there: bool,
    room: Option<u64>,
    backup_serial: Option<String>,
    saved: Vec<(Saved, u64)>,
    chosen: Option<PathBuf>,
    extra: Extra,
    what: What,
    /// All headsets' backups, and whether one of them is being deleted.
    library: Vec<(Saved, u64)>,
    deleting: bool,
    /// Tracks when a headset disappeared after Task::Restart so the restarting banner clears on reconnect.
    restart_saw_away: bool,
    /// Optional newer GitHub release found by the background check at startup.
    latest_release: Arc<Mutex<Option<Release>>>,
}

fn big(t: &str) -> RichText {
    slate::bold(t, 22.0)
}

/// Errors begin small, because the command line puts "Stopped:" before them,
/// and end without a full stop.
fn sentence(t: &str) -> String {
    let mut c = t.trim_end().chars();
    let mut s: String = c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect());
    if s.ends_with(|c: char| c.is_alphanumeric() || c == ')') {
        s.push('.');
    }
    s
}

fn button(ui: &mut Ui, text: &str) -> bool {
    ui.add(egui::Button::new(text).min_size(vec2(96.0, 32.0)).corner_radius(6)).clicked()
}

/// On Windows a helper attaches the driver. It works unseen, so its trouble shows up here.
fn no_driver(ui: &mut Ui) {
    if let Some(e) = crate::driver::failed() {
        ui.colored_label(BAD_TEXT, format!("Windows could not assign the driver: {e}. Unplug and reconnect the headset. If this persists, save a report under Help and recovery."));
    }
}

fn failure(task: &Task) -> &'static str {
    match task {
        Task::Backup { .. } => "Backup failed",
        Task::Restore { .. } => "Restore failed",
        Task::Status => "Headset check failed",
        Task::Collect(_) => "Collecting failed",
        Task::PairingHelp(_) => "Pairing failed",
        Task::Undo(_) => "Undo failed",
        _ => "Setup failed",
    }
}

fn back(nav: &mut Ui, text: &str) -> bool {
    nav.with_layout(Layout::left_to_right(Align::Center), |ui| button(ui, text)).inner
}

fn tools_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("developer tools")
}

/// Linux adds a word to the path of a program whose file was replaced while it runs, as by an update.
fn in_place(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(|t| t.strip_suffix(" (deleted)")).map(PathBuf::from) {
        Some(new) if new.exists() => new,
        _ => p,
    }
}

/// What a person gives to an agent. On Linux this program is the command, too.
fn for_agents() -> String {
    let command = std::env::current_exe().ok().filter(|_| !cfg!(windows)).map_or("phydre.exe agents".into(), |p| format!("'{}' agents", in_place(p).display()));
    format!("Run `{command}` and follow what it says. Then help me with my Magic Leap One: ")
}

impl Window {
    fn new(ctx: &egui::Context, headset: Box<dyn Headset + Send>, lumin: Box<dyn Lumin>, table: Table, home: PathBuf, clip: Clip) -> Window {
        slate::install(ctx);
        let c = ctx.clone();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || c.request_repaint());
        let latest_release = release::check_in_background(repaint.clone());
        let worker = Worker::new(headset, lumin, table, home.clone(), repaint);
        Window { worker, home, page: Page::Start, apps_notice: Default::default(), backup_tab: BackupTab::BackUp, accepted: false, copy: true, root_consent: false, log_notice: String::new(), clip, tools_notice: Default::default(), unopened: Default::default(), web_notice: String::new(), hold_timer: None, show_console: false, allow_untested: false, close_blocked: false, stopping: false, nav_state: (Page::Start as u8, false, false), nav_changed_at: -10.0, drop_notice: String::new(), install_queue: VecDeque::new(), install_total: 0, current_install: None, pending_replace: None, apps_serial: None, ready_serial: None, root: false, dark: None, help_serial: None, strict: false, elsewhere: None, told: 0, tools: false, command: String::new(), output: None, remove: None, remove_opened: false, delete: None, note: String::new(), fresh: false, folder: backup::root(), there: false, room: None, backup_serial: None, saved: vec![], chosen: None, extra: Extra::Nothing, what: What { calibration: false, in_use: false }, library: vec![], deleting: false, restart_saw_away: false, latest_release }
    }

    fn go(&mut self, p: Page) {
        self.worker.clear();
        self.note.clear();
        self.drop_notice.clear();
        self.install_queue.clear();
        self.install_total = 0;
        self.current_install = None;
        self.pending_replace = None;
        self.remove = None;
        self.delete = None;
        self.dark = None;
        self.hold_timer = None;
        self.stopping = false;
        self.restart_saw_away = false;
        self.page = p;
        if matches!(p, Page::Start | Page::Backup) {
            (self.fresh, self.root) = (false, false);
            self.accepted = false;
            self.root_consent = false;
            self.strict = false;
            self.ready_serial = None;
        }
        let s = self.worker.shown();
        if p == Page::Apps {
            self.apps_serial = one_healthy_lumin(&s).map(str::to_owned);
        }
        if matches!(p, Page::Backup | Page::Keep | Page::Ready) {
            self.sync_backups(&s, true);
        }
        if p == Page::Backup {
            // Smart initial tab on entry; never auto-switched on later USB events.
            self.backup_tab = match self.backup_serial.as_deref() {
                None => BackupTab::Saved,
                Some(serial) if self.home.join(serial).join(backup::CUT_OFF).exists() => BackupTab::Restore,
                Some(_) => BackupTab::BackUp,
            };
            if self.backup_tab == BackupTab::Saved {
                self.read_library();
            }
        }
    }

    fn save_report(&mut self, s: &Shown) {
        if let Some(p) = rfd::FileDialog::new().set_file_name(files::dated("report")).save_file() {
            self.note = match std::fs::write(&p, files::report(&self.home, &s.log_lines())) {
                Ok(()) => format!("Saved without serial numbers: {}", p.display()),
                Err(e) => format!("Could not save report: {e}"),
            };
        }
    }

    fn read_library(&mut self) {
        (self.there, self.room) = backup::place(&self.folder);
        self.library = backup::list(&self.folder).into_iter().map(|s| (s.bytes(), s)).map(|(n, s)| (s, n)).collect();
    }

    fn sync_backups(&mut self, s: &Shown, refresh: bool) {
        let serial = one_healthy_lumin(s);
        if serial != self.backup_serial.as_deref() {
            self.backup_serial = serial.map(str::to_owned);
            self.chosen = None;
            self.delete = None;
            self.strict = false;
            self.what = What { calibration: false, in_use: false };
            self.extra = Extra::Nothing;
        } else if !refresh {
            return;
        }
        self.read_backups();
    }

    /// Only when the page opens or something was done: a folder may lie on a slow disk.
    fn read_backups(&mut self) {
        (self.there, self.room) = backup::place(&self.folder);
        self.saved = self.backup_serial.as_deref().map(|serial| {
            backup::list_for(&self.folder, serial).into_iter().map(|s| {
                let bytes = s.bytes();
                (s, bytes)
            }).collect()
        }).unwrap_or_default();
        if !self.saved.iter().any(|s| Some(&s.0.dir) == self.chosen.as_ref()) {
            self.chosen = None;
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let s = self.worker.shown();
        if s.busy.is_none() {
            self.close_blocked = false;
            self.stopping = false;
        }
        if ui.input(|i| i.viewport().close_requested()) {
            if s.plan.is_some() {
                // Never strand the worker awaiting review confirmation.
                self.worker.answer(false);
            } else if s.busy.is_some() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_blocked = true;
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.remove = None;
            self.delete = None;
            self.pending_replace = None;
        }
        if matches!(self.page, Page::Backup | Page::Keep | Page::Ready) {
            self.sync_backups(&s, false);
        }
        if self.deleting && s.busy.is_none() {
            self.deleting = false;
            self.read_library();
            self.read_backups();
        }
        slate::header(ui, &s);
        slate::footer(ui, |ui| {
            // In the empty right end of the log's line, so that nothing moves when it comes or goes.
            let right = ui.max_rect().right();
            let title = self.log(ui, &s);
            self.footer_right(ui, title.with_min_x(title.right() + 20.0).with_max_x(right), &s);
        });
        self.developer(ui, &s);
        let stage = self.stage(&s);
        if let Some(now) = stage {
            slate::progress(ui, now, matches!(s.done, Some((_, Err(_)))));
        }
        let margin = if ui.available_width() >= 610.0 { 30 } else { 20 };
        let now = ui.input(|i| i.time);
        let cur_nav = (self.page as u8, s.plan.is_some(), s.busy.is_some());
        if cur_nav != self.nav_state {
            self.nav_state = cur_nav;
            self.nav_changed_at = now;
        }
        let nav_ready = now - self.nav_changed_at >= NAV_GUARD;
        if !nav_ready {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
        }
        let frame = Frame::new().fill(ui.visuals().panel_fill).inner_margin(Margin::symmetric(margin, 12));
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            let area = ui.available_rect_before_wrap();
            let tool = s.busy.as_ref().is_some_and(long) || s.done.as_ref().is_some_and(|(t, _)| long(t));
            let home = self.page == Page::Start && !tool;
            let (body, bar) = area.split_top_bottom_at_y(area.bottom() - if home { 0.0 } else { 56.0 });
            let mut nav = ui.new_child(egui::UiBuilder::new().id_salt("actions")
                .max_rect(bar.with_min_y((bar.top() + 8.0).min(bar.bottom()))).layout(Layout::right_to_left(Align::Center)));
            if !nav_ready {
                nav.disable();
            }
            if !home {
                ui.painter().hline(bar.x_range(), bar.top(), egui::Stroke::new(1.0, slate::LINE));
            }
            let pinned_backup = self.page == Page::Backup && !tool && s.plan.is_none();
            let width = body.width().min(if home { 660.0 } else { 780.0 });
            let mut content = ui.new_child(egui::UiBuilder::new().max_rect(body));
            content.set_clip_rect(body);
            if self.close_blocked && s.busy.is_some() {
                // Pin the close guard above ScrollArea using its measured height so it never clips at 600x500.
                content.vertical_centered(|ui| {
                    ui.set_width(width);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| self.close_guard(ui, &s));
                });
                content.add_space(6.0);
            }
            if pinned_backup {
                content.vertical_centered(|ui| {
                    ui.set_width(width);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.label(big("Backup and restore"));
                        if tabs(ui, &mut self.backup_tab, &[
                            (BackupTab::BackUp, "Back up"),
                            (BackupTab::Restore, "Restore"),
                            (BackupTab::Saved, "Saved backups"),
                        ]) {
                            self.delete = None;
                            self.note.clear();
                            match self.backup_tab {
                                BackupTab::Saved => self.read_library(),
                                BackupTab::Restore => self.read_backups(),
                                BackupTab::BackUp => {}
                            }
                        }
                    });
                });
                content.add_space(4.0);
            }
            let scroll_h = content.available_height();
            ScrollArea::vertical().id_salt(("body", self.page as u8, self.backup_tab as u8, stage, s.plan.is_some(), tool))
                .auto_shrink(false).show(&mut content, |ui| {
                    let width = ui.available_width().min(if home { 660.0 } else { 780.0 });
                    ui.add_space(if pinned_backup { 4.0 } else if scroll_h > 440.0 { 10.0 } else { 2.0 });
                    ui.vertical_centered(|ui| {
                        ui.set_width(width);
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            self.body(ui, &mut nav, &s);
                        });
                    });
                });
        });
    }

    fn close_guard(&mut self, ui: &mut Ui, s: &Shown) {
        if !self.close_blocked || s.busy.is_none() {
            return;
        }
        if !cancellable(s) {
            let writing = matches!(s.busy, Some(Task::Unlock { .. } | Task::Undo(_) | Task::PairingHelp(_) | Task::Restore { .. }));
            callout(ui, if writing { Badge::Stop } else { Badge::Warning }, if writing { "Modifying the headset" } else { "Still working" }, |ui| {
                ui.label(if writing {
                    "Do not close Phydre or unplug the cable until this step finishes."
                } else {
                    "Wait for this action to finish before closing Phydre."
                });
            });
        } else if self.stopping {
            callout(ui, Badge::Warning, "Stopping safely…", |ui| {
                ui.label("Waiting for the current step to finish before closing.");
            });
        } else {
            callout(ui, Badge::Warning, "Operation still in progress", |ui| {
                ui.label("Stop safely before closing Phydre so the headset stays in a clean state.");
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    if button(ui, "Keep going") {
                        self.close_blocked = false;
                    }
                    if main_button(ui, "Stop safely", true) {
                        self.worker.stop();
                        self.stopping = true;
                    }
                });
            });
        }
    }

    // The home screen, completion summary and standalone tools aren't wizard steps.
    fn stage(&self, s: &Shown) -> Option<usize> {
        if matches!(s.busy, Some(Task::Unlock { .. })) {
            return Some(if s.agreed { 4 } else if s.plan.is_some() { 3 } else { 2 });
        }
        if let Some((Task::Unlock { .. }, result)) = &s.done {
            return Some(if result.is_ok() || s.agreed { 4 } else { 2 });
        }
        match self.page {
            Page::Before => Some(0),
            Page::Plug => Some(1),
            Page::Connect if self.fresh => Some(4),
            Page::Keep => Some(5),
            _ => None,
        }
    }

    fn body(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown) {
        if let Some((short, long)) = &s.plan {
            return self.question(ui, nav, s, short, long);
        }
        match (&s.busy, &s.done) {
            (Some(t), _) if long(t) => return self.working(ui, nav, s),
            // Goes on without a click: the headset does, too.
            (_, Some((Task::Unlock { .. }, Ok(_)))) => {
                self.fresh = true;
                self.go(Page::Connect);
                return self.connect(ui, nav, &self.worker.shown());
            }
            (_, Some((t, r))) if long(t) => return self.ended(ui, nav, s, &t.clone(), &r.clone()),
            _ => {}
        }
        match self.page {
            Page::Start => self.start(ui, s),
            Page::Before => self.before(ui, nav, s),
            Page::Plug => self.plug(ui, nav, s),
            Page::Keep => self.keep(ui, nav, s),
            Page::Ready => self.ready(ui, nav, s),
            Page::Connect => self.connect(ui, nav, s),
            Page::Apps => self.apps(ui, nav, s),
            Page::Backup => self.backup(ui, nav, s),
            Page::More => self.more(ui, nav, s),
        }
    }

    /// The headset here may be half changed.
    fn blocked<'a>(&self, s: &'a Shown) -> Option<&'a Open> {
        s.unfinished.as_ref().filter(|o| o.sure || self.elsewhere.as_ref() != Some(&o.serial))
    }

    fn warning(&mut self, ui: &mut Ui, s: &Shown) {
        let Some(o) = self.blocked(s) else { return };
        callout(ui, Badge::Stop, "Do not turn on this headset yet", |ui| {
            let body = DO_NOT_START.strip_prefix("Do not turn on this headset yet: ").unwrap_or(DO_NOT_START);
            ui.label(sentence(body));
            if !o.sure {
                ui.weak(format!("Headset serial number: {}", o.serial));
                if button(ui, "I'm using a different headset") {
                    self.elsewhere = Some(o.serial.clone());
                }
            }
        });
    }

    fn start(&mut self, ui: &mut Ui, s: &Shown) {
        ui.label(slate::bold("Magic Leap One", 25.0));
        self.warning(ui, s);
        ui.add_space(4.0);
        let here = s.about.as_ref().filter(|_| one_healthy_lumin(s).is_some());
        let blocked = self.blocked(s).is_some();
        let unsupported = !blocked && here.and_then(|a| a.release.as_deref()).is_some_and(|r| !about::fits(r));
        let hard_blocked = unsupported && !self.allow_untested;
        let experimental_os = unsupported && self.allow_untested;
        let help_on = self.help_for(s);
        let set_up = here.is_some_and(About::is_set_up) && !blocked && !unsupported && !help_on;
        let paired_no_root = !blocked && !unsupported && !set_up && here.is_some_and(|a| a.trusts && a.root == Some(false));
        // The card keeps its shape and place when it learns more, so no click lands elsewhere.
        let edge = if blocked || hard_blocked { BAD } else if experimental_os { WAIT } else if set_up { GOOD } else { slate::LINE };
        card(ui, edge, |ui| {
            let (title, text) = match here {
                _ if blocked => ("Finish incomplete setup", "Phydre will check what is missing and finish the remaining changes."),
                _ if hard_blocked => ("Unsupported Lumin OS version", "Setup only supports Lumin OS 0.98.35. You can help us support yours: Help and recovery > Collect files. Saved backups and reports stay available."),
                _ if experimental_os => ("Untested Lumin OS version (experimental mode)", "Phydre checks every known block first. If the release name is elsewhere or any block differs, nothing is changed."),
                _ if set_up => ("This headset is already set up", "Unlocked, paired, and root-enabled. Ready for apps and backups."),
                Some(a) if a.trusts && a.root.is_none() => ("Set up a new or reset headset", "Checking whether this headset is already set up…"),
                Some(a) if a.trusts => ("Headset is paired", "Root access hasn't answered yet (1 to 2 min after boot). Apps work."),
                Some(_) => ("Set up a new or reset headset", "Already unlocked on another computer? Choose Manage apps."),
                None => ("Set up a new or reset headset", "Offline setup · USB-C data cable · About 15 minutes with backup"),
            };
            let title_rt = if blocked || hard_blocked {
                slate::bold(title, 18.0).color(BAD_TEXT)
            } else if experimental_os {
                slate::bold(title, 18.0).color(WAIT_TEXT)
            } else {
                slate::bold(title, 18.0)
            };
            ui.label(title_rt);
            ui.weak(text);
            ui.add_space(3.0);
            let cta = if blocked { "Resume setup" } else { "Set up headset" };
            let pressed = ui.horizontal(|ui| {
                let p = if set_up {
                    ui.add(egui::Button::new("Set up another headset").min_size(vec2(125.0, 40.0)).corner_radius(7)).clicked()
                } else if paired_no_root {
                    ui.add(egui::Button::new("Enable root access").min_size(vec2(125.0, 40.0)).corner_radius(7)).clicked()
                } else {
                    main_button(ui, cta, !hard_blocked)
                };
                if experimental_os && button(ui, "Turn off experimental") {
                    self.allow_untested = false;
                    self.worker.set_allow_untested(false);
                }
                p
            }).inner;
            if pressed {
                self.go(Page::Before);
            }
        });
        ui.add_space(2.0);
        if choice(ui, Glyph::Apps, "Manage apps", "Install, launch, or remove apps.") {
            if set_up && s.busy.is_none() {
                self.go(Page::Apps);
                self.worker.start(Task::Apps);
            } else {
                self.go(Page::Connect);
            }
        }
        ui.separator();
        if choice(ui, Glyph::Backup, "Backup and restore", "Save your data or restore files from a backup.") {
            self.go(Page::Backup);
        }
        ui.separator();
        if choice(ui, Glyph::Help, "Help and recovery", "Check changes, undo them, or save a report.") {
            self.go(Page::More);
        }
        self.trouble(ui, s);
        // Keep the hit targets stable if the USB device appears during a click.
        if let Some(a) = &s.about {
            ui.add_space(6.0);
            card(ui, slate::LINE, |ui| details(ui, a, self.allow_untested));
        }
    }

    /// The computer's side: permission or driver. Offered as soon as it is known.
    fn trouble(&mut self, ui: &mut Ui, s: &Shown) {
        if let Some(e) = &s.usb_trouble {
            ui.colored_label(BAD_TEXT, e);
        }
        if s.shaky {
            inline_note(ui, Badge::Warning, "Unsteady connection:", words::SHAKY);
        }
        let connected = s.seen.iter().any(|x| x.trouble.is_none());
        if let Some((Task::AllowUsb, r)) = &s.done {
            // Once a healthy headset is detected, hide the stale "unplug and reconnect" success notice.
            if r.is_err() || !connected {
                outcome(ui, r);
            }
        }
        if let Some(t) = s.seen.iter().find_map(|x| x.trouble) {
            self.allow(ui, t, s.busy.is_none());
        }
    }

    fn allow(&mut self, ui: &mut Ui, t: Trouble, free: bool) {
        let (title, text) = words::need(Need::Help(t));
        callout(ui, Badge::Warning, title, |ui| {
            ui.label(text);
            no_driver(ui);
            ui.add_space(4.0);
            if main_button(ui, "Allow USB access", free) {
                self.worker.start(Task::AllowUsb);
            }
        });
    }

    fn before(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown) {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            ui.label(big("Prepare your headset"));
            self.warning(ui, s);
            ui.horizontal_wrapped(|ui| {
                chip(ui, Glyph::Battery(60), "50%+ battery");
                chip(ui, Glyph::Cable, "USB-C data cable (no hub)");
                chip(ui, Glyph::Offline, "Keep offline");
            });
            if one_healthy(s) {
                if let Some(b) = s.about.as_ref().and_then(|a| a.battery).filter(|&b| b < 50) {
                    inline_note(ui, Badge::Warning, "Low battery:", &format!("Headset battery is at {b}%. Charge to 50%+ before starting if possible."));
                }
            }
            callout(ui, Badge::Risk, "Risk of permanent damage", |ui| {
                ui.label(words::RISK);
                ui.checkbox(&mut self.accepted, slate::bold("I own this headset and accept this risk", 15.0));
            });
            // Up front, because it is the step that surprises people.
            ui.weak("You will need the two buttons once or more for the unlock. If the headset never asks to trust this computer, as many new ones do not, twice more after it: for \"auto-pair mode\", which lets it trust any computer on its cable until you turn it off again.");
            card(ui, ACCENT, |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                if ui.radio(self.copy, slate::bold("Unlock + backup & root (recommended)", 15.0)).clicked() && !self.copy {
                    self.copy = true;
                    self.root_consent = false;
                }
                ui.indent("opt-copy", |ui| {
                    ui.weak("Saves your data and factory calibration (+5 min). Needs root access.");
                });
                if self.copy {
                    inline_note(ui, Badge::Warning, "Requires root access:", "Gives trusted computers full system control, and stays enabled even if you skip the backup. Tested on two headsets.");
                    ui.checkbox(&mut self.root_consent, "I allow root access on this headset");
                }
                if ui.radio(!self.copy, slate::bold("Unlock only (apps only, no backup)", 15.0)).clicked() && self.copy {
                    self.copy = false;
                    self.root_consent = false;
                }
                ui.indent("opt-only", |ui| {
                    ui.weak("Lets you install apps without root access. You can turn on root and back up later.");
                });
            });
        });
        let consent = self.accepted && (!self.copy || self.root_consent);
        nav.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if main_button(ui, "Continue", consent && s.busy.is_none()) {
                self.root = self.copy && self.root_consent;
                // The next page would ask to switch it on.
                if self.blocked(s).is_some() {
                    return self.worker.start(Task::Unlock { setup: true, root: self.root });
                }
                self.go(Page::Plug);
            }
            if self.accepted && !consent {
                ui.weak("Allow root access or choose Unlock only");
            }
            if back(ui, "Back") {
                self.go(Page::Start);
            }
        });
    }

    fn plug(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown) {
        // In fastboot the buttons were pressed already.
        let here = one_healthy(s);
        let blocked = self.blocked(s).is_some();
        ui.label(big(if blocked { "Keep the headset off and plugged in" } else { "Turn on the headset and plug it in" }));
        if s.seen.len() > 1 {
            inline_note(ui, Badge::Warning, "Multiple headsets connected:", "Unplug all but one headset before continuing.");
        }
        card(ui, if here { GOOD } else { ACCENT }, |ui| {
            if blocked {
                ui.label(RichText::new("Leave the headset as it is, with the cable plugged in, and continue.").size(17.0));
            } else {
                ui.label(RichText::new("1. Press Power once briefly and put the headset on. First boot takes a moment.\n2. A new headset runs its own setup first (fit, eye calibration, and more). Follow it until “Account setup” asks for Wi-Fi.\n3. Stop there. Do not connect to Wi-Fi.\n4. Plug the USB-C cable into the Lightpack and into this computer.").size(17.0));
                ui.weak("Already at the Wi-Fi screen or home menu? Just plug it in.");
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if here {
                    ui.label(slate::bold("Found your headset", 17.0).color(GOOD));
                } else {
                    ui.spinner();
                    ui.weak("Looking for the headset…");
                }
            });
            if let Some(a) = s.about.as_ref().filter(|_| here) {
                details(ui, a, self.allow_untested);
            }
        });
        self.trouble(ui, s);
        let mut on = false;
        nav.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let text = if blocked { "Continue" } else { "Headset is ready" };
            on = main_button(ui, text, here && s.busy.is_none());
            if back(ui, "Back") {
                self.go(Page::Before);
            }
        });
        if !here && s.seen.is_empty() {
            egui::CollapsingHeader::new("Connection issues").show(ui, |ui| {
                ui.label("Try another cable first (many USB-C cables only charge), then a USB port directly on your computer. Some headsets stay silent over USB until setup starts. If yours does, you can continue anyway.");
                on |= ui.button("Continue anyway").clicked();
            });
        }
        if on {
            self.worker.start(Task::Unlock { setup: true, root: self.root });
        }
    }

    fn working(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown) {
        if copies(s.busy.as_ref()) {
            return self.copying(ui, nav, s);
        }
        let (mut title, mut text, mut done) = ("Connecting".to_string(), "Looking for the headset.".to_string(), None);
        let mut running = false;
        let mut help_need = None;
        match &s.step {
            Some(Step::Need(Need::Help(t))) => help_need = Some(*t),
            Some(Step::Need(n)) => (title, text) = (words::need(*n).0.into(), words::need(*n).1.into()),
            Some(Step::Session(p, changes)) => {
                let n = words::progress(*p, *changes);
                (title, text, done) = (n.title, n.text, n.done);
                running = true;
            }
            Some(Step::Missed(n, _)) => (title, text) = (format!("Attempt {n} missed"), words::missed(*n)),
            Some(Step::Note(t)) => (title, text) = ("Checking the headset".into(), t.clone()),
            None => {}
        }
        if let Some(t) = help_need {
            self.hold_timer = None;
            // The worker is busy with the unlock, so this runs beside it. Keep Stop and Session log reachable.
            let (title, text) = words::need(Need::Help(t));
            callout(ui, Badge::Warning, title, |ui| {
                ui.label(text);
                no_driver(ui);
                ui.add_space(4.0);
                if main_button(ui, "Allow USB access", true) {
                    std::thread::spawn(crate::driver::allow);
                }
            });
            if button(nav, "Stop") {
                self.worker.stop();
                self.stopping = true;
            }
            self.console_toggle(ui, s);
            return;
        }
        let buttons = matches!(s.step, Some(Step::Need(Need::Fastboot | Need::OffFromLumin | Need::OffFromRecovery)));
        if !buttons {
            self.hold_timer = None;
        }
        // First of all, or it looks as if the window forgot that the buttons were pressed.
        if buttons && s.missed > 0 {
            slate::alert(ui, &format!("Attempt {} missed. Press the buttons again.", s.missed), &words::missed(s.missed));
            // The try took over a minute, so the window may lie behind others: let the taskbar blink.
            if self.told != s.missed {
                self.hold_timer = None;
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            }
            self.told = s.missed;
        } else if buttons {
            self.told = 0;
            ui.weak(words::TRIES);
        }
        card(ui, ACCENT, |ui| {
            ui.label(big(&title));
            if running && s.missed > 0 {
                ui.label(slate::bold(&format!("Attempt {}", s.missed + 1), 15.0).color(WAIT_TEXT));
            }
            ui.add_space(4.0);
            ui.label(RichText::new(text).size(16.5));
            ui.add_space(6.0);
            if s.step == Some(Step::Need(Need::OffFromLumin)) && s.about.as_ref().is_some_and(|a| a.trusts) {
                ui.label(slate::bold("Or without the buttons", 15.5));
                ui.label(words::FROM_HERE);
                if ui.button("Send it into recovery mode").clicked() {
                    self.worker.from_here();
                }
                ui.add_space(6.0);
            }
            if buttons {
                keys(ui);
                ui.add_space(6.0);
                let now = ui.input(|i| i.time);
                ui.horizontal_wrapped(|ui| {
                    match self.hold_timer {
                        None => {
                            if ui.button("Start 15s hold timer").clicked() {
                                self.hold_timer = Some(now + LEAD);
                            }
                            ui.weak("Optional: 3 seconds to get ready first");
                        }
                        Some(started) => {
                            let elapsed = now - started;
                            if elapsed < 0.0 {
                                let left = (-elapsed).ceil() as u32;
                                ui.label(slate::bold(&format!("Pick up the Lightpack. Start holding both buttons in {left}…"), 15.5).color(WAIT_TEXT));
                                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                            } else if elapsed < 15.0 {
                                let left = (15.0 - elapsed).ceil() as u32;
                                // The change of words is the signal to begin.
                                let word = if elapsed < 2.0 { "Now! Hold both buttons…" } else { "Keep holding…" };
                                ui.label(slate::bold(&format!("{word} {left}s left"), 15.5).color(ACCENT));
                                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                            } else {
                                ui.label(slate::bold("15 seconds! Let go of both buttons now.", 15.5).color(GOOD));
                            }
                            if ui.small_button("Reset").clicked() {
                                self.hold_timer = None;
                            }
                        }
                    }
                });
                ui.add_space(4.0);
            }
            slate::meter(ui, done);
        });
        if !running {
            self.warning(ui, s);
        }
        if buttons {
            egui::CollapsingHeader::new("No response after 20 seconds").show(ui, |ui| {
                let charging = if self.blocked(s).is_some() { "" } else { "•  A colored bar on the lights means it is only charging: press Power once briefly and start again.\n" };
                ui.label(format!("•  Hold Power alone for 15 seconds and let go, then hold both buttons again.\n{charging}•  Unplug the cable, hold the two buttons, and plug it back in while the blue light sweeps.\n•  Try another cable or USB port. Many cables only charge."));
            });
        }
        if let Some(a) = &s.about {
            ui.weak(a.line());
        }
        if running {
            inline_note(ui, Badge::Warning, "Do not unplug:", "Leave this window open and the cable plugged in until this step finishes.");
        } else if self.stopping {
            if !self.close_blocked {
                nav.weak("Stopping safely…");
            }
        } else if button(nav, "Stop") {
            self.worker.stop();
            self.stopping = true;
        }
        self.console_toggle(ui, s);
    }

    fn console_toggle(&mut self, ui: &mut Ui, s: &Shown) {
        ui.add_space(2.0);
        let label = if self.show_console { "Hide session log" } else { "Show session log" };
        if ui.add(egui::Button::new(RichText::new(label).size(13.0)).corner_radius(6)).clicked() {
            self.show_console = !self.show_console;
            self.log_notice.clear();
        }
        if self.show_console {
            let lines = s.log_lines();
            if slate::terminal(ui, &lines, &self.log_notice) {
                self.log_notice = self.clip.copy(&files::session_log(&self.home, &lines));
            }
        }
    }

    fn question(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown, short: &str, long: &str) {
        if copies(s.busy.as_ref()) {
            ui.label(big("Review files to restore"));
            card(ui, ACCENT, |ui| ui.label(RichText::new(short).size(16.0)));
            inline_note(ui, Badge::Warning, "Keep connected:", "Leave the cable plugged in and keep the headset awake until the restore finishes.");
            nav.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if caution_button(ui, "Restore files", true) {
                    self.worker.agree();
                }
                if back(ui, "Cancel") {
                    self.worker.answer(false);
                }
            });
            egui::CollapsingHeader::new("File details").show(ui, |ui| {
                // Can be thousands of lines; only the visible ones are drawn.
                let lines: Vec<&str> = long.lines().collect();
                ScrollArea::both().max_height(260.0).auto_shrink([false, true]).show_rows(ui, 15.0, lines.len(), |ui, r| {
                    for l in &lines[r] {
                        ui.add(egui::Label::new(RichText::new(*l).monospace().size(12.0)).extend());
                    }
                });
            });
            return;
        }
        ui.label(big("Review changes"));
        if let Some(a) = &s.about {
            card(ui, slate::LINE, |ui| details(ui, a, self.allow_untested));
        }
        card(ui, ACCENT, |ui| ui.label(RichText::new(short).size(15.5)));
        let root_extra = if matches!(s.busy, Some(Task::Unlock { root: true, .. })) {
            " Root access will remain enabled even if you skip the backup."
        } else {
            ""
        };
        inline_note(
            ui,
            Badge::Warning,
            "Do not unplug or touch the headset:",
            &format!("After clicking below, the display stays dark for a few seconds, then restarts automatically.{root_extra}"),
        );
        nav.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if caution_button(ui, "Apply changes", true) {
                self.worker.agree();
            }
            if back(ui, "Cancel") {
                self.worker.answer(false);
            }
        });
        egui::CollapsingHeader::new("Block details").show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(long).monospace().size(12.0)).selectable(true));
        });
    }

    fn ended(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown, t: &Task, r: &Result<String, String>) {
        if copies(Some(t)) {
            return self.copied(ui, nav, s, t, r);
        }
        self.hold_timer = None;
        let failed = matches!(r, Err(e) if !e.starts_with(STOPPED));
        // An unfinished change always needs another try.
        let hopeless = matches!(r, Err(e) if e.contains(about::FINAL) && !e.contains(DO_NOT_START));
        match r {
            Ok(text) if matches!(t, Task::Status) => {
                ui.label(big("System changes"));
                let (text, advice) = text.split_once("\n\n").unwrap_or((text, ""));
                if advice.starts_with(DO_NOT_START) {
                    callout(ui, Badge::Stop, "Do not turn on this headset yet", |ui| {
                        let body = advice.strip_prefix("Do not turn on this headset yet: ").unwrap_or(advice);
                        ui.label(sentence(body));
                    });
                } else {
                    ui.label(format!("Nothing was written. {advice}"));
                }
                ScrollArea::horizontal().show(ui, |ui| ui.add(egui::Label::new(RichText::new(text).monospace().size(13.0)).selectable(true)));
            }
            Ok(text) => {
                card(ui, GOOD, |ui| {
                    ui.label(big(if matches!(t, Task::Undo(_)) { "Changes undone" } else { "Done" }));
                    ui.label(RichText::new(text).size(16.5));
                });
            }
            Err(e) if e.starts_with(STOPPED) && e.contains(DO_NOT_START) => {
                ui.label(big("Stopped"));
                let advice = e.trim_start_matches(STOPPED).trim_start_matches(". ");
                callout(ui, Badge::Stop, "Do not turn on this headset yet", |ui| {
                    let body = advice.strip_prefix("Do not turn on this headset yet: ").unwrap_or(advice);
                    ui.label(sentence(body));
                });
            }
            Err(e) if e.starts_with(STOPPED) => {
                ui.label(big("Stopped"));
                ui.label("You can resume later and Phydre will pick up where it left off. If nothing was written yet, the headset was not changed.\nIf the display is dark, hold Power for 15 seconds, then press Power once briefly.");
            }
            Err(e) => {
                callout(ui, Badge::Error, failure(t), |ui| {
                    ui.label(RichText::new(sentence(e)).size(15.5));
                });
                ui.label(if hopeless { "You can help us support this version: collect files from the headset (it only reads), or save a diagnostic report." } else { "Click Try again to resume, or save a diagnostic report." });
            }
        }
        if failed && !self.note.is_empty() {
            ui.label(&self.note);
        }
        ui.add_space(6.0);
        nav.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let (Task::PairingHelp(on), Ok(_)) = (t, r) {
                self.help_serial = if *on {
                    s.about.as_ref().map(|a| a.serial.clone()).or_else(|| Some(String::new()))
                } else {
                    None
                };
            }
            if matches!(t, Task::PairingHelp(_)) && r.is_ok() && main_button(ui, "Connect", true) {
                return self.go(Page::Connect);
            }
            if r.is_err() && !hopeless && main_button(ui, "Try again", true) {
                self.note.clear();
                self.worker.start(t.clone());
            }
            if hopeless && main_button(ui, "Save report…", true) || failed && !hopeless && button(ui, "Save report…") {
                self.save_report(s);
            }
            if hopeless && button(ui, "Collect files…") {
                self.note.clear();
                self.worker.start(Task::Collect(collect::place(&self.folder)));
            }
            if let (Task::Collect(to), Ok(_)) = (t, r) {
                if main_button(ui, "Open folder", true) {
                    open_folder(to);
                }
            }
            if back(ui, "Home") {
                self.go(Page::Start);
            }
        });
    }

    fn help_for(&self, s: &Shown) -> bool {
        let Some(ref h) = self.help_serial else { return false };
        if h.is_empty() {
            return true;
        }
        s.about.as_ref().is_none_or(|a| a.serial == *h)
    }

    fn connect(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown) {
        let here = one_healthy_lumin(s).is_some();
        let now = ui.input(|i| i.time);
        self.dark = s.seen.iter().any(|x| x.mode != Mode::Lumin).then(|| self.dark.unwrap_or(now));
        let dark = self.dark.is_some_and(|t| now - t > 6.0);
        if matches!(s.busy, Some(Task::Finish(_) | Task::Apps)) {
            nav.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.stopping {
                    // One question to the headset is never broken off.
                    ui.weak("Stopping. This can take up to 90 seconds if the headset is still asking.");
                } else if button(ui, "Stop") {
                    self.worker.stop();
                    self.stopping = true;
                }
            });
            ui.label(big("Check inside the headset"));
            return card(ui, ACCENT, |ui| {
                ui.label(RichText::new("Put the headset on. It may ask to allow USB debugging. Check the box to always trust this computer, then accept with the Control.\n\nNo prompt? This computer may already be trusted. Just wait a moment.").size(16.5));
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spinner();
                    ui.weak(s.log.last().map_or("", |entry| entry.text.as_str()));
                });
            });
        }
        match &s.done {
            // With the pairing help on, switching that off comes first.
            Some((Task::Finish(_), Ok(_))) => {
                self.ready_serial = s.about.as_ref().map(|a| a.serial.clone());
                let help_on = self.help_for(s);
                return self.go(if self.fresh && self.copy && self.root && !help_on { Page::Keep } else { Page::Ready });
            }
            // Also after a restart of this program, which then does not know about the help.
            Some((Task::Finish(_), Err(e))) if e == crate::lumin::HELP_ON => {
                self.help_serial = s.about.as_ref().map(|a| a.serial.clone()).or_else(|| Some(String::new()));
                self.ready_serial = s.about.as_ref().map(|a| a.serial.clone());
                return self.go(Page::Ready);
            }
            Some((Task::Finish(_) | Task::Apps, Err(e))) if e == STOPPED => self.worker.clear(),
            // It is not running, so "Try again" could only fail again. The page below says what to do,
            // also when a change is not finished. The way to the pairing help stays: that starts here too.
            Some((Task::Finish(_), Err(e))) if dark && e != crate::mldb::NO_TRUST => self.worker.clear(),
            Some((Task::Finish(_), Err(e))) => {
                let e = e.clone();
                return self.not_connected(ui, nav, s, &e);
            }
            _ => {}
        }
        if self.blocked(s).is_some() && !here {
            ui.label(big("Setup incomplete"));
            self.warning(ui, s);
            if main_button(nav, "Resume setup", true) {
                self.go(Page::Before);
            }
            return;
        }
        if s.seen.len() > 1 {
            inline_note(ui, Badge::Warning, "Multiple headsets connected:", "Unplug all but one headset before connecting.");
        }
        let (title, text) = if dark {
            ("Start the headset", "The headset is waiting with a dark display.\n\n1. Hold Power for 15 seconds, then let go.\n2. Press Power once briefly.")
        } else if here {
            ("Put the headset on", "Continue until you see the circular home menu with your apps. A new headset shows a couple of screens first:\n•  “Where would you like to store world feature map data?”: choose On-device.\n•  “Begin mapping your space”: you can skip this.\n\nLeave the cable plugged in, and do not connect to Wi-Fi.")
        } else if !self.fresh && s.seen.is_empty() {
            ("Connect your headset", "To manage apps, connect your headset with a USB-C data cable and wait for the home menu.")
        } else {
            ("Starting the headset", "The headset restarts automatically and takes 1 to 2 minutes.\n\n•  Still dark after 2 minutes? Press Power once briefly.\n•  Already see the display? Unplug the cable from the Lightpack, wait 5 seconds, and plug it back in. Computers often detect the headset only after reconnecting.")
        };
        ui.label(big(title));
        card(ui, if here { GOOD } else { ACCENT }, |ui| {
            ui.label(RichText::new(text).size(16.5));
            if !here {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Waiting for the headset…");
                });
            }
            if let Some(a) = s.about.as_ref().filter(|_| here) {
                ui.add_space(6.0);
                details(ui, a, self.allow_untested);
            }
        });
        self.trouble(ui, s);
        nav.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if main_button(ui, "I see the home menu", here && s.busy.is_none()) {
                self.worker.start(Task::Finish(self.root));
            }
            if back(ui, "Home") {
                self.go(Page::Start);
            }
        });
        if here {
            egui::CollapsingHeader::new("Setup screen still visible").show(ui, |ui| {
                ui.label("Wait 5 minutes, then restart the headset. If the setup screen remains, return to setup to resume.");
            });
        }
    }

    fn not_connected(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown, e: &str) {
        let root = needs_root(e);
        let title = if root { "Connected, but root access did not respond" } else { "Connection failed" };
        callout(ui, Badge::Warning, title, |ui| {
            ui.label(RichText::new(sentence(e)).size(15.5));
        });
        let silent = e == crate::mldb::NO_TRUST;
        if silent {
            card(ui, ACCENT, |ui| {
                ui.label(slate::bold("No prompt in the headset?", 18.0));
                ui.label("Many new headsets never show the USB debugging prompt. Temporary auto-pair mode lets the headset trust a connected computer without asking. You will need to hold the two buttons twice: once to turn it on, and once to turn it off.");
            });
        }
        if !self.note.is_empty() {
            ui.label(&self.note);
        }
        nav.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if silent {
                if main_button(ui, "Enable auto-pair mode", true) {
                    self.worker.start(Task::PairingHelp(true));
                }
                if button(ui, "Try again") {
                    self.worker.start(Task::Finish(self.root));
                }
            } else if main_button(ui, "Try again", true) {
                self.worker.start(Task::Finish(self.root));
            }
            if button(ui, "Save report…") {
                self.save_report(s);
            }
            if root && button(ui, "Continue without root") {
                self.root = false;
                self.go(Page::Ready);
                self.worker.start(Task::Apps);
            }
            if back(ui, "Home") {
                self.go(Page::Start);
            }
        });
    }

    fn ready(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown) {
        let free = s.busy.is_none();
        let active = one_healthy_lumin(s);
        let swapped = self.ready_serial.as_deref().is_some_and(|exp| active.is_some_and(|cur| cur != exp));
        if self.help_for(s) {
            callout(ui, Badge::Warning, "Paired. Now turn auto-pair mode off", |ui| {
                ui.label("This computer is now trusted and saved on the headset. Turn auto-pair mode back off so apps, root access, and backups work again. You will need to hold the two buttons one more time.");
            });
            if main_button(nav, "Turn off auto-pair mode", free) {
                self.worker.start(Task::PairingHelp(false));
            }
            return;
        }
        let still_here = active.is_some() && !swapped;
        card(ui, if still_here { GOOD } else { WAIT }, |ui| {
            ui.label(big(if swapped { "Different headset connected" } else { "Your headset is ready" }));
            if swapped {
                ui.label("Another headset was plugged in. Go Home to check its status before installing apps.");
            } else if active.is_none() {
                ui.label("Reconnect your headset over USB-C to install apps or run a backup.");
            } else {
                ui.label("You can now install apps from this computer.");
            }
            if let Some(a) = s.about.as_ref().filter(|_| active.is_some()) {
                ui.add_space(4.0);
                details(ui, a, self.allow_untested);
                ui.horizontal_wrapped(|ui| {
                    ui.weak("Last backup");
                    match self.saved.iter().find(|b| b.0.files && !b.0.before && b.0.serial == a.serial) {
                        Some((b, n)) => ui.label(format!("{} ({})", backup::date(b.made), backup::size(*n))),
                        None if self.there => ui.label(slate::bold("None yet", 14.5).color(WAIT_TEXT)),
                        None => ui.weak("Unknown (backup folder is currently unavailable)"),
                    }
                });
            }
        });
        inline_note(ui, Badge::Warning, "Keep offline:", "An update could undo setup. Avoid factory resets, as they have not been tested. The headset clock may show a wrong date offline (like July 8), but apps and backups still work fine.");
        ui.horizontal_wrapped(|ui| {
            if button(ui, "Back up") {
                self.go(Page::Backup);
            }
            if ui.add_enabled(still_here && free, egui::Button::new("Install test app (Desk Timer)").min_size(vec2(96.0, 32.0)).corner_radius(6)).clicked() {
                let serial = active.unwrap_or_default().to_owned();
                self.go(Page::Apps);
                self.worker.start(Task::FirstApp(serial));
            }
        });
        if main_button(nav, "Manage apps", free && still_here) {
            self.go(Page::Apps);
        }
        if back(nav, "Home") {
            self.go(Page::Start);
        }
    }

    fn apps(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown) {
        let active_serial = one_healthy_lumin(s).map(str::to_owned);
        if active_serial != self.apps_serial {
            if !self.install_queue.is_empty() {
                self.drop_notice = "Remaining queued installs were canceled because the headset changed or disconnected.".into();
            }
            self.apps_serial = active_serial.clone();
            self.remove = None;
            self.pending_replace = None;
            self.install_queue.clear();
            self.install_total = 0;
        }
        let connected = active_serial.is_some();
        let mut free = s.busy.is_none() && connected;
        if free && self.pending_replace.is_none() && !self.install_queue.is_empty() {
            if matches!(&s.done, Some((Task::Install { .. }, Err(_)))) {
                let skipped: Vec<String> = self.install_queue.drain(..).map(|p| {
                    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
                }).collect();
                let failed_name = self.current_install.take().unwrap_or_else(|| "previous file".into());
                self.drop_notice = format!("Stopped batch after {failed_name} failed (not installed: {}).", skipped.join(", "));
                self.install_total = 0;
            } else if let Some(next) = self.install_queue.pop_front() {
                if self.start_or_confirm_install(next, s) {
                    free = false;
                }
            }
        } else if free && self.pending_replace.is_none() {
            self.install_total = 0;
            self.current_install = None;
        }
        ui.label(big("Apps"));
        if let Some(a) = s.about.as_ref().filter(|_| connected) {
            let mut parts = vec![a.name.clone(), a.serial.clone()];
            if let Some(sys) = a.system() {
                parts.push(sys.split(" (").next().unwrap_or(&sys).to_string());
            }
            if let Some(b) = a.battery {
                parts.push(format!("{b}%"));
            }
            ui.add(egui::Label::new(RichText::new(parts.join(" · ")).weak()).truncate());
        } else if s.seen.len() > 1 {
            inline_note(ui, Badge::Warning, "Multiple headsets connected:", "Unplug all but one headset to manage apps.");
        } else {
            inline_note(ui, Badge::Warning, "No headset connected:", "Connect one awake Magic Leap One headset over USB-C to manage apps.");
        }
        if s.shaky {
            inline_note(ui, Badge::Warning, "Unsteady connection:", words::SHAKY);
        }
        if let Some((_, r)) = s.done.as_ref().filter(|(t, _)| !matches!(t, Task::Root { .. })) {
            match (&s.done, r) {
                // With its list. Before there is one, a failure is like any other.
                (Some((Task::SaveApps { .. }, _)), Err(t)) if t.contains('\n') => callout(ui, Badge::Warning, "Not every app is saved", |ui| {
                    ui.add(egui::Label::new(t).selectable(true));
                }),
                _ => outcome(ui, r),
            }
        }
        if let Some((Task::SaveApp { to, .. }, Ok(_))) = &s.done {
            if button(ui, "Open folder") {
                open_folder(to);
            }
        }
        if let Some((Task::SaveApps { to, .. }, Ok(t) | Err(t))) = &s.done {
            ui.horizontal(|ui| {
                if button(ui, "Open folder") {
                    open_folder(to);
                }
                if button(ui, "Copy list") {
                    self.apps_notice = (t.clone(), self.clip.copy(t));
                }
                // Not beside the next list.
                if self.apps_notice.0 == *t {
                    slate::said(ui, &self.apps_notice.1);
                }
            });
        }
        if let Some(t) = &s.busy {
            ui.horizontal(|ui| {
                let copied = s.now.as_ref().and_then(|n| n.done).filter(|_| matches!(t, Task::SaveApp { .. } | Task::SaveApps { .. }));
                match s.sending.or(copied) {
                    Some(f) if f < 1.0 => {
                        ui.allocate_ui(vec2(200.0, 24.0), |ui| slate::meter(ui, Some(f)));
                    }
                    _ => drop(ui.spinner()),
                }
                let text = match t {
                    Task::Install { .. } if self.install_total > 1 => {
                        let idx = self.install_total.saturating_sub(self.install_queue.len());
                        format!("Installing ({idx} of {}). Wear the headset: it may ask you to trust the app's developer.", self.install_total)
                    }
                    Task::Install { .. } | Task::FirstApp(_) => "Installing. Wear the headset: it may ask you to trust the app's developer.".into(),
                    Task::Root { .. } => "The developer tools are running a command.".into(),
                    Task::SaveApp { .. } | Task::SaveApps { .. } => s.now.as_ref().map_or("Saving a copy.".into(), |n| format!("{}. {}", n.title, n.text)),
                    _ => "Connecting.".into(),
                };
                ui.label(text);
            });
        }
        if let Some((path, pkg, title, ver)) = self.pending_replace.clone() {
            callout(ui, Badge::Warning, "Replace installed app?", |ui| {
                let full = ml1_mpk::manifest::full_name(&title, &ver);
                ui.label(format!("{full} ({pkg}) is already installed on this headset. Replacing it may overwrite an app you can no longer download."));
                if pkg == crate::mldb::ROOT_APP {
                    ui.label(slate::bold("This package is also used for Phydre's root and backup channel.", 14.0).color(WAIT_TEXT));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if button(ui, "Cancel") {
                        self.pending_replace = None;
                    }
                    if caution_button(ui, "Replace app", free) {
                        let serial = self.apps_serial.clone().unwrap_or_default();
                        self.current_install = path.file_name().map(|n| n.to_string_lossy().into_owned());
                        self.pending_replace = None;
                        self.remove = None;
                        self.worker.start(Task::Install { path, serial });
                    }
                });
            });
        }
        let hovered_label: Option<String> = ui.input(|i| {
            let files = &i.raw.hovered_files;
            if files.is_empty() {
                None
            } else if files.len() == 1 {
                Some(files[0].path.as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "app file".into()))
            } else {
                Some(format!("{} files", files.len()))
            }
        });
        if drop_zone(ui, hovered_label.as_deref(), free && self.pending_replace.is_none()) {
            if let Some(paths) = rfd::FileDialog::new().add_filter("Magic Leap app", &["mpk"]).pick_files() {
                self.remove = None;
                self.enqueue_mpks(paths, s);
            }
        }
        let dropped: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            if free && self.pending_replace.is_none() {
                self.remove = None;
                self.enqueue_mpks(dropped, s);
            } else {
                self.drop_notice = "Wait for the current action to finish before dropping files.".into();
            }
        }
        if !self.drop_notice.is_empty() {
            inline_note(ui, Badge::Warning, "Notice:", &self.drop_notice);
        }
        // Known only once the headset has answered; the job itself looks too.
        let root = s.about.as_ref().is_some_and(|a| a.root != Some(false));
        ui.horizontal_wrapped(|ui| {
            let there = s.apps.iter().any(|a| a == lumin::FIRST);
            if ui.add_enabled(free && self.pending_replace.is_none(), egui::Button::new(if there { "Update Desk Timer" } else { "Install Desk Timer (test app)" }).min_size(vec2(96.0, 32.0)).corner_radius(6)).clicked() {
                if let Some(serial) = self.apps_serial.clone() {
                    self.drop_notice.clear();
                    self.remove = None;
                    self.worker.start(Task::FirstApp(serial));
                }
            }
            if ui.add_enabled(s.busy.is_none() && self.pending_replace.is_none(), egui::Button::new("Refresh").min_size(vec2(96.0, 32.0)).corner_radius(6)).clicked() {
                self.remove = None;
                self.worker.start(Task::Apps);
            }
            let b = ui.add_enabled(free && root && !s.apps.is_empty() && self.pending_replace.is_none(), egui::Button::new("Save all apps").min_size(vec2(96.0, 32.0)).corner_radius(6));
            let b = b.on_hover_text("Saves every added app as an .mpk file on this computer, one after the other, and lists those that cannot be saved. Apps that are saved already are not copied again.");
            if b.on_disabled_hover_text(NEEDS_ROOT).clicked() {
                if let Some(serial) = self.apps_serial.clone() {
                    self.remove = None;
                    self.worker.start(Task::SaveApps { serial, to: backup::app::place(&self.folder) });
                }
            }
        });
        // Each app has a "Stop" of its own, so these say what they stop. Down here nothing moves when they go.
        let what = match &s.busy {
            Some(Task::SaveApp { .. } | Task::SaveApps { .. }) => Some("Stop copying"),
            Some(Task::Apps | Task::Finish(_)) => Some("Stop connecting"),
            _ => None,
        };
        nav.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(what) = what {
                if self.stopping {
                    ui.weak("Stopping safely…");
                } else if button(ui, what) {
                    self.worker.stop();
                    self.stopping = true;
                }
            }
            if back(ui, "Back") {
                self.go(Page::Start);
            }
        });
        if s.apps.is_empty() && free {
            ui.add_space(6.0);
            ui.weak("No apps listed yet. Click Refresh or drop an .mpk file above.");
        }
        for a in &s.apps {
            let needed = a == crate::mldb::ROOT_APP;
            let armed = self.remove.as_ref().is_some_and(|(name, _)| name == a);
            let serial = self.apps_serial.clone().unwrap_or_default();
            let copy = Task::SaveApp { app: a.clone(), serial: serial.clone(), to: backup::app::place(&self.folder) };
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(free && !armed, |ui| {
                    // The root shell answers through this one.
                    let b = ui.add_enabled(!needed, egui::Button::new("Remove…"));
                    if b.on_disabled_hover_text("Root access requires this app").clicked() {
                        (self.remove, self.remove_opened) = (Some((a.clone(), false)), true);
                    }
                    let b = ui.add_enabled(!needed && root, egui::Button::new("Save a copy"));
                    let why = if needed { "This app came with the headset" } else { NEEDS_ROOT };
                    if b.on_hover_text("Saves this app as an .mpk file on this computer, so that you can install it again").on_disabled_hover_text(why).clicked() {
                        self.remove = None;
                        self.worker.start(copy.clone());
                    }
                    if ui.button("Stop").clicked() {
                        self.remove = None;
                        self.worker.start(Task::Stop { app: a.clone(), serial: serial.clone() });
                    }
                    if ui.button("Start").clicked() {
                        self.remove = None;
                        self.worker.start(Task::Start { app: a.clone(), serial: serial.clone() });
                    }
                });
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(a).truncate());
                    if needed {
                        ui.add(egui::Label::new(RichText::new("·  Required for root access").weak()).truncate());
                    }
                });
            });
            if armed {
                let opened = std::mem::take(&mut self.remove_opened);
                let question = ui.scope(|ui| callout(ui, Badge::Warning, "Remove this app?", |ui| {
                    ui.label(format!("{a} and everything saved in it will be deleted from the headset. Magic Leap's store is closed: many apps can no longer be downloaded."));
                    let mut sure = self.remove.as_ref().is_some_and(|r| r.1);
                    ui.checkbox(&mut sure, "I have a copy of this app, or I do not need it any more");
                    self.remove = Some((a.clone(), sure));
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if button(ui, "Cancel") {
                            self.remove = None;
                        }
                        if ui.add_enabled_ui(free && root, |ui| button(ui, "Save a copy first")).inner {
                            self.remove = None;
                            self.worker.start(copy.clone());
                        }
                        if danger_button(ui, "Remove for good", free && sure && !needed) {
                            self.remove = None;
                            self.worker.start(Task::Uninstall { app: a.clone(), serial: serial.clone() });
                        }
                    });
                }));
                if opened {
                    question.response.scroll_to_me(None);
                }
            }
            ui.separator();
        }
    }

    fn enqueue_mpks(&mut self, paths: Vec<PathBuf>, s: &Shown) {
        let (mpks, bad): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter()
            .partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mpk")));
        if !bad.is_empty() {
            let names: Vec<String> = bad.iter()
                .map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string()))
                .collect();
            self.drop_notice = format!("Only .mpk app files can be installed (ignored: {}).", names.join(", "));
        } else {
            self.drop_notice.clear();
        }
        if !mpks.is_empty() {
            self.install_total = mpks.len();
            let mut iter = mpks.into_iter();
            if let Some(first) = iter.next() {
                self.install_queue.extend(iter);
                self.start_or_confirm_install(first, s);
            }
        }
    }

    /// Inspects an .mpk manifest before installing; if it replaces an installed app, asks first.
    /// Reads only the ZIP central directory and `manifest.xml` so multi-GB packages never stall the UI.
    fn start_or_confirm_install(&mut self, path: PathBuf, s: &Shown) -> bool {
        if let Ok(file) = std::fs::File::open(&path) {
            if let Ok(manifest) = ml1_mpk::check::peek_manifest(&file) {
                if s.apps.iter().any(|a| a == &manifest.package) {
                    self.pending_replace = Some((path, manifest.package, manifest.title, manifest.version));
                    return false;
                }
            }
        }
        let serial = self.apps_serial.clone().unwrap_or_default();
        self.current_install = path.file_name().map(|n| n.to_string_lossy().into_owned());
        self.worker.start(Task::Install { path, serial });
        true
    }

    /// A window of its own, so that nobody meets a root shell on the way to their apps.
    fn developer(&mut self, ui: &Ui, s: &Shown) {
        // Kept here: the next work in the main window clears its result.
        if let Some((Task::Root { command: c, .. }, r)) = &s.done {
            if self.output.as_ref().is_none_or(|o| (&o.0, &o.1) != (c, r)) {
                self.output = Some((c.clone(), r.clone()));
                self.tools_notice = Default::default();
            }
        }
        if !self.tools {
            return;
        }
        let window = egui::ViewportBuilder::default().with_title("Phydre Unlock: Developer tools").with_icon(slate::icon())
            .with_app_id("phydre-unlock").with_inner_size([680.0, 600.0]).with_min_inner_size([480.0, 400.0]);
        let closed = ui.ctx().clone().show_viewport_immediate(tools_id(), window, |ui, _| {
            let frame = Frame::new().fill(ui.visuals().panel_fill).inner_margin(20);
            egui::CentralPanel::default().frame(frame).show(ui, |ui| {
                ScrollArea::vertical().id_salt("tools").auto_shrink(false).show(ui, |ui| self.tools(ui, s));
            });
            ui.input(|i| i.viewport().close_requested())
        });
        if closed {
            self.tools = false;
        }
    }

    fn tools(&mut self, ui: &mut Ui, s: &Shown) {
        let free = s.busy.is_none() && s.plan.is_none();
        let here = s.about.as_ref().filter(|_| matches!(&s.seen[..], [one] if one.mode == Mode::Lumin && one.trouble.is_none()));
        ui.label(big("Developer tools"));
        ui.weak(here.map_or("No headset connected.".into(), About::line));
        card(ui, slate::LINE, |ui| {
            ui.label(slate::bold("Root shell", 16.0));
            if let Some(here) = here.filter(|a| a.root == Some(true)) {
                ui.horizontal(|ui| {
                    let wide = (ui.available_width() - 80.0).max(120.0);
                    let field = ui.add(TextEdit::singleline(&mut self.command).hint_text("one command, for example: id").desired_width(wide).font(egui::TextStyle::Monospace));
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let ready = free && !self.command.trim().is_empty();
                    if (ui.add_enabled(ready, egui::Button::new("Run")).clicked() || enter) && ready {
                        self.worker.start(Task::Root { command: self.command.clone(), serial: here.serial.clone() });
                    }
                });
            } else {
                ui.label("Available if this headset was set up with root access. Put it on or keep it awake at the home menu.");
                if ui.add_enabled(free && here.is_some(), egui::Button::new("Open root shell")).clicked() {
                    self.worker.start(Task::Finish(true));
                }
                if let Some((Task::Finish(true), Err(e))) = &s.done {
                    ui.colored_label(BAD_TEXT, sentence(e));
                }
            }
            if let Some(t) = &s.busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(match t {
                        Task::Root { .. } => "Running. The headset polls for commands every 10 seconds.",
                        Task::Finish(_) => "Connecting. Check inside the headset.",
                        _ => "The main window is busy with the headset.",
                    });
                });
            }
            if let Some((command, r)) = &self.output {
                let (Ok(text) | Err(text)) = r;
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(RichText::new(format!("# {command}")).monospace().strong()).truncate());
                    if ui.button("Copy output").clicked() {
                        self.tools_notice = ("output", self.clip.copy(text));
                    }
                    if self.tools_notice.0 == "output" {
                        slate::said(ui, &self.tools_notice.1);
                    }
                });
                ScrollArea::both().id_salt("answer").max_height(190.0).auto_shrink([false, true]).show(ui, |ui| {
                    let text = RichText::new(text.trim_end()).monospace().size(13.0);
                    ui.add(egui::Label::new(if r.is_ok() { text } else { text.color(BAD_TEXT) }).selectable(true).extend());
                });
            }
            inline_note(ui, Badge::Warning, "Caution:", "Root access can permanently break the headset. Never write to partitions or factory-reset it.");
        });
        card(ui, slate::LINE, |ui| {
            ui.label(slate::bold("AI agents", 16.0));
            ui.label("Any agent that can run commands on this computer can work with the headset (Claude Code, Codex, Gemini CLI, OpenCode, or a local model). Paste this prompt and add your request:");
            let text = for_agents();
            ui.add(egui::Label::new(RichText::new(&text).monospace().size(13.0)).selectable(true).wrap());
            ui.horizontal(|ui| {
                if ui.button("Copy text").clicked() {
                    self.tools_notice = ("prompt", self.clip.copy(&text));
                }
                if self.tools_notice.0 == "prompt" {
                    slate::said(ui, &self.tools_notice.1);
                }
            });
            if cfg!(windows) {
                ui.weak("On Windows this requires the command-line download, phydre.exe.");
            }
            ui.weak("This tells the agent what it can run on its own and what needs your approval. It is a guide, not a hard lock.");
            ui.add_space(6.0);
            ui.label(slate::bold("Recent agent activity", 16.0));
            if s.agents.now.is_none() && s.agents.done.is_empty() {
                ui.weak("Nothing yet. Once an agent reads its guide, its activity appears here and at the bottom of the main window.");
            }
            if let Some(w) = &s.agents.now {
                act(ui, "now", &w.name, &w.what, None);
            }
            for d in s.agents.done.iter().rev().take(ACTS) {
                act(ui, &turn::ago(d.at), &d.name, &d.what, Some(d.trouble.as_deref()));
            }
        });
        card(ui, if self.allow_untested { WAIT } else { slate::LINE }, |ui| {
            ui.label(slate::bold("Experimental firmware testing", 16.0));
            if ui.checkbox(&mut self.allow_untested, "Allow untested Lumin OS releases (community testing)").changed() {
                self.worker.set_allow_untested(self.allow_untested);
            }
            inline_note(
                ui,
                Badge::Warning,
                "Community testers only:",
                "Only tested on Lumin OS 0.98.35 (and one 0.98.30 headset). Run Check the headset first: it only reads. Then save a diagnostic report to share. If the release name is elsewhere or any block differs, nothing is written. Resets when Phydre closes.",
            );
        });
    }

    /// Where backups go. The choice stays for the next time.
    fn into(&mut self, ui: &mut Ui) {
        let mut picked = None;
        ui.horizontal(|ui| {
            ui.weak("Backup folder");
            let max_chars = if ui.available_width() < 520.0 { 22 } else { 40 };
            let shown_path = short_path(&self.folder, max_chars);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Change…").clicked() {
                    picked = rfd::FileDialog::new().set_title("Choose the parent folder for all headsets").pick_folder();
                }
                if self.there && self.folder.exists() && ui.button("Open").clicked() {
                    open_folder(&self.folder);
                }
                if let Some(n) = self.room {
                    ui.weak(format!("({} free)", backup::size(n)));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(shown_path).selectable(true).truncate())
                        .on_hover_text(self.folder.display().to_string());
                });
            });
        });
        if let Some(p) = picked {
            self.choose(p);
        }
        if !self.there {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(BAD_TEXT, "Folder unavailable. Connect the drive or choose another folder.");
                if ui.button("Refresh").clicked() {
                    self.choose(self.folder.clone());
                }
            });
        }
        if !self.note.is_empty() {
            ui.colored_label(BAD_TEXT, &self.note);
        }
    }

    fn choose(&mut self, p: PathBuf) {
        self.note = backup::set_root(&p).err().unwrap_or_default();
        self.delete = None;
        self.folder = p;
        self.read_backups();
        self.read_library();
    }

    /// The end of the setup, before anything else is done with the headset.
    fn keep(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown) {
        let active = self.backup_serial.clone();
        let swapped = self.ready_serial.as_deref().is_some_and(|exp| active.as_deref().is_some_and(|cur| cur != exp));
        ui.label(big("Back up your headset"));
        if swapped {
            inline_note(ui, Badge::Warning, "Different headset connected:", "Reconnect the headset you just set up before backing up.");
        }
        card(ui, if swapped { WAIT } else { ACCENT }, |ui| {
            if let Some(serial) = active.as_deref() {
                ui.weak(format!("Headset {serial}"));
            }
            ui.label(RichText::new("Save your data and the factory calibration for this headset’s lenses, cameras and sensors.").size(16.5));
            ui.add_space(4.0);
            ui.label(slate::bold("Allow about five minutes. Keep the headset connected.", 15.5).color(ACCENT));
            ui.label(format!("If you do not wear it, it can go to sleep and disconnect. {}", backup::NO_SLEEP));
            ui.weak("Each headset has its own folder, named by serial number.");
            self.into(ui);
        });
        self.backup_button(nav, s.busy.is_none() && !swapped, Extra::Nothing);
        if back(nav, "Skip backup") {
            self.go(Page::Ready);
        }
    }

    fn backup_button(&mut self, ui: &mut Ui, free: bool, extra: Extra) {
        let label = match extra {
            Extra::Nothing => "Back up now",
            Extra::Startup => "Back up with kernel",
            Extra::All => "Back up with partitions",
        };
        if main_button(ui, label, free && self.there && self.backup_serial.is_some()) {
            if let Some(serial) = &self.backup_serial {
                self.worker.start(Task::Backup { serial: serial.clone(), to: self.folder.clone(), extra });
            }
        }
    }

    fn restart_outcome(&mut self, ui: &mut Ui, s: &Shown) {
        if let Some((Task::Restart(_), r)) = &s.done {
            if r.is_ok() {
                if s.seen.is_empty() {
                    self.restart_saw_away = true;
                    outcome(ui, r);
                } else if self.restart_saw_away && one_healthy_lumin(s).is_some() {
                    self.restart_saw_away = false;
                    self.worker.clear();
                } else {
                    outcome(ui, r);
                }
            } else {
                outcome(ui, r);
            }
        }
    }

    fn backup(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown) {
        self.warning(ui, s);
        self.into(ui);
        let free = s.busy.is_none() && self.blocked(s).is_none();
        let edge = ui.visuals().widgets.noninteractive.bg_stroke.color;
        match self.backup_tab {
            BackupTab::BackUp => {
                self.trouble(ui, s);
                self.restart_outcome(ui, s);
                if s.seen.len() > 1 {
                    inline_note(ui, Badge::Warning, "Multiple headsets connected:", "Unplug all but one headset to back up or restore.");
                } else if self.backup_serial.is_none() && self.blocked(s).is_none() {
                    callout(ui, Badge::Warning, "Connect your headset", |ui| {
                        ui.label("Power on the headset, wait for the home menu, and plug it in. The headset must already be set up.");
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.weak("Looking for the headset…");
                        });
                    });
                }
                if one_healthy(s) {
                    if let Some(b) = s.about.as_ref().and_then(|a| a.battery).filter(|&b| b < 50) {
                        inline_note(ui, Badge::Warning, "Low battery:", &format!("Headset battery is at {b}%. Charge before starting if possible."));
                    }
                }
                let needed = match self.extra {
                    Extra::Nothing => 500 * 1024 * 1024,
                    Extra::Startup => 1024 * 1024 * 1024,
                    Extra::All => 19 * 1024 * 1024 * 1024,
                };
                if self.there {
                    if let Some(avail) = self.room.filter(|&n| n < needed) {
                        inline_note(ui, Badge::Warning, "Low disk space:", &format!("Only {} free in this folder (estimated {} needed). Choose another folder or free space before starting.", backup::size(avail), backup::size(needed)));
                    }
                }
                card(ui, edge, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(slate::bold("Back up this headset", 18.0));
                        if let Some(serial) = &self.backup_serial {
                            ui.weak(format!("·  Headset {serial}"));
                        }
                    });
                    ui.label("Save settings, room maps, app data, and factory calibration. Allow about 5 minutes per GB.");
                    ui.label(format!("If you are not wearing the headset, it may go to sleep and disconnect. {}", backup::NO_SLEEP));
                    let title = match self.extra {
                        Extra::Nothing => "Advanced backup options",
                        Extra::Startup => "Advanced · Kernel and startup files selected",
                        Extra::All => "Advanced · All partitions selected",
                    };
                    egui::CollapsingHeader::new(title)
                        .id_salt("backup-options").show(ui, |ui| {
                            ui.label("Extra copies for safekeeping. Phydre cannot restore partition images back onto a headset.");
                            ui.radio_value(&mut self.extra, Extra::Nothing, "None (recommended)");
                            ui.radio_value(&mut self.extra, Extra::Startup, "Kernel and startup files (about 500 MB, 10 minutes)");
                            ui.radio_value(&mut self.extra, Extra::All, "All partitions (about 18 GB, about 1 hour)");
                        });
                });
                egui::CollapsingHeader::new("Backup details").show(ui, |ui| {
                    ui.label(words::BACKUP);
                });
                self.backup_button(nav, free, self.extra);
            }
            BackupTab::Restore => {
                self.trouble(ui, s);
                self.restart_outcome(ui, s);
                if s.seen.len() > 1 {
                    inline_note(ui, Badge::Warning, "Multiple headsets connected:", "Unplug all but one headset to back up or restore.");
                } else if self.backup_serial.is_none() && self.blocked(s).is_none() {
                    callout(ui, Badge::Warning, "Connect your headset", |ui| {
                        ui.label("Power on the headset, wait for the home menu, and plug it in. The headset must already be set up.");
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.weak("Looking for the headset…");
                        });
                    });
                } else if let Some(mark) = self.backup_serial.as_ref().map(|m| self.home.join(m).join(backup::CUT_OFF)).filter(|p| p.exists()) {
                    let dir = std::fs::read_to_string(&mark).ok()
                        .and_then(|raw| raw.lines().find_map(|l| l.strip_prefix("dir=")).map(str::trim).map(str::to_owned));
                    let several = dir.as_deref() == Some("");
                    let missing_orig = dir.is_some_and(|dir| !dir.is_empty() && !self.saved.iter().any(|(b, _)| b.dir.file_name().and_then(|n| n.to_str()) == Some(dir.as_str())));
                    callout(ui, Badge::Stop, "Previous restore was interrupted", |ui| {
                        if several {
                            ui.label("More than one restore was cut off. Some files may have been replaced while others were not. Restore any complete backup (all restorable files) below to finish recovery.");
                        } else if missing_orig {
                            ui.label("Some files may have been replaced while others were not, and the original backup is no longer in this folder. Restore any complete backup (all restorable files) below to finish recovery.");
                        } else {
                            ui.label("Some files may have been replaced while others were not. Select the same backup below and restore it again to finish the remaining files.");
                        }
                    });
                }
                let mut restore_from = None;
                card(ui, edge, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(slate::bold("Restore a backup", 18.0));
                        if let Some(serial) = &self.backup_serial {
                            ui.weak(format!("·  Headset {serial}"));
                        }
                    });
                    let Some(serial) = self.backup_serial.as_deref() else {
                        ui.weak("Connect one headset to view its backups.");
                        return;
                    };
                    if !self.there {
                        ui.weak("Connect the backup drive or choose another folder.");
                        return;
                    }
                    if self.saved.is_empty() {
                        ui.label(format!("No backups for headset {serial} yet."));
                        return;
                    }
                    ui.label("Select a backup for this headset. You will review all differences before anything is written. Allow about 6 minutes.");
                    for (b, bytes) in &self.saved {
                        let text = format!("{}: {} ({})", backup::date(b.made), b.what(), backup::size(*bytes));
                        ui.add_enabled_ui(b.files, |ui| {
                            if ui.radio(self.chosen.as_ref() == Some(&b.dir), text).clicked() {
                                self.chosen = Some(b.dir.clone());
                            }
                        });
                    }
                    ui.separator();
                    ui.radio_value(&mut self.what.calibration, false, "All restorable files (data and calibration)");
                    ui.radio_value(&mut self.what.calibration, true, "Factory calibration only");
                    ui.checkbox(&mut self.what.in_use, "Also replace files currently in use (restart headset right afterward)");
                    restore_from = self.saved.iter().find(|b| Some(&b.0.dir) == self.chosen.as_ref() && b.0.files && serial == b.0.serial).map(|b| b.0.clone());
                });
                if main_button(nav, "Compare with headset", free && restore_from.is_some()) {
                    self.worker.start(Task::Restore { from: Box::new(restore_from.unwrap()), what: self.what, keep: self.folder.clone() });
                }
            }
            BackupTab::Saved => self.saved_backups(ui, s),
        }
        if back(nav, "Back") {
            self.go(Page::Start);
        }
    }

    /// What is on this computer. Works without a headset.
    fn saved_backups(&mut self, ui: &mut Ui, s: &Shown) {
        let free = s.busy.is_none();
        if let Some((Task::Delete(_), r)) = &s.done {
            outcome(ui, r);
        }
        if self.there {
            let all: u64 = self.library.iter().map(|b| b.1).sum();
            ui.label(match self.library.len() {
                0 => "No backups here yet.".into(),
                1 => format!("1 backup, {}", backup::size(all)),
                n => format!("{n} backups, {} together", backup::size(all)),
            });
        }
        let mut serials: Vec<&str> = vec![];
        for (b, _) in &self.library {
            if !serials.contains(&&b.serial[..]) {
                serials.push(&b.serial);
            }
        }
        let (now, ui_time, mut ask, mut sure) = (backup::seconds(), ui.input(|i| i.time), None, None);
        for serial in serials {
            let mine: Vec<_> = self.library.iter().filter(|b| b.0.serial == serial).collect();
            let usable_count = mine.iter().filter(|o| o.0.files && !o.0.before).count();
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(slate::bold(&format!("Headset {serial}"), 18.0));
                ui.weak(backup::size(mine.iter().map(|b| b.1).sum()));
                if self.backup_serial.as_deref() == Some(serial) {
                    ui.colored_label(GOOD, "connected");
                }
            });
            for (b, bytes) in &mine {
                let armed_at = self.delete.as_ref().filter(|(dir, _)| dir == &b.dir).map(|(_, t)| *t);
                card(ui, if armed_at.is_some() { BAD } else { slate::LINE }, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(slate::bold(&backup::date(b.made), 15.0));
                        ui.weak(backup::ago(b.made, now));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(slate::bold(&backup::size(*bytes), 16.5)));
                    });
                    let what = b.what();
                    ui.label(what[..1].to_uppercase() + &what[1..]);
                    let Some(since) = armed_at else {
                        ui.horizontal(|ui| {
                            if ui.button("Open folder").clicked() {
                                open_folder(&b.dir);
                            }
                            if ui.add_enabled(free, egui::Button::new("Delete…")).clicked() {
                                ask = Some(Some((b.dir.clone(), ui_time)));
                            }
                        });
                        return;
                    };
                    let ready = ui_time - since >= CONFIRM_DELAY;
                    if !ready {
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    }
                    ui.add_space(4.0);
                    let folder_name = b.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| b.dir.display().to_string());
                    callout(ui, Badge::Risk, "Delete this backup permanently?", |ui| {
                        ui.weak(format!("Headset {} · {} · {}", b.serial, backup::date(b.made), folder_name));
                        if b.files && !b.before && usable_count == 1 {
                            ui.label("This is your only complete backup for this headset. It holds the factory calibration data, which cannot be recreated.");
                        }
                        if b.before {
                            ui.label("This backup contains the previous files replaced by a restore. Deleting it means you cannot undo that restore.");
                        }
                        ui.label(format!("Frees {} on this computer. Nothing changes on the headset.", backup::size(*bytes)));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if button(ui, "Keep backup") {
                                ask = Some(None);
                            }
                            if danger_button(ui, "Delete permanently", free && ready) {
                                sure = Some(b.clone());
                            }
                        });
                    });
                });
            }
        }
        if let Some(b) = sure {
            (self.delete, self.deleting) = (None, true);
            self.worker.start(Task::Delete(Box::new(b)));
        } else if let Some(a) = ask {
            self.delete = a;
        }
        if s.busy.is_some() && self.deleting {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Deleting…");
            });
        }
    }

    fn copying(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown) {
        let (title, text, done, pace) = match &s.now {
            Some(n) => (&n.title[..], &n.text[..], n.done, n.pace.as_ref()),
            None => ("Connecting", s.log.last().map_or("", |entry| entry.text.as_str()), None, None),
        };
        let lost = title == backup::LOST;
        if lost {
            slate::alert(ui, title, text);
        }
        card(ui, ACCENT, |ui| {
            if lost {
                ui.label(big("Waiting for the headset"));
            } else {
                if let Some(Task::Backup { extra, .. }) = &s.busy {
                    ui.weak(match extra {
                        Extra::Nothing => "Backup of your data and calibration",
                        Extra::Startup => "Backup with kernel and startup files",
                        Extra::All => "Full backup with every partition",
                    });
                }
                ui.label(big(title));
                ui.add_space(4.0);
                slate::meter(ui, done);
                if let Some(p) = pace {
                    slate::pace(ui, p);
                    ui.add_space(4.0);
                }
                ui.label(text);
            }
            let elapsed = s.started.map_or(0, |time| time.elapsed().as_secs());
            let hours = if elapsed < 3600 { String::new() } else { format!("{}:", elapsed / 3600) };
            ui.weak(format!("Elapsed  {hours}{:02}:{:02}", elapsed / 60 % 60, elapsed % 60));
        });
        // The clock runs also while nothing else is new.
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        if let Some(a) = &s.about {
            ui.weak(a.line());
        }
        self.console_toggle(ui, s);
        nav.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !cancellable(s) {
                ui.weak("Modifying the headset. Do not unplug or close Phydre.");
            } else if self.stopping {
                if !self.close_blocked {
                    ui.weak("Stopping safely…");
                }
            } else if button(ui, "Stop") {
                self.worker.stop();
                self.stopping = true;
            } else {
                ui.weak(&self.note);
            }
        });
    }

    fn copied(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown, t: &Task, r: &Result<String, String>) {
        let restore_serial = match t {
            Task::Restore { from, .. } => Some(from.serial.as_str()),
            _ => None,
        };
        let restore = restore_serial.is_some();
        let failed = matches!(r, Err(e) if e != STOPPED);
        let wrote = restore && s.restore_wrote;
        let can_restart = restore_serial.is_some_and(|exp| one_healthy_lumin(s) == Some(exp));
        match r {
            Ok(text) => card(ui, GOOD, |ui| {
                ui.label(big(if restore { "Restored" } else { "Backed up" }));
                if !restore {
                    if let Some(dir) = &s.last_backup {
                        let first_line = text.lines().next().unwrap_or("Backup saved");
                        let rest = text.split_once("\n\n").map(|(_, r)| r).unwrap_or("");
                        let folder_name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| short_path(dir, 40));
                        ui.label(RichText::new(format!("{} {}", first_line.trim_end_matches(':'), folder_name)).size(16.0))
                            .on_hover_text(dir.display().to_string());
                        if !rest.is_empty() {
                            ui.add_space(2.0);
                            ui.label(rest);
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if button(ui, "Open backup folder") {
                                open_folder(dir);
                            }
                            if button(ui, "Copy path") {
                                self.note = self.clip.copy(&dir.display().to_string());
                            }
                            slate::said(ui, &self.note);
                        });
                        return;
                    }
                }
                ui.add(egui::Label::new(RichText::new(text).size(16.0)).selectable(true));
                if wrote && !can_restart {
                    ui.add_space(4.0);
                    inline_note(ui, Badge::Warning, "Reconnect headset to restart:", &format!("Headset {} is no longer the only connected headset. Reconnect it (or restart it manually) so running apps load the restored files.", restore_serial.unwrap_or("")));
                }
            }),
            Err(e) if e == STOPPED => {
                ui.label(big("Stopped"));
                ui.label(match t {
                    Task::Restore { .. } => "No files were modified on the headset.",
                    Task::Backup { extra: Extra::Nothing, .. } => "No backup was saved. Any unfinished files were removed.",
                    Task::Backup { .. } => "Completed partition copies are kept and can be resumed on the next backup. Any unfinished data archive was removed.",
                    _ => "Stopped.",
                });
            }
            Err(e) => callout(ui, Badge::Error, failure(t), |ui| {
                ui.add(egui::Label::new(RichText::new(sentence(e)).size(15.5)).selectable(true));
                if needs_root(e) {
                    ui.label("Backup and restore require root access. Review the setup options to turn it on.");
                }
            }),
        }
        if failed && !self.note.is_empty() {
            ui.label(&self.note);
        }
        ui.add_space(6.0);
        nav.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if wrote && main_button(ui, "Restart the headset", can_restart) {
                let target = restore_serial.unwrap_or_default().to_owned();
                self.go(Page::Backup);
                return self.worker.start(Task::Restart(target));
            }
            if r.is_err() && main_button(ui, "Try again", true) {
                self.note.clear();
                return self.worker.start(t.clone());
            }
            if failed && button(ui, "Save report…") {
                self.save_report(s);
            }
            // Another disk may be the way out.
            if self.fresh && r.as_ref().is_err_and(|e| e.contains("another folder")) && button(ui, "Choose another folder") {
                return self.go(Page::Keep);
            }
            if r.as_ref().is_err_and(|e| needs_root(e)) && button(ui, "Review setup") {
                self.copy = true;
                self.accepted = false;
                self.root_consent = false;
                return self.go(Page::Before);
            }
            if self.fresh && (if r.is_ok() { main_button(ui, "Continue", true) } else { back(ui, "Continue without backup") }) {
                return self.go(Page::Ready);
            }
            // Nothing follows here, so the way on is home.
            if !self.fresh && r.is_ok() && !wrote && main_button(ui, "Done", true) {
                return self.go(Page::Start);
            }
            if !self.fresh && back(ui, "Back") {
                self.go(Page::Backup);
            }
        });
    }

    fn more(&mut self, ui: &mut Ui, nav: &mut Ui, s: &Shown) {
        ui.horizontal(|ui| {
            ui.label(big("Help and recovery"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let b = ui.add(egui::Button::new("Developer tools").min_size(vec2(118.0, 30.0)).corner_radius(6));
                if b.on_hover_text("Opens another window, with a root shell and help for AI agents").clicked() {
                    self.open_tools(ui);
                }
            });
        });
        self.warning(ui, s);
        self.trouble(ui, s);
        let free = s.busy.is_none();
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            card(ui, ui.visuals().widgets.noninteractive.bg_stroke.color, |ui| {
                ui.label(slate::bold("Diagnostics", 16.0));
                ui.label("Check what is changed on the headset without writing anything, or save a report (serial numbers are stripped).");
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(free, egui::Button::new("Check the headset")).clicked() {
                        self.worker.start(Task::Status);
                    }
                    if ui.button("Save diagnostic report…").clicked() {
                        self.save_report(s);
                    }
                    if !self.note.is_empty() {
                        ui.label(&self.note);
                    }
                });
            });
            card(ui, ui.visuals().widgets.noninteractive.bg_stroke.color, |ui| {
                ui.label(slate::bold("Another Lumin OS version than 0.98.35?", 16.0));
                ui.label(words::COLLECT);
                if ui.add_enabled(free, egui::Button::new("Collect files")).clicked() {
                    self.worker.start(Task::Collect(collect::place(&self.folder)));
                }
            });
            card(ui, ui.visuals().widgets.noninteractive.bg_stroke.color, |ui| {
                ui.label(slate::bold("Temporary auto-pair mode", 16.0));
                ui.label("If the headset never prompts to trust this computer, temporarily turn auto-pair mode on, connect, then turn it off. Apps cannot be installed while it is on.");
                if self.help_for(s) {
                    inline_note(ui, Badge::Warning, "Currently turned on:", "Turn auto-pair mode off before installing apps or running backups.");
                }
                ui.horizontal(|ui| {
                    for (t, on) in [("Turn on", true), ("Turn off", false)] {
                        if ui.add_enabled(free, egui::Button::new(t)).clicked() {
                            self.worker.start(Task::PairingHelp(on));
                        }
                    }
                });
            });
            callout(ui, Badge::Risk, "Undo unlock", |ui| {
                ui.label("Reverts every block Phydre changed. The headset then deletes the script apps Phydre signed and their data, so make a backup first. Root access and backups stop working until you run setup again; saved backups on this computer stay safe. It also helps a headset that keeps restarting. You will review all changes first.");
                ui.checkbox(&mut self.strict, "Also forbid system changes again, as shipped. Only if the command \"phydre check-system\" found nothing else: otherwise the headset restarts endlessly");
                if ui.add_enabled(free, egui::Button::new("Undo the unlock")).clicked() {
                    self.worker.start(Task::Undo(self.strict));
                }
            });
        });
        if back(nav, "Back") {
            self.go(Page::Start);
        }
        // Below the buttons: they must not move away when the headset appears during a click.
        if let Some(a) = &s.about {
            card(ui, slate::LINE, |ui| details(ui, a, self.allow_untested));
        }
        egui::CollapsingHeader::new("About Phydre Unlock").show(ui, |ui| {
            ui.label(concat!("Phydre Unlock ", env!("CARGO_PKG_VERSION"), " · Unofficial Magic Leap One utility"));
            egui::CollapsingHeader::new("Open Sans license").show(ui, |ui| {
                ui.label(include_str!("../docs/OpenSans-OFL.txt"));
            });
            // Long: only what is in sight is laid out.
            for (title, text) in [("License", words::LICENSE), ("Licenses of the libraries", words::THIRD_PARTY)] {
                egui::CollapsingHeader::new(title).show(ui, |ui| {
                    let lines: Vec<&str> = text.lines().collect();
                    let high = ui.text_style_height(&egui::TextStyle::Monospace);
                    ScrollArea::both().id_salt(title).max_height(240.0).show_rows(ui, high, lines.len(), |ui, rows| {
                        for l in &lines[rows] {
                            ui.add(egui::Label::new(RichText::new(*l).monospace().size(12.0)).extend());
                        }
                    });
                });
            }
        });
    }

    fn open_tools(&mut self, ui: &Ui) {
        self.tools = true;
        ui.ctx().send_viewport_cmd_to(tools_id(), egui::ViewportCommand::Focus);
    }

    /// Right side of the footer: GitHub release indicator, plus AI agent activity beside it.
    fn footer_right(&mut self, ui: &mut Ui, row: egui::Rect, s: &Shown) {
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("footer_right").max_rect(row).layout(Layout::right_to_left(Align::Center)));
        let update = self.latest_release.lock().ok().and_then(|g| g.clone());
        if slate::github_release(&mut ui, env!("CARGO_PKG_VERSION"), update.as_ref()) {
            let target = update.as_ref().map_or(release::RELEASES_URL, |r| r.url.as_str());
            self.web_notice.clear();
            open_url(ui.ctx(), target, &self.unopened);
        }
        if let Some(url) = self.unopened.lock().ok().and_then(|mut u| u.take()) {
            self.web_notice = match &*self.clip.copy(&url) {
                "Copied" => "No browser opened. Address copied".into(),
                _ => format!("No browser opened. The address: {url}"),
            };
        }
        if !self.web_notice.is_empty() {
            ui.add_space(10.0);
            ui.add(egui::Label::new(RichText::new(&self.web_notice).weak().size(14.0)).selectable(true).truncate());
            return;
        }
        let Some((text, now)) = s.agents.sign() else { return };
        ui.add_space(10.0);
        // Constrain the agent link to the space remaining beside the GitHub indicator so it never overlaps Log.
        let avail = (ui.available_width() - 16.0).max(0.0);
        let color = if now { ACCENT } else { ui.visuals().weak_text_color() };
        if avail >= 24.0 {
            let resp = ui
                .scope(|ui| {
                    ui.set_max_width(avail);
                    let label = egui::Label::new(RichText::new(&text).color(color).size(14.0))
                        .sense(egui::Sense::click())
                        .truncate();
                    let r = ui.add(label);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, text.clone()));
                    r
                })
                .inner
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Opens the developer tools, with a list of what AI agents did");
            if resp.clicked() {
                self.open_tools(&ui);
            }
        }
        let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), egui::Sense::hover());
        ui.painter().circle_filled(dot.center(), 4.0, color);
        // The time in it goes on without anything else happening.
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(10));
    }

    /// Tells where its title is.
    fn log(&mut self, ui: &mut Ui, s: &Shown) -> egui::Rect {
        egui::CollapsingHeader::new(RichText::new("Log").weak().size(14.0)).show(ui, |ui| {
            if s.log.is_empty() {
                ui.weak("No activity yet");
                return;
            }
            let lines = s.log_lines();
            ui.horizontal(|ui| {
                if ui.button("Copy log").clicked() {
                    self.log_notice = self.clip.copy(&files::session_log(&self.home, &lines));
                }
                if ui.button("Save log…").clicked() {
                    if let Some(path) = rfd::FileDialog::new().set_file_name(files::dated("log")).save_file() {
                        self.log_notice = match std::fs::write(&path, files::session_log(&self.home, &lines)) {
                            Ok(()) => format!("Saved: {}", path.display()),
                            Err(e) => format!("Could not save log: {e}"),
                        };
                    }
                }
                slate::said(ui, &self.log_notice);
            });
            let height = (ui.ctx().content_rect().height() * 0.19).min(150.0);
            ScrollArea::vertical().max_height(height).auto_shrink([false, true]).stick_to_bottom(true).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(lines.join("\n")).monospace().size(13.0)).selectable(true).wrap());
            });
        }).header_response.rect
    }
}

/// What is known about the headset, one line each. The values can be copied.
fn details(ui: &mut Ui, a: &About, experimental: bool) {
    let wrong = a.release.as_ref().is_some_and(|r| !about::fits(r));
    let system = match a.system() {
        Some(t) if wrong && experimental => format!("{t} (untested release)"),
        Some(t) if wrong => format!("{t} (unsupported release)"),
        Some(t) => t,
        None => "Pending system check".into(),
    };
    let tone = if wrong { Some(if experimental { WAIT_TEXT } else { BAD_TEXT }) } else { None };
    let mut rows = vec![(Glyph::Model, "Model", a.name.clone()), (Glyph::Serial, "Serial number", a.serial.clone()), (Glyph::System, "System", system)];
    rows.extend(a.battery.map(|b| (Glyph::Battery(b), "Battery", format!("{b}%"))));
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (index, (icon, title, value)) in rows.into_iter().enumerate() {
            if index > 0 {
                ui.separator();
            }
            slate::detail(ui, icon, title, &value, if title == "System" { tone } else { None });
        }
    });
}

/// Minimum delay before an in-place destructive confirmation accepts a click (prevents double-click accidents).
const CONFIRM_DELAY: f64 = 0.8;
/// Brief delay after a page/plan/busy transition so a double-click cannot hit the next screen's nav button.
const NAV_GUARD: f64 = 0.45;

/// Seconds between the click on the timer and "now": both hands are needed for the buttons.
const LEAD: f64 = 3.0;

fn needs_root(e: &str) -> bool {
    e.contains("root access") || e.contains("root shell") || e.contains("root channel")
}

fn one_healthy_lumin(s: &Shown) -> Option<&str> {
    match s.seen.as_slice() {
        [one] if one.mode == Mode::Lumin && one.trouble.is_none() && about::usable(&one.serial) => Some(one.serial.as_str()),
        _ => None,
    }
}

fn one_healthy(s: &Shown) -> bool {
    matches!(s.seen.as_slice(), [one] if one.trouble.is_none())
}

fn cancellable(s: &Shown) -> bool {
    if matches!(s.step, Some(Step::Session(_, true))) {
        return false;
    }
    if matches!(s.busy, Some(Task::Restore { .. }))
        && s.now.as_ref().is_some_and(|n| matches!(n.title.as_str(), "Putting the files in their places" | "Comparing once more"))
    {
        return false;
    }
    matches!(s.busy, Some(Task::Unlock { .. } | Task::Undo(_) | Task::PairingHelp(_) | Task::Status | Task::Collect(_) | Task::Backup { .. } | Task::Restore { .. } | Task::Finish(_) | Task::Apps | Task::SaveApp { .. } | Task::SaveApps { .. }))
}

const NEEDS_ROOT: &str = "Needs root access: choose \"Unlock + backup & root\" in the setup";

/// So many of them in the list of what agents did.
const ACTS: usize = 12;

/// One line of that list. `end`: nothing while it runs, or what went wrong, if something did.
fn act(ui: &mut Ui, when: &str, who: &str, what: &str, end: Option<Option<&str>>) {
    ui.horizontal(|ui| {
        for (text, width) in [(when, 80.0), (who, 110.0)] {
            ui.allocate_ui_with_layout(vec2(width, 20.0), Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(width);
                ui.add(egui::Label::new(RichText::new(text).weak()).truncate());
            });
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            match end {
                None => ui.colored_label(ACCENT, "working"),
                Some(None) => ui.colored_label(GOOD, "done"),
                Some(Some(why)) => ui.colored_label(BAD, "failed").on_hover_text(why),
            };
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(what).selectable(true).truncate()));
        });
    });
}

/// In the computer's own file manager.
fn open_folder(p: &std::path::Path) {
    if cfg!(test) {
        return;
    }
    let program = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if let Ok(mut c) = std::process::Command::new(program).arg(p).spawn() {
        // Somebody has to wait for it, or it stays as a dead entry.
        std::thread::spawn(move || c.wait());
    }
}

/// Opens a hardcoded GitHub release URL in the default browser. If none opens, the address goes into `unopened`.
fn open_url(ctx: &egui::Context, url: &str, unopened: &Arc<Mutex<Option<String>>>) {
    if cfg!(test) || !url.starts_with(release::RELEASES_URL) {
        return;
    }
    let program = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let (ctx, url, unopened) = (ctx.clone(), url.to_owned(), unopened.clone());
    let child = std::process::Command::new(program).arg(&url).spawn();
    std::thread::spawn(move || {
        // On Windows `explorer` often exits 1 even when the browser opens; only treat
        // non-zero exit as a failure on Unix.
        let opened = child.and_then(|mut c| c.wait()).is_ok_and(|s| cfg!(windows) || s.success());
        if !opened {
            if let Ok(mut u) = unopened.lock() {
                *u = Some(url);
            }
            ctx.request_repaint();
        }
    });
}

/// Tasks that fill the whole window.
fn long(t: &Task) -> bool {
    matches!(t, Task::Unlock { .. } | Task::Undo(_) | Task::Status | Task::Collect(_) | Task::PairingHelp(_)) || copies(Some(t))
}

fn copies(t: Option<&Task>) -> bool {
    matches!(t, Some(Task::Backup { .. } | Task::Restore { .. }))
}

fn outcome(ui: &mut Ui, r: &Result<String, String>) {
    match r {
        Ok(t) if !t.is_empty() => card(ui, GOOD, |ui| {
            ui.add(egui::Label::new(t).selectable(true));
        }),
        Err(t) if t == STOPPED => drop(ui.weak("Stopped.")),
        Err(t) if !t.is_empty() => callout(ui, Badge::Error, "Action failed", |ui| {
            ui.add(egui::Label::new(sentence(t)).selectable(true));
        }),
        _ => {}
    }
}

fn status(ui: &mut Ui, s: &Shown) {
    let (color, text) = match (&s.step, &s.seen[..]) {
        _ if s.busy.is_some() && s.now.as_ref().is_some_and(|n| n.title == backup::LOST) => (slate::ALERT, "Waiting for headset"),
        _ if s.plan.is_some() => (GOOD, "Review required"),
        _ if matches!(s.busy, Some(Task::Backup { .. })) => (ACCENT, "Backing up"),
        _ if matches!(s.busy, Some(Task::Restore { .. })) => (ACCENT, "Restoring"),
        (Some(Step::Session(_, _)), _) if s.busy.is_some() => (ACCENT, "Working on headset"),
        (Some(Step::Need(Need::Fastboot | Need::OffFromLumin | Need::OffFromRecovery)), _) if s.missed > 0 => (slate::ALERT, "Missed, press buttons again"),
        (Some(Step::Need(Need::OffFromLumin)), _) => (GOOD, "Headset connected"),
        (Some(Step::Need(Need::OffFromRecovery)), _) => (GOOD, "Headset in recovery mode"),
        (Some(Step::Need(Need::Fastboot)), _) => (WAIT, "Waiting for headset"),
        (_, []) => (ui.visuals().weak_text_color(), "No headset connected"),
        (_, [one]) if one.trouble.is_some() => (WAIT, "USB access needed"),
        (_, [one]) => match one.mode {
            Mode::Fastboot => (GOOD, "Headset in fastboot"),
            Mode::Recovery => (GOOD, "Headset in recovery mode"),
            Mode::Lumin => (GOOD, "Headset connected"),
        },
        _ => (WAIT, "Multiple headsets"),
    };
    ui.label(RichText::new(text).color(color));
    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), 5.0, color);
}

struct Real(Window);
impl eframe::App for Real {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.0.show(ui);
    }
}

/// Size of the window, and where it goes if that is known. All in points.
fn place(free: Option<[f32; 4]>) -> ([f32; 2], Option<[f32; 2]>) {
    let size = [820.0, 680.0];
    let Some([left, top, right, bottom]) = free.filter(|f| f[2] - f[0] >= 640.0 && f[3] - f[1] >= 400.0) else { return (size, None) };
    // The title bar and the frame come on top of it.
    let (across, down) = (right - left - 16.0, bottom - top - 40.0);
    let size = [size[0].min(across), size[1].min(down)];
    (size, Some([left + (across - size[0]) / 2.0, top + (down - size[1]) / 2.0]))
}

/// The part of the first screen that the taskbar leaves free. Windows itself puts a window
/// anywhere, on a small screen with its lower edge and our buttons behind the taskbar.
#[cfg(windows)]
fn free() -> Option<[f32; 4]> {
    use windows_sys::Win32::{Foundation::RECT, UI::{HiDpi::GetDpiForSystem, WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA}}};
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // Both speak of the same unit, whether or not this program has said yet that it knows of scaling.
    let (there, dpi) = unsafe { (SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut r).cast(), 0), GetDpiForSystem()) };
    (there != 0 && dpi != 0).then(|| [r.left, r.top, r.right, r.bottom].map(|n| n as f32 * 96.0 / dpi as f32))
}
#[cfg(not(windows))]
fn free() -> Option<[f32; 4]> {
    None
}

pub fn open() -> crate::Res<()> {
    let (size, at) = place(free());
    let mut viewport = egui::ViewportBuilder::default().with_title(slate::TITLE).with_icon(slate::icon()).with_app_id("phydre-unlock").with_inner_size(size).with_min_inner_size([600.0, size[1].min(500.0)]);
    if let Some(at) = at {
        viewport = viewport.with_position(at);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let make: eframe::AppCreator = Box::new(|c| Ok(Box::new(Real(Window::new(&c.egui_ctx, Box::new(Usb::default()), Box::new(Cable), Table::load(), files::records(), Clip::of(c))))));
    eframe::run_native("phydre-unlock", options, make).map_err(|e| {
        // On Windows main.rs says what to do instead.
        let more = if cfg!(windows) { "" } else { ". Everything also works from the command line: phydre help" };
        format!("the window cannot be opened ({}){more}", e.to_string().trim_end_matches(['.', ' ']))
    })
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;
