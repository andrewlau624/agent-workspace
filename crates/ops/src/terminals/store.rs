use anyhow::Result;
use cockpit_core::Db;
use rusqlite::{params, OptionalExtension};

/// `terminal_commands`: the command last run in each repo's terminals.
pub struct TerminalCommandStore<'a> {
    pub db: &'a Db,
}

impl TerminalCommandStore<'_> {
    pub fn get(&self, repo: &str) -> Result<Option<String>> {
        Ok(self.db.conn()?.query_row("SELECT command FROM terminal_commands WHERE repo = ?1", [repo], |r| r.get(0)).optional()?)
    }

    pub fn set(&self, repo: &str, command: &str) -> Result<()> {
        self.db.conn()?.execute(
            "INSERT INTO terminal_commands (repo, command, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(repo) DO UPDATE SET command = excluded.command, updated_at = excluded.updated_at",
            params![repo, command, cockpit_core::now()],
        )?;
        Ok(())
    }
}
