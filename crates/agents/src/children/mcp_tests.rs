//! The `spawn_session` and `list_child_sessions` MCP tools, without the protocol around them.
use super::service::tests::{db, session};
use super::types::{ChildSettings, ChildState, NewChild};
use super::service::child_harness;
use super::ChildService;
use crate::mcp::server::{HarnessModels, SpawnSessionParams, Tools, SPAWN_OPTIONS};
use crate::routing::types::{ModelRef, ModelSource, ModelTurn, RoutingSettings, RoutingState, UsageWindowKind};
use crate::routing::windows::RateLimitReport;
use crate::routing::{ModelFactsService, RoutingService, UsageWindowService};
use cockpit_core::inbox::InboxService;
use cockpit_core::types::{Harness, InboxKind, InboxState, SessionState};
use cockpit_core::Db;
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

/// A folder in a git repository, which `spawn_session` needs from the parent's folder: a repository of its own, made once
/// per test process, so the tests do not depend on the source sitting in a checkout (a source tarball, a worktree).
fn repo() -> &'static str {
    static REPO: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    REPO.get_or_init(|| {
        let dir = tempfile::Builder::new().prefix("cockpit-mcp-test-repo-").tempdir().expect("create the test repository").keep();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").arg("-C").arg(&dir).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().expect("run git");
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "first"]);
        dir.to_string_lossy().into_owned()
    })
}

fn tools(db: &Db, session_id: Option<&str>) -> Tools {
    Tools::new(db.clone(), PathBuf::from(repo()), session_id.map(str::to_owned), PathBuf::from("/nonexistent/cockpit"))
}

fn params(prompt: &str, profile: Option<&str>, harness: Option<&str>, model: Option<&str>, images: &[String]) -> SpawnSessionParams {
    let text = |v: Option<&str>| v.map(str::to_owned);
    SpawnSessionParams { prompt: prompt.into(), profile: text(profile), harness: text(harness), model: text(model), images: images.to_vec(), parent_images: false }
}

async fn open_card(db: &Db) -> cockpit_core::inbox::InboxItem {
    for _ in 0..200 {
        if let Some(item) = InboxService::new(db).list(Some(InboxState::Open), None).unwrap().into_iter().next() {
            return item;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no decision card appeared");
}

/// Plays the app: starts whatever is queued, as session `child-1`.
async fn start_queued(db: &Db) {
    for _ in 0..200 {
        if let Some(child) = ChildService::new(db).claim(None).unwrap() {
            session(db, "child-1", SessionState::Working, Some("/wt/a"));
            ChildService::new(db).started(&child.id, "child-1", &cockpit_core::project::Worktree { workspace_id: "ws".into(), path: "/wt/a".into(), branch: "child/a".into() }).unwrap();
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("nothing was queued");
}

#[tokio::test]
async fn spawn_session_asks_first_and_starts_only_when_approved() {
    let (_dir, db) = db();
    crate::profiles::ProfileService::new(&db).seed().unwrap();
    session(&db, "parent", SessionState::Working, Some(repo()));
    let children = ChildService::new(&db);
    let nowhere = Tools::new(db.clone(), PathBuf::from("/elsewhere"), None, PathBuf::from("/nonexistent/cockpit"));
    assert!(nowhere.spawn_session(&params("x", None, None, None, &[])).await.is_err(), "needs a session");
    assert!(tools(&db, Some("parent")).list_child_sessions().unwrap().contains("no child sessions"));

    // Approved: the card names the profile, the child queues, and the tool reports the session once the app started it.
    let task = tokio::spawn({
        let db = db.clone();
        async move { tools(&db, Some("parent")).spawn_session(&params("Review the diff", Some("reviewer"), None, None, &[])).await }
    });
    let card = open_card(&db).await;
    assert_eq!((card.kind, card.title.as_str(), card.session_id.as_deref()), (InboxKind::Decision, "Start a child session (Reviewer) on Claude Code with model opus?", Some("parent")));
    assert_eq!((card.payload["options"][0].as_str(), card.payload["tool"].as_str(), card.body.as_str()), (Some("Start it"), Some("spawn_session"), "Review the diff"));
    // The card is filed a moment before the request row.
    for _ in 0..200 {
        if !children.list("parent").unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(children.list("parent").unwrap()[0].state, ChildState::AwaitingApproval);
    InboxService::new(&db).answer(&card.id, &json!({ "choice": SPAWN_OPTIONS[0] })).unwrap();
    start_queued(&db).await;
    let said = task.await.unwrap().unwrap();
    assert!(said.starts_with("Started child session child-1 on branch child/a in /wt/a"), "{said}");
    let listed: serde_json::Value = serde_json::from_str(&tools(&db, Some("parent")).list_child_sessions().unwrap()).unwrap();
    assert_eq!((listed[0]["session_id"].as_str(), listed[0]["profile"].as_str(), listed[0]["session_state"].as_str()), (Some("child-1"), Some("Reviewer"), Some("working")));

    // Refused or dismissed: nothing is queued, and the agent is told.
    for answer in [Some(json!({ "choice": SPAWN_OPTIONS[1] })), None] {
        let task = tokio::spawn({
            let db = db.clone();
            async move { tools(&db, Some("parent")).spawn_session(&params("Second task", None, None, None, &[])).await }
        });
        let card = open_card(&db).await;
        match &answer {
            Some(answer) => InboxService::new(&db).answer(&card.id, answer).unwrap(),
            None => InboxService::new(&db).dismiss(&card.id).unwrap(),
        }
        assert!(task.await.unwrap().unwrap().contains("did not approve"));
    }
    assert_eq!(children.list("parent").unwrap().iter().filter(|c| c.state == ChildState::Denied).count(), 2);
    assert!(children.claim(None).unwrap().is_none());
}

#[tokio::test]
async fn spawn_session_refuses_past_the_cap_before_asking_and_can_skip_the_card() {
    let (_dir, db) = db();
    session(&db, "parent", SessionState::Working, Some(repo()));
    let children = ChildService::new(&db);
    children.set_settings(ChildSettings { max_children: 1, require_approval: false, default_profile: None }).unwrap();
    // Approval off: queued at once, started by the app, no card.
    let task = tokio::spawn({
        let db = db.clone();
        async move { tools(&db, Some("parent")).spawn_session(&params("First", None, None, None, &[])).await }
    });
    start_queued(&db).await;
    assert!(task.await.unwrap().unwrap().starts_with("Started child session child-1"));
    assert!(InboxService::new(&db).list(None, None).unwrap().is_empty());
    // The one slot is taken (the child is working): refused with the limit, with or without the card.
    for require_approval in [false, true] {
        children.set_settings(ChildSettings { max_children: 1, require_approval, default_profile: None }).unwrap();
        let refused = tools(&db, Some("parent")).spawn_session(&params("Second", None, None, None, &[])).await.unwrap_err().to_string();
        assert!(refused.contains("already has 1 child session running") && refused.contains("limit is 1"), "{refused}");
    }
    assert!(InboxService::new(&db).list(None, None).unwrap().is_empty(), "the user is not asked about a spawn that would be refused");
    // A failed start is reported as such.
    session(&db, "child-1", SessionState::Idle, None);
    children.set_settings(ChildSettings { max_children: 1, require_approval: false, default_profile: None }).unwrap();
    let task = tokio::spawn({
        let db = db.clone();
        async move { tools(&db, Some("parent")).spawn_session(&params("Third", None, None, None, &[])).await }
    });
    for _ in 0..200 {
        if let Some(child) = children.claim(None).unwrap() {
            children.failed(&child.id, "/repo is not in a git repository").unwrap();
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(task.await.unwrap().unwrap_err().to_string().contains("not in a git repository"));
}

#[tokio::test]
async fn spawn_session_records_the_harness_and_model_and_shows_them_on_the_card() {
    let (_dir, db) = db();
    session(&db, "parent", SessionState::Working, Some(repo()));
    let children = ChildService::new(&db);
    let task = tokio::spawn({
        let db = db.clone();
        async move { tools(&db, Some("parent")).spawn_session(&params("Port the parser", None, Some("opencode"), Some(" opencode-go/deepseek-v4.1 "), &[])).await }
    });
    let card = open_card(&db).await;
    assert_eq!(card.title, "Start a child session on OpenCode with model opencode-go/deepseek-v4.1?");
    assert_eq!((card.payload["harness"].as_str(), card.payload["model"].as_str()), (Some("opencode"), Some("opencode-go/deepseek-v4.1")));
    InboxService::new(&db).answer(&card.id, &json!({ "choice": SPAWN_OPTIONS[0] })).unwrap();
    start_queued(&db).await;
    task.await.unwrap().unwrap();
    // Persisted on the row, so it survives the approval and the queue.
    let child = &children.list("parent").unwrap()[0];
    assert_eq!((child.harness, child.model.as_deref(), child.images.is_empty()), (Some(Harness::Opencode), Some("opencode-go/deepseek-v4.1"), true));
    let listed: serde_json::Value = serde_json::from_str(&tools(&db, Some("parent")).list_child_sessions().unwrap()).unwrap();
    assert_eq!((listed[0]["harness"].as_str(), listed[0]["model"].as_str()), (Some("opencode"), Some("opencode-go/deepseek-v4.1")));
}

#[test]
fn the_harness_is_the_one_asked_for_else_the_profiles_else_the_parents() {
    let (_dir, db) = db();
    let profiles = crate::profiles::ProfileService::new(&db);
    profiles.seed().unwrap();
    let mut input = profiles.find("reviewer").unwrap().input;
    input.name = "Cheap".into();
    input.harness = Harness::Opencode;
    let cheap = profiles.create(&input).unwrap();
    assert_eq!(child_harness(&db, Some(Harness::ClaudeCode), Some(&cheap.id), Harness::Opencode).unwrap(), Harness::ClaudeCode);
    assert_eq!(child_harness(&db, None, Some(&cheap.id), Harness::ClaudeCode).unwrap(), Harness::Opencode);
    assert_eq!(child_harness(&db, None, None, Harness::Opencode).unwrap(), Harness::Opencode);
}

#[tokio::test]
async fn spawn_session_checks_harness_model_and_images_before_asking() {
    let (dir, db) = db();
    let profiles = crate::profiles::ProfileService::new(&db);
    profiles.seed().unwrap();
    let mut input = profiles.find("reviewer").unwrap().input;
    input.name = "Cheap".into();
    input.harness = Harness::Opencode;
    // No model of its own (the Reviewer starter names a Claude model), so asking for claude_code runs it.
    input.model = None;
    profiles.create(&input).unwrap();
    session(&db, "parent", SessionState::Working, Some(repo()));
    let png = dir.path().join("shot.png");
    std::fs::write(&png, b"png").unwrap();
    let txt = dir.path().join("notes.txt");
    std::fs::write(&txt, b"hi").unwrap();
    let (png, txt) = (png.to_string_lossy().into_owned(), txt.to_string_lossy().into_owned());
    let missing = dir.path().join("gone.png").to_string_lossy().into_owned();
    let t = tools(&db, Some("parent"));
    let err = |r: anyhow::Result<String>| r.unwrap_err().to_string();
    assert!(err(t.spawn_session(&params("x", None, Some("gemini"), None, &[])).await).contains("harness must be claude_code, opencode or codex"));
    assert!(err(t.spawn_session(&params("x", None, Some("opencode"), Some("deepseek"), &[])).await).contains("providerID/modelID"));
    assert!(err(t.spawn_session(&params("x", None, None, None, &["shot.png".into()])).await).contains("must be absolute"));
    assert!(err(t.spawn_session(&params("x", None, None, None, &[missing])).await).contains("does not exist"));
    assert!(err(t.spawn_session(&params("x", None, None, None, &[txt])).await).contains("png, jpg, gif, webp or pdf"));
    assert!(err(t.spawn_session(&params("x", None, Some("opencode"), Some("opencode-go/m"), std::slice::from_ref(&png))).await).contains("images can only be sent to a Claude Code or Codex child"));
    // An OpenCode profile counts too, unless the harness asked for overrides it.
    assert!(err(t.spawn_session(&params("x", Some("Cheap"), None, None, std::slice::from_ref(&png))).await).contains("images can only be sent to a Claude Code or Codex child"));
    // Codex takes images but not PDFs.
    let pdf = dir.path().join("spec.pdf");
    std::fs::write(&pdf, b"%PDF").unwrap();
    assert!(err(t.spawn_session(&params("x", None, Some("codex"), None, &[pdf.to_string_lossy().into_owned()])).await).contains("a Codex child takes images, not PDFs"));
    assert!(InboxService::new(&db).list(None, None).unwrap().is_empty(), "the user is not asked about a spawn that would be refused");
    assert!(ChildService::new(&db).list("parent").unwrap().is_empty());

    // A good image is named on the card and kept on the row.
    let task = tokio::spawn({
        let (db, png) = (db.clone(), png.clone());
        async move { tools(&db, Some("parent")).spawn_session(&params("Look", Some("Cheap"), Some("claude_code"), None, &[png])).await }
    });
    let card = open_card(&db).await;
    assert_eq!(card.title, "Start a child session (Cheap) on Claude Code?");
    assert!(card.body.ends_with(&format!("Images: {png}")), "{}", card.body);
    InboxService::new(&db).answer(&card.id, &json!({ "choice": SPAWN_OPTIONS[0] })).unwrap();
    start_queued(&db).await;
    task.await.unwrap().unwrap();
    let child = &ChildService::new(&db).list("parent").unwrap()[0];
    assert_eq!((child.harness, child.images.clone()), (Some(Harness::ClaudeCode), vec![png]));
}

/// Routing as `list_agents` computes it, with every harness counted as installed.
fn routing(db: &Db) -> RoutingState {
    RoutingService::new(db).state(chrono::Utc::now(), &|_| true, Some(&ModelRef { harness: Harness::ClaudeCode, model: "claude-opus-5".into() })).unwrap()
}

fn report(db: &Db, used: f64) {
    let resets_at = Some((chrono::Utc::now().timestamp() + 3600) as u64);
    UsageWindowService::new(db).record_event(&RateLimitReport { status: "allowed_warning", rate_limit_type: Some("five_hour"), resets_at, utilization: Some(used), is_using_overage: None }).unwrap();
}

fn deepseek() -> ModelRef {
    ModelRef { harness: Harness::Opencode, model: "opencode-go/deepseek-v4.1".into() }
}

#[test]
fn list_agents_names_the_profiles_their_facts_the_usage_and_the_routing() {
    let (_dir, db) = db();
    crate::profiles::ProfileService::new(&db).seed().unwrap();
    let reviewer = crate::profiles::ProfileService::new(&db).find("reviewer").unwrap();
    let t = tools(&db, Some("parent"));
    let none = t.agents_json(HarnessModels::default(), HarnessModels::default(), &routing(&db)).unwrap();
    assert_eq!((none["default_child_agent"].is_null(), none["opencode"]["installed"].as_bool(), none["opencode"]["models"].is_null()), (true, Some(false), true));
    assert_eq!(none["codex"], json!({ "installed": false, "models": null, "models_error": null }));
    let names: Vec<&str> = none["profiles"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"Reviewer"), "{names:?}");
    assert_eq!(none["profiles"][0]["harness"].as_str(), Some("claude_code"));
    assert!(none["profiles"][0].get("description").is_some() && none["profiles"][0].get("model").is_some());
    // Enough to choose by task, speed and cost: when to use it, its model's facts, and the name the Agent tool knows it by.
    let by = |all: &serde_json::Value, name: &str| all["profiles"].as_array().unwrap().iter().find(|p| p["name"] == name).unwrap().clone();
    let scout = by(&none, "Scout");
    assert_eq!((scout["model_facts"]["summary"].as_str(), scout["model_facts"]["tokens_per_second"].is_null(), scout["subagent"].as_str(), scout["read_only"].as_bool()), (Some("not measured yet"), true, Some("scout"), Some(true)));
    assert!(by(&none, "General")["model_facts"]["summary"].as_str().unwrap().starts_with("no model pinned"));
    assert_eq!((by(&none, "Second opinion")["harness"].as_str(), by(&none, "Second opinion")["subagent"].is_null()), (Some("codex"), true));
    // Nothing reported, no fallback: no usage, and routing says to stay.
    assert_eq!((none["usage"].clone(), none["routing"]["active"].as_bool(), none["routing"]["guidance"].as_str()), (json!([]), Some(false), Some("Stay on the current provider.")));
    assert_eq!(none["routing"]["prefer_fallback_at_percent"].as_u64(), Some(80));

    // Scout pins `haiku`; facts measured under the id it resolves to are its facts.
    let facts = ModelFactsService::new(&db);
    facts.record_aliases(Harness::ClaudeCode, &[("haiku".into(), "claude-haiku-5".into())]).unwrap();
    facts.record("s", Harness::ClaudeCode, &ModelTurn { model: "claude-haiku-5".into(), output_tokens: 12_000, cost_usd: Some(0.06), timed_output_tokens: 12_000, generation_ms: Some(100_000), ..Default::default() }).unwrap();
    facts.record("s", Harness::ClaudeCode, &ModelTurn { model: "claude-opus-5".into(), output_tokens: 8_500, cost_usd: Some(0.2), timed_output_tokens: 8_500, generation_ms: Some(100_000), ..Default::default() }).unwrap();
    facts.record("c", Harness::Opencode, &ModelTurn { model: deepseek().model, output_tokens: 2_200, cost_usd: Some(0.002), timed_output_tokens: 2_200, generation_ms: Some(100_000), ..Default::default() }).unwrap();

    // At 86% of the 5-hour window with a fallback chosen, routing is active and says why, with what was measured.
    RoutingService::new(&db).set_settings(&RoutingSettings { prefer_fallback_at: 80, fallback_models: vec![deepseek()] }).unwrap();
    report(&db, 0.86);
    ChildService::new(&db).set_settings(ChildSettings { default_profile: Some(reviewer.id.clone()), ..ChildSettings::default() }).unwrap();
    let listed = |models: Vec<&str>| HarnessModels { installed: true, models: Some(Ok(models.into_iter().map(str::to_owned).collect())) };
    let all = t.agents_json(listed(vec!["opencode-go/deepseek-v4.1"]), listed(vec!["gpt-5.5"]), &routing(&db)).unwrap();
    let scout = by(&all, "Scout");
    assert_eq!((scout["model_facts"]["tokens_per_second"].as_f64(), scout["model_facts"]["usd_per_m_output_tokens"].as_f64(), scout["model_facts"]["turns_measured"].as_u64()), (Some(120.0), Some(5.0), Some(1)));
    assert_eq!(all["usage"][0]["window"].as_str(), Some("five_hour"));
    assert_eq!(all["usage"][0]["used_percent"].as_f64(), Some(86.0));
    let fallback = &all["routing"]["fallback_models"][0];
    assert_eq!((all["routing"]["active"].as_bool(), fallback["harness"].as_str(), fallback["model"].as_str(), fallback["installed"].as_bool(), fallback["model_facts"]["tokens_per_second"].as_f64()), (Some(true), Some("opencode"), Some("opencode-go/deepseek-v4.1"), Some(true), Some(22.0)));
    let guidance = all["routing"]["guidance"].as_str().unwrap();
    assert!(guidance.starts_with("Usage is at 86% of the 5-hour window (resets "), "{guidance}");
    assert!(guidance.contains("prefer the fallback models below for new child sessions; they are cheaper but slower (measured 22 tok/s vs 85 tok/s), so keep latency-critical work on the current provider."), "{guidance}");
    assert!(guidance.contains("send work meant for a fallback model through spawn_session"), "{guidance}");

    assert_eq!((all["default_child_agent"]["id"].as_str(), all["default_child_agent"]["name"].as_str()), (Some(reviewer.id.as_str()), Some("Reviewer")));
    assert_eq!(all["opencode"], json!({ "installed": true, "models": ["opencode-go/deepseek-v4.1"], "models_error": null }));
    assert_eq!(all["codex"]["models"], json!(["gpt-5.5"]));
    let failed = t.agents_json(HarnessModels { installed: true, models: Some(Err("opencode models failed".into())) }, HarnessModels::default(), &routing(&db)).unwrap();
    assert_eq!((failed["opencode"]["models"].is_null(), failed["opencode"]["models_error"].as_str()), (true, Some("opencode models failed")));
}

#[tokio::test]
async fn the_default_child_agent_is_used_only_when_nothing_is_named() {
    let (_dir, db) = db();
    let profiles = crate::profiles::ProfileService::new(&db);
    profiles.seed().unwrap();
    let mut input = profiles.find("reviewer").unwrap().input;
    input.name = "Cheap".into();
    input.harness = Harness::Opencode;
    input.model = Some("opencode-go/deepseek-v4.1".into());
    let cheap = profiles.create(&input).unwrap();
    session(&db, "parent", SessionState::Working, Some(repo()));
    let children = ChildService::new(&db);
    // Persisted; an unknown profile is refused; None clears it.
    assert!(children.set_settings(ChildSettings { default_profile: Some("nobody".into()), ..ChildSettings::default() }).is_err());
    children.set_settings(ChildSettings { default_profile: Some(cheap.id.clone()), ..ChildSettings::default() }).unwrap();
    assert_eq!(children.settings().unwrap().default_profile.as_deref(), Some(cheap.id.as_str()));

    let new = |profile: Option<&str>, harness: Option<Harness>, model: Option<&str>| NewChild { parent_session_id: "parent".into(), task: "t".into(), profile: profile.map(Into::into), harness, model: model.map(Into::into), images: vec![] };
    let named = |r: super::service::Runtime| { let model = r.shown_model().map(str::to_owned); (r.profile.map(|p| p.input.name), r.harness, model) };
    // Nothing named: the default, with its harness and model.
    assert_eq!(named(children.runtime(&new(None, None, None), Harness::ClaudeCode, ModelSource::Agent).unwrap()), (Some("Cheap".into()), Harness::Opencode, Some("opencode-go/deepseek-v4.1".into())));
    // A profile named wins over the default.
    assert_eq!(named(children.runtime(&new(Some("Quick"), None, None), Harness::Opencode, ModelSource::Agent).unwrap()).0.as_deref(), Some("Quick"));
    // A harness or model named: no default, the parent's harness fills in.
    assert_eq!(named(children.runtime(&new(None, Some(Harness::ClaudeCode), None), Harness::Opencode, ModelSource::Agent).unwrap()), (None, Harness::ClaudeCode, None));
    assert_eq!(named(children.runtime(&new(None, None, Some("opencode-go/glm")), Harness::Opencode, ModelSource::Agent).unwrap()), (None, Harness::Opencode, Some("opencode-go/glm".into())));
    // A profile's model is not carried to another harness silently.
    assert!(children.runtime(&new(Some("Cheap"), Some(Harness::ClaudeCode), None), Harness::ClaudeCode, ModelSource::Agent).unwrap_err().to_string().contains("name a model for claude_code"));
    assert_eq!(named(children.runtime(&new(Some("Cheap"), Some(Harness::ClaudeCode), Some("opus")), Harness::ClaudeCode, ModelSource::Agent).unwrap()), (Some("Cheap".into()), Harness::ClaudeCode, Some("opus".into())));

    // The card names what will actually run, and the row keeps the default profile.
    let task = tokio::spawn({
        let db = db.clone();
        async move { tools(&db, Some("parent")).spawn_session(&params("Port it", None, None, None, &[])).await }
    });
    let card = open_card(&db).await;
    assert_eq!(card.title, "Start a child session (Cheap) on OpenCode with model opencode-go/deepseek-v4.1?");
    InboxService::new(&db).answer(&card.id, &json!({ "choice": SPAWN_OPTIONS[1] })).unwrap();
    task.await.unwrap().unwrap();
    let row = &children.list("parent").unwrap()[0];
    // Nothing was asked for, so what it runs on is the profile's, and that is what the parent reads.
    assert_eq!((row.profile_id.as_deref(), row.harness, row.model.as_deref()), (Some(cheap.id.as_str()), Some(Harness::Opencode), Some("opencode-go/deepseek-v4.1")));
    let listed = tools(&db, Some("parent")).list_child_sessions().unwrap();
    assert!(listed.contains(r#""harness": "opencode""#) && listed.contains(r#""model": "opencode-go/deepseek-v4.1""#), "{listed}");
}

#[tokio::test]
async fn parent_images_passes_on_what_the_user_pasted() {
    let (dir, db) = db();
    let transcript = dir.path().join("parent.jsonl");
    let user = |content: serde_json::Value| json!({ "type": "user", "message": { "role": "user", "content": content } }).to_string();
    let image = |data: &str| json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": data } });
    // "old!" then "png!" (base64): the latest message with images wins; a later text-only one does not reset it.
    let lines = [user(json!([image("b2xkIQ=="), { "type": "text", "text": "first" }])), user(json!([image("cG5nIQ=="), { "type": "text", "text": "this one" }])), user(json!("no images here"))];
    std::fs::write(&transcript, lines.join("\n") + "\n").unwrap();
    let transcript_path = transcript.to_string_lossy().into_owned();
    cockpit_core::sessions::SessionService::new(&db)
        .seen(&cockpit_core::sessions::SessionSeen { id: "parent", harness: Harness::ClaudeCode, origin: cockpit_core::types::SessionOrigin::App, state: SessionState::Working, cwd: Some(repo()), transcript_path: Some(&transcript_path) })
        .unwrap();
    let home = dir.path().join("home");
    let tools_home = |db: &Db| tools(db, Some("parent")).with_home(home.clone());
    let pasted = |harness: Option<&str>| SpawnSessionParams { parent_images: true, harness: harness.map(Into::into), model: harness.map(|_| "opencode-go/m".into()), ..params("Look at this", None, None, None, &[]) };

    // OpenCode takes no images: refused, and nothing is left behind.
    assert!(tools_home(&db).spawn_session(&pasted(Some("opencode"))).await.unwrap_err().to_string().contains("images can only be sent to a Claude Code or Codex child"));
    assert_eq!(std::fs::read_dir(home.join("child-images")).map(|d| d.count()).unwrap_or(0), 0);

    // Denied by the user: the saved images go too.
    let task = tokio::spawn({
        let t = tools_home(&db);
        let p = pasted(None);
        async move { t.spawn_session(&p).await }
    });
    let card = open_card(&db).await;
    InboxService::new(&db).answer(&card.id, &json!({ "choice": SPAWN_OPTIONS[1] })).unwrap();
    assert!(task.await.unwrap().unwrap().contains("did not approve"));
    assert_eq!(std::fs::read_dir(home.join("child-images")).map(|d| d.count()).unwrap_or(0), 0);

    let task = tokio::spawn({
        let t = tools_home(&db);
        async move { t.spawn_session(&pasted(None)).await }
    });
    let card = open_card(&db).await;
    assert!(card.body.contains("pasted-1.png"), "{}", card.body);
    InboxService::new(&db).answer(&card.id, &json!({ "choice": SPAWN_OPTIONS[0] })).unwrap();
    start_queued(&db).await;
    task.await.unwrap().unwrap();
    let child = ChildService::new(&db).list("parent").unwrap().pop().unwrap();
    assert_eq!(child.images.len(), 1);
    assert!(child.images[0].starts_with(&home.join("child-images").to_string_lossy().into_owned()));
    assert_eq!(std::fs::read(&child.images[0]).unwrap(), b"png!");

    // Nothing pasted: said so.
    std::fs::write(&transcript, user(json!("just text")) + "\n").unwrap();
    assert!(tools_home(&db).spawn_session(&pasted(None)).await.unwrap_err().to_string().contains("no images were pasted"));
}

/// A fresh database with the starter profiles, an OpenCode profile "Cheap" and a Claude Code parent.
fn with_cheap() -> (tempfile::TempDir, Db, String) {
    let (dir, db) = db();
    let profiles = crate::profiles::ProfileService::new(&db);
    profiles.seed().unwrap();
    let mut input = profiles.find("reviewer").unwrap().input;
    input.name = "Cheap".into();
    input.harness = Harness::Opencode;
    input.model = Some("opencode-go/deepseek-v4.1".into());
    let cheap = profiles.create(&input).unwrap().id;
    session(&db, "parent", SessionState::Working, Some(repo()));
    (dir, db, cheap)
}

#[tokio::test]
async fn the_user_can_pick_another_agent_on_the_card() {
    // Another profile: it replaces the profile, harness and model the agent asked for.
    let (_dir, db, cheap) = with_cheap();
    let task = tokio::spawn({
        let db = db.clone();
        async move { tools(&db, Some("parent")).spawn_session(&params("Review the diff", Some("reviewer"), Some("claude_code"), Some("opus"), &[])).await }
    });
    let card = open_card(&db).await;
    assert_eq!(card.payload["parent_harness"].as_str(), Some("claude_code"));
    InboxService::new(&db).answer(&card.id, &json!({ "choice": SPAWN_OPTIONS[0], "run_as": { "profile_id": cheap } })).unwrap();
    start_queued(&db).await;
    let said = task.await.unwrap().unwrap();
    assert!(said.contains("The user changed what it runs as: it runs (Cheap) on OpenCode with model opencode-go/deepseek-v4.1, not as you asked."), "{said}");
    let child = &ChildService::new(&db).list("parent").unwrap()[0];
    // The model is the profile's; the harness shown is the started session's own (a Claude Code row in this fixture).
    assert_eq!((child.profile_name.as_deref(), child.harness, child.model.as_deref()), (Some("Cheap"), Some(Harness::ClaudeCode), Some("opencode-go/deepseek-v4.1")));
    // The row itself still names no runtime, so the profile decides it when the child starts.
    let asked: (Option<String>, Option<String>) = db.conn().unwrap().query_row("SELECT harness, model FROM child_sessions", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(asked, (None, None));
    assert_eq!(child_harness(&db, None, child.profile_id.as_deref(), Harness::ClaudeCode).unwrap(), Harness::Opencode);

    // Like the parent: its harness, no profile, the harness's default model.
    let (_dir, db, _) = with_cheap();
    let task = tokio::spawn({
        let db = db.clone();
        async move { tools(&db, Some("parent")).spawn_session(&params("Port it", Some("Cheap"), None, None, &[])).await }
    });
    let card = open_card(&db).await;
    InboxService::new(&db).answer(&card.id, &json!({ "choice": SPAWN_OPTIONS[0], "run_as": { "like_parent": true } })).unwrap();
    start_queued(&db).await;
    let said = task.await.unwrap().unwrap();
    assert!(said.contains("it runs on Claude Code, not as you asked."), "{said}");
    let child = &ChildService::new(&db).list("parent").unwrap()[0];
    assert_eq!((child.profile_id.as_deref(), child.harness, child.model.as_deref()), (None, Some(Harness::ClaudeCode), None));
}

#[tokio::test]
async fn the_user_can_pick_another_model_on_the_card_and_it_is_recorded_as_theirs() {
    let (_dir, db, _) = with_cheap();
    let task = tokio::spawn({
        let db = db.clone();
        async move { tools(&db, Some("parent")).spawn_session(&params("Review the diff", Some("reviewer"), None, None, &[])).await }
    });
    let card = open_card(&db).await;
    InboxService::new(&db).answer(&card.id, &json!({ "choice": SPAWN_OPTIONS[0], "run_as": { "harness": "claude_code", "model": "claude-haiku-5" } })).unwrap();
    start_queued(&db).await;
    assert!(task.await.unwrap().unwrap().contains("it runs (Reviewer) on Claude Code with model claude-haiku-5, not as you asked."));
    let child = &ChildService::new(&db).list("parent").unwrap()[0];
    assert_eq!((child.profile_name.as_deref(), child.model.as_deref(), child.model_choice.as_ref().map(|c| c.source)), (Some("Reviewer"), Some("claude-haiku-5"), Some(ModelSource::User)));
}

/// Near the limit, a child nobody chose a model for runs the first fallback, and the row says why;
/// a model the agent names always wins.
#[tokio::test]
async fn a_routed_child_records_the_usage_that_routed_it() {
    let (_dir, db) = db();
    crate::profiles::ProfileService::new(&db).seed().unwrap();
    session(&db, "parent", SessionState::Working, Some(repo()));
    ChildService::new(&db).set_settings(ChildSettings { require_approval: false, max_children: 8, default_profile: None }).unwrap();
    // A Claude fallback, so the test does not depend on what is installed on this machine.
    let haiku = ModelRef { harness: Harness::ClaudeCode, model: "claude-haiku-5".into() };
    RoutingService::new(&db).set_settings(&RoutingSettings { prefer_fallback_at: 80, fallback_models: vec![haiku.clone()] }).unwrap();
    let spawn = |profile: Option<&'static str>, model: Option<&'static str>| {
        let db = db.clone();
        async move {
            let task = tokio::spawn({
                let db = db.clone();
                async move { tools(&db, Some("parent")).spawn_session(&params("Build it", profile, None, model, &[])).await }
            });
            start_queued(&db).await;
            let said = task.await.unwrap().unwrap();
            let child = ChildService::new(&db).list("parent").unwrap().pop().unwrap();
            db.conn().unwrap().execute("UPDATE child_sessions SET session_id = NULL", []).unwrap();
            (said, child)
        }
    };

    report(&db, 0.79);
    let (_, below) = spawn(Some("Builder"), None).await;
    assert_eq!((below.model.as_deref(), below.model_choice.clone().map(|c| c.source)), (Some("sonnet"), Some(ModelSource::Profile)));
    let (_, plain) = spawn(None, None).await;
    assert_eq!((plain.model.as_deref(), plain.model_choice.map(|c| c.source)), (None, Some(ModelSource::Default)));

    report(&db, 0.86);
    let (said, routed) = spawn(Some("Builder"), None).await;
    assert!(said.contains("Usage is at 86% of the 5-hour window, so it runs on the fallback model claude-haiku-5."), "{said}");
    let choice = routed.model_choice.unwrap();
    assert_eq!((routed.profile_name.as_deref(), routed.model.as_deref(), choice.source, choice.window, choice.used_percent.map(f64::round)), (Some("Builder"), Some("claude-haiku-5"), ModelSource::Routed, Some(UsageWindowKind::FiveHour), Some(86.0)));
    let (said, named) = spawn(Some("Builder"), Some("opus")).await;
    assert!(!said.contains("fallback"), "{said}");
    assert_eq!((named.model.as_deref(), named.model_choice.map(|c| c.source)), (Some("opus"), Some(ModelSource::Agent)));
}

#[tokio::test]
async fn an_agent_picked_on_the_card_that_cannot_run_the_child_fails_it() {
    let (dir, db, cheap) = with_cheap();
    let png = dir.path().join("shot.png");
    std::fs::write(&png, b"png").unwrap();
    let png = png.to_string_lossy().into_owned();
    for run_as in [json!({ "profile_id": cheap }), json!({ "profile_id": "nobody" }), json!({ "something": "else" })] {
        let task = tokio::spawn({
            let (db, png) = (db.clone(), png.clone());
            async move { tools(&db, Some("parent")).spawn_session(&params("Look", None, None, None, &[png])).await }
        });
        let card = open_card(&db).await;
        InboxService::new(&db).answer(&card.id, &json!({ "choice": SPAWN_OPTIONS[0], "run_as": run_as })).unwrap();
        let err = task.await.unwrap().unwrap_err().to_string();
        assert!(err.starts_with("the user approved it but picked an agent that cannot run it"), "{err}");
        let child = ChildService::new(&db).list("parent").unwrap().pop().unwrap();
        assert_eq!(child.state, ChildState::Failed);
        assert_eq!(child.error.as_deref(), Some(err.as_str()));
    }
    // OpenCode takes no images: said so.
    let first = &ChildService::new(&db).list("parent").unwrap()[0];
    assert!(first.error.as_deref().unwrap().contains("images can only be sent to a Claude Code or Codex child"), "{:?}", first.error);
    assert!(ChildService::new(&db).claim(None).unwrap().is_none());
}

#[tokio::test]
async fn spawn_session_in_a_folder_without_a_repository_refuses_before_asking() {
    let (dir, db) = db();
    let scratch = dir.path().join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    session(&db, "parent", SessionState::Working, Some(&scratch.to_string_lossy()));
    let refused = tools(&db, Some("parent")).spawn_session(&params("do it", None, None, None, &[])).await.unwrap_err().to_string();
    assert!(refused.contains("git repository"), "{refused}");
    assert!(InboxService::new(&db).list(Some(InboxState::Open), None).unwrap().is_empty(), "no card for something that cannot start");
    assert!(ChildService::new(&db).list("parent").unwrap().is_empty());
}
