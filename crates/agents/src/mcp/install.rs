//! `cockpit mcp install --dry-run`: prints what registers the MCP server with each harness.
//! It only prints. The lead applies it: this project never edits `~/.claude`, OpenCode or Codex config itself.
use std::path::Path;

/// The commands and config for every harness, for the given `cockpit` binary.
/// Syntax checked on 2026-12-06 against `claude mcp add --help` (2.1.337) and `opencode2 mcp add --help`,
/// and on 2026-12-08 against `codex mcp add --help` (codex-cli 0.142.5).
pub fn instructions(cockpit_exe: &Path) -> String {
    let exe = cockpit_exe.display();
    let opencode_config = serde_json::to_string_pretty(&serde_json::json!({
        "mcp": { "cockpit": { "type": "local", "command": [cockpit_exe, "mcp"], "enabled": true } }
    }))
    .expect("static JSON");
    format!(
        "# Claude Code (all projects):
claude mcp add --scope user --transport stdio cockpit -- {exe} mcp

# Check it:
claude mcp get cockpit

# OpenCode (global config), either with the CLI:
opencode mcp add --global cockpit -- {exe} mcp
# (on this machine the CLI is ~/.opencode/bin/opencode2)

# or by merging this into ~/.config/opencode/opencode.jsonc:
{opencode_config}

# Codex (~/.codex/config.toml):
codex mcp add cockpit -- {exe} mcp

# Sessions the app starts get COCKPIT_SESSION_ID in their environment. Terminal sessions are
# matched to the session the hooks last saw working in the same project directory.
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_every_harness_with_the_binary_path() {
        let text = instructions(Path::new("/opt/cockpit/bin/cockpit"));
        assert!(text.contains("claude mcp add --scope user --transport stdio cockpit -- /opt/cockpit/bin/cockpit mcp"));
        assert!(text.contains("opencode mcp add --global cockpit -- /opt/cockpit/bin/cockpit mcp"));
        assert!(text.contains(r#""type": "local""#) && text.contains(r#""/opt/cockpit/bin/cockpit""#));
        assert!(text.contains("codex mcp add cockpit -- /opt/cockpit/bin/cockpit mcp"));
    }
}
