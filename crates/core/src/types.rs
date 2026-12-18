//! Enums stored as text in SQLite and sent to the UI. `Display`/`FromStr` give the stored form.
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

/// Declares an enum stored as snake_case text in SQLite and JSON. The calling crate needs serde, strum and rusqlite.
#[macro_export]
macro_rules! text_enum {
    ($(#[$m:meta])* $name:ident { $($v:ident),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Display, EnumString)]
        #[serde(rename_all = "snake_case")]
        #[strum(serialize_all = "snake_case")]
        pub enum $name { $($v),+ }

        impl rusqlite::types::ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
                Ok(rusqlite::types::ToSqlOutput::from(self.to_string()))
            }
        }
        impl rusqlite::types::FromSql for $name {
            fn column_result(v: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
                v.as_str()?.parse().map_err(|e: strum::ParseError| rusqlite::types::FromSqlError::Other(Box::new(e)))
            }
        }
    };
}

text_enum!(Harness { ClaudeCode, Opencode, Codex });

impl Harness {
    /// The product name, for messages and cards.
    pub fn label(self) -> &'static str {
        match self {
            Harness::ClaudeCode => "Claude Code",
            Harness::Opencode => "OpenCode",
            Harness::Codex => "Codex",
        }
    }
}
text_enum!(
    /// Where a session was started.
    SessionOrigin { App, Terminal, Workflow }
);
text_enum!(
    /// What started a session, for the user to read and filter by (`sessions.started_by`). Unlike `SessionOrigin`
    /// (who hosts its process), it names the source: `User` the composer, `Project` a project's Start or intent,
    /// `Cli` `cockpit sessions start`, `Child` another session's `spawn_session` (the parent is `parent_session_id`),
    /// `Fork` the user's fork, `Automation` a workflow run, `Terminal` a session the user ran in a terminal, adopted
    /// from its hooks. Sessions recorded before it was kept have none.
    StartedBy { User, Project, Cli, Child, Fork, Automation, Terminal }
);
text_enum!(
    /// Who archived a session (`sessions.archived_by`): `User` put it away, `Rule` is the chat tidy sweep
    /// (`cockpit_ops::chat_tidy`). Only a `Rule` archive is undone on its own (a linked PR reopens, the user sends to it).
    ArchivedBy { User, Rule }
);
text_enum!(
    /// Why a rule archived a session (`sessions.archive_reason`): `MergedUntouched` its pull requests are done, at
    /// least one merged, and the user never wrote to it; `FinishedStale` it finished and has had no activity for the
    /// set number of days (`chats.archive_after_days`).
    ArchiveReason { MergedUntouched, FinishedStale }
);
text_enum!(
    /// Why the app closed a resting session's process to save memory (`sessions.sleep_cause`): it rested past the
    /// idle-close setting (`Idle`), or more sessions were live than the cap allows (`Cap`). It reopens on the next send.
    SleepCause { Idle, Cap }
);

impl SessionOrigin {
    /// What a session first seen from this origin (a hook, a workflow run, the app's events) was started by.
    /// `None` for `App`: the launcher writes what started the sessions the app hosts.
    pub fn started_by(self) -> Option<StartedBy> {
        match self {
            SessionOrigin::App => None,
            SessionOrigin::Terminal => Some(StartedBy::Terminal),
            SessionOrigin::Workflow => Some(StartedBy::Automation),
        }
    }
}
text_enum!(
    /// `Background`: the turn ended but subagents or background tasks it started still run (`sessions.background_tasks`).
    SessionState { Working, Waiting, Background, Idle, Done, Failed }
);
text_enum!(
    /// Why a session stopped on its own (`cockpit_core::lifecycle`). `AppStopped`: the app quit or crashed while it worked.
    StopCause { UserInterrupt, TurnFailed, RateLimited, ProcessLost, AppStopped }
);
text_enum!(WorkItemSource { Github, Manual });
text_enum!(WorkspaceKind { Worktree, Folder, None });
text_enum!(InboxKind { Question, Permission, Decision, Learning, Notice, Digest });
text_enum!(InboxState { Open, Answered, Dismissed });
text_enum!(
    /// How much an agent's `notify` matters (`payload.level` of its notice).
    NotifyLevel { Info, Success, Warning, Error }
);
