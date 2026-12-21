//! What a long command tells about itself while it runs. Nothing here prints; `cli` decides how.

use std::{cell::RefCell, fmt};

/// What is being done to the current file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Hashing before deciding whether to copy. Does not count towards the total.
    Reading,
    Copying,
    Checking,
}

/// How the current file ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    AlreadyStored,
    Skipped,
    Missing,
    Damaged,
    /// Replaced on the share after the last snapshot.
    Newer,
}

/// `id` tells apart the files that are worked on at the same time; a command that does one at a time uses 0.
#[derive(Debug, Clone, Copy)]
pub enum Event<'a> {
    Phase(&'static str),
    /// `bytes` is 0 when no content will be read; progress then goes by files.
    Start {
        files: u64,
        bytes: u64,
    },
    File {
        id: usize,
        name: &'a str,
        size: u64,
    },
    /// So many more bytes of a file.
    Bytes(usize, Stage, u64),
    FileDone(usize, Outcome),
    End,
}

type Watcher = Box<dyn FnMut(Event)>;

/// Where the events go. Nowhere, unless someone is watching.
#[derive(Default)]
pub struct Progress(Option<RefCell<Watcher>>);

impl Progress {
    pub fn new(watch: impl FnMut(Event) + 'static) -> Self {
        Self(Some(RefCell::new(Box::new(watch))))
    }

    pub fn emit(&self, event: Event) {
        if let Some(watch) = &self.0 {
            watch.borrow_mut()(event);
        }
    }

    pub fn bytes(&self, id: usize, stage: Stage, count: u64) {
        self.emit(Event::Bytes(id, stage, count));
    }
}

impl fmt::Debug for Progress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_some() { "Progress(watched)" } else { "Progress(silent)" })
    }
}
