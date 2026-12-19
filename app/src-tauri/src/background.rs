//! The loop the app runs while it is open (there is no daemon): attention banners and the dock badge every couple of
//! seconds, the workflow scheduler and the GitHub poll (then the sessions waiting on checks) about every 30 s, the model-backed
//! learn/brag drains every few minutes, due session retries every 15 s, queued worktree setups every 5 s, and the GitHub-backed brag/skills collection every half hour. Deadlines are wall-clock times, so after the Mac wakes
//! everything that came due during sleep runs on the next pass. The first GitHub pass also reads Home's grouping once, so
//! the git it needs is cached before Home asks.
use cockpit_core::Db;
use cockpit_ops::attention::FeedService;
use cockpit_ops::notify::{NotifyService, OsascriptNotifier};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Manager};

const PASS: Duration = Duration::from_secs(2);
/// Stopped sessions whose retry is due are resumed this soon after (a rate limit's reset, a backoff).
const RETRY_EVERY: Duration = Duration::from_secs(15);
const TICK_EVERY: Duration = Duration::from_secs(30);
/// Queued worktree setups are picked up this soon after the worktree is made.
const SETUP_EVERY: Duration = Duration::from_secs(5);
/// The drains call a model: not more often than this, and never two at once.
const DRAIN_EVERY: Duration = Duration::from_secs(5 * 60);
const FIRST_DRAIN_AFTER: Duration = Duration::from_secs(60);
/// `brag collect` and `skills outcomes` ask GitHub about merged work: a slow schedule is enough.
const COLLECT_EVERY: Duration = Duration::from_secs(30 * 60);
const FIRST_COLLECT_AFTER: Duration = Duration::from_secs(3 * 60);
/// Retention of the append-only tables (`maintenance.rs`): once a day is plenty.
const PRUNE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const FIRST_PRUNE_AFTER: Duration = Duration::from_secs(2 * 60);

/// A job that runs on its own thread, at most one instance at a time, when its wall-clock deadline passes.
struct Job {
    name: &'static str,
    every: Duration,
    due: SystemTime,
    busy: Arc<AtomicBool>,
    run: Arc<dyn Fn() -> anyhow::Result<()> + Send + Sync>,
}

impl Job {
    fn new(name: &'static str, every: Duration, first_after: Duration, run: impl Fn() -> anyhow::Result<()> + Send + Sync + 'static) -> Self {
        Job { name, every, due: SystemTime::now() + first_after, busy: Arc::default(), run: Arc::new(run) }
    }

    fn poll(&mut self, db: &Db) {
        let now = SystemTime::now();
        if now < self.due || self.busy.swap(true, Ordering::SeqCst) {
            return; // not due, or the previous run is still going: it is looked at again on the next pass
        }
        self.due = now + self.every;
        let (name, busy, run, db) = (self.name, self.busy.clone(), self.run.clone(), db.clone());
        let spawned = std::thread::Builder::new().name(format!("bg-{name}")).spawn(move || {
            if let Err(e) = run() {
                db.log_error(&format!("app.background.{name}"), &format!("{e:#}"));
            }
            busy.store(false, Ordering::SeqCst);
        });
        if spawned.is_err() {
            self.busy.store(false, Ordering::SeqCst);
        }
    }
}

/// The count on the Dock icon: what needs the user in the attention feed. Set only when it changes.
#[derive(Default)]
struct DockBadge {
    shown: Option<usize>,
}

impl DockBadge {
    fn show(&mut self, app: &AppHandle, count: usize) -> tauri::Result<()> {
        if self.shown == Some(count) {
            return Ok(());
        }
        // Tried once per change: a failure is logged, not retried every pass.
        self.shown = Some(count);
        match app.get_webview_window("main") {
            Some(window) => window.set_badge_count((count > 0).then_some(count as i64)),
            None => Ok(()), // the window is gone: the app is quitting
        }
    }
}

pub fn spawn(app: AppHandle, db: Db) {
    let mut jobs = {
        let (tick_app, tick_db, github_db, drain_db, collect_db, prune_db, retry_app, github_app) = (app.clone(), db.clone(), db.clone(), db.clone(), db.clone(), db.clone(), app.clone(), app.clone());
        let warmed = AtomicBool::new(false);
        let unlocated = cockpit_agents::session_pr::UnlocatedTranscripts::default();
        let sweeps = cockpit_ops::chat_tidy::SweepSchedule::default();
        let (setup_db, setup_started) = (db.clone(), AtomicBool::new(false));
        [
            Job::new("retry", RETRY_EVERY, Duration::ZERO, move || crate::agents::retry_due(&retry_app)),
            Job::new("tick", TICK_EVERY, Duration::ZERO, move || crate::ops::tick(&tick_app, &tick_db)),
            // First the chats' pull requests and the repos they are in, so the poll covers them; then the sessions
            // waiting on a pull request's checks hear the ones that finished.
            Job::new("github", TICK_EVERY, Duration::ZERO, move || {
                // Once per launch, first: Home's grouping reads git for every recent chat; later reads take the cached answers.
                if !warmed.swap(true, Ordering::SeqCst) {
                    if let Err(e) = crate::work_graph::warm(&github_db) {
                        github_db.log_error("app.work_rows.warm", &format!("{e:#}"));
                    }
                }
                if let Err(e) = crate::chat_links::refresh(&github_db, &unlocated) {
                    github_db.log_error("app.chat_links", &format!("{e:#}"));
                }
                // A poll that fails (no `gh` login, an unreadable config) does not stop the rest: the sweep and the watches
                // read what the earlier polls stored, and the watches wait for a poll that succeeded after they began.
                let polled = crate::ops::github_poll(&github_db);
                // Their pull requests' states are fresh now: archive the chats that are finished, when one changed state
                // (and once an hour, for the chats that only went quiet), not on every tick.
                let synced = polled.as_ref().map(Clone::clone).unwrap_or_default();
                if sweeps.due(&synced, std::time::Instant::now()) {
                    if let Err(e) = crate::ops::chat_tidy(&github_db) {
                        github_db.log_error("app.chat_tidy", &format!("{e:#}"));
                    }
                }
                let settled = crate::check_watches::settle_now(&github_app, &github_db);
                crate::insight::all(vec![("github", polled.map(drop)), ("check watches", settled)])
            }),
            Job::new("drain", DRAIN_EVERY, FIRST_DRAIN_AFTER, move || {
                // Each drain runs, and every one that failed is reported (not only the first).
                crate::insight::all(vec![
                    ("learn", crate::learn::process(&drain_db)),
                    ("insight", crate::insight::process(&drain_db)),
                    ("tickets", crate::chat_links::find_tickets(&drain_db)),
                ])
            }),
            Job::new("collect", COLLECT_EVERY, FIRST_COLLECT_AFTER, move || crate::insight::collect(&collect_db)),
            // A worktree's setup recipe (install dependencies) runs soon after the worktree is made; one at a time.
            Job::new("setup", SETUP_EVERY, Duration::ZERO, move || crate::ops::setup_pass(&setup_db, !setup_started.swap(true, Ordering::SeqCst))),
            Job::new("prune", PRUNE_EVERY, FIRST_PRUNE_AFTER, move || crate::maintenance::prune(&prune_db).map(|_| ())),
        ]
    };
    let mut badge = DockBadge::default();
    std::thread::Builder::new()
        .name("background".into())
        .spawn(move || loop {
            // One banner per item of the attention feed worth one that has not been announced; then the dock's count.
            crate::attention::with_app_sources(|extra| {
                if let Err(e) = NotifyService::new(&db, &OsascriptNotifier, extra).drain() {
                    db.log_error("app.background.notify", &format!("{e:#}"));
                }
                match FeedService::new(&db, extra).list() {
                    Ok(items) => {
                        if let Err(e) = badge.show(&app, cockpit_core::attention::needs_you_in_chats(&items)) {
                            db.log_error("app.background.badge", &format!("{e:#}"));
                        }
                    }
                    Err(e) => db.log_error("app.background.badge", &format!("{e:#}")),
                }
            });
            for job in &mut jobs {
                job.poll(&db);
            }
            std::thread::sleep(PASS);
        })
        .expect("spawn background thread");
}
