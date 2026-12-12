use cockpit_core::text_enum;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};
use std::collections::BTreeMap;

text_enum!(
    /// Where the Claude CLI keeps a server. `Local`: this project, private to the user. `Project`:
    /// the project's `.mcp.json`. `User`: every project. `Other`: not one of the CLI's three
    /// (a claude.ai connector, a plugin's or a managed server); such a server is not added or removed here.
    ConnectorScope { Local, Project, User, Other }
);

text_enum!(ConnectorHealth { Connected, NeedsAuth, Failed, Pending, NotChecked, Disabled, Unknown });

text_enum!(ConnectorTransport { Stdio, Http, Sse });

text_enum!(
    /// `Mcp`: added with `claude mcp add`. `Cli`: a command-line tool the agent already uses (GitHub through `gh`).
    CatalogKind { Mcp, Cli }
);

/// One line of `claude mcp list`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Connector {
    pub name: String,
    /// The command or URL, with secrets in it masked.
    pub target: String,
    pub transport: ConnectorTransport,
    pub health: ConnectorHealth,
    /// The CLI's own words for the state, e.g. "Connected", "Needs authentication".
    pub status_text: String,
    /// From `claude mcp get`; `None` when the list was asked for without scopes or the lookup failed.
    pub scope: Option<ConnectorScope>,
    /// The CLI's own words for the scope, e.g. "User config (available in all your projects)".
    pub scope_text: Option<String>,
    /// The catalogue entry this server is, when it is a well-known one.
    pub catalog_id: Option<String>,
    /// A server the user added themselves while the claude.ai connector of the same catalogue entry is also listed: that
    /// connector's name. The local one can usually be removed.
    #[serde(default)]
    pub superseded_by: Option<String>,
}

/// `claude mcp get <name>`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConnectorDetail {
    pub name: String,
    pub scope: Option<ConnectorScope>,
    pub scope_text: Option<String>,
    pub health: ConnectorHealth,
    pub status_text: String,
    pub transport: Option<ConnectorTransport>,
    pub command: Option<String>,
    pub args: Option<String>,
    pub url: Option<String>,
    /// Every `Key: value` line the CLI printed, secrets masked, in its order.
    pub fields: Vec<(String, String)>,
    /// What to run in a terminal to sign in (OAuth opens a browser, so the app does not run it itself).
    pub login_command: String,
}

/// What `connector add` takes. Nothing is written by the app: the Claude CLI adds the server.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AddConnector {
    pub name: String,
    pub transport: ConnectorTransport,
    /// The URL (http, sse) or the command to run (stdio).
    pub target: String,
    /// stdio: the command's arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// stdio: environment for the server process.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// http, sse: request headers.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Defaults to `Project` (the project's `.mcp.json`). `User` must be asked for.
    #[serde(default)]
    pub scope: Option<ConnectorScope>,
}

/// What a CLI call changed, in the CLI's own words.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConnectorChange {
    pub name: String,
    pub scope: Option<ConnectorScope>,
    /// The command that ran, for showing to the user.
    pub command: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub kind: CatalogKind,
    pub description: String,
    /// What the agent can do once it is connected.
    pub unlocks: Vec<String>,
    pub transport: Option<ConnectorTransport>,
    pub target: Option<String>,
    pub args: Vec<String>,
    /// The command that sets it up, as the user would type it (project scope).
    pub add_command: String,
    /// What it needs from the user after adding: a sign-in, a token, an app running.
    pub needs: String,
    pub docs_url: String,
    /// The add command was checked against Claude Code's documentation or this machine's own config.
    pub verified: bool,
    /// The name `claude mcp list` gives the claude.ai connector of the same service ("claude.ai Slack"), when claude.ai
    /// has one. With that connector listed, this entry is not suggested, and a local server of it is a duplicate.
    #[serde(default)]
    pub claude_ai_name: Option<String>,
}

/// A catalogue entry with whether the user already has it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CatalogStatus {
    #[serde(flatten)]
    pub entry: CatalogEntry,
    pub installed: bool,
    /// The configured server's name when installed under another name.
    pub installed_as: Option<String>,
}

/// GitHub is connected through the `gh` CLI's own login, not an MCP server.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct GithubConnector {
    /// `gh` is on PATH.
    pub installed: bool,
    pub authenticated: bool,
    /// The active account.
    pub account: Option<String>,
    pub host: Option<String>,
    pub scopes: Vec<String>,
    /// Every signed-in account, the active one first.
    pub accounts: Vec<String>,
    /// What to tell the user when it is not usable, in `gh`'s words; never a token.
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConnectorList {
    pub connectors: Vec<Connector>,
    pub github: GithubConnector,
    /// The well-known connectors, each marked when one of `connectors` (or GitHub) is it.
    #[serde(default)]
    pub catalog: Vec<CatalogStatus>,
    /// The folder the CLI ran in (project and local servers depend on it); `None` = the cockpit home.
    pub cwd: Option<String>,
    pub checked_at: String,
}
