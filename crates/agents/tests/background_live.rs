//! Against a real Claude Code session (costs a few cheap model turns):
//! `cargo test -p cockpit-agents --test background_live -- --ignored --nocapture --test-threads=1`
//!
//! Starts a session, waits for a foreground Bash (or Agent) call to be running, moves it to the
//! background with `AgentService::background_task`, and checks the turn goes on while the task
//! reports through `task_started` / `task_updated` / `background_tasks_changed` / `task_notification`.

use cockpit_agents::live::{LiveEvent, TaskOutput};
use cockpit_agents::launch::testing::FixedProjects;
use cockpit_agents::launch::{LaunchFolder, LaunchSpec, SessionLauncher};
use cockpit_agents::types::{AgentEvent, Block, PermissionMode, Reply};
use cockpit_agents::AgentService;
use cockpit_core::types::{Harness, StartedBy};
use cockpit_core::Db;
use futures::StreamExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Outcome {
    backgrounded_at: Duration,
    turn_ended_at: Option<Duration>,
    notification_at: Option<Duration>,
    notification_status: Option<String>,
    started_backgrounded: bool,
    updated_backgrounded: bool,
    listed_in_background: bool,
    turns: usize,
    /// `task_output` read about 3s after the task was backgrounded (or started), and after it ended.
    running_output: Option<TaskOutput>,
    ended_output: Option<TaskOutput>,
}

/// `background`: move the call to the background (a Monitor starts there). `read_output`: call `task_output`.
async fn run(tool: &str, prompt: &str, background: bool, read_output: bool) -> Outcome {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("COCKPIT_HOME", home.path());
    let db = Db::open(&home.path().join("cockpit.db")).unwrap();
    cockpit_agents::init(&db).unwrap();
    let service = Arc::new(AgentService::discover(db, Arc::new(FixedProjects::default())).unwrap());
    // As the app does: records `task_notification` output files, which `task_output` reads once a task ended.
    let _bridge = service.spawn_bridge();
    let work = tempfile::tempdir().unwrap();
    let mut events = service.subscribe();
    let t0 = Instant::now();
    let spec = LaunchSpec { folder: LaunchFolder::Path(work.path().to_owned()), model: Some("haiku".into()), permission_mode: Some(PermissionMode::BypassPermissions), ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, prompt) };
    let id = SessionLauncher::new(&service).launch(spec).await.unwrap().session.id;
    println!("[{tool}] session {id}");

    let ms = |t: Instant| format!("{:>6}ms", t.duration_since(t0).as_millis());
    let mut call_id: Option<String> = None;
    let mut call_seen: Option<Instant> = None;
    let mut backgrounded_at = None;
    let mut last_try: Option<Instant> = None;
    let mut out = Outcome { backgrounded_at: Duration::ZERO, turn_ended_at: None, notification_at: None, notification_status: None, started_backgrounded: false, updated_backgrounded: false, listed_in_background: false, turns: 0, running_output: None, ended_output: None };
    let mut task_id: Option<String> = None;
    let mut task_seen: Option<Instant> = None;
    let deadline = t0 + Duration::from_secs(180);
    loop {
        // Background the call once it has been running a moment (tool_progress, or 3s after the call was stored).
        if read_output && out.running_output.is_none() && out.notification_at.is_none() {
            if let (Some(tid), Some(seen)) = (&task_id, backgrounded_at.or(task_seen).filter(|_| backgrounded_at.is_some() || !background)) {
                if seen.elapsed() >= Duration::from_secs(3) {
                    let o = service.task_output(&id, tid).await.unwrap();
                    println!("{} [{tool}] task_output({tid}) while running -> {o:?}", ms(Instant::now()));
                    out.running_output = Some(o);
                }
            }
        }
        if background && backgrounded_at.is_none() {
            if let (Some(cid), Some(seen)) = (&call_id, call_seen) {
                // Retried every second: `false` means no foreground task has that tool_use id (yet).
                if seen.elapsed() >= Duration::from_secs(1) && last_try.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(1)) {
                    let ok = service.background_task(&id, Some(cid)).await.unwrap();
                    println!("{} [{tool}] background_task({cid}) -> backgrounded={ok}", ms(Instant::now()));
                    last_try = Some(Instant::now());
                    if ok {
                        backgrounded_at = Some(Instant::now());
                        out.backgrounded_at = t0.elapsed();
                    } else {
                        assert!(seen.elapsed() < Duration::from_secs(20), "background_task kept returning false");
                    }
                }
            }
        }
        let wait = if (background && backgrounded_at.is_none() && call_id.is_some()) || (read_output && task_id.is_some() && out.running_output.is_none()) { Duration::from_millis(250) } else { Duration::from_secs(5) };
        let event = match tokio::time::timeout(wait, events.next()).await {
            Ok(Some(e)) => e,
            Ok(None) => panic!("event stream ended"),
            Err(_) => {
                assert!(Instant::now() < deadline, "timed out");
                continue;
            }
        };
        if event.session_id() != id {
            continue;
        }
        let now = Instant::now();
        match &event {
            AgentEvent::Live { event: LiveEvent::Delta { .. } | LiveEvent::BlockStart { .. } | LiveEvent::BlockFinal { .. } | LiveEvent::StreamEnd { .. }, .. } => {}
            AgentEvent::Live { event: ev, .. } => {
                let json = serde_json::to_string(ev).unwrap();
                println!("{} [{tool}] live {}", ms(now), json.chars().take(400).collect::<String>());
                match ev {
                    LiveEvent::ToolProgress { .. } if call_seen.is_none() => {}
                    LiveEvent::TaskStarted { task_id: tid, tool_use_id, is_backgrounded, .. } if call_id.is_some() && tool_use_id.as_deref() == call_id.as_deref() => {
                        out.started_backgrounded |= *is_backgrounded;
                        task_id = Some(tid.clone());
                        task_seen = Some(now);
                    }
                    LiveEvent::TaskUpdated { patch, .. } if patch.is_backgrounded == Some(true) => out.updated_backgrounded = true,
                    LiveEvent::BackgroundTasksChanged { tasks } if !tasks.is_empty() => out.listed_in_background = true,
                    LiveEvent::TaskNotification { tool_use_id, status, .. } if tool_use_id.as_deref() == call_id.as_deref() || call_id.is_none() => {
                        out.notification_at = Some(t0.elapsed());
                        out.notification_status = Some(status.clone());
                        if read_output {
                            if let Some(tid) = &task_id {
                                // The bridge records the output file from this same event; give it a moment.
                                let first = Instant::now();
                                let o = loop {
                                    let o = service.task_output(&id, tid).await.unwrap();
                                    if o.done || first.elapsed() > Duration::from_secs(3) {
                                        break o;
                                    }
                                    println!("{} [{tool}] task_output({tid}) right after task_notification -> {o:?}", ms(Instant::now()));
                                    tokio::time::sleep(Duration::from_millis(100)).await;
                                };
                                println!("{} [{tool}] task_output({tid}) after it ended -> {o:?}", ms(Instant::now()));
                                out.ended_output = Some(o);
                            }
                        }
                    }
                    _ => {}
                }
            }
            AgentEvent::Message { message, .. } => {
                for b in &message.blocks {
                    match b {
                        Block::ToolCall { id: cid, name, input_summary, .. } => {
                            println!("{} [{tool}] tool_call {name} {cid} {input_summary}", ms(now));
                            if name == tool && call_id.is_none() {
                                call_id = Some(cid.clone());
                                call_seen = Some(now);
                            }
                        }
                        Block::ToolResult { tool_call_id, text, .. } => {
                            println!("{} [{tool}] tool_result {tool_call_id} {}", ms(now), text.chars().take(200).collect::<String>().replace('\n', " "));
                            // The call ended before it could be backgrounded (refused, failed): wait for the next one.
                            if background && backgrounded_at.is_none() && call_id.as_deref() == Some(tool_call_id) {
                                call_id = None;
                                call_seen = None;
                            }
                        }
                        Block::Text { text, .. } => println!("{} [{tool}] {:?} text {}", ms(now), message.role, text.chars().take(200).collect::<String>().replace('\n', " ")),
                        _ => {}
                    }
                }
            }
            AgentEvent::PermissionRequested(p) => {
                println!("{} [{tool}] permission {}", ms(now), p.tool_name);
                service.reply(p.harness, &p.request_id, Reply::Allow { always: false, updated_input: None, session: false, mode: None, suggestions: None }).await.unwrap();
            }
            AgentEvent::StateChanged { state, .. } => println!("{} [{tool}] state {state}", ms(now)),
            AgentEvent::Finished { ok, error, .. } => {
                out.turns += 1;
                println!("{} [{tool}] finished ok={ok} {error:?}", ms(now));
                if (backgrounded_at.is_some() || (!background && task_id.is_some())) && out.turn_ended_at.is_none() {
                    out.turn_ended_at = Some(t0.elapsed());
                }
            }
            _ => {}
        }
        // Done once the task reported and a turn has ended after it (Claude Code answers the notification).
        if let (Some(n), Some(_)) = (out.notification_at, out.turn_ended_at) {
            if out.turns >= 2 || now.duration_since(t0) > n + Duration::from_secs(45) {
                break;
            }
        }
        assert!(Instant::now() < deadline, "timed out");
    }
    service.shutdown().await;
    out
}

fn check(tool: &str, o: &Outcome) {
    println!("[{tool}] backgrounded at {:?}, turn ended at {:?}, notification {:?} at {:?}, started_bg={} updated_bg={} listed={} turns={}", o.backgrounded_at, o.turn_ended_at, o.notification_status, o.notification_at, o.started_backgrounded, o.updated_backgrounded, o.listed_in_background, o.turns);
    let ended = o.turn_ended_at.expect("the turn never ended");
    let notified = o.notification_at.expect("no task_notification");
    assert!(ended < notified, "the turn should end before the backgrounded task finishes");
    assert!(o.started_backgrounded || o.updated_backgrounded || o.listed_in_background, "nothing marked the task as backgrounded");
}

fn check_output(o: &Outcome, running: &str, ended: &str) {
    let r = o.running_output.as_ref().expect("task_output was not read while the task ran");
    assert!(!r.done && r.text.contains(running), "while running: {r:?}");
    let e = o.ended_output.as_ref().expect("task_output was not read after the task ended");
    assert!(e.done && e.text.contains(ended), "after it ended: {e:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn real_background_bash() {
    let o = run("Bash", r#"Run this exact Bash command in the foreground (not in the background, do not set run_in_background): perl -e '$|=1; print "tick\n"; sleep 25' && echo finished-bg. Then tell me it's done."#, true, true).await;
    check("Bash", &o);
    assert_eq!(o.notification_status.as_deref(), Some("completed"));
    check_output(&o, "tick", "finished-bg");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn real_monitor_output() {
    let o = run("Monitor", r#"Use the Monitor tool (not Bash) to watch this exact command: perl -e '$|=1; print "tick\n"; sleep 25; print "finished-bg\n"'. Do not wait for it or check on it; reply "watching" and end your turn."#, false, true).await;
    check("Monitor", &o);
    check_output(&o, "tick", "finished-bg");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn real_background_agent() {
    let o = run("Agent", "Use the Agent tool once, in the foreground (do not set run_in_background), with subagent_type general-purpose, model haiku, and this prompt: \"Run this exact Bash command in the foreground: perl -e 'sleep 25' && echo agent-done. Reply with its output only.\" Then tell me what it returned.", true, false).await;
    check("Agent", &o);
}
