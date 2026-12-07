use super::store::SchedulerStore;
use super::types::{Day, Due, DueReason, Missed, Schedule, Trigger, WorkflowState};
use crate::github::store::GithubStore;
use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Duration, TimeZone, Utc};
use cockpit_core::Db;

/// A scheduled run this late or less still counts as on time (ticks come every ~30 s).
pub const GRACE_SECONDS: i64 = 120;
/// `missed: run_all` replays at most this many occurrences, the newest ones.
pub const MAX_CATCH_UP: usize = 50;
const MAX_EVENTS_PER_TICK: u32 = 20;

/// Agent runs going at once unless `[automations] max_concurrent` says otherwise (RAM).
pub const MAX_CONCURRENT_AGENT_RUNS: u32 = 2;

pub struct SchedulerService<'a> {
    store: SchedulerStore<'a>,
    events: GithubStore<'a>,
    max_agents: u32,
}

/// What a run on this event is about: its work item, else `owner/name#n`, else nothing.
pub fn scope_of(event: &crate::github::types::GithubEvent) -> String {
    match (&event.work_item_id, event.number) {
        (Some(item), _) => item.clone(),
        (None, Some(number)) => format!("{}#{number}", event.repo),
        (None, None) => String::new(),
    }
}

fn rfc3339(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// The first occurrence strictly after `after`. `None` for triggers that have no clock schedule.
/// `at` times are read in `after`'s time zone, so they follow the wall clock across DST.
pub fn next_after<Tz: TimeZone>(trigger: &Trigger, after: &DateTime<Tz>) -> Option<DateTime<Utc>> {
    match trigger {
        Trigger::Every { seconds } => Some(after.with_timezone(&Utc) + Duration::seconds(i64::from(*seconds))),
        Trigger::At { hour, minute, days } => {
            let start = after.date_naive();
            (0..=7).find_map(|offset| {
                let date = start + Duration::days(offset);
                if !days.contains(&Day::of(date.weekday())) {
                    return None;
                }
                // A time skipped by a DST jump does not occur that day.
                let local = after.timezone().from_local_datetime(&date.and_hms_opt(*hour, *minute, 0)?).earliest()?;
                (local > *after).then(|| local.with_timezone(&Utc))
            })
        }
        Trigger::Github { .. } | Trigger::Manual => None,
        // Checked on the clock only when switched on; each occurrence is a check, not a run (`workflows::service::connector`).
        Trigger::Connector { scheduled, every_seconds, .. } => scheduled.then(|| after.with_timezone(&Utc) + Duration::seconds(i64::from(*every_seconds))),
    }
}

/// Which occurrences to run now, given that `next_run` has come due, and when the next one is.
/// Depends only on its arguments: `now` is the wall clock, which keeps moving while the Mac sleeps.
pub fn plan<Tz: TimeZone>(trigger: &Trigger, missed: Missed, next_run: DateTime<Utc>, now: &DateTime<Tz>) -> (Vec<DateTime<Utc>>, Option<DateTime<Utc>>) {
    let now_utc = now.with_timezone(&Utc);
    let mut due: std::collections::VecDeque<DateTime<Utc>> = Default::default();
    let next = match trigger {
        Trigger::Every { seconds } => {
            let step = i64::from(*seconds);
            let count = (now_utc - next_run).num_seconds() / step + 1;
            for i in (count - (MAX_CATCH_UP as i64).min(count))..count {
                due.push_back(next_run + Duration::seconds(i * step));
            }
            Some(next_run + Duration::seconds(count * step))
        }
        _ => {
            let mut t = Some(next_run);
            while let Some(at) = t.filter(|at| *at <= now_utc) {
                due.push_back(at);
                if due.len() > MAX_CATCH_UP {
                    due.pop_front();
                }
                t = next_after(trigger, &at.with_timezone(&now.timezone()));
            }
            t
        }
    };
    let last = *due.back().expect("next_run is due, so there is at least one occurrence");
    let on_time = (now_utc - last).num_seconds() <= GRACE_SECONDS;
    let runs = match missed {
        Missed::Skip if on_time => vec![last],
        Missed::Skip => vec![],
        Missed::RunOnce => vec![last],
        Missed::RunAll => due.into_iter().collect(),
    };
    (runs, next)
}

impl<'a> SchedulerService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { store: SchedulerStore { db }, events: GithubStore { db }, max_agents: MAX_CONCURRENT_AGENT_RUNS }
    }

    pub fn with_max_agents(mut self, max_agents: u32) -> Self {
        self.max_agents = max_agents.max(1);
        self
    }

    /// Returns the runs that are due at `now` and advances the persisted schedule past them.
    ///
    /// A clock-scheduled workflow whose previous run is still going is left untouched until it
    /// finishes. GitHub events wait per issue or pull request: one that is busy (or has no free
    /// agent slot) keeps its newest event for a later tick while the others start, so several
    /// pull requests never queue behind one.
    pub fn tick<Tz: TimeZone>(&self, now: &DateTime<Tz>, schedules: &[Schedule]) -> Result<Vec<Due>> {
        let now_utc = now.with_timezone(&Utc);
        let mut out: Vec<Due> = vec![];
        let mut slots = self.max_agents.saturating_sub(self.store.agent_locks()?);
        for schedule in schedules {
            let state = self.store.ensure(&schedule.name, self.events.max_event_id()?)?;
            match &schedule.trigger {
                Trigger::Manual => {}
                Trigger::Github { kinds, repos, label } => {
                    let events = self.events.events_after(state.event_cursor, None, MAX_EVENTS_PER_TICK)?;
                    if let Some(last) = events.last() {
                        self.store.set_cursor(&schedule.name, last.id)?;
                    }
                    // One run per issue or pull request, on its newest event: a review with eight inline
                    // comments is one run (the agent reads every open thread anyway), not eight.
                    let labelled = |e: &crate::github::types::GithubEvent| e.kind != crate::github::GithubEventKind::LabelAdded || label.as_deref().is_none_or(|l| e.payload["label"].as_str().is_some_and(|have| have.eq_ignore_ascii_case(l)));
                    for event in events.iter().filter(|e| kinds.contains(&e.kind) && Trigger::matches_repo(repos, &e.repo) && labelled(e)) {
                        self.store.set_pending(&schedule.name, &scope_of(event), event.id)?;
                    }
                    for (scope, event_id) in self.store.pending(&schedule.name)? {
                        if self.store.locked(&schedule.name, &scope)? || (schedule.agent && slots == 0) {
                            continue;
                        }
                        slots -= u32::from(schedule.agent);
                        self.store.clear_pending(&schedule.name, Some(&scope))?;
                        out.push(Due { workflow: schedule.name.clone(), scope, reason: DueReason::Github { event_id } });
                    }
                }
                trigger => {
                    if self.store.locked(&schedule.name, "")? {
                        continue;
                    }
                    let sig = serde_json::to_string(trigger)?;
                    let stored = match (&state.next_run, state.trigger_sig.as_deref() == Some(sig.as_str())) {
                        (Some(next_run), true) => Some(next_run.parse::<DateTime<Utc>>().with_context(|| format!("bad next_run for {}", schedule.name))?),
                        _ => None,
                    };
                    let next = match stored {
                        // New workflow or edited trigger: start counting from now.
                        None => next_after(trigger, now),
                        Some(next_run) if next_run > now_utc => continue,
                        // No agent slot: the occurrence stays due and runs when one frees up.
                        Some(_) if schedule.agent && slots == 0 => continue,
                        Some(next_run) => {
                            let (runs, next) = plan(trigger, schedule.missed, next_run, now);
                            slots -= u32::from(schedule.agent && !runs.is_empty());
                            out.extend(runs.into_iter().map(|at| Due { workflow: schedule.name.clone(), scope: String::new(), reason: DueReason::Scheduled { at: rfc3339(at) } }));
                            next
                        }
                    };
                    self.store.set_schedule(&schedule.name, next.map(rfc3339).as_deref(), &sig)?;
                }
            }
        }
        Ok(out)
    }

    pub fn state(&self, name: &str) -> Result<Option<WorkflowState>> {
        self.store.get(name)
    }

    pub fn states(&self) -> Result<Vec<WorkflowState>> {
        self.store.all()
    }

    /// Takes the lock of (workflow, scope); false when a run on it is already going. `agent`
    /// locks count against the concurrent cap.
    pub fn try_lock(&self, name: &str, scope: &str, run_id: &str, agent: bool) -> Result<bool> {
        self.store.ensure(name, self.events.max_event_id()?)?;
        self.store.try_lock(name, scope, run_id, agent)
    }

    pub fn unlock(&self, name: &str, run_id: &str) -> Result<()> {
        self.store.unlock(name, run_id)
    }

    /// Counts a finished run toward the failure streak; returns the streak.
    pub fn record_result(&self, name: &str, failed: bool) -> Result<u32> {
        self.store.record_result(name, failed)
    }

    pub fn pause(&self, name: &str, reason: &str) -> Result<()> {
        self.store.set_paused(name, Some(reason))
    }

    /// Un-pauses and forgets events that queued up meanwhile, so resuming does not start a burst.
    pub fn resume(&self, name: &str) -> Result<()> {
        self.store.ensure(name, self.events.max_event_id()?)?;
        self.store.set_cursor(name, self.events.max_event_id()?)?;
        self.store.clear_pending(name, None)?;
        self.store.set_paused(name, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::types::{GithubEventKind, NewGithubEvent};
    use crate::test_db;
    use chrono::FixedOffset;

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn every(name: &str, seconds: u32, missed: Missed) -> Schedule {
        Schedule { name: name.into(), trigger: Trigger::Every { seconds }, missed, agent: false }
    }

    fn times(due: &[Due]) -> Vec<String> {
        due.iter().map(|d| match &d.reason { DueReason::Scheduled { at } => at[11..16].to_owned(), other => format!("{other:?}") }).collect()
    }

    #[test]
    fn runs_on_schedule_and_never_twice() {
        let (_dir, db) = test_db();
        let svc = SchedulerService::new(&db);
        let s = [every("a", 300, Missed::Skip)];
        assert!(svc.tick(&at("2026-06-01T10:00:00Z"), &s).unwrap().is_empty(), "first sighting only schedules");
        assert_eq!(svc.state("a").unwrap().unwrap().next_run.as_deref(), Some("2026-06-01T10:05:00Z"));
        assert!(svc.tick(&at("2026-06-01T10:04:59Z"), &s).unwrap().is_empty());
        assert_eq!(times(&svc.tick(&at("2026-06-01T10:05:10Z"), &s).unwrap()), ["10:05"]);
        assert!(svc.tick(&at("2026-06-01T10:05:40Z"), &s).unwrap().is_empty());
        assert_eq!(times(&svc.tick(&at("2026-06-01T10:10:00Z"), &s).unwrap()), ["10:10"]);
    }

    #[test]
    fn catches_up_after_sleep_per_policy() {
        let (_dir, db) = test_db();
        let svc = SchedulerService::new(&db);
        let s = [every("skip", 300, Missed::Skip), every("once", 300, Missed::RunOnce), every("all", 300, Missed::RunAll)];
        svc.tick(&at("2026-06-01T10:00:00Z"), &s).unwrap();
        // The lid closes at 10:01 and opens at 10:22: 10:05, 10:10, 10:15 and 10:20 were missed.
        let due = svc.tick(&at("2026-06-01T10:22:30Z"), &s).unwrap();
        let of = |name: &str| times(&due.iter().filter(|d| d.workflow == name).cloned().collect::<Vec<_>>());
        assert!(of("skip").is_empty());
        assert_eq!(of("once"), ["10:20"]);
        assert_eq!(of("all"), ["10:05", "10:10", "10:15", "10:20"]);
        for name in ["skip", "once", "all"] {
            assert_eq!(svc.state(name).unwrap().unwrap().next_run.as_deref(), Some("2026-06-01T10:25:00Z"), "{name} stays on its grid");
        }
        assert!(svc.tick(&at("2026-06-01T10:23:00Z"), &s).unwrap().is_empty(), "the catch-up happens once");
        // Waking right on an occurrence: skip still runs the one that is on time.
        let due = svc.tick(&at("2026-06-01T10:40:20Z"), &s).unwrap();
        assert_eq!(times(&due.iter().filter(|d| d.workflow == "skip").cloned().collect::<Vec<_>>()), ["10:40"]);
        // A very long sleep is capped.
        let due = svc.tick(&at("2026-06-11T10:40:20Z"), &[every("all", 300, Missed::RunAll)]).unwrap();
        assert_eq!(due.len(), MAX_CATCH_UP);
    }

    #[test]
    fn at_triggers_use_local_wall_clock() {
        let tz = FixedOffset::west_opt(8 * 3600).unwrap();
        let weekdays = Trigger::At { hour: 9, minute: 0, days: Day::ALL[..5].to_vec() };
        // Friday 2026-06-05 10:00 local → Monday 09:00 local = 17:00 UTC.
        let friday = tz.with_ymd_and_hms(2026, 6, 5, 10, 0, 0).unwrap();
        assert_eq!(next_after(&weekdays, &friday).unwrap(), at("2026-06-08T17:00:00Z"));
        let early = tz.with_ymd_and_hms(2026, 6, 5, 8, 59, 0).unwrap();
        assert_eq!(next_after(&weekdays, &early).unwrap(), at("2026-06-05T17:00:00Z"));

        let (_dir, db) = test_db();
        let svc = SchedulerService::new(&db);
        let s = [Schedule { name: "digest".into(), trigger: Trigger::At { hour: 16, minute: 0, days: vec![Day::Fri] }, missed: Missed::RunOnce, agent: false }];
        svc.tick(&tz.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap(), &s).unwrap();
        assert_eq!(svc.state("digest").unwrap().unwrap().next_run.as_deref(), Some("2026-06-06T00:00:00Z"));
        // Asleep all Friday afternoon, opened Monday: run_once fires the one missed digest.
        let due = svc.tick(&tz.with_ymd_and_hms(2026, 6, 8, 9, 0, 0).unwrap(), &s).unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(svc.state("digest").unwrap().unwrap().next_run.as_deref(), Some("2026-06-13T00:00:00Z"));
    }

    #[test]
    fn one_run_at_a_time_and_trigger_edits_reschedule() {
        let (_dir, db) = test_db();
        let svc = SchedulerService::new(&db);
        let s = [every("a", 300, Missed::RunOnce)];
        svc.tick(&at("2026-06-01T10:00:00Z"), &s).unwrap();
        assert!(svc.try_lock("a", "", "run1", false).unwrap());
        assert!(!svc.try_lock("a", "", "run2", false).unwrap());
        assert!(svc.tick(&at("2026-06-01T10:05:00Z"), &s).unwrap().is_empty(), "busy workflows do not fire");
        svc.unlock("a", "run2").unwrap();
        assert!(!svc.try_lock("a", "", "run2", false).unwrap(), "only the holder can unlock");
        svc.unlock("a", "run1").unwrap();
        assert_eq!(svc.tick(&at("2026-06-01T10:07:00Z"), &s).unwrap().len(), 1, "the occurrence that came due while busy runs afterwards");

        let edited = [every("a", 3600, Missed::RunOnce)];
        assert!(svc.tick(&at("2026-06-01T10:30:00Z"), &edited).unwrap().is_empty());
        assert_eq!(svc.state("a").unwrap().unwrap().next_run.as_deref(), Some("2026-06-01T11:30:00Z"));
    }

    #[test]
    fn github_events_fire_once_for_matching_repos() {
        let (_dir, db) = test_db();
        let svc = SchedulerService::new(&db);
        let events = GithubStore { db: &db };
        let add_n = |key: &str, kind: GithubEventKind, repo: &str, number: i64, label: &str| {
            events.insert_event(&NewGithubEvent { key: key.into(), kind, repo: repo.into(), number: Some(number), work_item_id: None, url: None, author: None, title: String::new(), body: String::new(), payload: serde_json::json!({ "label": label }), occurred_at: cockpit_core::now() }).unwrap();
        };
        let add = |key: &str, kind: GithubEventKind, repo: &str| add_n(key, kind, repo, 1, "");
        add("old", GithubEventKind::CiFailed, "o/n");
        let s = [Schedule { name: "ci".into(), trigger: Trigger::Github { kinds: vec![GithubEventKind::CiFailed], repos: vec!["o/*".into()], label: None }, missed: Missed::Skip, agent: false }, Schedule { name: "m".into(), trigger: Trigger::Manual, missed: Missed::Skip, agent: false }];
        let now = at("2026-06-01T10:00:00Z");
        assert!(svc.tick(&now, &s).unwrap().is_empty(), "events from before the workflow existed are not replayed");
        add("k1", GithubEventKind::CiFailed, "o/n");
        add("k2", GithubEventKind::CiFailed, "other/x");
        add("k3", GithubEventKind::IssueComment, "o/n");
        let due = svc.tick(&now, &s).unwrap();
        assert_eq!(due, [Due { workflow: "ci".into(), scope: "o/n#1".into(), reason: DueReason::Github { event_id: 2 } }]);
        assert!(svc.tick(&now, &s).unwrap().is_empty());

        // Three failed checks on one pull request and one on another: one run each, on the newest event.
        add("k4", GithubEventKind::CiFailed, "o/n");
        add("k5", GithubEventKind::CiFailed, "o/n");
        add("k6", GithubEventKind::CiFailed, "o/m");
        add("k7", GithubEventKind::CiFailed, "o/n");
        let ids: Vec<DueReason> = svc.tick(&now, &s).unwrap().into_iter().map(|d| d.reason).collect();
        assert_eq!(ids, [DueReason::Github { event_id: 7 }, DueReason::Github { event_id: 8 }]);
    }

    #[test]
    fn a_busy_pull_request_does_not_hold_up_the_others_and_agents_are_capped() {
        let (_dir, db) = test_db();
        let svc = SchedulerService::new(&db);
        let events = GithubStore { db: &db };
        let add = |key: &str, kind: GithubEventKind, number: i64, label: &str| {
            events.insert_event(&NewGithubEvent { key: key.into(), kind, repo: "o/n".into(), number: Some(number), work_item_id: None, url: None, author: None, title: String::new(), body: String::new(), payload: serde_json::json!({ "label": label }), occurred_at: cockpit_core::now() }).unwrap();
        };
        let s = [Schedule { name: "fb".into(), trigger: Trigger::Github { kinds: vec![GithubEventKind::PrReview, GithubEventKind::PrReviewComment, GithubEventKind::LabelAdded], repos: vec![], label: Some("agent".into()) }, missed: Missed::Skip, agent: true }];
        let now = at("2026-06-01T10:00:00Z");
        svc.tick(&now, &s).unwrap();
        let scopes = |due: Vec<Due>| due.into_iter().map(|d| d.scope).collect::<Vec<_>>();

        // A run on PR 1 is going (parked runs hold no lock, so this is a live one).
        assert!(svc.try_lock("fb", "o/n#1", "run1", true).unwrap());
        add("a", GithubEventKind::PrReview, 1, "");
        add("b", GithubEventKind::PrReviewComment, 2, "");
        add("c", GithubEventKind::LabelAdded, 3, "bug");
        add("d", GithubEventKind::LabelAdded, 4, "Agent");
        add("e", GithubEventKind::CiFailed, 5, "");
        // PR 2 starts although PR 1 is busy; the cap of two agent runs holds PR 4 back; other labels and kinds never match.
        assert_eq!(scopes(svc.tick(&now, &s).unwrap()), ["o/n#2"]);
        assert!(svc.try_lock("fb", "o/n#2", "run2", true).unwrap());
        assert!(svc.tick(&now, &s).unwrap().is_empty());
        svc.unlock("fb", "run1").unwrap();
        // PR 1's event waited for its own lock, not for the workflow's: both held events start, oldest first, one per free slot.
        assert_eq!(scopes(svc.tick(&now, &s).unwrap()), ["o/n#1"]);
        svc.unlock("fb", "run2").unwrap();
        assert_eq!(scopes(svc.tick(&now, &s).unwrap()), ["o/n#4"]);
        assert!(svc.tick(&now, &s).unwrap().is_empty());

        // Health: three failures in a row are counted, a success resets, pause and resume are explicit.
        assert_eq!([svc.record_result("fb", true).unwrap(), svc.record_result("fb", true).unwrap(), svc.record_result("fb", false).unwrap()], [1, 2, 0]);
        svc.pause("fb", "3 failures in a row").unwrap();
        assert_eq!(svc.state("fb").unwrap().unwrap().paused_reason.as_deref(), Some("3 failures in a row"));
        add("f", GithubEventKind::PrReview, 9, "");
        svc.resume("fb").unwrap();
        assert!(svc.state("fb").unwrap().unwrap().paused_reason.is_none());
        assert!(svc.tick(&now, &s).unwrap().is_empty(), "events from the paused stretch do not burst on resume");
    }
}
