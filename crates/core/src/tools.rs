//! The agent tool vocabulary: Claude Code's built-in tools by their current name, the older names
//! they still arrive under, and what each can do. Tool lists handed to the CLI (`--allowedTools`,
//! `--disallowedTools`, a profile's `disallowedTools`) are built from capabilities here, never
//! written out by hand. The TypeScript twin is `app/src/lib/tools.ts`.
use std::fmt;

/// What a tool can do. A read-only run keeps `READ_ONLY` and loses the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Capability {
    /// Reads a file: `Read`.
    Reads,
    /// Finds files or text in them: `Grep`, `Glob`.
    Searches,
    /// Changes files: `Edit`, `Write`, `NotebookEdit`.
    Edits,
    /// Runs commands and follows them: `Bash`, `BashOutput`, `KillShell`.
    Runs,
    /// Reaches the network: `WebFetch`, `WebSearch`.
    Web,
    /// Starts subagents: `Agent`.
    Spawns,
    /// Keeps the session's checklist: `TodoWrite`, `TaskCreate`, `TaskUpdate`.
    Tracks,
    /// Asks the user to approve a plan: `ExitPlanMode`.
    Plans,
    /// Loads a skill: `Skill`.
    Skills,
}

/// What a read-only run may use.
pub const READ_ONLY: &[Capability] = &[Capability::Reads, Capability::Searches];
/// Every capability that changes something or reaches outside the folder.
pub const BEYOND_READS: &[Capability] = &[Capability::Edits, Capability::Runs, Capability::Web, Capability::Spawns];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Builtin {
    Read,
    Grep,
    Glob,
    Edit,
    Write,
    NotebookEdit,
    Bash,
    BashOutput,
    KillShell,
    WebFetch,
    WebSearch,
    Agent,
    TodoWrite,
    TaskCreate,
    TaskUpdate,
    ExitPlanMode,
    Skill,
}

impl Builtin {
    pub const ALL: [Builtin; 17] = [
        Builtin::Read,
        Builtin::Grep,
        Builtin::Glob,
        Builtin::Edit,
        Builtin::Write,
        Builtin::NotebookEdit,
        Builtin::Bash,
        Builtin::BashOutput,
        Builtin::KillShell,
        Builtin::WebFetch,
        Builtin::WebSearch,
        Builtin::Agent,
        Builtin::TodoWrite,
        Builtin::TaskCreate,
        Builtin::TaskUpdate,
        Builtin::ExitPlanMode,
        Builtin::Skill,
    ];

    /// The name Claude Code gives the tool today.
    pub fn name(self) -> &'static str {
        match self {
            Builtin::Read => "Read",
            Builtin::Grep => "Grep",
            Builtin::Glob => "Glob",
            Builtin::Edit => "Edit",
            Builtin::Write => "Write",
            Builtin::NotebookEdit => "NotebookEdit",
            Builtin::Bash => "Bash",
            Builtin::BashOutput => "BashOutput",
            Builtin::KillShell => "KillShell",
            Builtin::WebFetch => "WebFetch",
            Builtin::WebSearch => "WebSearch",
            Builtin::Agent => "Agent",
            Builtin::TodoWrite => "TodoWrite",
            Builtin::TaskCreate => "TaskCreate",
            Builtin::TaskUpdate => "TaskUpdate",
            Builtin::ExitPlanMode => "ExitPlanMode",
            Builtin::Skill => "Skill",
        }
    }

    /// Older names of the same tool, still found in transcripts and understood by older CLIs.
    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            Builtin::Agent => &["Task"],
            Builtin::Edit => &["MultiEdit"],
            Builtin::Read => &["NotebookRead"],
            Builtin::Glob => &["LS"],
            _ => &[],
        }
    }

    pub fn capability(self) -> Capability {
        match self {
            Builtin::Read => Capability::Reads,
            Builtin::Grep | Builtin::Glob => Capability::Searches,
            Builtin::Edit | Builtin::Write | Builtin::NotebookEdit => Capability::Edits,
            Builtin::Bash | Builtin::BashOutput | Builtin::KillShell => Capability::Runs,
            Builtin::WebFetch | Builtin::WebSearch => Capability::Web,
            Builtin::Agent => Capability::Spawns,
            Builtin::TodoWrite | Builtin::TaskCreate | Builtin::TaskUpdate => Capability::Tracks,
            Builtin::ExitPlanMode => Capability::Plans,
            Builtin::Skill => Capability::Skills,
        }
    }

    /// The built-in tool a name (current or older) refers to.
    pub fn from_name(name: &str) -> Option<Builtin> {
        Builtin::ALL.into_iter().find(|b| b.name() == name || b.aliases().contains(&name))
    }
}

/// Any tool name an agent calls: a built-in, a tool of an MCP server, or one this vocabulary does
/// not know yet (kept by name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tool {
    Builtin(Builtin),
    /// `mcp__<server>__<tool>`; `server` is the key Claude Code derived from the server's name.
    Mcp { server: String, tool: String },
    Other(String),
}

impl Tool {
    pub fn parse(name: &str) -> Tool {
        if let Some((server, tool)) = name.strip_prefix("mcp__").and_then(|rest| rest.split_once("__")) {
            return Tool::Mcp { server: server.to_owned(), tool: tool.to_owned() };
        }
        Builtin::from_name(name).map_or_else(|| Tool::Other(name.to_owned()), Tool::Builtin)
    }

    pub fn capability(&self) -> Option<Capability> {
        match self {
            Tool::Builtin(b) => Some(b.capability()),
            Tool::Mcp { .. } | Tool::Other(_) => None,
        }
    }
}

impl fmt::Display for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tool::Builtin(b) => f.write_str(b.name()),
            Tool::Mcp { server, tool } => write!(f, "mcp__{server}__{tool}"),
            Tool::Other(name) => f.write_str(name),
        }
    }
}

/// Every name (current and older) of the built-in tools with these capabilities, for a CLI tool
/// list: denying a tool by every name it has holds on old and new CLIs alike.
pub fn names(capabilities: &[Capability]) -> Vec<String> {
    Builtin::ALL.into_iter().filter(|b| capabilities.contains(&b.capability())).flat_map(|b| std::iter::once(b.name()).chain(b.aliases().iter().copied())).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_resolve_to_one_tool_whatever_name_it_came_under() {
        let cases = [
            ("Agent", Tool::Builtin(Builtin::Agent)),
            ("Task", Tool::Builtin(Builtin::Agent)),
            ("MultiEdit", Tool::Builtin(Builtin::Edit)),
            ("NotebookEdit", Tool::Builtin(Builtin::NotebookEdit)),
            ("mcp__claude_ai_Linear__list_issues", Tool::Mcp { server: "claude_ai_Linear".into(), tool: "list_issues".into() }),
            ("mcp__cockpit__notify", Tool::Mcp { server: "cockpit".into(), tool: "notify".into() }),
            ("mcp__broken", Tool::Other("mcp__broken".into())),
            ("LSP", Tool::Other("LSP".into())),
        ];
        for (name, want) in cases {
            assert_eq!(Tool::parse(name), want, "{name}");
        }
        assert_eq!(Tool::parse("Task").to_string(), "Agent", "an old name prints as the current one");
    }

    #[test]
    fn every_builtin_has_one_name_and_parses_back() {
        for b in Builtin::ALL {
            assert_eq!(Builtin::from_name(b.name()), Some(b));
            for alias in b.aliases() {
                assert_eq!(Builtin::from_name(alias), Some(b));
            }
        }
    }

    #[test]
    fn tool_lists_carry_every_name_of_each_tool() {
        assert_eq!(names(READ_ONLY), ["Read", "NotebookRead", "Grep", "Glob", "LS"]);
        assert_eq!(names(&[Capability::Edits]), ["Edit", "MultiEdit", "Write", "NotebookEdit"]);
        assert_eq!(names(BEYOND_READS), ["Edit", "MultiEdit", "Write", "NotebookEdit", "Bash", "BashOutput", "KillShell", "WebFetch", "WebSearch", "Agent", "Task"]);
    }
}
