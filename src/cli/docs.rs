//! Documentation generated from the code, so that it cannot drift from the binary.
//! `tests/docs.rs` keeps the committed copies current.

use clap::CommandFactory;
use schemars::schema_for;

use super::args::Cli;
use crate::{
    commands::{
        Report,
        backup::BackupReport,
        changes::ChangesReport,
        check::CheckReport,
        cleanup::CleanupReport,
        compress::CompressReport,
        config_check::ConfigReport,
        config_evaluate::EvaluateReport,
        config_init::ConfigInitReport,
        config_open::{ConfigEditReport, ConfigPathReport},
        history::{HostsReport, ListReport, LsReport, VersionsReport},
        init::InitReport,
        ps::PsReport,
        purge::PurgeReport,
        restore::RestoreReport,
        schedule::{ScheduleInstallReport, ScheduleLogReport, ScheduleStatusReport, ScheduleUninstallReport},
        speedtest::SpeedtestReport,
        status::StatusReport,
    },
    domain::failure::Exit,
    infra::config::{ConfigFile, EXAMPLE},
};

const SUMMARY: &str = "chronocopy is a command-line tool for macOS that backs up chosen folders to a NAS share, \
copies only what changed, and restores any file, folder or whole backup as it was at a past date.";

const SAFETY: &str = "\
- Only `cleanup`, `compress` and `purge` delete anything on the NAS. Run them with `--dry-run --json` first, show the
  result to the person, and only then repeat with `--yes`.
- `schedule install --maintain` makes the scheduled runs `compress` and `cleanup` without asking. Use it only if the
  person asked for that.
- `restore` writes only into its `--to` folder and never touches the originals, so it needs no confirmation.
- Without a terminal chronocopy never prompts: it exits with code 4 and names the flag to add.
";

/// The table in `llms-full.txt`, built from `Exit` so that it cannot differ from the binary.
fn exit_codes() -> String {
    let rows: String = Exit::ALL.iter().map(|exit| format!("| {} | {} |\n", exit.code(), exit.meaning())).collect();
    format!("| Code | Meaning |\n| --- | --- |\n{rows}")
}

const RECIPES: &str = include_str!("../../docs/recipes.md");

/// Every command with its help, `config check` included.
fn commands() -> Vec<(String, String)> {
    fn walk(command: &mut clap::Command, name: String, out: &mut Vec<(String, String)>) {
        out.push((name.clone(), command.render_long_help().to_string()));
        for sub in command.get_subcommands_mut() {
            let name = format!("{name} {}", sub.get_name());
            walk(sub, name, out);
        }
    }
    let mut root = Cli::command();
    root.build();
    let mut out = Vec::new();
    walk(&mut root, "chronocopy".into(), &mut out);
    out
}

fn tidy(help: &str) -> String {
    help.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim_end().to_string()
}

pub fn all_help() -> String {
    commands().iter().map(|(name, help)| format!("=== {name} ===\n\n{}\n\n", tidy(help))).collect()
}

pub fn commands_md() -> String {
    let sections: String =
        commands().iter().map(|(name, help)| format!("## `{name}`\n\n```text\n{}\n```\n\n", tidy(help))).collect();
    format!(
        "# Commands\n\nThis page lists every command that chronocopy offers, together with the same help text that \
         you get in the terminal when you run `chronocopy help <command>`.\n\n{sections}"
    )
}

fn json_block(value: &impl serde::Serialize) -> String {
    format!("```json\n{}\n```\n", serde_json::to_string_pretty(value).unwrap_or_default())
}

pub fn config_md() -> String {
    format!(
        "# Config file\n\nchronocopy looks for its config file at `~/.config/chronocopy/config.toml` unless you point \
         it somewhere else. In that file you should set either `repo` or an `[smb]` section, but never both of them. \
         The patterns follow the style of `.gitignore`, so a pattern without a `/` matches at any depth, a leading \
         `/` anchors it to the top of the source folder, a `*` never crosses a `/`, and whenever an include and an \
         exclude both match, the exclude wins. A source with `gitignore = true` also skips what the `.gitignore` \
         files inside it ignore, except for what its `gitignore_keep` patterns name.\n\n## Example\n\n```toml\n{EXAMPLE}```\n\n\
         ## Schema\n\n{}",
        json_block(&schema_for!(ConfigFile))
    )
}

fn document<T: Report>() -> String {
    format!("## `{}`\n\n{}\n", T::SCHEMA, json_block(&schema_for!(T)))
}

fn documents() -> String {
    [
        document::<BackupReport>(),
        document::<StatusReport>(),
        document::<CheckReport>(),
        document::<CleanupReport>(),
        document::<CompressReport>(),
        document::<PurgeReport>(),
        document::<ListReport>(),
        document::<LsReport>(),
        document::<VersionsReport>(),
        document::<ChangesReport>(),
        document::<RestoreReport>(),
        document::<PsReport>(),
        document::<InitReport>(),
        document::<HostsReport>(),
        document::<SpeedtestReport>(),
        document::<ConfigReport>(),
        document::<ConfigInitReport>(),
        document::<ConfigPathReport>(),
        document::<ConfigEditReport>(),
        document::<EvaluateReport>(),
        document::<ScheduleInstallReport>(),
        document::<ScheduleUninstallReport>(),
        document::<ScheduleStatusReport>(),
        document::<ScheduleLogReport>(),
    ]
    .join("\n")
}

pub fn json_md() -> String {
    format!(
        "# JSON output\n\nWhen you add `--json` to a command, it prints a single document on stdout, while warnings \
         and progress information go to stderr. Every document carries a `schema` field that tells you what kind of \
         document it is, and within one schema version fields are only ever added. Sizes are given in bytes, and \
         times are written in ISO 8601 format including the offset.\n\nThe `diff` command prints the same document \
         as `backup` does, but with the schema `chronocopy.diff/1`. When something goes wrong, you receive an error \
         document of the form `{{\"schema\": \"chronocopy.error/1\", \"code\", \"message\", \"hint\"}}`.\n\n{}",
        documents()
    )
}

pub fn llms_txt() -> String {
    format!(
        "# chronocopy\n\n> {SUMMARY}\n\nSafety rules:\n\n{SAFETY}\n## Docs\n\n\
         - [Commands](docs/commands.md): every command and flag\n\
         - [Config](docs/config.md): the config file and its schema\n\
         - [JSON output](docs/json.md): the schema of every `--json` document\n\
         - [Recipes](docs/recipes.md): set up, restore, inspect, free space, check health, what is not backed up, errors\n\n\
         ## Optional\n\n- [Full reference](llms-full.txt): all of the above in one file\n"
    )
}

/// What `llm-guide` prints: everything an agent needs to run commands, the ones it needs most first. The
/// JSON formats are longer than all of it together, so they are asked for with `--json-formats`.
pub fn llm_guide() -> String {
    format!(
        "# chronocopy: full reference\n\n> {SUMMARY}\n\n## Safety rules\n\n{SAFETY}\n## Exit codes\n\n{}\n\
         The formats of the `--json` documents are printed by `chronocopy llm-guide --json-formats`.\n\n\
         {RECIPES}\n{}\n{}",
        exit_codes(),
        commands_md(),
        config_md()
    )
}

pub fn llms_full() -> String {
    format!("{}\n{}", llm_guide(), json_md())
}
