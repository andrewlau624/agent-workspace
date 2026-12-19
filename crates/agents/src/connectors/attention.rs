//! Connector health in the attention feed: the user's own servers as the last `connectors_list` found
//! them (the cache file, no CLI call: the feed is read every couple of seconds).
use super::service::load_cache;
use super::policy::paused;
use super::types::ConnectorHealth;
use anyhow::Result;
use cockpit_core::attention::{AttentionItem, AttentionKind, AttentionSource, SettingsSection, Severity, Subject};
use cockpit_core::remedy::Remedy;
use cockpit_core::Db;
use std::path::PathBuf;

/// A connector that needs signing in, or failed to connect, when it was last checked.
pub struct ConnectorHealthSource {
    /// The cache `connectors_list` keeps (`connectors.json` in the cockpit home).
    pub cache: PathBuf,
}

impl AttentionSource for ConnectorHealthSource {
    fn items(&self, db: &Db) -> Result<Vec<AttentionItem>> {
        // Before the first list there is nothing known to be wrong.
        let Some(list) = load_cache(&self.cache)? else { return Ok(vec![]) };
        // A connector the user paused is not their concern until they resume it (paused names are the listed names).
        let paused = paused(db)?;
        let mut out = vec![];
        for c in list.connectors.into_iter().filter(|c| !paused.contains(&c.name)) {
            // A server that needs signing in is offered the sign-in (run from the app); one that cannot connect is
            // offered the one thing that works from here, turning it off.
            let (severity, what, remedy) = match c.health {
                ConnectorHealth::NeedsAuth => (Severity::Warning, "needs you to sign in", Remedy::SignInConnector { name: c.name.clone() }),
                ConnectorHealth::Failed => (Severity::Error, "cannot connect", Remedy::PauseConnector { name: c.name.clone() }),
                ConnectorHealth::Connected | ConnectorHealth::Pending | ConnectorHealth::NotChecked | ConnectorHealth::Disabled | ConnectorHealth::Unknown => continue,
            };
            // A local copy of a service whose claude.ai connector is there too says so: that one is what to use.
            let reason = match &c.superseded_by {
                Some(native) => format!("{} · {native} is also added; this one can be removed", c.status_text),
                None => c.status_text,
            };
            let mut item = AttentionItem::new(format!("connector:{}", c.name), AttentionKind::ConnectorUnhealthy, Subject::Settings { section: SettingsSection::Connectors }, severity, format!("{} {what}", c.name), reason, list.checked_at.clone());
            item.remedy = Some(remedy);
            out.push(item);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::service::save_cache;
    use crate::connectors::types::{Connector, ConnectorList, ConnectorTransport, GithubConnector};

    #[test]
    fn unhealthy_connectors_are_news_and_healthy_ones_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let source = ConnectorHealthSource { cache: dir.path().join("connectors.json") };
        assert!(source.items(&db).unwrap().is_empty(), "nothing listed yet");
        let connector = |name: &str, health, status: &str| Connector { name: name.into(), target: String::new(), transport: ConnectorTransport::Http, health, status_text: status.into(), scope: None, scope_text: None, catalog_id: None, superseded_by: None };
        let list = ConnectorList {
            connectors: vec![connector("Gmail", ConnectorHealth::Connected, "Connected"), connector("Ramp", ConnectorHealth::NeedsAuth, "Needs authentication"), connector("Asana", ConnectorHealth::Failed, "HTTP 410"), connector("ctx", ConnectorHealth::NotChecked, "Not checked")],
            github: GithubConnector::default(),
            catalog: vec![],
            cwd: None,
            checked_at: "2026-12-01T00:00:00Z".into(),
        };
        save_cache(&source.cache, &list).unwrap();
        let items = source.items(&db).unwrap();
        let got: Vec<(&str, Severity, &str, &str)> = items.iter().map(|i| (i.key.as_str(), i.severity, i.title.as_str(), i.reason.as_str())).collect();
        assert_eq!(got, vec![("connector:Ramp", Severity::Warning, "Ramp needs you to sign in", "Needs authentication"), ("connector:Asana", Severity::Error, "Asana cannot connect", "HTTP 410")]);
        assert_eq!((&items[0].subject, items[0].created_at.as_str()), (&Subject::Settings { section: SettingsSection::Connectors }, "2026-12-01T00:00:00Z"));
        // Signing in is offered from the item; a server that cannot connect is offered turning it off.
        assert_eq!((items[0].remedy.as_ref(), items[1].remedy.as_ref()), (Some(&Remedy::SignInConnector { name: "Ramp".into() }), Some(&Remedy::PauseConnector { name: "Asana".into() })));

        crate::connectors::policy::set_paused(&db, "Ramp", true).unwrap();
        let keys: Vec<String> = source.items(&db).unwrap().into_iter().map(|i| i.key).collect();
        assert_eq!(keys, vec!["connector:Asana"], "a paused connector raises nothing");

        // A failing local copy of a service whose claude.ai connector is listed points to that one.
        let mut list = list;
        list.connectors[2].superseded_by = Some("claude.ai Asana".into());
        save_cache(&source.cache, &list).unwrap();
        let asana = source.items(&db).unwrap().into_iter().find(|i| i.key == "connector:Asana").unwrap();
        assert_eq!(asana.reason, "HTTP 410 · claude.ai Asana is also added; this one can be removed");
    }

    #[test]
    fn a_corrupt_cache_is_an_error_not_a_healthy_list() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        crate::init(&db).unwrap();
        let source = ConnectorHealthSource { cache: dir.path().join("connectors.json") };
        std::fs::write(&source.cache, "{not json").unwrap();
        assert!(source.items(&db).is_err());
    }
}
