//! `chronocopy ui`: a full-screen window over the same commands, in the manner of lazygit.

mod app;
mod draw;
mod tree;
mod worker;

use std::{
    io::{self, IsTerminal},
    sync::mpsc::TryRecvError,
    time::Duration,
};

use anyhow::{Result, bail};
use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event, KeyEventKind},
};

use self::{
    app::{App, Effect, Job, Pane},
    worker::Worker,
};
use super::{
    render::{self, Text},
    warn_line,
};
use crate::{
    commands::{Report, schedule},
    domain::failure::{Code, Exit, Failure},
    infra::{
        config::{Config, Location},
        interrupt::Interrupt,
    },
};

/// How long to wait for a key before looking at what the worker has sent.
const TICK: Duration = Duration::from_millis(50);
/// Scheduled runs shown in `Log & check`.
const LOG_RUNS: usize = 20;

pub fn require_terminal(json: bool) -> Result<()> {
    if json || !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        bail!(Failure::new(
            Code::Usage,
            "ui needs a terminal and prints no JSON",
            "Scripts and agents use the other commands; see `chronocopy help --all`.",
        ));
    }
    Ok(())
}

/// The scheduler and the log of its runs, which need neither the NAS nor the worker.
fn read_log() -> Pane {
    let read = || -> Result<Pane> {
        let status = schedule::status()?;
        let log = schedule::log(&schedule::LogOptions { count: Some(LOG_RUNS), failed: false })?;
        let warnings = [status.warnings(), log.warnings()].concat();
        // The state goes last, where the view opens.
        Ok(Pane::new(&format!("{}\n{}", log.text(), status.text()), &warnings))
    };
    let pane =
        read().unwrap_or_else(|error| Pane::new(&format!("error: {}", render::safe(&format!("{error:#}"))), &[]));
    // The newest run is at the end.
    pane.at_end()
}

/// Carries out what the state asks for. Returns `false` to quit.
fn perform(app: &mut App, worker: &Worker, effect: Effect) -> Result<bool> {
    match effect {
        Effect::Run(job, interrupt) => worker.run(job, interrupt)?,
        Effect::ReadLog => app.log = read_log(),
        Effect::Quit => return Ok(false),
    }
    Ok(true)
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App, worker: &Worker, signals: &Interrupt) -> Result<()> {
    if let Some(effect) = app.start(Job::Load) {
        perform(app, worker, effect)?;
    }
    loop {
        app.sync_tree();
        app.sync_versions();
        terminal.draw(|frame| draw::draw(frame, app))?;

        // Every key that is waiting is taken before drawing again, so holding one down does not lag.
        let mut wait = TICK;
        while event::poll(wait)? {
            wait = Duration::ZERO;
            if let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
                && let Some(effect) = app.on_key(key)
                && !perform(app, worker, effect)?
            {
                return Ok(());
            }
        }
        loop {
            match worker.replies.try_recv() {
                Ok(reply) => {
                    if let Some(effect) = app.on_reply(reply) {
                        perform(app, worker, effect)?;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => bail!("the worker stopped unexpectedly"),
            }
        }
        // `kill` and a closed terminal end the window the same way `q` does.
        if signals.check().is_err() {
            app.cancel();
            return Ok(());
        }
    }
}

pub fn run(config: Config, no_mount: bool, signals: &Interrupt) -> Result<Exit> {
    let mut app = App::new(config.warning.clone().unwrap_or_default());
    let smb = matches!(config.location, Location::Smb(_));
    let mut terminal = ratatui::try_init()?;
    let worker = Worker::start(config, no_mount);
    let result = event_loop(&mut terminal, &mut app, &worker, signals);
    ratatui::restore();

    // Said after the window is gone, because disconnecting can take a while.
    if app.running.is_some() {
        app.cancel();
        eprintln!("Stopping after the current file…");
    } else if smb {
        eprintln!("Disconnecting…");
    }
    if let Some(warning) = worker.finish() {
        warn_line(&warning);
    }
    result.map(|()| Exit::Success)
}
