//! How far a backup is, how fast it goes and how long it still takes.
use super::{size, Talk};
use crate::words::{Now, Pace};
use std::time::{Duration, Instant};

/// A start for the estimate, from a whole backup of our own headset: bytes, seconds. The real pace
/// replaces it as the backup goes on.
const USUAL: (f64, f64) = (300e6, 30.0);
/// The same for the comparison at the end of a large partition. It is all on the headset.
const COMPARE: (f64, f64) = (800e6, 20.0);
/// So much of the bar is a compared byte, when a copied one is 1.
const LIGHT: f64 = 0.25;
/// The speed shown is that of the last seconds, so that it moves, but does not jump.
const RECENT: f64 = 30.0;
/// So long without a piece is not a slow cable: the headset packs or compares.
const QUIET: f64 = 10.0;

/// Bytes. The headset first packs its data, then this computer fetches it, then the partitions.
/// Packing and fetching count as the same amount of work, so the bar goes from 0 to 100 once.
pub struct Way {
    packed: u64,
    data: u64,
    /// The headset has not said yet how much `data` is.
    guess: bool,
    rest: u64,
    done: u64,
    /// Fetched here and now, without what an earlier try had left.
    moved: u64,
    /// To be compared at the end of each large partition, and what already is.
    compare: u64,
    compared: u64,
    /// Seconds of comparing, all bytes that it took, and when the last step ended.
    comparing: (f64, u64),
    last: f64,
    /// Seconds, and all bytes until then, copied and compared.
    marks: Vec<(f64, u64)>,
    /// The bar never goes back, also when the headset's guess was too high.
    best: f32,
    start: Instant,
    /// How long the headset had been away by then.
    away: Duration,
}

impl Way {
    /// `used`: at most so much data; `rest`: what the partitions need.
    pub fn new(used: u64, rest: u64) -> Way {
        Way { packed: 0, data: used, guess: used > 0, rest, done: 0, moved: 0, compare: 0, compared: 0, comparing: (0.0, 0), last: 0.0, marks: vec![], best: 0.0, start: Instant::now(), away: Duration::ZERO }
    }
    pub fn packed(&mut self, n: u64) {
        self.packed = n.min(self.data);
    }
    /// From here on it copies `data` bytes.
    pub fn ready(&mut self, t: &Talk, data: u64) {
        (self.packed, self.data, self.guess) = (data, data, false);
        self.begin(t.away);
    }
    fn begin(&mut self, away: Duration) {
        (self.start, self.away) = (Instant::now(), away);
        self.mark(0.0, 0);
    }
    /// The partitions, now that the headset has listed them; `have` came with an earlier try.
    pub fn partitions(&mut self, t: &Talk, all: u64, have: u64, compare: u64) {
        (self.rest, self.compare) = (all, compare);
        self.done += have;
        if self.marks.is_empty() {
            self.begin(t.away);
        }
    }
    pub fn add(&mut self, t: &Talk, n: u64) {
        self.mark(self.clock(t.away), n);
    }
    pub fn compared(&mut self, t: &Talk, n: u64) {
        self.mark_compared(self.clock(t.away), n);
    }
    /// It is there without any work, or will never come.
    pub fn skip(&mut self, n: u64) {
        self.done += n;
    }
    /// It has to be done once more.
    pub fn again(&mut self, n: u64) {
        self.done -= n.min(self.done);
        self.compared -= n.min(self.compared);
    }

    fn mark(&mut self, at: f64, n: u64) {
        self.done += n;
        self.moved += n;
        self.step(at);
    }
    fn mark_compared(&mut self, at: f64, n: u64) {
        self.compared = (self.compared + n).min(self.compare);
        self.comparing.0 += at - self.last;
        self.comparing.1 += n;
        self.step(at);
    }
    fn step(&mut self, at: f64) {
        self.last = at;
        self.marks.push((at, self.moved + self.comparing.1));
    }
    /// Seconds of work: without the time in which the headset was away.
    fn clock(&self, away: Duration) -> f64 {
        self.start.elapsed().saturating_sub(away.saturating_sub(self.away)).as_secs_f64()
    }
    fn all(&self) -> u64 {
        self.data + self.rest
    }

    fn part(&mut self) -> f32 {
        let light = |n: u64| n as f64 * LIGHT;
        let now = ((self.packed + self.done) as f64 + light(self.compared)) / ((self.data + self.all()) as f64 + light(self.compare)).max(1.0);
        self.best = self.best.max(now.min(1.0) as f32);
        self.best
    }
    /// Bytes in a second.
    fn speed(&self, at: f64) -> Option<f64> {
        let first = self.marks.iter().find(|m| m.0 >= at - RECENT)?;
        // After the headset worked alone, many pieces come at once. The first of them, over all
        // that time, would be "212 kB/s" (seen on a headset). The whole run says more then.
        let last = self.marks.last()?;
        let quiet = self.marks.windows(2).rev().take_while(|w| w[1].0 >= at - RECENT).any(|w| w[1].0 - w[0].0 > QUIET);
        if quiet || at - last.0 > QUIET {
            return (last.1 > 0 && at > 0.0).then(|| last.1 as f64 / at);
        }
        // Between two pieces the headset may work alone for a while.
        let first = if at - first.0 < 3.0 { self.marks.iter().rev().find(|m| at - m.0 >= 3.0)? } else { first };
        let n = self.marks.last()?.1 - first.1;
        (n > 0).then(|| n as f64 / (at - first.0))
    }
    fn left(&self, at: f64) -> f64 {
        let copy = self.all().saturating_sub(self.done) as f64 * (USUAL.1 + at - self.comparing.0) / (USUAL.0 + self.moved as f64);
        copy + self.compare.saturating_sub(self.compared) as f64 * (COMPARE.1 + self.comparing.0) / (COMPARE.0 + self.comparing.1 as f64)
    }

    fn pace(&self, at: f64) -> Pace {
        let all = format!("{}{}", if self.guess { "about " } else { "" }, size(self.all()));
        // Before the first byte only the partitions can be judged: they are always the same.
        let known = !self.guess || self.rest > 0;
        Pace {
            amount: format!("{} of {all}", size(self.done)),
            speed: self.speed(at).map_or("–".into(), speed),
            left: if known { time(self.left(if self.guess { 0.0 } else { at })) } else { "–".into() },
        }
    }
    pub fn show(&mut self, t: &mut Talk, title: &str, text: impl Into<String>) {
        let pace = self.pace(self.clock(t.away));
        t.watch.now(Now { title: title.into(), text: text.into(), done: Some(self.part()), pace: Some(pace) });
    }
}

/// "12.4 MB/s"
fn speed(n: f64) -> String {
    if n < 1e6 { format!("{:.0} kB/s", (n / 1e3).max(1.0)) } else { format!("{:.1} MB/s", n / 1e6) }
}

/// "About 1 h 40 min". Rough where it is a guess: nobody wants to see it jump by a minute.
fn time(seconds: f64) -> String {
    let m = (seconds / 60.0).ceil() as u64;
    match m {
        0 | 1 => "Under a minute".into(),
        2..=20 => format!("About {m} min"),
        21..=57 => format!("About {} min", m.next_multiple_of(5)),
        _ => {
            let m = m.next_multiple_of(10);
            if m % 60 == 0 { format!("About {} h", m / 60) } else { format!("About {} h {} min", m / 60, m % 60) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_speeds_in_words() {
        let m = |m: f64| time(m * 60.0);
        assert_eq!([m(0.0), m(0.9), m(1.5), m(12.0), m(21.0), m(56.0)], ["Under a minute", "Under a minute", "About 2 min", "About 12 min", "About 25 min", "About 60 min"]);
        assert_eq!([m(58.0), m(61.0), m(118.0), m(150.0)], ["About 1 h", "About 1 h 10 min", "About 2 h", "About 2 h 30 min"]);
        assert_eq!([speed(12.0), speed(850e3), speed(12.44e6)], ["1 kB/s", "850 kB/s", "12.4 MB/s"]);
    }

    fn ready(w: &mut Way, data: u64) {
        (w.packed, w.data, w.guess) = (data, data, false);
        w.begin(Duration::ZERO);
    }

    #[test]
    fn time_without_the_headset_does_not_count() {
        let mut w = Way::new(0, 0);
        // It was away for an hour while it packed, and later for ten minutes.
        w.begin(Duration::from_secs(3600));
        w.start = w.start.checked_sub(Duration::from_secs(1200)).unwrap();
        assert_eq!(w.clock(Duration::from_secs(3600)).round(), 1200.0);
        assert_eq!(w.clock(Duration::from_secs(4200)).round(), 600.0);
    }

    #[test]
    fn one_bar_from_nothing_to_everything() {
        let mb = 1_000_000;
        let mut w = Way::new(300 * mb, 1000 * mb);
        let mut seen = vec![w.part()];
        assert!(w.pace(0.0).amount == "0 kB of about 1.3 GB" && w.pace(0.0).speed == "–" && w.pace(0.0).left.starts_with("About"));
        for n in [100, 250, 900] {
            w.packed(n * mb);
            seen.push(w.part());
        }
        // Less than the headset's used room had promised.
        ready(&mut w, 200 * mb);
        seen.push(w.part());
        w.mark(10.0, 200 * mb);
        seen.push(w.part());
        w.rest = 1000 * mb;
        for k in 1..=10 {
            w.mark(10.0 + 10.0 * k as f64, 100 * mb);
            seen.push(w.part());
        }
        assert!(seen.windows(2).all(|p| p[0] <= p[1]) && seen[0] == 0.0 && *seen.last().unwrap() == 1.0, "{seen:?}");
        assert_eq!((&w.pace(110.0).speed[..], &w.pace(110.0).left[..]), ("10.0 MB/s", "Under a minute"));
    }

    /// 0.5.0 said "100 %, about 0 minutes left" for seven minutes while the headset compared.
    #[test]
    fn comparing_moves_the_bar_too() {
        let gb = 1_000_000_000;
        let mut w = Way::new(0, 8 * gb);
        w.compare = 8 * gb;
        w.begin(Duration::ZERO);
        (1..=800).for_each(|s| w.mark(s as f64, gb / 100));
        assert!((0.79..0.81).contains(&w.part()) && w.pace(800.0).amount == "8.0 GB of 8.0 GB");
        assert_ne!(w.pace(800.0).left, "Under a minute");
        (1..=4).for_each(|k| w.mark_compared(800.0 + 100.0 * k as f64, gb));
        assert!((0.89..0.91).contains(&w.part()));
        // 10 MB in a second, four more GB.
        assert!((300.0..400.0).contains(&w.left(1200.0)), "{}", w.left(1200.0));
        assert_eq!(w.pace(1200.0).speed, "10.0 MB/s");
        // Something had changed: one GB of it once more, then everything is compared again.
        w.mark_compared(1600.0, 4 * gb);
        w.again(8 * gb);
        w.skip(7 * gb);
        w.mark(1700.0, gb);
        w.mark_compared(2500.0, 8 * gb);
        assert!(w.part() == 1.0 && w.pace(2500.0).left == "Under a minute");
    }

    /// A headset, 28 December: 159 MB in 45 seconds, 25 seconds of packing, then a burst.
    #[test]
    fn a_burst_after_a_pause_is_not_slow() {
        let mut w = Way::new(0, 631_000_000);
        w.begin(Duration::ZERO);
        (1..=45).for_each(|s| w.mark(s as f64, 3_500_000));
        assert_eq!(w.pace(45.0).speed, "3.5 MB/s");
        w.mark(70.0, 78_000);
        assert_eq!(w.pace(70.0).speed, "2.3 MB/s");
        w.mark(71.0, 40_000_000);
        assert_eq!(w.pace(71.0).speed, "2.8 MB/s");
        // Without a pause it is again that of the last seconds.
        (72..=105).for_each(|s| w.mark(s as f64, 5_000_000));
        assert_eq!(w.pace(105.0).speed, "5.0 MB/s");
    }

    #[test]
    fn the_estimate_follows_the_real_pace() {
        let mut w = Way::new(0, 18_000_000_000);
        w.begin(Duration::ZERO);
        // A slow computer: 1 MB in a second for an hour.
        (1..=3600).for_each(|s| w.mark(s as f64, 1_000_000));
        let left = w.left(3600.0) / 14_400.0;
        assert!((0.85..=1.0).contains(&left), "{left}");
        // The headset works alone for a minute: the last speed goes down, and nothing breaks.
        assert!(w.speed(3660.0).is_none_or(|s| s < 1e6));
        assert_eq!(w.speed(3601.0).map(speed).unwrap(), "967 kB/s");
        // Gone on with later: what is there counts as done, not as fast.
        let mut w = Way::new(0, 10_000_000_000);
        w.skip(9_000_000_000);
        w.begin(Duration::ZERO);
        assert_eq!((w.pace(0.0).amount, w.pace(0.0).speed), ("9.0 GB of 10.0 GB".into(), "–".into()));
        assert!(w.part() == 0.9 && w.left(0.0) < 600.0);
        w.skip(500_000_000);
        w.again(500_000_000);
        assert_eq!(w.part(), 0.9);
    }
}
