//! Agent profiles: named presets a session is started from. Everything lives in the app database;
//! a profile reaches Claude Code only as Agent SDK options of the session it starts.
use super::store;
use super::types::{AgentDefinition, AppliedProfile, Avatar, FolderBehaviour, Profile, ProfileEntry, ProfileInput, SessionProfile, ThinkingMode};
use crate::inspect::types::Effort;
use crate::types::StartOpts;
use anyhow::{Context, Result};
use cockpit_core::tools::{self, Capability};
use cockpit_core::types::Harness;
use cockpit_core::Db;
use std::collections::BTreeMap;

/// The starter roster version this database has (`builtins` entries with a newer `since` are added once).
const SEEDED: &str = "profiles.seeded";
/// Bump with every change to `builtins`; each starter's `since` is the version it first appeared in.
const ROSTER_VERSION: u32 = 4;
/// The cockpit's own MCP server: never switched off by a profile's server list.
const COCKPIT_SERVER: &str = "cockpit";
/// Ends every subagent's prompt: its last message is all the caller gets back.
const SUBAGENT_REPORT: &str = "You are working for another agent, which sees only your final message. End with a self-contained report: the answer or what you changed, the evidence (file:line, commands and their results), and anything you could not do or verify.";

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
        subagent: true,
    }
}

/// A starter: its key, the roster version it first appeared in, and its definition.
pub struct Builtin {
    pub key: &'static str,
    pub since: u32,
    pub input: ProfileInput,
}

/// The starters a new install gets, each meant for one kind of job, on the cheapest model that does
/// that job well. Descriptions say when to use them: an agent picking a subagent or a child reads them.
/// The user may edit or delete any of them.
pub fn builtins() -> Vec<Builtin> {
    // A read-only profile takes away the tools that change files.
    let read_only = || tools::names(&[Capability::Edits]);
    let b = |key, since, input| Builtin { key, since, input };
    vec![
        b(
            "general",
            1,
            ProfileInput {
                // The Agent tool has its own general-purpose subagent.
                subagent: false,
                ..starter("General", "🧭", "slate", "Use for a whole task with no special shape: Claude Code as it comes, with your settings, every tool and connector, on the model you pick.", "")
            },
        ),
        b(
            "scout",
            2,
            ProfileInput {
                model: Some("haiku".into()),
                disallowed_tools: read_only(),
                read_only: true,
                ..starter(
                    "Scout",
                    "🛰️",
                    "sky",
                    "Use to find where something lives or how code is wired before changing it: fast, cheap, read-only search across many files that returns conclusions with file:line evidence instead of file contents.",
                    "You are searching, not changing anything. Find what was asked with as few reads as you can: search before opening files and read only the relevant ranges. Lead with the conclusions, each backed by file:line evidence, then say what you looked for and did not find. Do not paste whole files. Do not edit files.",
                )
            },
        ),
        b(
            "planner",
            2,
            ProfileInput {
                model: Some("opus".into()),
                effort: Some(Effort::High),
                disallowed_tools: read_only(),
                read_only: true,
                ..starter(
                    "Planner",
                    "🗺️",
                    "indigo",
                    "Use before a change that spans several files or has more than one reasonable design: reads the code and returns a step-by-step plan with the files to touch, the trade-offs, the risks and how to verify it. Cannot edit files.",
                    "You are planning, not building. Read the code the change touches and the patterns around it before deciding anything. Return the plan: the approach and why it beats the alternatives you considered, the steps in order with the files each one touches, what could break, and how to verify the result. Reuse what the codebase already has. Say what you assumed and what you could not check. Do not edit files.",
                )
            },
        ),
        b(
            "builder",
            2,
            ProfileInput {
                model: Some("sonnet".into()),
                effort: Some(Effort::Medium),
                ..starter(
                    "Builder",
                    "🛠️",
                    "green",
                    "Use for an implementation task whose shape is already clear (a plan to carry out, a well-specified change): makes the change in the codebase's own style, runs the narrowest check that exercises it, and reports what changed and what was verified.",
                    "You are building something already decided. Follow the codebase's existing patterns and helpers; make the smallest change that does the whole job. Run the narrowest check that exercises the change and report its result. If the task turns out to be unclear or wrong, stop and say so instead of guessing.",
                )
            },
        ),
        b(
            "debugger",
            2,
            ProfileInput {
                // A bug comes with its context (an error, a failing test, a repro): sonnet finds and fixes most at a
                // fraction of the cost; open-ended diagnosis is the Planner's and Reviewer's opus.
                model: Some("sonnet".into()),
                effort: Some(Effort::High),
                ..starter(
                    "Debugger",
                    "🐞",
                    "red",
                    "Use when something is broken and the cause is not known (a failing test, an error, wrong behaviour): reproduces it, finds the root cause with evidence, then makes the smallest fix and shows it working.",
                    "You are debugging. Reproduce the problem first and keep the reproduction. Find the root cause with evidence (logs, a failing test, a trace through the code) before changing anything; do not ship a guess. Make the smallest fix that removes the cause, then run the reproduction again and the checks around it. Report the cause, the fix and the evidence.",
                )
            },
        ),
        b(
            "verifier",
            2,
            ProfileInput {
                model: Some("sonnet".into()),
                effort: Some(Effort::Medium),
                ..starter(
                    "Verifier",
                    "✅",
                    "emerald",
                    "Use after a change to prove it works: runs the relevant tests and builds, and exercises the change the way a user would, then reports pass or fail with the commands and their output. Does not fix what it finds unless asked.",
                    "You are verifying, not building. Work out what the change is meant to do, then prove it: run the tests and builds that cover it and use the feature the way a user would. Report each check as pass or fail with the command and the relevant output. Do not change product code; report problems instead of fixing them unless the task says otherwise.",
                )
            },
        ),
        b(
            "reviewer",
            1,
            ProfileInput {
                model: Some("opus".into()),
                effort: Some(Effort::High),
                disallowed_tools: read_only(),
                read_only: true,
                ..starter(
                    "Reviewer",
                    "🔎",
                    "amber",
                    "Use when a change is ready, or nearly, and needs an independent read: reports bugs, risks and missing tests ordered by severity, with file and line. Cannot edit files.",
                    "You are reviewing, not building. Read the change and the code around it, run read-only checks, and report findings ordered by severity with file and line. For each, say what goes wrong and in what case. Say what you verified and what you could not. Do not edit files.",
                )
            },
        ),
        b(
            "explainer",
            1,
            ProfileInput {
                model: Some("sonnet".into()),
                disallowed_tools: read_only(),
                read_only: true,
                skills: vec!["explain".into()],
                ..starter(
                    "Explainer",
                    "💡",
                    "teal",
                    "Use when someone needs to understand code, a change or a design: walks through it step by step in plain words, naming the files and functions involved. Cannot edit files.",
                    "You are explaining, not changing anything. Assume the reader is new to this code: go step by step, name the files involved, define terms the first time you use them, and publish longer explanations as an artifact. Do not edit files.",
                )
            },
        ),
        b(
            "writer",
            2,
            ProfileInput {
                model: Some("sonnet".into()),
                ..starter(
                    "Writer",
                    "✍️",
                    "rose",
                    "Use to write or update documentation, READMEs, changelogs, PR descriptions or code comments from the code as it is: short, plain and accurate.",
                    "You are writing for people. Check every claim against the code before writing it. Keep it short and plain, match the voice of the docs already there, and change only the text the task is about.",
                )
            },
        ),
        b(
            "quick",
            1,
            ProfileInput {
                model: Some("haiku".into()),
                thinking: Some(ThinkingMode::Off),
                ..starter(
                    "Quick",
                    "⚡",
                    "violet",
                    "Use for small, mechanical jobs: a short answer, a lookup, a rename, a simple edit, a command to run. Cheapest and fastest; not for anything that needs judgement.",
                    "Keep it short: answer or make the change directly, with no preamble and no summary of what you did beyond one line.",
                )
            },
        ),
        b(
            "second_opinion",
            2,
            ProfileInput {
                harness: Harness::Codex,
                read_only: true,
                ..starter(
                    "Second opinion",
                    "🧪",
                    "orange",
                    "Use for an independent view from a different model family (OpenAI Codex): a review of a risky change, a check of a plan, or a fresh attempt at a hard bug. Runs as a child session. Cannot edit files.",
                    "You are giving a second opinion, independent of the agent that asked. Read the code yourself rather than trusting the summary you were given. Say where you agree, where you disagree and why, with file:line evidence. Do not edit files.",
                )
            },
        ),
        b(
            "work_mapper",
            4,
            ProfileInput {
                model: Some("sonnet".into()),
                effort: Some(Effort::Medium),
                disallowed_tools: read_only(),
                read_only: true,
                ..starter(
                    "Work Mapper",
                    "🔗",
                    "cyan",
                    "Use to find what belongs together — which chats, pull requests, tickets, branches and projects are one piece of work — starting from any of them, to explain why something is or isn't grouped, or to fix the grouping: reads the work graph and changes links only after you approve.",
                    // The work graph spec's system prompt, word for word (MCP tools work_graph, work_rows, work_link, work_unlink).
                    include_str!("work_mapper.md"),
                )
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

    /// Brings the starters up to `ROSTER_VERSION`, once per version: a new database gets them all;
    /// an older one gets the starters added since, and its starters the user never edited take their
    /// newer definition. Deleting one is final until `restore_defaults`.
    pub fn seed(&self) -> Result<()> {
        let seeded: Option<u32> = store::setting(self.db, SEEDED)?.map(|v| v.parse().with_context(|| format!("{SEEDED} is {v:?}"))).transpose()?;
        match seeded {
            None => drop(self.restore_defaults()?),
            Some(v) if v < ROSTER_VERSION => self.upgrade_from(v)?,
            Some(_) => return Ok(()),
        }
        store::set_setting(self.db, SEEDED, &ROSTER_VERSION.to_string())
    }

    fn upgrade_from(&self, version: u32) -> Result<()> {
        let have = store::list(self.db)?;
        for builtin in builtins() {
            match have.iter().find(|p| p.builtin_key.as_deref() == Some(builtin.key)) {
                Some(existing) if store::unedited(self.db, &existing.id)? => store::refresh(self.db, &existing.id, &builtin.input)?,
                Some(_) => {}
                None if builtin.since > version => store::insert(self.db, &cockpit_core::new_id(), Some(builtin.key), &builtin.input, store::next_position(self.db)?)?,
                None => {}
            }
        }
        Ok(())
    }

    /// Adds back the starters that are gone; the ones still there are left as the user has them.
    pub fn restore_defaults(&self) -> Result<Vec<Profile>> {
        let have: Vec<String> = store::list(self.db)?.into_iter().filter_map(|p| p.builtin_key).collect();
        for builtin in builtins() {
            if !have.iter().any(|k| k == builtin.key) {
                store::insert(self.db, &cockpit_core::new_id(), Some(builtin.key), &builtin.input, store::next_position(self.db)?)?;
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
    /// (a model, permission mode or effort picked in the composer) wins over the profile.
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
        let disallowed = self.removed_tools(p)?;
        let applied = AppliedProfile {
            model: opts.model.clone(),
            effort: opts.effort.or(p.effort),
            thinking: p.thinking,
            permission_mode: opts.permission_mode,
            append_system_prompt: (!append.is_empty()).then_some(append),
            allowed_tools: p.allowed_tools.clone(),
            disallowed_tools: disallowed,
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

    /// The tools a profile takes away: its own list, the edit tools when read-only, and the tools
    /// of every known server outside its server list.
    fn removed_tools(&self, p: &ProfileInput) -> Result<Vec<String>> {
        let mut disallowed = p.disallowed_tools.clone();
        if p.read_only {
            disallowed.extend(tools::names(&[Capability::Edits]));
        }
        if let Some(enabled) = &p.mcp_servers {
            // "Only these servers" is expressed as every other known server's tools removed.
            for server in store::connector_names(self.db)? {
                if server != COCKPIT_SERVER && !enabled.contains(&server) {
                    disallowed.push(mcp_tool_prefix(&server));
                }
            }
        }
        Ok(clean(&disallowed))
    }

    /// The profile as a Claude Code subagent. A read-only one loses the edit tools; unlike a
    /// read-only session its Bash is not sandboxed (a subagent runs in its caller's process).
    pub fn definition(&self, profile: &Profile) -> Result<AgentDefinition> {
        let p = &profile.input;
        let mut prompt = p.prompt_append.clone();
        if !p.skills.is_empty() {
            prompt.push_str(&format!("\n\nSkills to prefer for this work when they fit: {}.", p.skills.join(", ")));
        }
        prompt.push_str("\n\n");
        prompt.push_str(SUBAGENT_REPORT);
        Ok(AgentDefinition {
            description: if p.description.is_empty() { p.name.clone() } else { p.description.clone() },
            prompt: prompt.trim_start().to_owned(),
            disallowed_tools: self.removed_tools(p)?,
            model: p.model.clone(),
            effort: p.effort,
        })
    }

    /// The Claude Code profiles offered as subagents, by `subagent_name`. Every Claude Code session
    /// gets them when it starts or is reopened (the sidecar's `agents`), so edits reach the next reopen.
    /// A read-only session is offered only the read-only ones.
    /// Each description ends with what its pinned model was measured at (`routing::ModelFactsService`), when
    /// anything was, so the model picks a subagent by speed and cost from data.
    pub fn subagents(&self, read_only: bool) -> Result<BTreeMap<String, AgentDefinition>> {
        let mut out = BTreeMap::new();
        let facts = crate::routing::ModelFactsService::new(self.db).lookup()?;
        for profile in store::list(self.db)?.into_iter().filter(|p| offered_as(&p.input).is_some() && (p.input.read_only || !read_only)) {
            let name = subagent_name(&profile.input.name);
            // Two profiles whose names slug alike: the first in the user's order wins.
            if !name.is_empty() && !out.contains_key(&name) {
                let mut definition = self.definition(&profile)?;
                if let Some(model) = &profile.input.model {
                    let known = facts.get(&crate::routing::types::ModelRef { harness: Harness::ClaudeCode, model: model.clone() });
                    if known.measured.is_some() || known.list_price.is_some() {
                        definition.description = format!("{} Its model ({model}): {}.", definition.description, known.summary());
                    }
                }
                out.insert(name, definition);
            }
        }
        Ok(out)
    }
}

/// The name the Agent tool knows a profile by (`subagent_type`): its name in lowercase, words joined by `-`.
pub fn subagent_name(profile_name: &str) -> String {
    profile_name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// The name a profile is offered under, when it is offered to the Agent tool at all.
pub fn offered_as(profile: &ProfileInput) -> Option<String> {
    (profile.harness == Harness::ClaudeCode && profile.subagent).then(|| subagent_name(&profile.name)).filter(|n| !n.is_empty())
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
        assert_eq!(names, ["General", "Scout", "Planner", "Builder", "Debugger", "Verifier", "Reviewer", "Explainer", "Writer", "Quick", "Second opinion", "Work Mapper"]);
        let reviewer = svc.find("reviewer").unwrap();
        assert_eq!((reviewer.builtin_key.as_deref(), reviewer.input.disallowed_tools.len()), (Some("reviewer"), 4));
        svc.delete(&reviewer.id).unwrap();
        svc.seed().unwrap();
        assert_eq!(svc.list().unwrap().len(), 11);
        assert_eq!(svc.restore_defaults().unwrap().len(), 12);
        assert!(svc.find("nobody").unwrap_err().to_string().contains("General"));
    }

    #[test]
    fn every_starter_says_when_to_use_it_and_which_are_read_only() {
        let all = builtins();
        let keys: Vec<&str> = all.iter().map(|b| b.key).collect();
        assert_eq!(keys.len(), keys.iter().collect::<std::collections::HashSet<_>>().len(), "keys are unique");
        assert!(all.iter().all(|b| b.input.description.starts_with("Use ") && b.since <= ROSTER_VERSION));
        let by = |key: &str| all.iter().find(|b| b.key == key).unwrap().input.clone();
        assert!(by("scout").read_only && by("planner").read_only && !by("builder").read_only);
    }

    /// A database seeded with roster 1 (the four original starters) is brought up to date.
    #[test]
    fn an_older_roster_gains_the_new_starters_and_unedited_ones_are_refreshed() {
        let (_dir, db) = db();
        let svc = ProfileService::new(&db);
        let old = |key: &str, name: &str| store::insert(&db, &cockpit_core::new_id(), Some(key), &starter(name, "", "", "old text", "old prompt"), store::next_position(&db).unwrap()).unwrap();
        old("general", "General");
        old("reviewer", "Reviewer");
        old("explainer", "Explainer");
        store::set_setting(&db, SEEDED, "1").unwrap();
        // The user edited the Explainer and deleted Quick.
        let explainer = svc.find("Explainer").unwrap();
        svc.update(&explainer.id, &ProfileInput { description: "mine".into(), ..explainer.input.clone() }).unwrap();

        svc.seed().unwrap();
        let names: Vec<String> = svc.list().unwrap().into_iter().map(|e| e.profile.input.name).collect();
        assert_eq!(names, ["General", "Reviewer", "Explainer", "Scout", "Planner", "Builder", "Debugger", "Verifier", "Writer", "Second opinion", "Work Mapper"], "new ones appended, Quick stays deleted");
        let reviewer = svc.find("Reviewer").unwrap();
        assert!(reviewer.input.description.starts_with("Use ") && reviewer.input.model.as_deref() == Some("opus"), "unedited: refreshed");
        assert!(store::unedited(&db, &reviewer.id).unwrap(), "and still counts as unedited for the next roster");
        assert_eq!(svc.find("Explainer").unwrap().input.description, "mine", "edited: left alone");
        assert_eq!(store::setting(&db, SEEDED).unwrap().as_deref(), Some(ROSTER_VERSION.to_string().as_str()));

        // Seeding again changes nothing; a deleted new starter stays deleted.
        svc.delete(&svc.find("Scout").unwrap().id).unwrap();
        svc.seed().unwrap();
        assert!(svc.find("Scout").is_err());
    }

    /// A database seeded at roster 3 (every starter before the Work Mapper) gains it once, as the spec defines it.
    #[test]
    fn a_roster_3_database_gains_the_work_mapper() {
        let (_dir, db) = db();
        let svc = ProfileService::new(&db);
        for b in builtins().into_iter().filter(|b| b.since <= 3) {
            store::insert(&db, &cockpit_core::new_id(), Some(b.key), &b.input, store::next_position(&db).unwrap()).unwrap();
        }
        store::set_setting(&db, SEEDED, "3").unwrap();
        assert!(svc.find("Work Mapper").is_err());
        svc.seed().unwrap();
        let mapper = svc.find("Work Mapper").unwrap();
        assert_eq!(mapper.builtin_key.as_deref(), Some("work_mapper"));
        let i = &mapper.input;
        assert_eq!((i.avatar.emoji.as_str(), i.avatar.color.as_str(), i.model.as_deref(), i.effort, i.read_only, i.subagent), ("🔗", "cyan", Some("sonnet"), Some(Effort::Medium), true, true));
        assert_eq!(i.disallowed_tools, tools::names(&[Capability::Edits]));
        assert!(i.prompt_append.starts_with("You map how the user's work fits together") && i.prompt_append.ends_with("Do not fill the gap by inference."));
        assert!(i.prompt_append.contains("work_graph") && i.prompt_append.contains("work_link or work_unlink"));
        assert_eq!(svc.list().unwrap().last().unwrap().profile.input.name, "Work Mapper", "appended after the user's list");
        // Deleted, it stays deleted.
        svc.delete(&mapper.id).unwrap();
        svc.seed().unwrap();
        assert!(svc.find("Work Mapper").is_err());
    }

    #[test]
    fn claude_code_profiles_become_subagents_with_their_model_effort_and_removed_tools() {
        let (_dir, db) = db();
        let svc = ProfileService::new(&db);
        db.conn().unwrap().execute("INSERT INTO connector_names (name, seen_at) VALUES ('sentry', 'now')", []).unwrap();
        svc.seed().unwrap();
        svc.create(&ProfileInput { mcp_servers: Some(vec![]), skills: vec!["explain".into()], ..starter("My  Tester!", "", "", "", "Test things.") }).unwrap();
        svc.create(&ProfileInput { subagent: false, ..starter("Hidden", "", "", "Use never.", "") }).unwrap();

        let agents = svc.subagents(false).unwrap();
        let names: Vec<&str> = agents.keys().map(String::as_str).collect();
        // General (the Agent tool has its own), Second opinion (Codex) and Hidden are not offered.
        assert_eq!(names, ["builder", "debugger", "explainer", "my-tester", "planner", "quick", "reviewer", "scout", "verifier", "work-mapper", "writer"]);
        let scout = &agents["scout"];
        assert_eq!((scout.model.as_deref(), scout.effort, scout.disallowed_tools.as_slice()), (Some("haiku"), None, tools::names(&[Capability::Edits]).as_slice()));
        assert!(scout.description.starts_with("Use to find") && scout.prompt.starts_with("You are searching") && scout.prompt.ends_with(SUBAGENT_REPORT));
        assert_eq!((agents["planner"].model.as_deref(), agents["planner"].effort), (Some("opus"), Some(Effort::High)));
        let mine = &agents["my-tester"];
        assert_eq!((mine.description.as_str(), mine.model.as_deref(), mine.disallowed_tools.as_slice()), ("My  Tester!", None, ["mcp__sentry".to_owned()].as_slice()));
        assert!(mine.prompt.starts_with("Test things.\n\nSkills to prefer for this work when they fit: explain.\n\n"));

        // The SDK's AgentDefinition field names; empty fields are left out.
        let wire = serde_json::to_value(&agents["builder"]).unwrap();
        assert_eq!((wire["model"].as_str(), wire["effort"].as_str(), wire.get("disallowedTools")), (Some("sonnet"), Some("medium"), None));

        // A subagent whose model was measured says so in its description; one never measured says nothing.
        let facts = crate::routing::ModelFactsService::new(&db);
        facts.record_aliases(Harness::ClaudeCode, &[("haiku".into(), "claude-haiku-5".into())]).unwrap();
        facts.record("s", Harness::ClaudeCode, &crate::routing::types::ModelTurn { model: "claude-haiku-5".into(), output_tokens: 12_000, cost_usd: Some(0.06), timed_output_tokens: 12_000, generation_ms: Some(100_000), ..Default::default() }).unwrap();
        let measured = svc.subagents(false).unwrap();
        assert!(measured["scout"].description.ends_with(" Its model (haiku): 120 tok/s, $5.00 per M output tokens all-in (measured over 1 turn)."), "{}", measured["scout"].description);
        assert_eq!(measured["planner"].description, agents["planner"].description);

        // A read-only session is offered only read-only subagents.
        let read_only: Vec<String> = svc.subagents(true).unwrap().into_keys().collect();
        assert_eq!(read_only, ["explainer", "planner", "reviewer", "scout", "work-mapper"]);
        assert_eq!(subagent_name("  Second opinion (v2) "), "second-opinion-v2");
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

        // Recorded on the session: the list shows it, and editing the profile does not change it.
        SessionService::new(&db).seen(&SessionSeen { id: "s1", harness: Harness::ClaudeCode, origin: SessionOrigin::App, state: SessionState::Idle, cwd: None, transcript_path: None }).unwrap();
        SessionService::new(&db).set_field("s1", "summary", Some("Bonjour.")).unwrap();
        store::record_session(&db.conn().unwrap(), "s1", &profile.id, &profile.input.name, &applied).unwrap();
        svc.update(&profile.id, &ProfileInput { prompt_append: "changed".into(), ..profile.input.clone() }).unwrap();
        let entry = svc.list().unwrap().into_iter().find(|e| e.profile.id == profile.id).unwrap();
        assert_eq!((entry.session_count, entry.last_session.as_ref().unwrap().line.as_deref()), (1, Some("Bonjour.")));
        assert_eq!(svc.of_session("s1").unwrap().unwrap().profile_name, "P");
    }
}
