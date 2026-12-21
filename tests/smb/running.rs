//! A chronocopy run that a test can watch, signal and wait for, without ever hanging on it.

use std::{
    io::{BufRead, BufReader, Read},
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError, channel},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::support::{Env, Run};

/// Long enough for a share that takes a while to notice that its server is gone.
const DEADLINE: Duration = Duration::from_secs(240);

pub struct Running {
    child: Child,
    lines: Receiver<String>,
    /// Everything the run has written to stderr so far.
    err: String,
    out: JoinHandle<String>,
}

impl Running {
    /// Progress is on by default, and its finished-file lines are what `after_files` counts.
    pub fn spawn(env: &Env, arguments: &[&str]) -> Self {
        let mut child = env.command(arguments).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let stderr = child.stderr.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (send, lines) = channel();
        thread::spawn(move || {
            BufReader::new(stderr).lines().map_while(Result::ok).for_each(|line| drop(send.send(line)))
        });
        let out = thread::spawn(move || {
            let mut text = String::new();
            let _ = stdout.read_to_string(&mut text);
            text
        });
        Self { child, lines, err: String::new(), out }
    }

    /// Waits until this many files are done, so that the run is known to be in the middle of its work.
    pub fn after_files(&mut self, count: usize) {
        let mut done = 0;
        while done < count {
            match self.lines.recv_timeout(DEADLINE) {
                Ok(line) => {
                    // `[ 12%]   1.0 MB  docs/a.txt`
                    done += usize::from(line.starts_with('[') && line.contains("%]"));
                    self.err += &line;
                    self.err.push('\n');
                }
                Err(error) => {
                    let _ = self.child.kill();
                    let why = if error == RecvTimeoutError::Timeout { "did not get there" } else { "ended too early" };
                    panic!("the run {why}: {done} of {count} files were done\nstderr:\n{}", self.err);
                }
            }
        }
    }

    /// Sends the signal `times` times, a moment apart: signals sent at the same instant merge into one.
    pub fn signal(&self, name: &str, times: usize) {
        let pid = self.child.id();
        let script = (0..times).map(|_| format!("kill -{name} {pid}")).collect::<Vec<_>>().join("; sleep 0.1; ");
        let status = Command::new("sh").args(["-c", &script]).status().unwrap();
        assert!(status.success(), "{script} failed: the run was already over");
    }

    /// Waits for the run to end. One that is still going after the deadline is killed and fails the test.
    pub fn finish(self) -> Run {
        self.finish_within(DEADLINE)
    }

    /// For a run that has to get through a server that has stopped answering, where every file operation
    /// takes about 20 s to fail, so a run needs minutes to give up.
    pub fn finish_within(mut self, deadline: Duration) -> Run {
        let started = Instant::now();
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            if started.elapsed() > deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                self.lines.try_iter().for_each(|line| self.err += &format!("{line}\n"));
                panic!("the run was still going after {}s\nstderr:\n{}", deadline.as_secs(), self.err);
            }
            thread::sleep(Duration::from_millis(50));
        };
        self.lines.iter().for_each(|line| self.err += &format!("{line}\n"));
        Run { code: status.code().unwrap_or(-1), out: self.out.join().unwrap(), err: self.err }
    }
}
