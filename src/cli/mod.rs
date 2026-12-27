//! The only code that prints or prompts: parse, run a command, show the result, pick the exit code.

mod args;
mod confirm;
pub mod docs;
mod follow;
mod progress;
mod render;
mod tui;

use std::{
    ffi::OsString,
    io::{self, Write},
    path::Path,
    process::ExitCode,
    rc::Rc,
};

use anyhow::{Result, bail};
use chrono::{DateTime, Local, Utc};
use clap::{CommandFactory, Parser};
use clap_complete::Shell;
use serde::Serialize;

use self::{
    args::{BackupArgs, Cli, Command, ConfigCommand, HostArgs, RepoCommand, ScheduleCommand},
    render::Text,
};
use crate::{
    commands::{
        backup, changes, check, cleanup, compress, config_check, config_evaluate, config_init, config_open, history,
        init, maintain,
        progress::Progress,
        ps, purge, restore, schedule,
        session::{Link, Notifier, Session, quiet},
        speedtest, status,
    },
    domain::{
        failure::{Code, Exit, Failure},
        pattern::Selector,
        schedule::Hour,
        types::HostName,
    },
    infra::{
        config::{Config, Location, default_path, expand},
        interrupt::Interrupt,
    },
};

pub fn run() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().collect();
    let json = arguments.iter().any(|argument| argument == "--json");
    let cli = match Cli::try_parse_from(&arguments) {
        Ok(cli) => cli,
        Err(error) => return usage_error(&error, json),
    };
    let json = cli.json;
    dispatch(cli).map_or_else(|error| show_error(&error, json), |exit| ExitCode::from(exit.code()))
}

/// `clap` would exit with 2, which here means "finished with warnings".
fn usage_error(error: &clap::Error, json: bool) -> ExitCode {
    if !error.use_stderr() {
        print(&error.render().to_string());
        return ExitCode::from(Exit::Success.code());
    }
    if json {
        let message = error.render().to_string();
        let failure = Failure::new(Code::Usage, message.trim(), "Run `chronocopy help --all`.");
        print_json(&ErrorDocument::from(&failure));
    } else {
        eprint!("{}", error.render());
    }
    ExitCode::from(Exit::Error.code())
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
    let failure = Failure::of(error);
    if json {
        print_json(&ErrorDocument::from(&failure));
    } else {
        eprintln!("error: {}", render::safe(&failure.to_string()));
    }
    ExitCode::from(failure.code.exit().code())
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

fn emit(report: &impl Text, json: bool) -> Exit {
    if json {
        print_json(&Document { schema: report.schema(), report });
    } else {
        print(&report.text());
    }
    report.warnings().iter().for_each(|warning| warn_line(warning));
    report.exit_code()
}

struct Context {
    config: Config,
    no_mount: bool,
    interrupt: Interrupt,
    progress: Progress,
    notify: Notifier,
    /// `--host`, on the commands that read one.
    host: Option<HostName>,
}

impl Context {
    fn showing_progress(mut self, wanted: bool) -> Self {
        if wanted {
            self.progress = progress::on_stderr();
        }
        self
    }

    fn on_host(mut self, args: HostArgs) -> Self {
        self.host = args.host;
        self
    }

    /// The files that `patterns` pick, which may be real paths inside the configured sources.
    fn selector(&self, patterns: &[String], excludes: &[String]) -> Result<Selector> {
        let sources: Vec<_> =
            self.config.sources.iter().map(|source| (source.name.as_str(), source.path.to_string_lossy())).collect();
        let sources: Vec<_> = sources.iter().map(|(name, path)| (*name, path.as_ref())).collect();
        Selector::within(patterns, excludes, &sources, &expand("~")?.to_string_lossy())
    }

    /// Runs a command with the repository open, and always disconnects afterwards.
    fn with_session<T>(self, command: impl FnOnce(&Session) -> Result<T>) -> Result<T> {
        let notify = &*self.notify;
        let mut session = Session::open(self.config, self.no_mount, self.interrupt, notify)?;
        session.progress = self.progress;
        let switched = self.host.map_or(Ok(()), |host| session.switch_host(host));
        let result = switched.and_then(|()| command(&session));
        warn(session.close(notify));
        result
    }
}

/// Prints the steps of the connection on stderr, if the config asks for it with `[smb] verbose`.
fn notifier(config: &Config) -> Notifier {
    match &config.location {
        Location::Smb(smb) if smb.verbose => Rc::new(|notice| {
            eprintln!("{} smb: {}", Local::now().format("%H:%M:%S"), render::safe(&render::notice(notice)));
        }),
        _ => quiet(),
    }
}

fn warn(warning: Option<String>) {
    warning.iter().for_each(|warning| warn_line(warning));
}

/// One line on stderr. Warnings carry file names, so control characters are shown as `?`.
fn warn_line(warning: &str) {
    eprintln!("warning: {}", render::safe(warning));
}

fn completions(shell: Shell) -> String {
    // Into memory first: `clap_complete` panics on a failed write, such as into a closed pipe.
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut Cli::command(), "chronocopy", &mut script);
    String::from_utf8_lossy(&script).into_owned()
}

fn help(all: bool, path: &[String]) -> Result<Exit> {
    if all {
        print(&docs::all_help());
        return Ok(Exit::Success);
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
    Ok(Exit::Success)
}

fn backup_options(args: &BackupArgs, dry_run: bool, break_lock: bool, now: DateTime<Utc>) -> backup::Options {
    backup::Options { dry_run, rehash: args.rehash, strict: args.strict, break_lock, now }
}

fn dispatch(cli: Cli) -> Result<Exit> {
    let Cli { config, no_mount, json, command, .. } = cli;
    match &command {
        Command::LlmGuide { json_formats } => {
            print(&if *json_formats { docs::json_md() } else { docs::llm_guide() });
            return Ok(Exit::Success);
        }
        Command::Completions { shell } => {
            print(&completions(*shell));
            return Ok(Exit::Success);
        }
        Command::Help { all, command } => return help(*all, command),
        // Before the config, so that a script learns at once that this is not for it.
        Command::Ui => tui::require_terminal(json)?,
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
    if let Some(code) = without_repository(&command, &path, no_mount, json) {
        return code;
    }
    let config = Config::load(&path)?;
    warn(config.warning.clone());
    let interrupt = Interrupt::install()?;
    let notify = notifier(&config);
    let context = Context { config, no_mount, interrupt, progress: Progress::default(), notify, host: None };
    with_repository(command, context, &path, json)
}

/// Reports the backup first, so that it is in the log even if the upkeep after it fails. The line that
/// says a step is done is written only once it is, so that a failed one runs again next time.
fn backup_and_maintain(session: &Session, options: backup::Options, from: Hour, now: DateTime<Utc>) -> Result<Exit> {
    let mut exit = emit(&backup::run(session, options)?, false);
    for upkeep in maintain::due(&session.config, from, now)? {
        let done = match maintain::run(session, upkeep, now)? {
            maintain::Outcome::Compressed(report) => emit(&report, false),
            maintain::Outcome::CleanedUp(report) => emit(&report, false),
            maintain::Outcome::Deferred(warning) => {
                warn_line(&warning);
                exit = Exit::Warnings;
                continue;
            }
        };
        eprintln!("{}", upkeep.done());
        if done != Exit::Success {
            exit = done;
        }
    }
    Ok(exit)
}

/// The log needs no config. With `--follow` it keeps going after the runs are shown, from where the file
/// ended before they were read, so that nothing in between is lost.
fn schedule_log(count: Option<usize>, failed: bool, follow: bool, json: bool) -> Result<Exit> {
    if follow && json {
        bail!(Failure::new(Code::Usage, "--follow cannot print a JSON document", "Leave out --json or --follow."));
    }
    let tail = follow.then(schedule::tail).transpose()?;
    let exit = emit(&schedule::log(&schedule::LogOptions { count, failed })?, json);
    tail.map(follow::run).transpose()?;
    Ok(exit)
}

/// The commands that run before a config is loaded, or without one: there may be none yet.
fn without_repository(command: &Command, path: &Path, no_mount: bool, json: bool) -> Option<Result<Exit>> {
    Some(match command {
        Command::Config(ConfigCommand::Init) => config_init::run(path).map(|report| emit(&report, json)),
        Command::Config(ConfigCommand::Path) => config_open::path(path).map(|report| emit(&report, json)),
        Command::Config(ConfigCommand::Edit { editor }) => {
            config_open::edit(path, editor.as_deref()).map(|report| emit(&report, json))
        }
        Command::Config(ConfigCommand::Reveal) => config_open::reveal(path).map(|report| emit(&report, json)),
        Command::Schedule(ScheduleCommand::Uninstall) => schedule::uninstall().map(|report| emit(&report, json)),
        Command::Schedule(ScheduleCommand::Status) => schedule::status().map(|report| emit(&report, json)),
        Command::Schedule(ScheduleCommand::Log { runs, all, failed, follow }) => {
            schedule_log(if *all { None } else { Some(runs.unwrap_or(5)) }, *failed, *follow, json)
        }
        // Lists what runs here even without a config, so it loads it itself.
        Command::Ps => {
            let config = Config::load(path).inspect(|config| warn(config.warning.clone()));
            let notify = config.as_ref().map_or_else(|_| quiet(), notifier);
            Interrupt::install()
                .and_then(|interrupt| ps::run(config, no_mount, &interrupt, &*notify, Utc::now()))
                .map(|report| emit(&report, json))
        }
        _ => return None,
    })
}

fn with_repository(command: Command, context: Context, path: &Path, json: bool) -> Result<Exit> {
    let now = Utc::now();
    Ok(match command {
        Command::Backup { dry_run, options, break_lock, no_progress, timestamp, maintain } => {
            if maintain.is_some() && json {
                let hint = "Leave out --json or --maintain.";
                bail!(Failure::new(Code::Usage, "--maintain prints more than one JSON document", hint));
            }
            let options = backup_options(&options, dry_run, break_lock, now);
            // `--timestamp` marks a run for a log file, which should not get a line per file.
            let context = context.showing_progress(!(no_progress || timestamp || dry_run || json));
            if let Some(from) = maintain {
                context.with_session(|s| backup_and_maintain(s, options, from, now))?
            } else {
                emit(&context.with_session(|s| backup::run(s, options))?, json)
            }
        }
        Command::Diff(options) => {
            let options = backup_options(&options, true, false, now);
            emit(&context.with_session(|s| backup::run(s, options))?, json)
        }
        Command::Status { max_age } => emit(&context.with_session(|s| status::run(s, now, max_age))?, json),
        Command::Check { quick, repair, break_lock, no_progress } => {
            let options = check::Options { quick, repair, break_lock };
            emit(&context.showing_progress(!(no_progress || json)).with_session(|s| check::run(s, options))?, json)
        }
        Command::Cleanup { keep_days, dry_run, yes, sweep, break_lock } => {
            confirm::unattended("cleanup", dry_run, yes)?;
            let options = cleanup::Options { keep_days, dry_run, break_lock, sweep, now };
            emit(&context.with_session(|s| cleanup::run(s, options))?, json)
        }
        Command::Compress { after_days, dry_run, yes, break_lock } => {
            confirm::unattended("compress", dry_run, yes)?;
            let options = compress::Options { after_days, dry_run, break_lock, now };
            emit(&context.with_session(|s| compress::run(s, options))?, json)
        }
        Command::Purge { patterns, exclude, dry_run, yes, break_lock } => {
            let options = purge::Options { selector: context.selector(&patterns, &exclude)?, dry_run, break_lock };
            let report = context.with_session(|s| purge::run(s, options, |preview| confirm::purge(preview, yes)))?;
            emit(&report, json)
        }
        Command::Snapshots { host, max_age } => {
            emit(&context.on_host(host).with_session(|s| history::list(s, now, max_age))?, json)
        }
        Command::Ls { host, state, level, files } => {
            let selector = context.selector(&files.patterns, &files.exclude)?;
            let (date, version, deleted) = (state.date, state.version, state.deleted);
            let options = history::LsOptions { date, version, deleted, level, selector };
            emit(&context.on_host(host).with_session(|s| history::ls(s, &options))?, json)
        }
        Command::Versions { host, all, since, patterns, exclude } => {
            let selector = context.selector(&patterns, &exclude)?;
            let options = history::VersionsOptions { selector, all, since };
            emit(&context.on_host(host).with_session(|s| history::versions(s, &options))?, json)
        }
        Command::Changes { host, from, to, files } => {
            let selector = context.selector(&files.patterns, &files.exclude)?;
            let options = changes::Options { from, to, selector };
            emit(&context.on_host(host).with_session(|s| changes::run(s, &options))?, json)
        }
        Command::Restore { host, state, to, overwrite, dry_run, no_progress, files } => {
            let selector = context.selector(&files.patterns, &files.exclude)?;
            let (date, version, deleted) = (state.date, state.version, state.deleted);
            let options = restore::Options { date, version, deleted, to, selector, overwrite, dry_run };
            let context = context.showing_progress(!(no_progress || dry_run || json)).on_host(host);
            emit(&context.with_session(|s| restore::run(s, &options))?, json)
        }
        Command::Repo(RepoCommand::Init) => {
            let notify = &*context.notify;
            let link = Link::open(&context.config, context.no_mount, &context.interrupt, notify)?;
            let report = init::run(&link, now);
            warn(link.close(notify));
            emit(&report?, json)
        }
        Command::Repo(RepoCommand::Hosts) => emit(&context.with_session(history::hosts)?, json),
        Command::Repo(RepoCommand::Speedtest { size, count, break_lock, no_progress }) => {
            let options = speedtest::Options { size, rounds: count, break_lock, now };
            let context = context.showing_progress(!(no_progress || json));
            emit(&context.with_session(|s| speedtest::run(s, options))?, json)
        }
        Command::Schedule(ScheduleCommand::Install { every, maintain, dry_run }) => {
            let (config, no_mount) = (path.to_path_buf(), context.no_mount);
            let options = schedule::Options { config, no_mount, every, maintain, dry_run };
            emit(&schedule::install(&options, &context.config)?, json)
        }
        Command::Config(ConfigCommand::Check { connect }) => {
            let Context { config, no_mount, interrupt, notify, .. } = &context;
            emit(&config_check::run(config, connect, *no_mount, interrupt, &**notify)?, json)
        }
        Command::Config(ConfigCommand::Evaluate { level }) => emit(&config_evaluate::run(&context.config, level), json),
        Command::Ui => tui::run(context.config, context.no_mount, &context.interrupt)?,
        Command::LlmGuide { .. }
        | Command::Completions { .. }
        | Command::Help { .. }
        | Command::Ps
        | Command::Config(
            ConfigCommand::Init | ConfigCommand::Path | ConfigCommand::Edit { .. } | ConfigCommand::Reveal,
        )
        | Command::Schedule(ScheduleCommand::Uninstall | ScheduleCommand::Status | ScheduleCommand::Log { .. }) => {
            Exit::Success
        }
    })
}
