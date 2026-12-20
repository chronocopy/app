//! The only code that prints or prompts: parse, run a command, show the result, pick the exit code.

mod args;
pub mod docs;
mod progress;
mod render;

use std::{
    ffi::OsString,
    io::{self, IsTerminal, Write},
    process::ExitCode,
};

use anyhow::{Result, bail};
use chrono::{Local, Utc};
use clap::{CommandFactory, Parser};
use serde::Serialize;

use self::{
    args::{Cli, Command, ConfigCommand, ScheduleCommand},
    render::Text,
};
use crate::{
    commands::{
        backup, check, cleanup, config_check, config_evaluate, config_init, history, init,
        progress::Progress,
        ps, purge, restore, schedule,
        session::{Link, Session},
        status,
    },
    domain::{
        failure::{Code, Failure},
        pattern::Selector,
    },
    infra::{config::Config, config::default_path, interrupt::Interrupt},
};

pub fn run() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().collect();
    let json = arguments.iter().any(|argument| argument == "--json");
    let cli = match Cli::try_parse_from(&arguments) {
        Ok(cli) => cli,
        Err(error) => return usage_error(&error, json),
    };
    let json = cli.json;
    dispatch(cli).map_or_else(|error| show_error(&error, json), ExitCode::from)
}

/// `clap` would exit with 2, which here means "finished with warnings".
fn usage_error(error: &clap::Error, json: bool) -> ExitCode {
    if !error.use_stderr() {
        print(&error.render().to_string());
        return ExitCode::SUCCESS;
    }
    if json {
        let message = error.render().to_string();
        let failure = Failure::new(Code::Usage, message.trim(), "Run `chronocopy help --all`.");
        print_json(&ErrorDocument::from(&failure));
    } else {
        eprint!("{}", error.render());
    }
    ExitCode::from(1)
}

#[derive(Serialize)]
struct ErrorDocument<'a> {
    schema: &'static str,
    code: Code,
    message: &'a str,
    hint: &'a str,
}

impl<'a> From<&'a Failure> for ErrorDocument<'a> {
    fn from(failure: &'a Failure) -> Self {
        Self { schema: "chronocopy.error/1", code: failure.code, message: &failure.message, hint: &failure.hint }
    }
}

fn show_error(error: &anyhow::Error, json: bool) -> ExitCode {
    let failure = match error.downcast_ref::<Failure>() {
        Some(failure) => {
            let causes: String = error.chain().skip(1).map(|cause| format!(": {cause}")).collect();
            Failure { message: format!("{}{causes}", failure.message), ..failure.clone() }
        }
        None => Failure::new(Code::Error, format!("{error:#}"), ""),
    };
    if json {
        print_json(&ErrorDocument::from(&failure));
    } else {
        eprintln!("error: {failure}");
    }
    ExitCode::from(if failure.code == Code::ConfirmationRequired { 4 } else { 1 })
}

fn print(text: &str) {
    // A closed pipe, as in `| head`, is not an error worth reporting.
    let _ = io::stdout().write_all(text.as_bytes());
}

fn print_json(document: &impl Serialize) {
    if let Ok(mut text) = serde_json::to_string_pretty(document) {
        text.push('\n');
        print(&text);
    }
}

#[derive(Serialize)]
struct Document<'a, T: Serialize> {
    schema: &'static str,
    #[serde(flatten)]
    report: &'a T,
}

fn emit(report: &impl Text, json: bool) -> u8 {
    if json {
        print_json(&Document { schema: report.schema(), report });
    } else {
        print(&report.text());
    }
    report.warnings().iter().for_each(|warning| eprintln!("warning: {warning}"));
    report.exit_code()
}

struct Context {
    config: Config,
    no_mount: bool,
    interrupt: Interrupt,
    progress: Progress,
}

impl Context {
    fn showing_progress(mut self, wanted: bool) -> Self {
        if wanted {
            self.progress = progress::on_stderr();
        }
        self
    }

    /// Runs a command with the repository open, and always disconnects afterwards.
    fn with_session<T>(self, command: impl FnOnce(&Session) -> Result<T>) -> Result<T> {
        let mut session = Session::open(self.config, self.no_mount, self.interrupt)?;
        session.progress = self.progress;
        let result = command(&session);
        warn(session.close());
        result
    }
}

fn warn(warning: Option<String>) {
    warning.iter().for_each(|warning| eprintln!("warning: {warning}"));
}

fn needs_terminal(command: &str) -> Failure {
    Failure::new(
        Code::ConfirmationRequired,
        format!("{command} needs confirmation and there is no terminal to ask on"),
        "Look at the list with --dry-run, then add --yes.",
    )
}

/// Shows what `purge` is about to delete and asks for the word `purge`.
fn confirm_purge(report: &purge::PurgeReport, yes: bool) -> Result<()> {
    if yes {
        return Ok(());
    }
    if !io::stdin().is_terminal() {
        bail!(needs_terminal("purge"));
    }
    eprint!("{}", report.text());
    report.warnings.iter().for_each(|warning| eprintln!("warning: {warning}"));
    eprint!("Type `purge` to confirm, or press Enter to cancel: ");
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if answer.trim() != "purge" {
        bail!(Failure::new(Code::ConfirmationRequired, "purge cancelled, nothing was deleted", ""));
    }
    Ok(())
}

fn help(all: bool, path: &[String]) -> Result<u8> {
    if all {
        print(&docs::all_help());
        return Ok(0);
    }
    let mut command = Cli::command();
    command.build();
    let mut found = &mut command;
    for name in path {
        let Some(next) = found.find_subcommand_mut(name) else {
            bail!(Failure::new(Code::Usage, format!("there is no command {name}"), "Run `chronocopy help --all`."));
        };
        found = next;
    }
    print(&found.render_long_help().to_string());
    Ok(0)
}

fn dispatch(cli: Cli) -> Result<u8> {
    let Cli { config, no_mount, json, command } = cli;
    match &command {
        Command::LlmGuide => {
            print(&docs::llms_full());
            return Ok(0);
        }
        Command::Help { all, command } => return help(*all, command),
        _ => {}
    }

    if let Command::Backup { timestamp: true, .. } = command {
        // On stderr, so that `--json` still prints one document; before anything can fail.
        eprintln!("--- {}", Local::now().format("%Y-%m-%d %H:%M:%S"));
    }

    let path = match config {
        Some(path) => path,
        None => default_path()?,
    };
    // Runs before the config is loaded: there may be none yet.
    if let Command::Config(ConfigCommand::Init) = command {
        return Ok(emit(&config_init::run(&path)?, json));
    }
    if let Command::Schedule(ScheduleCommand::Uninstall) = command {
        return Ok(emit(&schedule::uninstall()?, json));
    }
    if let Command::Schedule(ScheduleCommand::Status) = command {
        return Ok(emit(&schedule::status()?, json));
    }
    // Lists what runs here even without a config, so it loads it itself.
    if let Command::Ps = command {
        let config = Config::load(&path).inspect(|config| warn(config.warning.clone()));
        let interrupt = Interrupt::install()?;
        return Ok(emit(&ps::run(config, no_mount, &interrupt, Utc::now())?, json));
    }
    let config = Config::load(&path)?;
    warn(config.warning.clone());
    let interrupt = Interrupt::install()?;
    let context = Context { config, no_mount, interrupt, progress: Progress::default() };
    let now = Utc::now();

    Ok(match command {
        Command::Backup { dry_run, options, break_lock, progress, .. } => {
            let options = backup::Options { dry_run, rehash: options.rehash, strict: options.strict, break_lock, now };
            let context = context.showing_progress(progress && !dry_run);
            emit(&context.with_session(|s| backup::run(s, options))?, json)
        }
        Command::Diff(options) => {
            let options = backup::Options {
                dry_run: true,
                rehash: options.rehash,
                strict: options.strict,
                break_lock: false,
                now,
            };
            emit(&context.with_session(|s| backup::run(s, options))?, json)
        }
        Command::Status => emit(&context.with_session(|s| status::run(s, now))?, json),
        Command::Check { quick, progress } => {
            emit(&context.showing_progress(progress).with_session(|s| check::run(s, quick))?, json)
        }
        Command::Cleanup { keep_days, dry_run, yes, break_lock } => {
            if !dry_run && !yes && !io::stdin().is_terminal() {
                bail!(needs_terminal("cleanup"));
            }
            let options = cleanup::Options { keep_days, dry_run, break_lock, now };
            emit(&context.with_session(|s| cleanup::run(s, options))?, json)
        }
        Command::Purge { patterns, exclude, dry_run, yes, break_lock } => {
            let options = purge::Options { selector: Selector::new(&patterns, &exclude)?, dry_run, break_lock };
            let report = context.with_session(|s| purge::run(s, options, |preview| confirm_purge(preview, yes)))?;
            emit(&report, json)
        }
        Command::List => emit(&context.with_session(history::list)?, json),
        Command::Ls { date, version, deleted, files } => {
            let selector = Selector::new(&files.patterns, &files.exclude)?;
            let options = history::LsOptions { date, version, deleted, selector };
            emit(&context.with_session(|s| history::ls(s, &options))?, json)
        }
        Command::Versions { all, since, patterns, exclude } => {
            let selector = Selector::new(&patterns, &exclude)?;
            let options = history::VersionsOptions { selector, all, since };
            emit(&context.with_session(|s| history::versions(s, &options))?, json)
        }
        Command::Restore { date, version, deleted, to, overwrite, dry_run, progress, files } => {
            let selector = Selector::new(&files.patterns, &files.exclude)?;
            let options = restore::Options { date, version, deleted, to, selector, overwrite, dry_run };
            let context = context.showing_progress(progress && !dry_run);
            emit(&context.with_session(|s| restore::run(s, &options))?, json)
        }
        Command::Init => {
            let link = Link::open(&context.config, context.no_mount, &context.interrupt)?;
            let report = init::run(&link, now);
            warn(link.close());
            emit(&report?, json)
        }
        Command::Schedule(ScheduleCommand::Install { every, dry_run }) => {
            let options = schedule::Options { config: path, no_mount, every, dry_run };
            emit(&schedule::install(&options)?, json)
        }
        Command::Config(ConfigCommand::Check { connect }) => {
            let Context { config, no_mount, interrupt, .. } = &context;
            emit(&config_check::run(config, connect, *no_mount, interrupt)?, json)
        }
        Command::Config(ConfigCommand::Evaluate) => emit(&config_evaluate::run(&context.config), json),
        Command::LlmGuide
        | Command::Help { .. }
        | Command::Ps
        | Command::Config(ConfigCommand::Init)
        | Command::Schedule(ScheduleCommand::Uninstall | ScheduleCommand::Status) => 0,
    })
}
