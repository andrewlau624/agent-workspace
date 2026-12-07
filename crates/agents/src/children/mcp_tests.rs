//! The `spawn_session` and `list_child_sessions` MCP tools, without the protocol around them.
use super::service::tests::{db, session};
use super::types::{ChildSettings, ChildState, ChildWorktree};
use super::ChildService;
use crate::mcp::server::{Tools, SPAWN_OPTIONS};
use cockpit_core::inbox::InboxService;
use cockpit_core::types::{InboxKind, InboxState, SessionState};
use cockpit_core::Db;
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;

fn tools(db: &Db, session_id: Option<&str>) -> Tools {
    Tools::new(db.clone(), PathBuf::from("/repo"), session_id.map(str::to_owned), PathBuf::from("/nonexistent/cockpit"))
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
            ChildService::new(db).started(&child.id, "child-1", &ChildWorktree { workspace_id: "ws".into(), path: "/wt/a".into(), branch: "child/a".into() }).unwrap();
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
    session(&db, "parent", SessionState::Working, Some("/repo"));
    let children = ChildService::new(&db);
    let nowhere = Tools::new(db.clone(), PathBuf::from("/elsewhere"), None, PathBuf::from("/nonexistent/cockpit"));
    assert!(nowhere.spawn_session("x", None).await.is_err(), "needs a session");
    assert!(tools(&db, Some("parent")).list_child_sessions().unwrap().contains("no child sessions"));

    // Approved: the card names the profile, the child queues, and the tool reports the session once the app started it.
    let task = tokio::spawn({
        let db = db.clone();
        async move { tools(&db, Some("parent")).spawn_session("Review the diff", Some("reviewer")).await }
    });
    let card = open_card(&db).await;
    assert_eq!((card.kind, card.title.as_str(), card.session_id.as_deref()), (InboxKind::Decision, "Start a child session (Reviewer)?", Some("parent")));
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
            async move { tools(&db, Some("parent")).spawn_session("Second task", None).await }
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
    session(&db, "parent", SessionState::Working, Some("/repo"));
    let children = ChildService::new(&db);
    children.set_settings(ChildSettings { max_children: 1, require_approval: false }).unwrap();
    // Approval off: queued at once, started by the app, no card.
    let task = tokio::spawn({
        let db = db.clone();
        async move { tools(&db, Some("parent")).spawn_session("First", None).await }
    });
    start_queued(&db).await;
    assert!(task.await.unwrap().unwrap().starts_with("Started child session child-1"));
    assert!(InboxService::new(&db).list(None, None).unwrap().is_empty());
    // The one slot is taken (the child is working): refused with the limit, with or without the card.
    for require_approval in [false, true] {
        children.set_settings(ChildSettings { max_children: 1, require_approval }).unwrap();
        let refused = tools(&db, Some("parent")).spawn_session("Second", None).await.unwrap_err().to_string();
        assert!(refused.contains("already has 1 child session running") && refused.contains("limit is 1"), "{refused}");
    }
    assert!(InboxService::new(&db).list(None, None).unwrap().is_empty(), "the user is not asked about a spawn that would be refused");
    // A failed start is reported as such.
    session(&db, "child-1", SessionState::Idle, None);
    children.set_settings(ChildSettings { max_children: 1, require_approval: false }).unwrap();
    let task = tokio::spawn({
        let db = db.clone();
        async move { tools(&db, Some("parent")).spawn_session("Third", None).await }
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
