//! "Does this have what it needs?": the state of each connector an automation or template names,
//! with the one step that fixes it, and the list of things an automation can be triggered by.
use super::catalog::catalog;
use super::policy::{get, PolicyTarget};
use super::service::{CliRunner, ConnectorService};
use super::types::*;
use anyhow::Result;
use cockpit_core::text_enum;
use cockpit_core::Db;
use serde::{Deserialize, Serialize};
use std::path::Path;
use strum::{Display, EnumString};

text_enum!(PreflightState { Ready, Missing, NeedsAuth, Failed, Off, NotInstalled });
text_enum!(FixKind { Add, Login, GhLogin, TurnOn, InstallHint });
text_enum!(
    /// `Push`: events arrive on their own (a schedule, GitHub polling the app already does). `Poll`: a scheduled check, one model run each.
    TriggerKind { Push, Poll }
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fix {
    pub kind: FixKind,
    /// What to run in a terminal, when the fix is a command.
    pub command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreflightItem {
    /// As asked: a catalogue id or a connector name.
    pub need: String,
    /// The connector that answers it, when the user has one.
    pub name: Option<String>,
    pub state: PreflightState,
    pub fix: Option<Fix>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preflight {
    pub ready: bool,
    pub items: Vec<PreflightItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggerSource {
    /// `schedule`, `github`, or a connector's name.
    pub id: String,
    pub name: String,
    pub ready: bool,
    /// Why it is not ready, in words.
    pub reason: Option<String>,
    pub kind: TriggerKind,
}

fn github_item(need: &str, github: &GithubConnector) -> PreflightItem {
    let (state, fix) = if !github.installed {
        (PreflightState::NotInstalled, Some(Fix { kind: FixKind::InstallHint, command: Some("brew install gh".into()) }))
    } else if !github.authenticated {
        (PreflightState::NeedsAuth, Some(Fix { kind: FixKind::GhLogin, command: Some("gh auth login".into()) }))
    } else {
        (PreflightState::Ready, None)
    };
    PreflightItem { need: need.to_owned(), name: Some("github".into()), state, fix }
}

fn item(need: &str, list: &ConnectorList, off: &[String]) -> PreflightItem {
    let wanted = need.trim();
    let entry = catalog().into_iter().find(|e| e.id.eq_ignore_ascii_case(wanted));
    if wanted.eq_ignore_ascii_case("github") || entry.as_ref().is_some_and(|e| e.kind == CatalogKind::Cli) {
        return github_item(need, &list.github);
    }
    let found = list.connectors.iter().find(|c| c.name.eq_ignore_ascii_case(wanted) || entry.as_ref().is_some_and(|e| c.catalog_id.as_deref() == Some(&e.id)));
    let Some(found) = found else {
        return PreflightItem { need: need.to_owned(), name: None, state: PreflightState::Missing, fix: Some(Fix { kind: FixKind::Add, command: entry.map(|e| e.add_command) }) };
    };
    let login = || Some(Fix { kind: FixKind::Login, command: Some(format!("claude mcp login {}", found.name)) });
    let (state, fix) = if off.contains(&found.name) {
        (PreflightState::Off, Some(Fix { kind: FixKind::TurnOn, command: None }))
    } else {
        match found.health {
            ConnectorHealth::NeedsAuth => (PreflightState::NeedsAuth, login()),
            ConnectorHealth::Failed => (PreflightState::Failed, None),
            ConnectorHealth::Disabled => (PreflightState::Off, Some(Fix { kind: FixKind::TurnOn, command: None })),
            _ => (PreflightState::Ready, None),
        }
    };
    PreflightItem { need: need.to_owned(), name: Some(found.name.clone()), state, fix }
}

/// One `claude mcp list` and one `gh auth status`. "Off" is the everywhere-level switch.
pub fn preflight(db: &Db, cli: &dyn CliRunner, needs: &[String], cwd: Option<&Path>) -> Result<Preflight> {
    let list = ConnectorService::new(db, cli).list(cwd, false)?;
    let off = get(db, &PolicyTarget::Global)?.off;
    let items: Vec<PreflightItem> = needs.iter().map(|need| item(need, &list, &off)).collect();
    Ok(Preflight { ready: items.iter().all(|i| i.state == PreflightState::Ready), items })
}

/// What an automation can be started by: the clock, GitHub (events the app already polls for), and
/// every connector the user has (a scheduled check).
pub fn trigger_sources(db: &Db, cli: &dyn CliRunner, cwd: Option<&Path>) -> Result<Vec<TriggerSource>> {
    let list = ConnectorService::new(db, cli).list(cwd, false)?;
    let off = get(db, &PolicyTarget::Global)?.off;
    let github = github_item("github", &list.github);
    let reason = |state: PreflightState| match state {
        PreflightState::Ready => None,
        PreflightState::NeedsAuth => Some("Needs sign-in".to_owned()),
        PreflightState::NotInstalled => Some("The gh command is not installed".to_owned()),
        PreflightState::Off => Some("Switched off".to_owned()),
        PreflightState::Failed => Some("Failed to connect".to_owned()),
        PreflightState::Missing => Some("Not added".to_owned()),
    };
    let mut out = vec![
        TriggerSource { id: "schedule".into(), name: "Schedule".into(), ready: true, reason: None, kind: TriggerKind::Push },
        TriggerSource { id: "github".into(), name: "GitHub".into(), ready: github.state == PreflightState::Ready, reason: reason(github.state), kind: TriggerKind::Push },
    ];
    for c in list.connectors.iter().filter(|c| c.name != super::policy::COCKPIT_SERVER) {
        let state = item(&c.name, &list, &off).state;
        out.push(TriggerSource { id: c.name.clone(), name: c.name.clone(), ready: state == PreflightState::Ready, reason: reason(state), kind: TriggerKind::Poll });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connector(name: &str, health: ConnectorHealth, catalog_id: Option<&str>) -> Connector {
        Connector { name: name.into(), target: String::new(), transport: ConnectorTransport::Http, health, status_text: String::new(), scope: None, scope_text: None, catalog_id: catalog_id.map(str::to_owned), superseded_by: None }
    }

    #[test]
    fn each_need_gets_a_state_and_the_step_that_fixes_it() {
        let signed_in = GithubConnector { installed: true, authenticated: true, ..Default::default() };
        let mut list = ConnectorList { connectors: vec![], github: GithubConnector::default(), catalog: vec![], cwd: None, checked_at: String::new() };
        let known = catalog().into_iter().find(|e| e.kind == CatalogKind::Mcp).unwrap();
        // Not there, then needing sign-in, then ready.
        let missing = item(&known.id, &list, &[]);
        assert_eq!((missing.state, missing.fix.as_ref().map(|f| f.kind), missing.fix.unwrap().command), (PreflightState::Missing, Some(FixKind::Add), Some(known.add_command.clone())));
        list.connectors.push(connector("mine", ConnectorHealth::NeedsAuth, Some(&known.id)));
        let auth = item(&known.id, &list, &[]);
        assert_eq!((auth.name.as_deref(), auth.state, auth.fix.unwrap().command.as_deref()), (Some("mine"), PreflightState::NeedsAuth, Some("claude mcp login mine")));
        list.connectors[0].health = ConnectorHealth::Connected;
        assert_eq!(item(&known.id, &list, &[]).state, PreflightState::Ready);
        assert_eq!(item("MINE", &list, &["mine".into()]).fix.unwrap().kind, FixKind::TurnOn);
        assert_eq!(item("nobody-has-this", &list, &[]).fix, Some(Fix { kind: FixKind::Add, command: None }));
        // GitHub is the gh command.
        assert_eq!(item("github", &list, &[]).state, PreflightState::NotInstalled);
        list.github.installed = true;
        assert_eq!(item("github", &list, &[]).fix.unwrap().command.as_deref(), Some("gh auth login"));
        list.github = signed_in;
        assert_eq!(item("GitHub", &list, &[]).state, PreflightState::Ready);
    }
}
