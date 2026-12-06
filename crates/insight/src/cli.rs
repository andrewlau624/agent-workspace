//! This crate's top-level `cockpit` subcommands. Thin: parse, call a service, print.
use anyhow::Result;
use clap::Subcommand;
use cockpit_core::Db;

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// (not implemented yet)
    Skills,
    /// (not implemented yet)
    Brag,
}

pub fn run(_db: &Db, cmd: Cmd) -> Result<()> {
    anyhow::bail!("{cmd:?} is not implemented yet")
}
