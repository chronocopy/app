//! Questions to the person at the terminal, and the refusal to ask when there is none.

use std::io::{self, IsTerminal};

use anyhow::{Result, bail};

use super::{render::Text, warn_line};
use crate::{
    commands::purge::PurgeReport,
    domain::failure::{Code, Failure},
};

fn needs_terminal(command: &str) -> Failure {
    Failure::new(
        Code::ConfirmationRequired,
        format!("{command} needs confirmation and there is no terminal to ask on"),
        "Look at the list with --dry-run, then add --yes.",
    )
}

/// `cleanup` and `compress` never ask, but they do not delete without `--yes` when nobody could have seen
/// the list.
pub fn unattended(command: &str, dry_run: bool, yes: bool) -> Result<()> {
    if !dry_run && !yes && !io::stdin().is_terminal() {
        bail!(needs_terminal(command));
    }
    Ok(())
}

/// Shows what `purge` is about to delete and asks for the word `purge`.
pub fn purge(report: &PurgeReport, yes: bool) -> Result<()> {
    if yes {
        return Ok(());
    }
    if !io::stdin().is_terminal() {
        bail!(needs_terminal("purge"));
    }
    eprint!("{}", report.text());
    report.warnings.iter().for_each(|warning| warn_line(warning));
    eprint!("Type `purge` to confirm, or press Enter to cancel: ");
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if answer.trim() != "purge" {
        bail!(Failure::new(Code::ConfirmationRequired, "purge cancelled, nothing was deleted", ""));
    }
    Ok(())
}
