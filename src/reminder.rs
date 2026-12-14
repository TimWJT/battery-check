//! Decides when to pop a notification. Waits a short grace period first, because Windows itself
//! needs a few seconds to switch energy saver off after you plug in. Then it reminds once, and
//! again every `repeat_every` while the problem is still there.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::model::Alert;

pub struct Reminder {
    pub grace: Duration,
    pub repeat_every: Duration,
    first_seen: HashMap<String, Instant>,
    last_shown: HashMap<String, Instant>,
}

impl Default for Reminder {
    fn default() -> Self {
        Self {
            grace: Duration::from_secs(20),
            repeat_every: Duration::from_secs(30 * 60),
            first_seen: HashMap::new(),
            last_shown: HashMap::new(),
        }
    }
}

impl Reminder {
    /// Forgets everything seen so far, so the grace period starts over.
    pub fn reset(&mut self) {
        self.first_seen.clear();
        self.last_shown.clear();
    }

    /// Returns the alerts that should pop up now (usually none).
    pub fn update(&mut self, alerts: &[Alert], now: Instant) -> Vec<Alert> {
        let current: Vec<&Alert> = alerts.iter().filter(|a| a.remind).collect();

        let last_shown = &mut self.last_shown;
        self.first_seen.retain(|k, _| {
            let keep = current.iter().any(|a| &a.title == k);
            if !keep {
                last_shown.remove(k);
            }
            keep
        });

        let mut due = Vec::new();
        for a in current {
            let Some(&first) = self.first_seen.get(&a.title) else {
                self.first_seen.insert(a.title.clone(), now);
                continue;
            };
            if now.saturating_duration_since(first) < self.grace {
                continue;
            }
            if let Some(&last) = self.last_shown.get(&a.title) {
                if now.saturating_duration_since(last) < self.repeat_every {
                    continue;
                }
            }
            self.last_shown.insert(a.title.clone(), now);
            due.push(a.clone());
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AlertLevel;

    fn saver() -> Alert {
        Alert::new(AlertLevel::Warning, "Energy saver is still on", "fix").reminding()
    }

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn waits_for_grace_then_reminds_then_repeats() {
        let mut r = Reminder::default();
        let t0 = Instant::now();
        let a = [saver()];
        assert!(r.update(&a, t0).is_empty()); // first seen
        assert!(r.update(&a, t0 + s(10)).is_empty()); // still in grace
        assert_eq!(r.update(&a, t0 + s(25)).len(), 1); // reminds
        assert!(r.update(&a, t0 + s(600)).is_empty()); // not again yet
        assert_eq!(r.update(&a, t0 + s(31 * 60)).len(), 1); // repeats
    }

    #[test]
    fn fixing_it_resets_the_clock() {
        let mut r = Reminder::default();
        let t0 = Instant::now();
        r.update(&[saver()], t0);
        r.update(&[], t0 + s(5)); // Windows turned it off itself
        assert!(r.update(&[saver()], t0 + s(30)).is_empty()); // new grace starts
    }

    #[test]
    fn non_remind_alerts_never_pop_up() {
        let mut r = Reminder { grace: Duration::ZERO, ..Default::default() };
        let info = [Alert::new(AlertLevel::Info, "x", "y")];
        let t0 = Instant::now();
        r.update(&info, t0);
        assert!(r.update(&info, t0 + s(3600)).is_empty());
    }

    #[test]
    fn reset_restarts_the_grace_period() {
        let mut r = Reminder::default();
        let a = [Alert::new(AlertLevel::Warning, "x", "y").reminding()];
        let t0 = Instant::now();
        assert!(r.update(&a, t0).is_empty());
        assert_eq!(r.update(&a, t0 + s(25)).len(), 1);
        r.reset();
        assert!(r.update(&a, t0 + s(30)).is_empty());
        assert_eq!(r.update(&a, t0 + s(55)).len(), 1);
    }
}
