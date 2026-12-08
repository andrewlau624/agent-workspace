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
