//! One thread that owns the connection: it runs the jobs it is sent, one at a time, with the same command
//! code as the command line.

use std::{
    rc::Rc,
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};

use anyhow::{Result, anyhow};
use chrono::Utc;

use super::app::{Job, Reply, Restore};
use crate::{
    cli::{
        progress,
        render::{self, Text},
    },
    commands::{
        backup, check, restore,
        session::{Notifier, Session},
        status,
    },
    domain::{
        dates::DateSpec,
        failure::{Code, Failure},
        pattern::Selector,
    },
    infra::{config::Config, interrupt::Interrupt, repo::Repo},
};

pub struct Worker {
    requests: Sender<(Job, Interrupt)>,
    pub replies: Receiver<Reply>,
    /// Ends with what went wrong while disconnecting.
    thread: JoinHandle<Option<String>>,
}

impl Worker {
    pub fn start(config: Config, no_mount: bool) -> Self {
        let (requests, jobs) = mpsc::channel();
        let (sender, replies) = mpsc::channel();
        let thread = thread::spawn(move || serve(&config, no_mount, &jobs, &sender));
        Self { requests, replies, thread }
    }

    pub fn run(&self, job: Job, interrupt: Interrupt) -> Result<()> {
        self.requests.send((job, interrupt)).map_err(|_| anyhow!("the worker has stopped"))
    }

    /// Waits for the running job, disconnects, and returns a warning if that did not work.
    pub fn finish(self) -> Option<String> {
        drop(self.requests);
        self.thread.join().unwrap_or_else(|_| Some("the worker failed, so the share may still be mounted".into()))
    }
}

fn serve(
    config: &Config,
    no_mount: bool,
    jobs: &Receiver<(Job, Interrupt)>,
    replies: &Sender<Reply>,
) -> Option<String> {
    let notices = replies.clone();
    let notify: Notifier = Rc::new(move |notice| {
        // Nobody listens once the window is closed, and that is fine.
        let _ = notices.send(Reply::Notice(render::notice(notice)));
    });
    let mut session = None;
    for (job, interrupt) in jobs {
        let reply = perform(config, no_mount, &mut session, job, interrupt, replies, &notify);
        // If the repository cannot be opened any more, the share is gone and the next job connects again.
        if reply.is_err()
            && session.as_ref().is_some_and(|session: &Session| Repo::open(session.repo.root()).is_err())
            && let Some(warning) = session.take().and_then(|session| session.close(&*notify))
        {
            let _ = replies.send(Reply::Notice(warning));
        }
        let reply = reply.unwrap_or_else(|error| failed(&error));
        let _ = replies.send(reply);
    }
    session.and_then(|session| session.close(&*notify))
}

fn failed(error: &anyhow::Error) -> Reply {
    match error.downcast_ref::<Failure>() {
        Some(failure) => {
            let causes: String = error.chain().skip(1).map(|cause| format!(": {cause}")).collect();
            let failure = Failure { message: format!("{}{causes}", failure.message), ..failure.clone() };
            Reply::Failed { code: failure.code, message: failure.to_string() }
        }
        None => Reply::Failed { code: Code::Error, message: format!("{error:#}") },
    }
}

fn report(report: &impl Text) -> Reply {
    Reply::Report { text: report.text(), warnings: report.warnings().to_vec() }
}

fn restore_options(request: &Restore) -> restore::Options {
    restore::Options {
        date: Some(DateSpec::Exact(request.snapshot)),
        version: None,
        deleted: request.deleted,
        to: request.to.clone(),
        selector: Selector::literal(&request.path),
        overwrite: request.overwrite,
        dry_run: request.dry_run,
    }
}

fn perform(
    config: &Config,
    no_mount: bool,
    session: &mut Option<Session>,
    job: Job,
    interrupt: Interrupt,
    replies: &Sender<Reply>,
    notify: &Notifier,
) -> Result<Reply> {
    let session = match session {
        Some(session) => session,
        None => session.insert(Session::open(config.clone(), no_mount, interrupt.clone(), &**notify)?),
    };
    session.interrupt = interrupt;
    let progress = replies.clone();
    session.progress = progress::relayed(move |line, status| {
        let _ = progress.send(Reply::Progress { line, status });
    });

    let now = Utc::now();
    let backup = |dry_run| backup::Options { dry_run, rehash: false, strict: false, break_lock: false, now };
    Ok(match job {
        Job::Load => Reply::Loaded(session.repo.manifests(&session.config.host)?),
        Job::Status => report(&status::run(session, now, None)?),
        Job::Diff => report(&backup::run(session, backup(true))?),
        Job::Backup => report(&backup::run(session, backup(false))?),
        Job::Check { quick } => report(&check::run(session, quick)?),
        Job::Restore(request) => report(&restore::run(session, &restore_options(&request))?),
    })
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path, time::Duration};

    use super::*;

    /// Runs one job and returns how it ended.
    fn run(worker: &Worker, job: Job) -> Reply {
        worker.run(job, Interrupt::default()).unwrap();
        loop {
            match worker.replies.recv_timeout(Duration::from_secs(30)).unwrap() {
                Reply::Notice(_) | Reply::Progress { .. } => {}
                done => return done,
            }
        }
    }

    fn world(root: &Path) -> Config {
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::write(root.join("docs/a [1]*.txt"), "exact").unwrap();
        fs::write(root.join("docs/a 1x.txt"), "other").unwrap();
        fs::create_dir_all(root.join("nas")).unwrap();
        Repo::init(&root.join("nas/repo"), Utc::now()).unwrap();
        let config = format!(
            "repo = {:?}\nhost = \"testmac\"\n[[source]]\nname = \"docs\"\npath = {:?}\n",
            root.join("nas/repo"),
            root.join("docs")
        );
        fs::write(root.join("config.toml"), config).unwrap();
        Config::load(&root.join("config.toml")).unwrap()
    }

    #[test]
    fn backs_up_loads_and_restores_exactly_the_chosen_file() {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let worker = Worker::start(world(&root), false);

        let Reply::Report { text, .. } = run(&worker, Job::Backup) else { panic!() };
        assert!(text.contains("written"), "{text}");
        let Reply::Loaded(manifests) = run(&worker, Job::Load) else { panic!() };
        assert_eq!(manifests.len(), 1);

        let request = Restore {
            snapshot: manifests[0].id,
            path: "docs/a [1]*.txt".into(),
            deleted: false,
            to: root.join("out"),
            overwrite: false,
            dry_run: false,
        };
        let Reply::Report { warnings, .. } = run(&worker, Job::Restore(request.clone())) else { panic!() };
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(fs::read_to_string(root.join("out/docs/a [1]*.txt")).unwrap(), "exact");
        assert!(!root.join("out/docs/a 1x.txt").exists());

        // The safety rules of `restore` hold here too.
        let into_source = Restore { to: root.join("docs"), ..request };
        let Reply::Failed { code, .. } = run(&worker, Job::Restore(into_source)) else { panic!() };
        assert_eq!(code, Code::Usage);
        assert_eq!(worker.finish(), None);
    }

    #[test]
    fn a_missing_repository_is_an_error_that_the_next_job_can_get_over() {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let config = world(&root);
        fs::rename(root.join("nas/repo"), root.join("nas/away")).unwrap();
        let worker = Worker::start(config, false);
        assert!(matches!(run(&worker, Job::Load), Reply::Failed { .. }));
        fs::rename(root.join("nas/away"), root.join("nas/repo")).unwrap();
        assert!(matches!(run(&worker, Job::Load), Reply::Loaded(manifests) if manifests.is_empty()));
    }
}
