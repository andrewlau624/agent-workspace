use super::*;
use crate::config::Config;
use crate::project_sources::types::{KnownLinear, LinearConnectorState, LinearReadiness};
use crate::workflows::{AgentOutcome, FakeAgentRunner};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

/// A Linear connector the last check found connected.
static READY: KnownLinear = KnownLinear(LinearReadiness { state: LinearConnectorState::Ready, connector: None });

fn structured(v: serde_json::Value) -> Result<AgentOutcome, String> {
    Ok(AgentOutcome { success: true, structured: Some(v), cost_usd: 0.01, ..Default::default() })
}

/// A `gh` that answers the read calls this module makes (and logs every call).
fn fake_gh(dir: &Path) -> Gh {
    let prs = json!([{ "number": 7, "title": "Add login", "url": "https://github.com/acme/web/pull/7", "repository": { "name": "web", "nameWithOwner": "acme/web" }, "state": "open", "isDraft": true }]);
    let issues = json!([{ "number": 3, "title": "Login is slow", "url": "https://github.com/acme/web/issues/3", "repository": { "name": "web", "nameWithOwner": "acme/web" }, "state": "open" }]);
    let branch = json!([{ "number": 7, "title": "Add login", "url": "https://github.com/acme/web/pull/7", "state": "OPEN", "closingIssuesReferences": [{ "number": 3, "repository": { "nameWithOwner": "acme/web" } }] }]);
    let view = json!({ "number": 7, "title": "Add login", "state": "OPEN", "isDraft": false, "author": { "login": "mona" }, "baseRefName": "main", "headRefName": "andrew/eng-12-login", "headRefOid": "abc", "url": "https://github.com/acme/web/pull/7", "changedFiles": 1, "additions": 1, "deletions": 0, "files": [{ "path": "a.rs", "additions": 1, "deletions": 0 }], "statusCheckRollup": [] });
    for (name, body) in [("prs.json", prs), ("issues.json", issues), ("branch.json", branch), ("view.json", view)] {
        std::fs::write(dir.join(name), body.to_string()).unwrap();
    }
    let program = dir.join("gh");
    let script = format!(
        "#!/bin/sh\nD='{}'\necho \"$*\" >> \"$D/calls.log\"\ncase \"$1 $2\" in\n  'search prs') cat \"$D/prs.json\";;\n  'search issues') cat \"$D/issues.json\";;\n  'pr list') cat \"$D/branch.json\";;\n  'pr view') cat \"$D/view.json\";;\n  'pr diff') echo '+fn login() {{}}';;\n  *) echo \"unexpected: $*\" >&2; exit 2;;\nesac\n",
        dir.display()
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    Gh { program }
}

fn session(db: &Db, id: &str, project: &str, branch: &str, title: &str) {
    let now = cockpit_core::now();
    db.conn()
        .unwrap()
        .execute(
            "INSERT INTO sessions (id, harness, origin, state, work_item_id, repo, branch, title, started_at, updated_at) VALUES (?1, 'claude_code', 'app', 'idle', ?2, 'acme/web', ?3, ?4, ?5, ?5)",
            params![id, project, branch, title, now],
        )
        .unwrap();
}

/// A session started in `cwd`, a plain folder (not a worktree the app made): `sessions.repo` and `branch` stay empty.
fn session_in(db: &Db, id: &str, project: &str, cwd: &Path, title: &str) {
    let now = cockpit_core::now();
    db.conn().unwrap().execute("INSERT INTO sessions (id, harness, origin, state, work_item_id, cwd, title, started_at, updated_at) VALUES (?1, 'claude_code', 'app', 'idle', ?2, ?3, ?4, ?5, ?5)", params![id, project, cwd.to_string_lossy(), title, now]).unwrap();
}

/// A git checkout of `acme/web` under `dir` with `branch` checked out.
fn checkout(dir: &Path, branch: &str) -> PathBuf {
    let repo = dir.join("checkout");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [&["init", "-q", "-b", branch][..], &["remote", "add", "origin", "https://github.com/acme/web.git"], &["-c", "user.email=t@example.com", "-c", "user.name=T", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "init"]] {
        crate::exec::run_ok(std::process::Command::new("git").arg("-C").arg(&repo).args(args)).unwrap();
    }
    repo
}

#[test]
fn identifiers_come_from_capitals_in_prose_and_any_case_in_branches() {
    let text = vec!["Fixes ENG-12 and OPS-7; uses UTF-8 and SHA-256, see eng-99 later. ENG-12 again.".to_owned()];
    let branches = vec!["andrew/eng-40-login".to_owned(), "feature-3-x".to_owned(), "main".to_owned(), "ab-1".to_owned()];
    // Candidates only: look-alikes ("UTF-8", "feature-3") are kept here and dropped when Linear does not know them.
    assert_eq!(linear_identifiers(&text, &branches), ["ENG-12", "OPS-7", "UTF-8", "SHA-256", "ENG-40", "FEATURE-3", "AB-1"]);
}

#[test]
fn a_pasted_link_becomes_the_right_kind_of_source() {
    let (tmp, db) = crate::test_db();
    let runner = FakeAgentRunner::default();
    let svc = ProjectSources::new(&db, &runner, fake_gh(tmp.path()), &READY).with_home(tmp.path().into());
    let project = WorkItemService::new(&db).create("Login").unwrap();

    let pr = svc.add(&project.id, "https://github.com/acme/web/pull/7/files", None, None).unwrap();
    assert_eq!((pr.kind, pr.value.as_str(), pr.item.as_ref().map(|i| i.number)), (ResourceKind::Github, "https://github.com/acme/web/pull/7", Some(Some(7))));
    let lin = svc.add(&project.id, "https://linear.app/acme/issue/ENG-12/fix-login", None, None).unwrap();
    assert_eq!((lin.kind, lin.value.as_str(), lin.label.as_deref(), lin.state.as_deref()), (ResourceKind::Linear, "https://linear.app/acme/issue/ENG-12", None, None));
    let picked = svc.add(&project.id, "https://linear.app/acme/issue/ENG-13", Some("Slow login"), Some("In Progress")).unwrap();
    assert_eq!((picked.label.as_deref(), picked.state.as_deref()), (Some("Slow login"), Some("In Progress")));
    let titled = svc.add(&project.id, "https://github.com/acme/web/pull/8", Some("Fix retry loop"), None).unwrap();
    assert_eq!(titled.label.as_deref(), Some("Fix retry loop"), "a picked GitHub item keeps its title");
    let doc = svc.add(&project.id, "https://docs.example.com/spec", None, None).unwrap();
    assert_eq!(doc.kind, ResourceKind::Url);
    assert!(svc.add(&project.id, "not a link", None, None).is_err());
    assert_eq!(runner.requests.lock().unwrap().len(), 0, "adding never calls a model");
    // The same link twice is one source.
    assert_eq!(svc.add(&project.id, "https://linear.app/acme/issue/ENG-12", None, None).unwrap().id, lin.id);
}

#[test]
fn linear_is_read_only_through_the_connector_cached_and_resolves_a_pasted_issue() {
    let (tmp, db) = crate::test_db();
    let runner = FakeAgentRunner::default();
    let svc = ProjectSources::new(&db, &runner, fake_gh(tmp.path()), &READY).with_home(tmp.path().into());
    let project = WorkItemService::new(&db).create("Login").unwrap();
    runner.outcomes.lock().unwrap().push(structured(json!({ "available": true, "issues": [
        { "identifier": "ENG-12", "title": " Fix login ", "url": "https://linear.app/acme/issue/ENG-12/fix-login", "state": "In Progress" },
        { "identifier": "ENG-13", "title": "Spoofed", "url": "https://evil.example.com/issue/ENG-13" },
        { "identifier": "ENG-14", "title": "Finished", "url": "https://linear.app/acme/issue/ENG-14", "state": "Duplicate" },
        { "identifier": "nope", "title": "Bad", "url": "https://linear.app/acme/issue/nope" }
    ] })));
    let open = svc.candidates("linear", false).unwrap();
    assert_eq!(open.iter().map(|c| (c.identifier.as_str(), c.title.as_str(), c.url.as_str(), c.state.as_deref())).collect::<Vec<_>>(), [("ENG-12", "Fix login", "https://linear.app/acme/issue/ENG-12", Some("In Progress"))]);
    {
        let requests = runner.requests.lock().unwrap();
        let r = &requests[0];
        assert_eq!(r.model.as_deref(), Some("haiku"));
        assert!(r.max_cost.unwrap() <= 0.20 && r.json_schema.is_some());
        assert!(r.allowed_tools.iter().all(|t| t.ends_with("__list_issues") || t.ends_with("__get_issue")) && !r.allowed_tools.is_empty());
        assert!(["mcp__claude_ai_Linear__save_issue", "mcp__claude_ai_Linear__save_comment", "Read", "Bash", "Write"].iter().all(|t| r.disallowed_tools.contains(&t.to_string())));
        assert!(r.env.contains(&(crate::headless::INTERNAL_ENV.to_owned(), "1".to_owned())), "the hook must not list the lookup as the user's chat");
    }
    // Cached: a second look makes no call; refresh does.
    svc.candidates("linear", false).unwrap();
    assert_eq!(runner.requests.lock().unwrap().len(), 1);
    runner.outcomes.lock().unwrap().push(structured(json!({ "available": true, "issues": [] })));
    assert!(svc.candidates("linear", true).unwrap().is_empty());
    assert_eq!(runner.requests.lock().unwrap().len(), 2);

    // ENG-12 was read before: pasting it fills title and state at once, with no call.
    let known = svc.add(&project.id, "https://linear.app/acme/issue/ENG-12", None, None).unwrap();
    assert_eq!((known.label.as_deref(), known.state.as_deref()), (Some("Fix login"), Some("In Progress")));
    // ENG-40 was not: it shows its identifier until resolved (one call), and a failed read leaves it as it is.
    let pasted = svc.add(&project.id, "https://linear.app/acme/issue/ENG-40/x", None, None).unwrap();
    assert_eq!(pasted.label, None);
    runner.outcomes.lock().unwrap().push(Err("claude not found".into()));
    assert!(svc.resolve(&project.id, &pasted.id).is_err());
    runner.outcomes.lock().unwrap().push(structured(json!({ "available": true, "issues": [{ "identifier": "ENG-40", "title": "Session expiry", "url": "https://linear.app/acme/issue/ENG-40", "state": "Todo" }] })));
    let resolved = svc.resolve(&project.id, &pasted.id).unwrap();
    assert_eq!((resolved.label.as_deref(), resolved.state.as_deref()), (Some("Session expiry"), Some("Todo")));
    assert!(runner.requests.lock().unwrap().last().unwrap().prompt.contains("ENG-40"));
    assert!(svc.candidates("jira", false).is_err());
}

#[test]
fn linear_issues_carry_their_cycle_phase_and_list_the_current_cycle_first() {
    let (tmp, db) = crate::test_db();
    let runner = FakeAgentRunner::default();
    let svc = ProjectSources::new(&db, &runner, fake_gh(tmp.path()), &READY).with_home(tmp.path().into());
    let day = chrono::Duration::days(1);
    let now = chrono::Utc::now();
    let at = |d: chrono::DateTime<chrono::Utc>| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let cycle = |n: i64, from: i64, to: i64| json!({ "number": n, "name": null, "starts_at": at(now + day * from as i32), "ends_at": at(now + day * to as i32) });
    let issue = |id: &str, updated: i64, cycle: serde_json::Value| json!({ "identifier": id, "title": id, "url": format!("https://linear.app/acme/issue/{id}"), "updated_at": at(now - day * updated as i32), "cycle": cycle });
    runner.outcomes.lock().unwrap().push(structured(json!({ "available": true, "issues": [
        issue("ENG-1", 1, cycle(13, -20, -6)),
        issue("ENG-2", 2, serde_json::Value::Null),
        issue("ENG-3", 90, cycle(14, -6, 8)),
        issue("ENG-4", 3, cycle(15, 8, 22)),
        issue("ENG-5", 1, cycle(14, -6, 8)),
        // Absent fields (an older cached answer, or a model that left them out) are tolerated.
        { "identifier": "ENG-6", "title": "Bare", "url": "https://linear.app/acme/issue/ENG-6" },
        // A cycle whose times are not times is dropped, the issue kept.
        issue("ENG-7", 4, json!({ "number": 9, "starts_at": "soon", "ends_at": "later" })),
    ] })));
    let found = svc.candidates("linear", false).unwrap();
    let got: Vec<_> = found.iter().map(|c| (c.identifier.as_str(), c.cycle.as_ref().map(|c| c.number), c.cycle_phase)).collect();
    use super::CyclePhase::*;
    assert_eq!(got, [("ENG-5", Some(14), Some(Current)), ("ENG-3", Some(14), Some(Current)), ("ENG-4", Some(15), Some(Upcoming)), ("ENG-2", None, None), ("ENG-7", None, None), ("ENG-6", None, None), ("ENG-1", Some(13), Some(Past))]);
    assert!(found[0].updated_at.as_deref().is_some_and(|u| u.ends_with('Z')));
    // ENG-3 is 90 days quiet but in the current cycle: not stale. ENG-1 is recent: not stale.
    assert!(found.iter().all(|c| !c.stale), "{:?}", found.iter().map(|c| (&c.identifier, c.stale)).collect::<Vec<_>>());
    let now = chrono::Utc::now();
    let old = (now - chrono::Duration::days(crate::project_sources::service::STALE_AFTER_DAYS + 1)).to_rfc3339();
    assert!(crate::project_sources::service::is_stale(Some(&old), None, now).unwrap());
    assert!(crate::project_sources::service::is_stale(Some(&old), Some(Past), now).unwrap());
    assert!(!crate::project_sources::service::is_stale(Some(&old), Some(Current), now).unwrap());
    assert!(!crate::project_sources::service::is_stale(None, None, now).unwrap());
    assert!(runner.requests.lock().unwrap()[0].prompt.contains("cycle"), "the read asks for each issue's cycle");
}

#[test]
fn github_candidates_come_from_gh_search() {
    let (tmp, db) = crate::test_db();
    let runner = FakeAgentRunner::default();
    let svc = ProjectSources::new(&db, &runner, fake_gh(tmp.path()), &READY).with_home(tmp.path().into());
    let found = svc.candidates("github", false).unwrap();
    assert_eq!(found.iter().map(|c| (c.kind.as_str(), c.identifier.as_str(), c.repo.as_deref(), c.is_draft)).collect::<Vec<_>>(), [("pr", "#7", Some("acme/web"), true), ("issue", "#3", Some("acme/web"), false)]);
    let calls = std::fs::read_to_string(tmp.path().join("calls.log")).unwrap();
    assert!(calls.contains("search prs --involves @me --state open") && calls.contains("search issues --involves @me --state open"));
}

#[test]
fn name_and_description_come_from_one_call_without_tools() {
    let (tmp, db) = crate::test_db();
    let runner = FakeAgentRunner::default();
    let svc = ProjectSources::new(&db, &runner, fake_gh(tmp.path()), &READY).with_home(tmp.path().into());
    let items = WorkItemService::new(&db);
    let empty = items.create("Untitled").unwrap();
    assert!(svc.generate_identity(&empty.id).is_err(), "nothing to name it from");
    assert_eq!(runner.requests.lock().unwrap().len(), 0);

    let repo = tmp.path().join("web");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("README.md"), "# Acme web\n\nThe customer dashboard.").unwrap();
    let project = items.create_project(&crate::work_items::NewProject { title: "Untitled".into(), folder: Some(repo.to_string_lossy().into()), ..Default::default() }).unwrap();
    session(&db, "s1", &project.id, "andrew/eng-12-login", "Make login remember the device");
    runner.outcomes.lock().unwrap().push(structured(json!({ "title": "\"Remembered login.\"", "description": " Login that remembers the device. " })));
    let made = svc.generate_identity(&project.id).unwrap();
    assert_eq!((made.title.as_str(), made.description.as_str()), ("Remembered login", "Login that remembers the device."));
    let requests = runner.requests.lock().unwrap();
    let r = requests.last().unwrap();
    assert!(r.prompt.contains("Make login remember the device") && r.prompt.contains("The customer dashboard."));
    assert!(r.allowed_tools.is_empty() && r.disallowed_tools.contains(&"Read".to_owned()) && r.model.as_deref() == Some("haiku") && r.max_cost.unwrap() <= 0.10);
    assert_eq!(items.get(&project.id).unwrap().unwrap().title, "Untitled", "nothing is applied");
}

#[test]
fn links_and_artifacts_attach_what_the_project_is_missing() {
    let (tmp, db) = crate::test_db();
    let runner = FakeAgentRunner::default();
    let gh = fake_gh(tmp.path());
    let svc = ProjectSources::new(&db, &runner, gh.clone(), &READY).with_home(tmp.path().into());
    let reviews = ReviewService::new(&db, &runner, gh, Config::default()).with_home(tmp.path().into());
    let project = WorkItemService::new(&db).create("Login").unwrap();
    // The session's folder is a checkout on the branch; the row itself has no repo or branch.
    session_in(&db, "s1", &project.id, &checkout(tmp.path(), "andrew/eng-12-login"), "Fix ENG-12, see also UTF-8 handling");
    runner.outcomes.lock().unwrap().extend([
        // Linear: ENG-12 exists.
        structured(json!({ "available": true, "issues": [{ "identifier": "ENG-12", "title": "Fix login", "url": "https://linear.app/acme/issue/ENG-12", "state": "In Progress" }] })),
        // The pull request's summary.
        structured(json!({ "summary": "Adds a login form.", "risk": "low", "risk_reason": "One new file.", "what_to_check": ["a.rs: the form posts once"] })),
    ]);
    let report = svc.generate_links(&project.id, Some(&reviews)).unwrap();
    let added: Vec<(ResourceKind, &str)> = report.added.iter().map(|r| (r.kind, r.value.as_str())).collect();
    assert_eq!(added, [(ResourceKind::Github, "https://github.com/acme/web/pull/7"), (ResourceKind::Github, "https://github.com/acme/web/issues/3"), (ResourceKind::Linear, "https://linear.app/acme/issue/ENG-12")]);
    assert_eq!(report.added[0].item.as_ref().unwrap().title, "Add login", "gh's title until sync reads it");
    assert_eq!(report.added[2].state.as_deref(), Some("In Progress"));
    assert_eq!(report.artifacts.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(), ["web #7 summary"]);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    {
        let requests = runner.requests.lock().unwrap();
        assert!(requests[0].prompt.contains("ENG-12"), "the candidates are asked about");
    }
    let calls = std::fs::read_to_string(tmp.path().join("calls.log")).unwrap();
    assert!(calls.contains("pr list --repo acme/web --head andrew/eng-12-login --state all"));
    assert!(!calls.lines().any(|l| l.contains("POST") || l.starts_with("pr create") || l.starts_with("issue")), "gh is only read");

    // A second run finds nothing new and makes no model call.
    let before = runner.requests.lock().unwrap().len();
    let again = svc.generate_links(&project.id, Some(&reviews)).unwrap();
    assert!(again.added.is_empty() && again.artifacts.is_empty());
    assert_eq!(runner.requests.lock().unwrap().len(), before);
}

#[test]
fn links_skip_what_linear_cannot_read_and_what_belongs_elsewhere() {
    let (tmp, db) = crate::test_db();
    let runner = FakeAgentRunner::default();
    let svc = ProjectSources::new(&db, &runner, fake_gh(tmp.path()), &READY).with_home(tmp.path().into());
    let items = WorkItemService::new(&db);
    let other = items.create("Other").unwrap();
    items.add_resource(&other.id, ResourceKind::Github, "https://github.com/acme/web/pull/7", None, false).unwrap();
    let project = items.create("Login").unwrap();
    session_in(&db, "s1", &project.id, &checkout(tmp.path(), "andrew/eng-12-login"), "Login");
    runner.outcomes.lock().unwrap().push(Err("Linear is not connected".into()));
    let report = svc.generate_links(&project.id, None).unwrap();
    assert_eq!(report.added.iter().map(|r| r.value.as_str()).collect::<Vec<_>>(), ["https://github.com/acme/web/issues/3"], "the pull request stays in the other project");
    assert!(report.skipped.iter().any(|s| s.starts_with("Linear could not be read")), "{:?}", report.skipped);
}

/// Real calls, run by hand only: `cargo test -p cockpit-ops live_ -- --ignored --nocapture`. Each is one tiny haiku run on the owner's account.
#[test]
#[ignore]
fn live_linear_open_issues() {
    let (tmp, db) = crate::test_db();
    let runner = crate::workflows::runner::CliAgentRunner;
    let svc = ProjectSources::new(&db, &runner, Gh::default(), &READY).with_home(tmp.path().into());
    let found = svc.candidates("linear", true);
    println!("{found:#?}");
    found.unwrap();
}

#[test]
#[ignore]
fn live_identity() {
    let (tmp, db) = crate::test_db();
    let runner = crate::workflows::runner::CliAgentRunner;
    let svc = ProjectSources::new(&db, &runner, Gh::default(), &READY).with_home(tmp.path().into());
    let project = WorkItemService::new(&db).create("Untitled").unwrap();
    session(&db, "s1", &project.id, "andrew/keyset", "Switch invoice listing to keyset pagination");
    session(&db, "s2", &project.id, "andrew/keyset", "Fix cursor skipping rows with equal created_at");
    let made = svc.generate_identity(&project.id);
    println!("{made:#?}");
    made.unwrap();
}

#[test]
fn a_session_joining_a_project_links_its_github_repo_and_ignores_other_checkouts() {
    let (tmp, db) = crate::test_db();
    let runner = FakeAgentRunner::default();
    let svc = ProjectSources::new(&db, &runner, fake_gh(tmp.path()), &READY).with_home(tmp.path().into());
    let project = WorkItemService::new(&db).create("Login").unwrap();
    let repos = crate::repos::service::RepoService::new(&db);

    // Not on GitHub: nothing linked, and no error.
    let elsewhere = checkout(tmp.path(), "main");
    crate::exec::run_ok(std::process::Command::new("git").arg("-C").arg(&elsewhere).args(["remote", "set-url", "origin", "https://gitlab.com/acme/web.git"])).unwrap();
    session_in(&db, "s1", &project.id, &elsewhere, "Login");
    runner.outcomes.lock().unwrap().push(Err("Linear is not connected".into()));
    svc.session_joined(&project.id, "s1").unwrap();
    assert!(repos.list().unwrap().is_empty());

    // On GitHub: linked with its clone.
    crate::exec::run_ok(std::process::Command::new("git").arg("-C").arg(&elsewhere).args(["remote", "set-url", "origin", "git@github.com:acme/web.git"])).unwrap();
    runner.outcomes.lock().unwrap().push(Err("Linear is not connected".into()));
    svc.session_joined(&project.id, "s1").unwrap();
    let linked = repos.list().unwrap();
    assert_eq!(linked.iter().map(|r| (r.repo.as_str(), r.path.as_deref())).collect::<Vec<_>>(), [("acme/web", Some(elsewhere.canonicalize().unwrap().to_str().unwrap()))]);

    // Unlinked by the user: left unlinked.
    repos.remove("acme/web").unwrap();
    runner.outcomes.lock().unwrap().push(Err("Linear is not connected".into()));
    svc.session_joined(&project.id, "s1").unwrap();
    assert!(repos.list().unwrap().is_empty(), "a repository the user unlinked is not linked again");
}

#[test]
fn a_chat_outside_projects_gets_the_linear_tickets_of_its_pull_requests() {
    let (tmp, db) = crate::test_db();
    let runner = FakeAgentRunner::default();
    let svc = ProjectSources::new(&db, &runner, fake_gh(tmp.path()), &READY).with_home(tmp.path().into());
    let now = cockpit_core::now();
    // A chat in a scratch folder (no project) that opened acme/web#7 from the branch naming ENG-12; its title names OPS-7.
    let scratch = tmp.path().join("scratch-chat");
    std::fs::create_dir_all(&scratch).unwrap();
    db.conn().unwrap().execute("INSERT INTO sessions (id, harness, origin, state, cwd, title, started_at, updated_at) VALUES ('chat', 'claude_code', 'app', 'idle', ?1, 'Also OPS-7', ?2, ?2)", params![scratch.to_string_lossy(), now]).unwrap();
    db.conn().unwrap().execute("INSERT INTO work_items (id, source, kind, title, url, repo, number, status, upstream_state, head_ref, created_at, updated_at) VALUES ('pr7', 'github', 'pr', 'Add login', 'https://github.com/acme/web/pull/7', 'acme/web', 7, 'open', 'open', 'andrew/eng-12-login', ?1, ?1)", [&now]).unwrap();
    cockpit_core::session_links::SessionLinkService::new(&db).record("chat", "https://github.com/acme/web/pull/7", cockpit_core::session_links::LinkSource::Transcript, None).unwrap();
    runner.outcomes.lock().unwrap().push(structured(json!({ "available": true, "issues": [{ "identifier": "ENG-12", "title": "Fix login", "url": "https://linear.app/acme/issue/ENG-12", "state": "In Progress" }] })));

    let tickets = svc.chat_tickets("chat").unwrap();
    assert_eq!(tickets, [SessionTicket { session_id: "chat".into(), identifier: "ENG-12".into(), url: "https://linear.app/acme/issue/ENG-12".into(), title: "Fix login".into(), state: Some("In Progress".into()) }]);
    let prompt = runner.requests.lock().unwrap()[0].prompt.clone();
    assert!(prompt.contains("OPS-7") && prompt.contains("ENG-12"), "{prompt}");

    // Each identifier is asked about once per chat: OPS-7, which Linear did not know, too.
    assert_eq!(svc.chat_tickets("chat").unwrap().len(), 1);
    assert_eq!(runner.requests.lock().unwrap().len(), 1);
    assert_eq!(store::found(&db, None).unwrap().len(), 1);

    // A chat in a project leaves its tickets to the project's links.
    let project = WorkItemService::new(&db).create("Login").unwrap();
    session(&db, "in-project", &project.id, "andrew/eng-40-x", "ENG-40");
    assert!(svc.chat_tickets("in-project").unwrap().is_empty());
    assert_eq!(runner.requests.lock().unwrap().len(), 1);
}

#[test]
fn a_project_attaches_the_pull_requests_its_chats_acted_on() {
    let (tmp, db) = crate::test_db();
    let runner = FakeAgentRunner::default();
    let svc = ProjectSources::new(&db, &runner, fake_gh(tmp.path()), &READY).with_home(tmp.path().into());
    let project = WorkItemService::new(&db).create("Review fixes").unwrap();
    let other = WorkItemService::new(&db).create("Elsewhere").unwrap();
    // A chat in a scratch folder: no branch to ask GitHub about, only its transcript's pr-links (real case: 0 resources
    // while its chat had pr-linked three PRs).
    let scratch = tmp.path().join("scratch-chat");
    std::fs::create_dir_all(&scratch).unwrap();
    session_in(&db, "chat", &project.id, &scratch, "Fix review comments");
    let links = cockpit_core::session_links::SessionLinkService::new(&db);
    for n in [7149, 7153] {
        links.record("chat", &format!("https://github.com/acme/server/pull/{n}"), cockpit_core::session_links::LinkSource::Transcript, None).unwrap();
    }
    // One of them the user put in another project: left there.
    WorkItemService::new(&db).add_resource(&other.id, ResourceKind::Github, "https://github.com/acme/server/pull/7153", None, false).unwrap();

    let report = svc.generate_links(&project.id, None).unwrap();
    assert_eq!(report.added.iter().map(|r| r.value.as_str()).collect::<Vec<_>>(), ["https://github.com/acme/server/pull/7149"]);
    assert!(runner.requests.lock().unwrap().is_empty(), "no Linear identifiers: no model call");
    assert!(svc.generate_links(&project.id, None).unwrap().added.is_empty());
}

#[test]
fn a_linear_outage_is_an_error_and_never_not_found() {
    let (tmp, db) = crate::test_db();
    let runner = FakeAgentRunner::default();
    let svc = ProjectSources::new(&db, &runner, fake_gh(tmp.path()), &READY).with_home(tmp.path().into());
    let project = WorkItemService::new(&db).create("Login").unwrap();
    let pasted = svc.add(&project.id, "https://linear.app/acme/issue/ENG-40/x", None, None).unwrap();
    let down = || structured(json!({ "available": false, "error": "the Linear tools asked to sign in", "issues": [] }));
    let unknown_markers = || -> i64 { db.conn().unwrap().query_row("SELECT COUNT(*) FROM kv WHERE k LIKE 'linear.%'", [], |r| r.get(0)).unwrap() };

    // The run could not reach Linear: the caller gets an error with a place to go, and nothing is remembered.
    runner.outcomes.lock().unwrap().push(down());
    let err = svc.resolve(&project.id, &pasted.id).unwrap_err();
    assert_eq!(cockpit_core::remedy::remedy_of(&err), Some(cockpit_core::remedy::Remedy::OpenConnectors), "{err:#}");
    assert!(format!("{err:#}").contains("asked to sign in"), "{err:#}");
    runner.outcomes.lock().unwrap().push(down());
    assert!(svc.candidates("linear", false).is_err());
    assert_eq!(unknown_markers(), 0, "no unknown marker and no cached empty list");

    // So the next read asks again, and finds it.
    runner.outcomes.lock().unwrap().push(structured(json!({ "available": true, "issues": [{ "identifier": "ENG-40", "title": "Session expiry", "url": "https://linear.app/acme/issue/ENG-40" }] })));
    assert_eq!(svc.resolve(&project.id, &pasted.id).unwrap().label.as_deref(), Some("Session expiry"));
    // In a project's Generate, an outage is reported as skipped, not as "nothing found".
    session(&db, "s1", &project.id, "andrew/eng-77-x", "ENG-77");
    runner.outcomes.lock().unwrap().push(down());
    let report = svc.generate_links(&project.id, None).unwrap();
    assert!(report.skipped.iter().any(|s| s.contains("could not be reached")), "{:?}", report.skipped);
    assert_eq!(db.conn().unwrap().query_row("SELECT COUNT(*) FROM kv WHERE k = 'linear.unknown:ENG-77'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn a_linear_connector_that_cannot_answer_costs_no_run() {
    let (tmp, db) = crate::test_db();
    let runner = FakeAgentRunner::default();
    let project = WorkItemService::new(&db).create("Login").unwrap();
    let cases = [
        (LinearConnectorState::NeedsAuth, Some("claude.ai Linear"), cockpit_core::remedy::Remedy::SignInConnector { name: "claude.ai Linear".into() }),
        (LinearConnectorState::Failed, Some("linear"), cockpit_core::remedy::Remedy::OpenConnectors),
        (LinearConnectorState::Missing, None, cockpit_core::remedy::Remedy::OpenConnectors),
    ];
    for (state, connector, remedy) in cases {
        let linear = KnownLinear(LinearReadiness { state, connector: connector.map(str::to_owned) });
        let svc = ProjectSources::new(&db, &runner, fake_gh(tmp.path()), &linear).with_home(tmp.path().into());
        let pasted = svc.add(&project.id, "https://linear.app/acme/issue/ENG-41", None, None).unwrap();
        let err = svc.resolve(&project.id, &pasted.id).unwrap_err();
        assert_eq!(cockpit_core::remedy::remedy_of(&err), Some(remedy), "{state}: {err:#}");
        assert!(svc.candidates("linear", true).is_err());
    }
    assert!(runner.requests.lock().unwrap().is_empty(), "no run was spent");
    // Not checked yet: the read runs, and its answer decides.
    let unchecked = KnownLinear(LinearReadiness { state: LinearConnectorState::Unchecked, connector: None });
    runner.outcomes.lock().unwrap().push(structured(json!({ "available": true, "issues": [] })));
    assert!(ProjectSources::new(&db, &runner, fake_gh(tmp.path()), &unchecked).with_home(tmp.path().into()).candidates("linear", true).unwrap().is_empty());
}
