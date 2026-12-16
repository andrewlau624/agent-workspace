//! What the agent receives, for every way a session is started. Runs the real sidecar
//! (sidecar/claude, under bun or node) with its fake query (`COCKPIT_SIDECAR_QUERY=fake`), which
//! records the Agent SDK `Options` each session is opened with and the first user message, and
//! answers with a scripted turn: no model is called.
//!
//! Entry points: the composer with a project (`session_start`'s spec), a project's Start
//! (`WorkItemService::start` with the app's `BlockingLauncher`), a child (`children::run::spawn_now`),
//! a fork, a reopen (a new host sends to a session it does not have open), and the CLI
//! (`cockpit sessions start --project`, `cockpit item start` with its handshake).
use cockpit_agents::children::run;
use cockpit_agents::children::types::NewChild;
use cockpit_agents::launch::{BlockingLauncher, LaunchSpec, SessionLauncher};
use cockpit_agents::AgentService;
use cockpit_core::types::{Harness, StartedBy};
use cockpit_core::Db;
use cockpit_ops::config::Config;
use cockpit_ops::work_items::{NewProject, ProjectHost, ResourceKind, WorkItemService};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

struct Env {
    _tmp: tempfile::TempDir,
    log: PathBuf,
    repo: PathBuf,
    docs: PathBuf,
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// Everything under one temp folder; this process and the `cockpit` processes it runs share it.
fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (home, log, repo, docs) = (root.join("home"), root.join("fake.jsonl"), root.join("repo"), root.join("docs"));
    for dir in [&home, &repo, &docs, &root.join("projects")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    git(&repo, &["init", "-q", "-b", "trunk"]);
    git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "first"]);
    let sidecar = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sidecar/claude").canonicalize().unwrap();
    for (key, value) in [
        ("COCKPIT_HOME", home.as_path()),
        ("COCKPIT_CLAUDE_PROJECTS", &root.join("projects")),
        ("COCKPIT_SIDECAR_FAKE_LOG", &log),
        ("COCKPIT_SIDECAR_DIR", &sidecar),
        ("COCKPIT_BIN", Path::new(env!("CARGO_BIN_EXE_cockpit"))),
    ] {
        std::env::set_var(key, value);
    }
    std::env::set_var("COCKPIT_SIDECAR_QUERY", "fake");
    // An installed app's sidecar binary (or another runtime) would run the real query: a real model call.
    for key in ["COCKPIT_SIDECAR_BIN", "COCKPIT_SIDECAR_RUNTIME", "COCKPIT_SESSION_ID", "COCKPIT_ORIGIN", "COCKPIT_WORK_ITEM_ID"] {
        std::env::remove_var(key);
    }
    Env { _tmp: tmp, log, repo, docs }
}

fn open_db() -> Db {
    let db = Db::open_default().unwrap();
    cockpit_learn::init(&db).unwrap();
    cockpit_insight::init(&db).unwrap();
    cockpit_agents::init(&db).unwrap();
    cockpit_ops::init(&db).unwrap();
    db
}

fn host(db: &Db) -> Arc<AgentService> {
    Arc::new(AgentService::discover(db.clone(), Arc::new(ProjectHost::new(db.clone()))).unwrap())
}

/// The fake query's log: one `open` per session process, one `message` per user message.
fn log(env: &Env) -> Vec<Value> {
    std::fs::read_to_string(&env.log).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

/// The options of the last time `id` was opened, and whether that was a resume.
fn opened(env: &Env, id: &str) -> (Value, bool) {
    let open = log(env).into_iter().filter(|e| e["event"] == "open" && e["sessionId"] == id).last().unwrap_or_else(|| panic!("session {id} was never opened"));
    (open["options"].clone(), open["resume"].as_bool().unwrap())
}

/// The text blocks of the first user message of `id`.
fn first_message(env: &Env, id: &str) -> Vec<String> {
    let message = log(env).into_iter().find(|e| e["event"] == "message" && e["sessionId"] == id).unwrap_or_else(|| panic!("session {id} got no message"));
    match &message["message"]["message"]["content"] {
        Value::String(text) => vec![text.clone()],
        Value::Array(blocks) => blocks.iter().filter_map(|b| b["text"].as_str().map(str::to_owned)).collect(),
        other => panic!("content {other}"),
    }
}

/// Waits (up to 10 s) for the fake to log what `done` looks for.
async fn until(env: &Env, done: impl Fn(&[Value]) -> bool) {
    for _ in 0..200 {
        if done(&log(env)) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the fake query never logged it; log: {:#?}", log(env));
}

fn dirs(options: &Value) -> Vec<String> {
    options["additionalDirectories"].as_array().map(|d| d.iter().map(|v| v.as_str().unwrap().to_owned()).collect()).unwrap_or_default()
}

fn denied(options: &Value) -> Vec<String> {
    options["settings"]["deniedMcpServers"].as_array().map(|d| d.iter().map(|v| v["serverName"].as_str().unwrap().to_owned()).collect()).unwrap_or_default()
}

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// What every session of the project gets, however it was started.
fn assert_project_session(options: &Value, project: &str) {
    assert_eq!(options["env"]["COCKPIT_WORK_ITEM_ID"].as_str(), Some(project), "{options:#}");
    assert!(options["mcpServers"]["cockpit"].is_object(), "the cockpit's own MCP server: {options:#}");
    assert_eq!(options["systemPrompt"]["preset"].as_str(), Some("claude_code"));
    // The agent profiles as subagents its Agent tool can pick, at every start and reopen.
    assert_eq!(options["agents"]["scout"]["model"].as_str(), Some("haiku"), "the profiles as subagents: {options:#}");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_way_of_starting_a_session_gives_the_agent_the_same_thing() {
    let env = env();
    let db = open_db();
    let projects = WorkItemService::new(&db);
    let project = projects.create_project(&NewProject { title: "Importer".into(), folder: Some(s(&env.repo)), ..Default::default() }).unwrap().id;
    projects.add_resource(&project, ResourceKind::Folder, &s(&env.docs), None, false).unwrap();
    // Off for this project: no session of it starts the connector.
    cockpit_agents::connectors::policy::set(&db, &cockpit_agents::connectors::policy::PolicyTarget::Project { work_item_id: project.clone() }, &cockpit_agents::connectors::policy::ConnectorPolicy { off: vec!["sentry".into()], ..Default::default() }).unwrap();
    let agents = host(&db);
    let _bridge = agents.spawn_bridge();

    // The composer, in a project, with no folder picked (`session_start`'s spec): where the project works.
    let spec = LaunchSpec { project_id: Some(project.clone()), connectors_off: vec!["linear".into()], ..LaunchSpec::new(Harness::ClaudeCode, StartedBy::User, "tidy the importer") };
    let composer = SessionLauncher::new(&agents).launch(spec).await.unwrap().session.id;
    until(&env, |l| l.iter().any(|e| e["event"] == "message" && e["sessionId"] == composer.as_str())).await;
    let (options, resumed) = opened(&env, &composer);
    assert!(!resumed);
    assert_eq!(options["cwd"].as_str(), Some(s(&env.repo).as_str()));
    assert_eq!(dirs(&options), [s(&env.docs)]);
    assert_project_session(&options, &project);
    assert_eq!(denied(&options), ["linear", "sentry"]);
    assert!(options["agents"]["builder"].is_object(), "a session that may edit is offered the profiles that edit");
    let first = first_message(&env, &composer);
    assert_eq!(first[0], "tidy the importer", "the typed text comes first");
    assert!(first[1].starts_with("<system-reminder>\nThis session belongs to my project \"Importer\"") && first[1].contains(&format!("You may also work in {}", s(&env.docs))), "{first:?}");

    // The CLI, in the project: the same.
    let out = Command::new(env!("CARGO_BIN_EXE_cockpit")).args(["sessions", "start", "--project", &project, "from the terminal"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let cli = String::from_utf8_lossy(&out.stdout).lines().find_map(|l| l.strip_prefix("session ").map(str::to_owned)).unwrap();
    let (options, _) = opened(&env, &cli);
    assert_eq!((options["cwd"].as_str(), dirs(&options)), (Some(s(&env.repo).as_str()), vec![s(&env.docs)]));
    assert_project_session(&options, &project);
    assert_eq!(denied(&options), ["sentry"]);
    assert!(first_message(&env, &cli)[1].contains("This session belongs to my project"));
    let row = cockpit_core::sessions::SessionService::new(&db).get(&cli).unwrap().unwrap();
    assert_eq!(row.work_item_id.as_deref(), Some(project.as_str()), "`--project` links the session");

    // A project's Start, from the app (its launcher) and from the CLI (`cockpit item start`, which reads a handshake).
    let config = Config::load().unwrap();
    let picked = projects.create_project(&NewProject { title: "Pick me up".into(), folder: Some(s(&env.repo)), ..Default::default() }).unwrap().id;
    let started = {
        let (db, picked) = (db.clone(), picked.clone());
        let starter = BlockingLauncher { agents: agents.clone(), runtime: tokio::runtime::Handle::current() };
        tokio::task::spawn_blocking(move || WorkItemService::new(&db).start(&config, &picked, &starter)).await.unwrap().unwrap()
    };
    until(&env, |l| l.iter().any(|e| e["event"] == "message" && e["sessionId"] == started.session_id.as_str())).await;
    let (options, _) = opened(&env, &started.session_id);
    assert_eq!(options["cwd"].as_str(), Some(s(&env.repo).as_str()));
    assert_project_session(&options, &picked);
    let first = first_message(&env, &started.session_id);
    assert!(first[0].starts_with("/explain the project \"Pick me up\""), "{first:?}");
    assert!(first[1].contains("This session belongs to my project \"Pick me up\""), "the project's Start is told what every session of it is told: {first:?}");
    let from_cli = projects.create_project(&NewProject { title: "From the terminal".into(), folder: Some(s(&env.repo)), ..Default::default() }).unwrap().id;
    let out = Command::new(env!("CARGO_BIN_EXE_cockpit")).args(["item", "start", &from_cli]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let printed: Value = serde_json::from_slice(&out.stdout).unwrap();
    let id = printed["session_id"].as_str().unwrap().to_owned();
    until(&env, |l| l.iter().any(|e| e["event"] == "message" && e["sessionId"] == id.as_str())).await;
    let (options, _) = opened(&env, &id);
    assert_project_session(&options, &from_cli);
    assert!(first_message(&env, &id)[1].contains("This session belongs to my project \"From the terminal\""));

    // A child of the composer's session, as a reviewer: its own worktree, the project's folders,
    // brief and environment, read-only, and the parent's mode.
    agents.set_permission_mode(&composer, cockpit_agents::types::PermissionMode::Plan).await.unwrap();
    let reviewer = cockpit_agents::profiles::ProfileService::new(&db).find("Reviewer").unwrap();
    let child = run::spawn_now(&agents, &db, Arc::new(ProjectHost::new(db.clone())), &NewChild { parent_session_id: composer.clone(), task: "review the importer".into(), profile: Some(reviewer.id), ..Default::default() }).await.unwrap();
    let child_id = child.session_id.clone().unwrap();
    until(&env, |l| l.iter().any(|e| e["event"] == "message" && e["sessionId"] == child_id.as_str())).await;
    let (options, _) = opened(&env, &child_id);
    let worktree = s(&Path::new(child.worktree_path.as_deref().unwrap()).canonicalize().unwrap());
    assert_eq!(options["cwd"].as_str(), Some(worktree.as_str()));
    assert_eq!(dirs(&options), [s(&env.repo), s(&env.docs)], "the project's folders besides its own worktree");
    assert_project_session(&options, &project);
    assert_eq!(options["permissionMode"].as_str(), Some("plan"), "the parent's mode");
    assert_eq!(options["sandbox"]["filesystem"]["denyWrite"], serde_json::json!([worktree, s(&env.repo), s(&env.docs)]), "read-only over every folder it has");
    assert!(options["agents"]["builder"].is_null(), "a read-only session is offered only the read-only profiles: {:#}", options["agents"]);
    assert!(first_message(&env, &child_id)[1].contains("This session belongs to my project \"Importer\""));

    // A fork of the composer's session: the same record, the mode as it is now.
    let fork = SessionLauncher::new(&agents).fork(&composer, None).await.unwrap().session.id;
    agents.send_message(&fork, "and now?", &[]).await.unwrap();
    until(&env, |l| l.iter().any(|e| e["event"] == "open" && e["sessionId"] == fork.as_str())).await;
    let (options, resumed) = opened(&env, &fork);
    assert!(resumed);
    assert_eq!((options["cwd"].as_str(), dirs(&options)), (Some(s(&env.repo).as_str()), vec![s(&env.docs)]));
    assert_project_session(&options, &project);
    assert_eq!((options["permissionMode"].as_str(), denied(&options)), (Some("plan"), vec!["linear".to_owned(), "sentry".to_owned()]));

    // A reopen: another host (an app restart) sends to the composer's session, which it does not have open.
    agents.shutdown().await;
    let again = host(&db);
    again.send_message(&composer, "still there?", &[]).await.unwrap();
    until(&env, |l| l.iter().filter(|e| e["event"] == "open" && e["sessionId"] == composer.as_str()).count() == 2).await;
    let (options, resumed) = opened(&env, &composer);
    assert!(resumed);
    assert_eq!((options["cwd"].as_str(), dirs(&options)), (Some(s(&env.repo).as_str()), vec![s(&env.docs)]));
    assert_project_session(&options, &project);
    assert_eq!((options["permissionMode"].as_str(), denied(&options)), (Some("plan"), vec!["linear".to_owned(), "sentry".to_owned()]));
    again.shutdown().await;
}
