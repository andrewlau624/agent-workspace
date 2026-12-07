//! Agent profiles: named presets a session is started from. Everything lives in the app database;
//! a profile reaches Claude Code only as Agent SDK options of the session it starts.
use super::store;
use super::types::{AppliedProfile, Avatar, FolderBehaviour, Profile, ProfileEntry, ProfileInput, SessionProfile, ThinkingMode};
use crate::inspect::types::Effort;
use crate::service::AgentService;
use crate::types::{SessionId, StartOpts};
use anyhow::{Context, Result};
use cockpit_core::types::Harness;
use cockpit_core::Db;
use serde_json::{json, Value};
use std::path::Path;

const SEEDED: &str = "profiles.seeded";
/// The tools that change files; a read-only profile takes them away.
pub const EDIT_TOOLS: [&str; 3] = ["Edit", "Write", "NotebookEdit"];
/// The cockpit's own MCP server: never switched off by a profile's server list.
const COCKPIT_SERVER: &str = "cockpit";

fn starter(name: &str, emoji: &str, color: &str, description: &str, prompt_append: &str) -> ProfileInput {
    ProfileInput {
        name: name.into(),
        avatar: Avatar { emoji: emoji.into(), color: color.into() },
        description: description.into(),
        prompt_append: prompt_append.into(),
        harness: Harness::ClaudeCode,
        model: None,
        effort: None,
        thinking: None,
        permission_mode: None,
        allowed_tools: vec![],
        disallowed_tools: vec![],
        mcp_servers: None,
        skills: vec![],
        folder: FolderBehaviour::Project,
        read_only: false,
    }
}

/// The starters a new install gets. The user may edit or delete any of them.
pub fn builtins() -> Vec<(&'static str, ProfileInput)> {
    let read_only = || EDIT_TOOLS.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
    vec![
        ("general", starter("General", "🧭", "slate", "Claude Code as it comes: your settings, every tool and connector.", "")),
        (
            "reviewer",
            ProfileInput {
                effort: Some(Effort::High),
                disallowed_tools: read_only(),
                read_only: true,
                ..starter(
                    "Reviewer",
                    "🔎",
                    "amber",
                    "Reads a change and reports what is wrong with it. Cannot edit files.",
                    "You are reviewing, not building. Read the change and the code around it, run read-only checks, and report findings ordered by severity with file and line. Say what you verified and what you could not. Do not edit files.",
                )
            },
        ),
        (
            "explainer",
            ProfileInput {
                disallowed_tools: read_only(),
                read_only: true,
                skills: vec!["explain".into()],
                ..starter(
                    "Explainer",
                    "💡",
                    "teal",
                    "Walks you through code or a change in plain words, step by step.",
                    "You are explaining, not changing anything. Assume the reader is new to this code: go step by step, name the files involved, define terms the first time you use them, and publish longer explanations as an artifact. Do not edit files.",
                )
            },
        ),
        (
            "quick",
            ProfileInput {
                model: Some("haiku".into()),
                thinking: Some(ThinkingMode::Off),
                ..starter("Quick", "⚡", "violet", "Small questions and simple edits on the cheapest model.", "Keep it short: answer or make the change directly, with no preamble and no summary of what you did beyond one line.")
            },
        ),
    ]
}

/// The tool-name prefix Claude Code gives a server's tools (`mcp__<name>`, other characters as `_`).
pub fn mcp_tool_prefix(server: &str) -> String {
    format!("mcp__{}", server.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect::<String>())
}

fn clean(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in list.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
        if !out.iter().any(|o| o == item) {
            out.push(item.to_owned());
        }
    }
    out
}

fn normalized(input: &ProfileInput) -> Result<ProfileInput> {
    let name = input.name.trim();
    anyhow::ensure!(!name.is_empty(), "a profile needs a name");
    Ok(ProfileInput {
        name: name.to_owned(),
        description: input.description.trim().to_owned(),
        prompt_append: input.prompt_append.trim().to_owned(),
        model: input.model.as_deref().map(str::trim).filter(|m| !m.is_empty()).map(str::to_owned),
        allowed_tools: clean(&input.allowed_tools),
        disallowed_tools: clean(&input.disallowed_tools),
        mcp_servers: input.mcp_servers.as_deref().map(clean),
        skills: clean(&input.skills),
        ..input.clone()
    })
}

pub struct ProfileService<'a> {
    db: &'a Db,
}

impl<'a> ProfileService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Adds the starters once per database. Deleting one afterwards is final until `restore_defaults`.
    pub fn seed(&self) -> Result<()> {
        if store::setting(self.db, SEEDED)?.is_some() {
            return Ok(());
        }
        self.restore_defaults()?;
        store::set_setting(self.db, SEEDED, "1")
    }

    /// Adds back the starters that are gone; the ones still there are left as the user has them.
    pub fn restore_defaults(&self) -> Result<Vec<Profile>> {
        let have: Vec<String> = store::list(self.db)?.into_iter().filter_map(|p| p.builtin_key).collect();
        for (key, input) in builtins() {
            if !have.iter().any(|k| k == key) {
                store::insert(self.db, &cockpit_core::new_id(), Some(key), &input, store::next_position(self.db)?)?;
            }
        }
        store::list(self.db)
    }

    /// In the user's order, each with the newest session started from it.
    pub fn list(&self) -> Result<Vec<ProfileEntry>> {
        store::list(self.db)?
            .into_iter()
            .map(|profile| {
                let (last_session, session_count) = store::last_session(self.db, &profile.id)?;
                Ok(ProfileEntry { profile, last_session, session_count })
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Result<Profile> {
        store::get(self.db, id)?.with_context(|| format!("no profile {id}"))
    }

    /// By id or by name (what an agent calling `spawn_session` knows).
    pub fn find(&self, id_or_name: &str) -> Result<Profile> {
        store::find(self.db, id_or_name)?.with_context(|| {
            let names: Vec<String> = store::list(self.db).unwrap_or_default().into_iter().map(|p| p.input.name).collect();
            format!("no profile named {id_or_name:?}; the profiles are: {}", names.join(", "))
        })
    }

    pub fn create(&self, input: &ProfileInput) -> Result<Profile> {
        let id = cockpit_core::new_id();
        store::insert(self.db, &id, None, &normalized(input)?, store::next_position(self.db)?)?;
        self.get(&id)
    }

    /// Replaces the profile's editable fields. Sessions already started keep what they were given.
    pub fn update(&self, id: &str, input: &ProfileInput) -> Result<Profile> {
        store::update(self.db, id, &normalized(input)?)?;
        self.get(id)
    }

    /// A copy named "<name> copy", placed right after the original. The copy is the user's own (no starter key).
    pub fn duplicate(&self, id: &str) -> Result<Profile> {
        let source = self.get(id)?;
        let copy_id = cockpit_core::new_id();
        store::open_slot(self.db, source.position + 1)?;
        store::insert(self.db, &copy_id, None, &ProfileInput { name: format!("{} copy", source.input.name), ..source.input }, source.position + 1)?;
        self.get(&copy_id)
    }

    /// Sessions started from it stay, with the name it had (`session_profiles`).
    pub fn delete(&self, id: &str) -> Result<()> {
        store::delete(self.db, id)
    }

    pub fn reorder(&self, ids: &[String]) -> Result<Vec<Profile>> {
        store::reorder(self.db, ids)?;
        store::list(self.db)
    }

    /// The profile a session was started from, as applied then.
    pub fn of_session(&self, session_id: &str) -> Result<Option<SessionProfile>> {
        store::session_profile(self.db, session_id)
    }

    /// Fills `opts` from the profile and returns what was applied. What the caller already chose
    /// (a model or permission mode picked in the composer) wins over the profile.
    pub fn apply(&self, profile: &Profile, opts: &mut StartOpts) -> Result<AppliedProfile> {
        let p = &profile.input;
        if opts.model.is_none() {
            opts.model = p.model.clone();
        }
        if opts.permission_mode.is_none() {
            opts.permission_mode = p.permission_mode;
        }
        let mut append = p.prompt_append.clone();
        if !p.skills.is_empty() {
            if !append.is_empty() {
                append.push_str("\n\n");
            }
            append.push_str(&format!("Skills to prefer for this work when they fit: {}.", p.skills.join(", ")));
        }
        let mut disallowed = p.disallowed_tools.clone();
        if p.read_only {
            disallowed.extend(EDIT_TOOLS.iter().map(|t| (*t).to_owned()));
        }
        if let Some(enabled) = &p.mcp_servers {
            // "Only these servers" is expressed as every other known server's tools removed.
            for server in store::connector_names(self.db)? {
                if server != COCKPIT_SERVER && !enabled.contains(&server) {
                    disallowed.push(mcp_tool_prefix(&server));
                }
            }
        }
        let applied = AppliedProfile {
            model: opts.model.clone(),
            effort: p.effort,
            thinking: p.thinking,
            permission_mode: opts.permission_mode,
            append_system_prompt: (!append.is_empty()).then_some(append),
            allowed_tools: p.allowed_tools.clone(),
            disallowed_tools: clean(&disallowed),
            read_only: p.read_only,
        };
        opts.read_only = applied.read_only;
        opts.effort = applied.effort;
        opts.thinking_off = applied.thinking == Some(ThinkingMode::Off);
        opts.append_system_prompt = applied.append_system_prompt.clone();
        opts.allowed_tools = applied.allowed_tools.clone();
        opts.disallowed_tools = applied.disallowed_tools.clone();
        Ok(applied)
    }
}

/// Sidecar `StartParams` fields a reopened session gets back from the profile it was started with
/// (the model, permission mode and effort are already restored from the session's own rows).
pub fn reopen_params(db: &Db, session_id: &str) -> Result<serde_json::Map<String, Value>> {
    let mut params = serde_json::Map::new();
    // What the session was started without (`connectors::policy`), with or without a profile.
    let (own_off, tools_off) = crate::connectors::policy::of_session(db, session_id)?;
    // A pause is read now, not when the session started: resuming a connector reaches it, and pausing one does too.
    let connectors_off = crate::connectors::policy::with_paused(db, &own_off)?;
    if !connectors_off.is_empty() {
        params.insert("deniedMcpServers".into(), json!(connectors_off));
    }
    let applied = store::session_profile(db, session_id)?.map(|stored| stored.applied).unwrap_or_default();
    let applied = AppliedProfile { disallowed_tools: clean(&[applied.disallowed_tools.clone(), tools_off].concat()), ..applied };
    if applied.read_only {
        params.insert("readOnly".into(), json!(true));
    }
    if let Some(append) = applied.append_system_prompt {
        params.insert("appendSystemPrompt".into(), json!(append));
    }
    if !applied.allowed_tools.is_empty() {
        params.insert("allowedTools".into(), json!(applied.allowed_tools));
    }
    if !applied.disallowed_tools.is_empty() {
        params.insert("disallowedTools".into(), json!(applied.disallowed_tools));
    }
    if applied.thinking == Some(ThinkingMode::Off) {
        params.insert("thinking".into(), json!("off"));
    }
    Ok(params)
}

/// Starts a session, from a profile when one is named (by id), and records the profile on it.
/// Without a profile this is `AgentService::start`.
pub async fn start(service: &AgentService, db: &Db, profile_id: Option<&str>, harness: Harness, dir: &Path, prompt: &str, mut opts: StartOpts) -> Result<SessionId> {
    let profiles = ProfileService::new(db);
    let profile = profile_id.map(|id| profiles.get(id)).transpose()?;
    // Connectors switched off for this session, its profile, its project or everywhere are not started.
    let chosen = crate::connectors::policy::selection(db, opts.policy_project.as_deref(), profile.as_ref(), &opts.connectors_off)?;
    let Some(profile) = profile else {
        opts.connectors_off = chosen.off.clone();
        opts.disallowed_tools = clean(&[opts.disallowed_tools.clone(), chosen.tools_off.clone()].concat());
        let id = service.start(harness, dir, prompt, opts).await?;
        if !chosen.own_off().is_empty() || !chosen.tools_off.is_empty() {
            crate::connectors::policy::record_session(db, &id, &chosen.own_off(), &chosen.tools_off)?;
        }
        return Ok(id);
    };
    let applied = profiles.apply(&profile, &mut opts)?;
    opts.connectors_off = chosen.off.clone();
    opts.disallowed_tools = clean(&[opts.disallowed_tools.clone(), chosen.tools_off.clone()].concat());
    // OpenCode takes no system-prompt option here: the instructions lead the first prompt instead.
    let prompt = match (&applied.append_system_prompt, harness) {
        (Some(append), Harness::Opencode) if !prompt.trim().is_empty() => format!("{append}\n\n{prompt}"),
        _ => prompt.to_owned(),
    };
    let id = service.start(harness, dir, &prompt, opts).await?;
    store::record_session(db, &id, &profile, &applied)?;
    if !chosen.own_off().is_empty() || !chosen.tools_off.is_empty() {
        crate::connectors::policy::record_session(db, &id, &chosen.own_off(), &chosen.tools_off)?;
    }
    if let (Harness::ClaudeCode, Some(effort)) = (harness, applied.effort) {
        crate::inspect::store::set_effort(db, &id, effort)?;
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::PermissionMode;
    use cockpit_core::sessions::{SessionSeen, SessionService};
    use cockpit_core::types::{SessionOrigin, SessionState};

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        db.migrate(crate::NAMESPACE, crate::MIGRATIONS).unwrap();
        (dir, db)
    }

    #[test]
    fn starters_are_seeded_once_and_a_deleted_one_stays_deleted_until_restored() {
        let (_dir, db) = db();
        let svc = ProfileService::new(&db);
        svc.seed().unwrap();
        let names: Vec<String> = svc.list().unwrap().into_iter().map(|e| e.profile.input.name).collect();
        assert_eq!(names, ["General", "Reviewer", "Explainer", "Quick"]);
        let reviewer = svc.find("reviewer").unwrap();
        assert_eq!((reviewer.builtin_key.as_deref(), reviewer.input.disallowed_tools.len()), (Some("reviewer"), 3));
        svc.delete(&reviewer.id).unwrap();
        svc.seed().unwrap();
        assert_eq!(svc.list().unwrap().len(), 3);
        assert_eq!(svc.restore_defaults().unwrap().len(), 4);
        assert!(svc.find("nobody").unwrap_err().to_string().contains("General"));
    }

    #[test]
    fn create_update_duplicate_reorder_delete() {
        let (_dir, db) = db();
        let svc = ProfileService::new(&db);
        assert!(svc.create(&starter("  ", "", "", "", "")).is_err());
        let a = svc.create(&ProfileInput { allowed_tools: vec![" Read ".into(), "Read".into(), "".into()], ..starter(" A ", "🅰", "red", "", "be brief") }).unwrap();
        assert_eq!((a.input.name.as_str(), a.input.allowed_tools.as_slice(), a.builtin_key.as_deref()), ("A", ["Read".to_owned()].as_slice(), None));
        let b = svc.create(&starter("B", "", "", "", "")).unwrap();
        let copy = svc.duplicate(&a.id).unwrap();
        assert_eq!((copy.input.name.as_str(), copy.input.prompt_append.as_str()), ("A copy", "be brief"));
        let order = |svc: &ProfileService| svc.list().unwrap().into_iter().map(|e| e.profile.input.name).collect::<Vec<_>>();
        assert_eq!(order(&svc), ["A", "A copy", "B"]);
        svc.reorder(&[b.id.clone(), a.id.clone()]).unwrap();
        assert_eq!(order(&svc), ["B", "A", "A copy"]);
        assert!(svc.reorder(&["missing".into()]).is_err());
        let edited = svc.update(&a.id, &ProfileInput { model: Some("opus".into()), ..a.input.clone() }).unwrap();
        assert_eq!(edited.input.model.as_deref(), Some("opus"));
        svc.delete(&a.id).unwrap();
        assert!(svc.get(&a.id).is_err() && svc.delete(&a.id).is_err());
    }

    #[test]
    fn apply_fills_start_options_and_the_callers_choice_wins() {
        let (_dir, db) = db();
        let svc = ProfileService::new(&db);
        for name in ["linear", "claude.ai Claude Docs", "cockpit", "sentry"] {
            db.conn().unwrap().execute("INSERT INTO connector_names (name, seen_at) VALUES (?1, 'now')", [name]).unwrap();
        }
        let profile = svc
            .create(&ProfileInput {
                model: Some("haiku".into()),
                effort: Some(Effort::Low),
                thinking: Some(ThinkingMode::Off),
                permission_mode: Some(PermissionMode::Plan),
                allowed_tools: vec!["Read".into()],
                disallowed_tools: vec!["Edit".into()],
                mcp_servers: Some(vec!["linear".into()]),
                skills: vec!["explain".into()],
                ..starter("P", "", "", "", "Always answer in French.")
            })
            .unwrap();
        let mut opts = StartOpts { model: Some("opus".into()), ..Default::default() };
        let applied = svc.apply(&profile, &mut opts).unwrap();
        assert_eq!((opts.model.as_deref(), opts.permission_mode, opts.effort, opts.thinking_off), (Some("opus"), Some(PermissionMode::Plan), Some(Effort::Low), true));
        assert_eq!(opts.append_system_prompt.as_deref(), Some("Always answer in French.\n\nSkills to prefer for this work when they fit: explain."));
        assert_eq!(opts.allowed_tools, ["Read"]);
        assert_eq!(opts.disallowed_tools, ["Edit", "mcp__claude_ai_Claude_Docs", "mcp__sentry"]);
        assert_eq!(applied.model.as_deref(), Some("opus"));

        // Recorded on the session: the list shows it, a reopen gets it back, and editing the profile changes neither.
        SessionService::new(&db).seen(&SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        SessionService::new(&db).set_field("s1", "summary", Some("Bonjour.")).unwrap();
        store::record_session(&db, "s1", &profile, &applied).unwrap();
        svc.update(&profile.id, &ProfileInput { prompt_append: "changed".into(), ..profile.input.clone() }).unwrap();
        let entry = svc.list().unwrap().into_iter().find(|e| e.profile.id == profile.id).unwrap();
        assert_eq!((entry.session_count, entry.last_session.as_ref().unwrap().line.as_deref()), (1, Some("Bonjour.")));
        assert_eq!(svc.of_session("s1").unwrap().unwrap().profile_name, "P");
        let reopened = reopen_params(&db, "s1").unwrap();
        assert_eq!(reopened["appendSystemPrompt"].as_str().unwrap().split('\n').next(), Some("Always answer in French."));
        assert_eq!((reopened["disallowedTools"][1].as_str(), reopened["thinking"].as_str()), (Some("mcp__claude_ai_Claude_Docs"), Some("off")));
        assert!(reopen_params(&db, "other").unwrap().is_empty());
    }

    #[test]
    fn a_pause_reaches_new_and_reopened_sessions_and_a_resume_takes_it_back() {
        use crate::connectors::policy::{record_session, selection, set_paused};
        let (_dir, db) = db();
        // Started while Playwright was paused and with Sentry left out for this session only.
        set_paused(&db, "playwright", true).unwrap();
        let chosen = selection(&db, None, None, &["sentry".into()]).unwrap();
        assert_eq!(chosen.off, ["sentry", "playwright"], "a new session is started without both");
        assert_eq!(chosen.own_off(), ["sentry"], "the session remembers only its own choice");
        record_session(&db, "s1", &chosen.own_off(), &chosen.tools_off).unwrap();
        assert_eq!(reopen_params(&db, "s1").unwrap()["deniedMcpServers"], serde_json::json!(["sentry", "playwright"]));
        // Resumed: the reopen gets it back. Paused later: a session that never had it paused loses it at its reopen.
        set_paused(&db, "playwright", false).unwrap();
        assert_eq!(reopen_params(&db, "s1").unwrap()["deniedMcpServers"], serde_json::json!(["sentry"]));
        set_paused(&db, "context7", true).unwrap();
        assert_eq!(reopen_params(&db, "other").unwrap()["deniedMcpServers"], serde_json::json!(["context7"]));
        assert!(set_paused(&db, "cockpit", true).is_err(), "the app's own server is never paused");
        assert_eq!(crate::connectors::policy::paused(&db).unwrap(), ["context7"]);
    }
}
