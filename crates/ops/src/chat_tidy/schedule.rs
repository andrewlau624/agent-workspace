use crate::github::SyncReport;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The longest chat tidy goes between sweeps: chats go quiet with no news from GitHub, so the stale rule needs a clock.
const SWEEP_EVERY: Duration = Duration::from_secs(60 * 60);

/// When the sweep runs: when a GitHub sync saw a pull request change state (the merged-and-untouched rule reads
/// them), and otherwise at most once an hour. The first sync after launch sweeps.
#[derive(Default)]
pub struct SweepSchedule {
    last: Mutex<Option<Instant>>,
}

impl SweepSchedule {
    /// Whether to sweep after `report`'s sync at `now`; says yes once per due time (it records that it did).
    pub fn due(&self, report: &SyncReport, now: Instant) -> bool {
        let mut last = self.last.lock().unwrap_or_else(|p| p.into_inner());
        let due = report.pr_state_changes > 0 || last.is_none_or(|at| now.duration_since(at) >= SWEEP_EVERY);
        if due {
            *last = Some(now);
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_sweeps_on_the_first_sync_when_a_pull_request_changed_and_otherwise_once_an_hour() {
        let schedule = SweepSchedule::default();
        let quiet = SyncReport::default();
        let changed = SyncReport { pr_state_changes: 1, ..Default::default() };
        let start = Instant::now();
        assert!(schedule.due(&quiet, start), "the first sync after launch");
        assert!(!schedule.due(&quiet, start + Duration::from_secs(30)), "not on every 30 s tick");
        assert!(schedule.due(&changed, start + Duration::from_secs(60)), "a pull request changed state");
        assert!(!schedule.due(&quiet, start + Duration::from_secs(60 * 59)));
        assert!(schedule.due(&quiet, start + Duration::from_secs(60 * 61)), "an hour since the last sweep");
    }
}
