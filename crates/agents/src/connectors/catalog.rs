//! Well-known connectors and the command each needs. Adding one runs the Claude CLI; nothing here edits a config file.
use super::types::{CatalogEntry, CatalogKind, ConnectorTransport};

fn http(id: &str, name: &str, url: &str, description: &str, unlocks: &[&str], needs: &str, docs_url: &str, verified: bool) -> CatalogEntry {
    CatalogEntry {
        id: id.into(),
        name: name.into(),
        kind: CatalogKind::Mcp,
        description: description.into(),
        unlocks: unlocks.iter().map(|u| (*u).to_owned()).collect(),
        transport: Some(ConnectorTransport::Http),
        target: Some(url.into()),
        args: vec![],
        add_command: format!("claude mcp add --scope project --transport http {id} {url}"),
        needs: needs.into(),
        docs_url: docs_url.into(),
        verified,
        claude_ai_name: None,
    }
}

fn stdio(id: &str, name: &str, command: &str, args: &[&str], description: &str, unlocks: &[&str], needs: &str, docs_url: &str, verified: bool) -> CatalogEntry {
    CatalogEntry {
        id: id.into(),
        name: name.into(),
        kind: CatalogKind::Mcp,
        description: description.into(),
        unlocks: unlocks.iter().map(|u| (*u).to_owned()).collect(),
        transport: Some(ConnectorTransport::Stdio),
        target: Some(command.into()),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        add_command: format!("claude mcp add --scope project {id} -- {command} {}", args.join(" ")),
        needs: needs.into(),
        docs_url: docs_url.into(),
        verified,
        claude_ai_name: None,
    }
}

const SIGN_IN: &str = "Sign in once after adding: Sign in on its row in Settings → Connectors, or `/mcp` inside a session.";

/// The entry with the name its claude.ai connector is listed under (`claude mcp list`, seen on this machine for Linear and
/// Notion; Slack's from the claude.ai connector directory).
fn on_claude_ai(entry: CatalogEntry, name: &str) -> CatalogEntry {
    CatalogEntry { claude_ai_name: Some(name.to_owned()), ..entry }
}

pub fn catalog() -> Vec<CatalogEntry> {
    vec![
        CatalogEntry {
            id: "github".into(),
            name: "GitHub".into(),
            kind: CatalogKind::Cli,
            description: "Pull requests, issues, checks and reviews through the gh CLI you are already signed in to.".into(),
            unlocks: vec!["Open and update pull requests".into(), "Read issues, reviews and CI results".into(), "The app's own GitHub polling".into()],
            transport: None,
            target: None,
            args: vec![],
            add_command: "gh auth login".into(),
            needs: "The gh CLI, signed in (`gh auth login`). No MCP server is added.".into(),
            docs_url: "https://cli.github.com/manual/gh_auth_login".into(),
            verified: true,
            claude_ai_name: None,
        },
        on_claude_ai(http("linear", "Linear", "https://mcp.linear.app/mcp", "Issues, projects and cycles in Linear.", &["Read and search issues", "Create and update issues", "Comment and change status"], SIGN_IN, "https://linear.app/docs/mcp", false), "claude.ai Linear"),
        on_claude_ai(http("slack", "Slack", "https://mcp.slack.com/mcp", "Search and read Slack, and post messages.", &["Search messages and channels", "Read threads", "Draft and send messages"], "A Slack workspace that allows the Slack MCP server; sign in after adding.", "https://docs.slack.dev/ai/mcp-server", false), "claude.ai Slack"),
        http("sentry", "Sentry", "https://mcp.sentry.dev/mcp", "Errors, issues and traces from Sentry.", &["Look up an error and its stack trace", "Search issues by project", "Read traces and releases"], SIGN_IN, "https://docs.sentry.io/product/sentry-mcp/", true),
        stdio(
            "playwright",
            "Playwright",
            "npx",
            &["-y", "@playwright/mcp@latest"],
            "Drives a real browser: open pages, click, type, take screenshots.",
            &["Test a web app end to end", "Take screenshots of a page", "Read the console and network of a page"],
            "Node.js 18 or later. The first run downloads the package.",
            "https://github.com/microsoft/playwright-mcp",
            true,
        ),
        stdio(
            "context7",
            "Context7",
            "npx",
            &["-y", "@upstash/context7-mcp"],
            "Current documentation and examples for libraries and frameworks.",
            &["Look up a library's current API", "Find version-specific examples"],
            "Node.js. Works without an account; an API key raises the rate limit.",
            "https://github.com/upstash/context7",
            true,
        ),
        http("figma", "Figma", "https://mcp.figma.com/mcp", "Designs, components and variables from Figma files.", &["Read a frame's layout and styles", "Pull design tokens and components", "Turn a design into code"], SIGN_IN, "https://developers.figma.com/docs/figma-mcp-server/", false),
        on_claude_ai(http("notion", "Notion", "https://mcp.notion.com/mcp", "Pages and databases in Notion.", &["Search and read pages", "Create and update pages", "Query databases"], SIGN_IN, "https://developers.notion.com/docs/mcp", true), "claude.ai Notion"),
    ]
}
