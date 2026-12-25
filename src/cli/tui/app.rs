//! What the window shows and what a key does. No files, no terminal and no NAS: a key changes the state
//! and may ask for something to be done.

use std::{collections::BTreeSet, path::PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::tree::Tree;
use crate::{
    cli::render::safe,
    commands::history::{self, SnapshotInfo, VersionRow, VersionsOptions},
    domain::{
        failure::Code,
        manifest::Manifest,
        pattern::Selector,
        types::{FileKey, SnapshotId},
    },
    infra::{config, interrupt::Interrupt},
};

const TARGET: &str = "~/chronocopy-restore";
/// Progress lines that are kept for the panel.
const KEPT_LINES: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Browse,
    Status,
    Backup,
    Log,
}

impl Tab {
    pub const ALL: [(Self, &'static str); 4] =
        [(Self::Browse, "Browse"), (Self::Status, "Status"), (Self::Backup, "Backup"), (Self::Log, "Log & check")];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Snapshots,
    Files,
    Versions,
}

/// What to restore, and where to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restore {
    pub snapshot: SnapshotId,
    /// `<source>` or `<source>/<path>`, taken literally.
    pub path: String,
    pub deleted: bool,
    pub to: PathBuf,
    pub overwrite: bool,
    pub dry_run: bool,
}

/// Something that needs the repository; one runs at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    Load,
    Status,
    Diff,
    Backup,
    Check { quick: bool },
    Restore(Restore),
}

impl Job {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Load => "reading snapshots",
            Self::Status => "reading status",
            Self::Diff => "comparing",
            Self::Backup => "backing up",
            Self::Check { .. } => "checking",
            Self::Restore(restore) if restore.dry_run => "looking at what would be restored",
            Self::Restore(_) => "restoring",
        }
    }
}

/// What the worker says back. A job ends with one `Loaded`, `Report` or `Failed`.
#[derive(Debug)]
pub enum Reply {
    Notice(String),
    Progress { line: Option<String>, status: Option<String> },
    Loaded(Vec<Manifest>),
    Report { text: String, warnings: Vec<String> },
    Failed { code: Code, message: String },
}

#[derive(Debug)]
pub enum Effect {
    Run(Job, Interrupt),
    /// The scheduler and its log are local, so they need no job.
    ReadLog,
    Quit,
}

#[derive(Debug)]
pub struct Running {
    pub job: Job,
    interrupt: Interrupt,
    /// Finished files and phases, oldest first.
    pub lines: Vec<String>,
    /// The live line.
    pub status: Option<String>,
}

/// A place in a list: the chosen line, and the first one and number of lines last drawn.
#[derive(Debug, Default, Clone, Copy)]
pub struct Cursor {
    pub at: usize,
    pub top: usize,
    pub page: usize,
}

impl Cursor {
    /// Applies a movement key within `length` lines. Returns whether it was one.
    fn key(&mut self, key: KeyCode, length: usize) -> bool {
        let last = length.saturating_sub(1);
        let page = self.page.max(2) - 1;
        self.at = match key {
            KeyCode::Down | KeyCode::Char('j') => self.at.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => self.at.saturating_sub(1),
            KeyCode::PageDown => self.at.saturating_add(page),
            KeyCode::PageUp => self.at.saturating_sub(page),
            KeyCode::Home | KeyCode::Char('g') => 0,
            KeyCode::End | KeyCode::Char('G') => last,
            _ => return false,
        }
        .min(last);
        true
    }
}

/// Text that can be scrolled.
#[derive(Debug, Default)]
pub struct Pane {
    pub lines: Vec<String>,
    pub scroll: usize,
    /// The height and number of lines last drawn, after wrapping.
    pub page: usize,
    pub total: usize,
}

impl Pane {
    pub fn new(text: &str, warnings: &[String]) -> Self {
        let warnings = warnings.iter().map(|warning| format!("warning: {}", safe(warning)));
        Self { lines: text.lines().map(Into::into).chain(warnings).collect(), ..Self::default() }
    }

    /// Opens at the last line, where the reports put their totals; drawing brings this into range.
    pub fn at_end(mut self) -> Self {
        self.scroll = usize::MAX;
        self
    }

    fn key(&mut self, key: KeyCode) {
        let bottom = self.total.saturating_sub(self.page);
        let step = self.page.max(2) - 1;
        self.scroll = match key {
            KeyCode::Down | KeyCode::Char('j') => self.scroll.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => self.scroll.saturating_sub(1),
            KeyCode::PageDown => self.scroll.saturating_add(step),
            KeyCode::PageUp => self.scroll.saturating_sub(step),
            KeyCode::Home | KeyCode::Char('g') => 0,
            KeyCode::End | KeyCode::Char('G') => bottom,
            _ => return,
        }
        .min(bottom);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Target,
    Preview,
    Confirm,
    Restoring,
    Done,
}

#[derive(Debug)]
pub struct Dialog {
    pub restore: Restore,
    pub input: String,
    pub step: Step,
    pub pane: Pane,
}

#[derive(Debug)]
pub enum Modal {
    Help,
    ConfirmBackup,
    ConfirmQuit,
    Restore(Dialog),
}

#[derive(Debug)]
pub struct App {
    pub tab: Tab,
    pub focus: Focus,
    pub modal: Option<Modal>,
    pub running: Option<Running>,
    /// The last thing worth saying, on the line above the keys.
    pub notice: String,

    /// Oldest first.
    manifests: Vec<Manifest>,
    /// Oldest first, like `manifests`.
    pub snapshots: Vec<SnapshotInfo>,
    /// Counts from the newest, which is drawn on top.
    pub snapshot: Cursor,
    pub tree: Tree,
    pub file: Cursor,
    open: BTreeSet<String>,
    /// Show the kept deleted files of the snapshot instead of its files.
    pub deleted: bool,
    /// The tree no longer matches the chosen snapshot.
    stale_tree: bool,
    /// Newest first.
    pub versions: Vec<VersionRow>,
    /// The file that `versions` belongs to.
    pub versions_of: Option<String>,
    pub version: Cursor,

    pub status: Pane,
    pub backup: Pane,
    pub log: Pane,
    pub check: Pane,
    /// In `Log & check`: the keys move the check result, not the log.
    pub on_check: bool,
}

impl App {
    pub fn new(notice: String) -> Self {
        Self {
            tab: Tab::Browse,
            focus: Focus::Snapshots,
            modal: None,
            running: None,
            notice,
            manifests: vec![],
            snapshots: vec![],
            snapshot: Cursor::default(),
            tree: Tree::default(),
            file: Cursor::default(),
            open: BTreeSet::new(),
            deleted: false,
            stale_tree: false,
            versions: vec![],
            versions_of: None,
            version: Cursor::default(),
            status: Pane::default(),
            backup: Pane::default(),
            log: Pane::default(),
            check: Pane::default(),
            on_check: false,
        }
    }

    /// Whether a job is running, which is then said.
    fn busy(&mut self) -> bool {
        let Some(running) = &self.running else { return false };
        self.notice = format!("Still {}; Esc stops it.", running.job.label());
        true
    }

    /// Asks for a job, unless one is running.
    pub fn start(&mut self, job: Job) -> Option<Effect> {
        if self.busy() {
            return None;
        }
        let interrupt = Interrupt::default();
        self.running = Some(Running { job: job.clone(), interrupt: interrupt.clone(), lines: vec![], status: None });
        self.notice.clear();
        Some(Effect::Run(job, interrupt))
    }

    /// Stops the running job as Ctrl-C would.
    pub fn cancel(&mut self) {
        if let Some(running) = &self.running {
            running.interrupt.raise();
            self.notice = "Stopping after the current file…".into();
        }
    }

    /// The chosen snapshot.
    pub fn manifest(&self) -> Option<&Manifest> {
        self.manifests.iter().rev().nth(self.snapshot.at)
    }

    /// Brings the folders up to date with the chosen snapshot.
    pub fn sync_tree(&mut self) {
        if !std::mem::take(&mut self.stale_tree) {
            return;
        }
        let chosen = self.tree.rows().get(self.file.at).map(|row| row.path.clone());
        self.tree = match self.manifest() {
            Some(manifest) if self.deleted => Tree::new(manifest.deleted.iter().map(|t| &t.file), &self.open),
            Some(manifest) => Tree::new(&manifest.files, &self.open),
            None => Tree::default(),
        };
        // The same file stays chosen if the other snapshot has it.
        let found = chosen.and_then(|path| self.tree.rows().iter().position(|row| row.path == path));
        self.file.at = found.unwrap_or(self.file.at).min(self.tree.rows().len().saturating_sub(1));
    }

    /// Brings the versions up to date with the chosen file. Separate from the tree, because it reads
    /// every snapshot and is only worth doing once the keys have stopped.
    pub fn sync_versions(&mut self) {
        let chosen = self.tree.rows().get(self.file.at).filter(|row| row.folder.is_none()).map(|row| &row.path);
        if chosen == self.versions_of.as_ref() {
            return;
        }
        self.versions_of = chosen.cloned();
        self.version = Cursor::default();
        self.versions = match &self.versions_of {
            Some(path) => {
                let options = VersionsOptions { selector: Selector::literal(path), all: false, since: None };
                let report = history::versions_of(&self.manifests, &options);
                let named = |key: &FileKey| key.to_string() == *path;
                let file = report.ok().and_then(|report| report.files.into_iter().find(|file| named(&file.key)));
                file.map(|file| file.rows.into_iter().rev().collect()).unwrap_or_default()
            }
            None => vec![],
        };
    }

    fn loaded(&mut self, manifests: Vec<Manifest>) {
        let chosen = self.manifest().map(|manifest| manifest.id);
        // The newest stays chosen when a newer one has appeared.
        let newest = self.snapshot.at == 0;
        if self.manifests.is_empty() {
            // The sources start open, so the first screen shows more than their names.
            let sources = manifests.iter().flat_map(|manifest| &manifest.sources);
            self.open.extend(sources.map(|source| source.name.to_string()));
        }
        self.snapshots = history::snapshot_infos(&manifests);
        self.manifests = manifests;
        let found = chosen.filter(|_| !newest).and_then(|id| self.manifests.iter().rev().position(|m| m.id == id));
        self.snapshot.at = found.unwrap_or(0);
        self.stale_tree = true;
        self.versions_of = None;
        self.versions.clear();
        if self.manifests.is_empty() {
            self.notice = "No snapshots yet: press 3, then b to make the first one.".into();
        }
    }

    pub fn on_reply(&mut self, reply: Reply) -> Option<Effect> {
        match reply {
            Reply::Notice(notice) => self.notice = safe(&notice).into_owned(),
            Reply::Progress { line, status } => {
                if let Some(running) = &mut self.running {
                    running.lines.extend(line);
                    let extra = running.lines.len().saturating_sub(KEPT_LINES);
                    running.lines.drain(..extra);
                    running.status = status.or(running.status.take());
                }
            }
            Reply::Loaded(manifests) => {
                self.running = None;
                self.notice = format!("{} snapshots.", manifests.len());
                self.loaded(manifests);
                return self.wanted();
            }
            Reply::Report { text, warnings } => {
                let job = self.running.take()?.job;
                self.notice.clear();
                let mut pane = Pane::new(&text, &warnings);
                if job != Job::Status {
                    pane = pane.at_end();
                }
                match job {
                    Job::Status => self.status = pane,
                    Job::Diff => self.backup = pane,
                    Job::Backup => {
                        self.backup = pane;
                        // What the other views hold is out of date now.
                        self.status = Pane::default();
                        return self.start(Job::Load);
                    }
                    Job::Check { .. } => self.check = pane,
                    Job::Restore(restore) => {
                        if let Some(Modal::Restore(dialog)) = &mut self.modal {
                            dialog.step = if restore.dry_run { Step::Confirm } else { Step::Done };
                            dialog.pane = pane;
                        }
                    }
                    Job::Load => {}
                }
                return self.wanted();
            }
            Reply::Failed { code, message } => {
                let job = self.running.take()?.job;
                let message =
                    if code == Code::Interrupted { "Stopped.".into() } else { format!("error: {}", safe(&message)) };
                let pane = Pane::new(&message, &[]);
                match job {
                    Job::Load => {}
                    Job::Status => self.status = pane,
                    Job::Diff | Job::Backup => self.backup = pane,
                    Job::Check { .. } => self.check = pane,
                    Job::Restore(_) => {
                        if let Some(Modal::Restore(dialog)) = &mut self.modal {
                            dialog.step = Step::Done;
                            dialog.pane = pane;
                        }
                    }
                }
                self.notice = if job == Job::Load && code != Code::Interrupted {
                    format!("{message}  (R tries again)")
                } else {
                    message
                };
            }
        }
        None
    }

    /// What the visible view still lacks.
    fn wanted(&mut self) -> Option<Effect> {
        let lacks = self.tab == Tab::Status && self.status.lines.is_empty() && self.running.is_none();
        lacks.then(|| self.start(Job::Status)).flatten()
    }

    fn show(&mut self, tab: Tab) -> Option<Effect> {
        self.tab = tab;
        match tab {
            Tab::Log => Some(Effect::ReadLog),
            _ => self.wanted(),
        }
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Option<Effect> {
        self.sync_tree();
        // Keys can arrive faster than the window is drawn, and these act on the list.
        if self.focus == Focus::Versions {
            self.sync_versions();
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if key.code != KeyCode::Char('c') {
                return None;
            }
            if self.running.is_some() {
                self.cancel();
                return None;
            }
            return Some(Effect::Quit);
        }
        if self.modal.is_some() {
            return self.on_modal_key(key.code);
        }
        match key.code {
            KeyCode::Char('q') if self.running.is_some() => self.modal = Some(Modal::ConfirmQuit),
            KeyCode::Char('q') => return Some(Effect::Quit),
            KeyCode::Char('?') => self.modal = Some(Modal::Help),
            KeyCode::Esc => self.cancel(),
            KeyCode::Char(digit @ '1'..='4') => {
                let tab = Tab::ALL[digit as usize - '1' as usize].0;
                return self.show(tab);
            }
            KeyCode::Char('R') => {
                return match self.tab {
                    Tab::Log => Some(Effect::ReadLog),
                    Tab::Status => self.start(Job::Status),
                    Tab::Browse | Tab::Backup => self.start(Job::Load),
                };
            }
            code => {
                return match self.tab {
                    Tab::Browse => self.on_browse_key(code),
                    Tab::Status => {
                        self.status.key(code);
                        None
                    }
                    Tab::Backup => self.on_backup_key(code),
                    Tab::Log => self.on_log_key(code),
                };
            }
        }
        None
    }

    fn on_backup_key(&mut self, key: KeyCode) -> Option<Effect> {
        match key {
            KeyCode::Char('d') => return self.start(Job::Diff),
            KeyCode::Char('b') if self.running.is_none() => self.modal = Some(Modal::ConfirmBackup),
            KeyCode::Char('b') => return self.start(Job::Backup),
            _ => self.backup.key(key),
        }
        None
    }

    fn on_log_key(&mut self, key: KeyCode) -> Option<Effect> {
        match key {
            KeyCode::Tab | KeyCode::BackTab => self.on_check = !self.on_check,
            KeyCode::Char(c @ ('c' | 'C')) => {
                self.on_check = true;
                return self.start(Job::Check { quick: c == 'c' });
            }
            _ if self.on_check => self.check.key(key),
            _ => self.log.key(key),
        }
        None
    }

    fn on_browse_key(&mut self, key: KeyCode) -> Option<Effect> {
        use Focus::{Files, Snapshots, Versions};
        match (key, self.focus) {
            (KeyCode::Tab, focus) => {
                self.focus = match focus {
                    Snapshots => Files,
                    Files => Versions,
                    Versions => Snapshots,
                };
            }
            (KeyCode::BackTab, focus) => {
                self.focus = match focus {
                    Snapshots => Versions,
                    Files => Snapshots,
                    Versions => Files,
                };
            }
            (KeyCode::Char('D'), _) => {
                self.deleted = !self.deleted;
                self.stale_tree = true;
                self.focus = Files;
            }
            (KeyCode::Char('r'), _) => self.ask_target(),
            (KeyCode::Enter | KeyCode::Right | KeyCode::Char('l'), Snapshots) => self.focus = Files,
            (KeyCode::Enter | KeyCode::Right | KeyCode::Char('l'), Files) => {
                let row = self.tree.rows().get(self.file.at)?;
                match row.folder {
                    // Enter also closes an open folder.
                    Some(open) if !open || key == KeyCode::Enter => self.set_open(row.path.clone(), !open),
                    Some(_) => {}
                    None => self.focus = Versions,
                }
            }
            (KeyCode::Left | KeyCode::Char('h'), Files) => {
                let row = self.tree.rows().get(self.file.at)?;
                if row.folder == Some(true) {
                    self.set_open(row.path.clone(), false);
                } else {
                    let depth = row.depth;
                    match self.tree.rows()[..self.file.at].iter().rposition(|above| above.depth < depth) {
                        Some(parent) => self.file.at = parent,
                        None => self.focus = Snapshots,
                    }
                }
            }
            (KeyCode::Left | KeyCode::Char('h'), Versions) => self.focus = Files,
            (key, Snapshots) => {
                let before = self.snapshot.at;
                self.snapshot.key(key, self.snapshots.len());
                self.stale_tree |= self.snapshot.at != before;
            }
            (key, Files) => {
                self.file.key(key, self.tree.rows().len());
            }
            (key, Versions) => {
                self.version.key(key, self.versions.len());
            }
        }
        None
    }

    fn set_open(&mut self, path: String, open: bool) {
        if open {
            self.open.insert(path);
        } else {
            self.open.remove(&path);
        }
        self.tree.refresh(&self.open);
    }

    /// The state that `r` would restore from where the focus is, or why there is none.
    fn chosen(&mut self) -> Result<Restore, &'static str> {
        let restore = |snapshot, path: &str, deleted| {
            let (path, to) = (path.to_string(), PathBuf::new());
            Restore { snapshot, path, deleted, to, overwrite: false, dry_run: true }
        };
        match self.focus {
            Focus::Snapshots => Err("Choose a file, folder or source first (Tab)."),
            Focus::Files => {
                let manifest = self.manifest().ok_or("There is nothing to restore.")?;
                let row = self.tree.rows().get(self.file.at).ok_or("There is nothing to restore.")?;
                Ok(restore(manifest.id, &row.path, self.deleted))
            }
            Focus::Versions => {
                self.sync_versions();
                let row = self.versions.get(self.version.at).ok_or("There is no version to restore.")?;
                let path = self.versions_of.as_ref().ok_or("There is no version to restore.")?;
                match &row.file {
                    None => Err("The file was gone then; choose a version that has it."),
                    Some(_) if !row.restorable => Err("Large files keep only their newest copy."),
                    Some(_) => Ok(restore(row.snapshot, path, false)),
                }
            }
        }
    }

    fn ask_target(&mut self) {
        if self.busy() {
            return;
        }
        match self.chosen() {
            Ok(restore) => {
                let dialog = Dialog { restore, input: TARGET.into(), step: Step::Target, pane: Pane::default() };
                self.notice.clear();
                self.modal = Some(Modal::Restore(dialog));
            }
            Err(reason) => self.notice = reason.into(),
        }
    }

    fn on_modal_key(&mut self, key: KeyCode) -> Option<Effect> {
        match self.modal.take()? {
            Modal::Help => {}
            Modal::ConfirmBackup => {
                if key == KeyCode::Char('y') {
                    return self.start(Job::Backup);
                }
            }
            Modal::ConfirmQuit => {
                if key == KeyCode::Char('y') {
                    self.cancel();
                    return Some(Effect::Quit);
                }
            }
            Modal::Restore(dialog) => return self.on_dialog_key(dialog, key),
        }
        None
    }

    /// The dialog stays open unless this drops it.
    fn on_dialog_key(&mut self, mut dialog: Dialog, key: KeyCode) -> Option<Effect> {
        let mut effect = None;
        match (dialog.step, key) {
            (Step::Target | Step::Confirm | Step::Done, KeyCode::Esc) => return None,
            (Step::Confirm, KeyCode::Char('n')) | (Step::Done, KeyCode::Enter) => return None,
            (Step::Preview | Step::Restoring, KeyCode::Esc) => self.cancel(),
            (Step::Target, KeyCode::Tab) => dialog.restore.overwrite = !dialog.restore.overwrite,
            (Step::Target, KeyCode::Backspace) => {
                dialog.input.pop();
            }
            (Step::Target, KeyCode::Char(c)) => dialog.input.push(c),
            (Step::Target, KeyCode::Enter) => match config::expand(&dialog.input) {
                Ok(to) => {
                    dialog.restore.to = to;
                    dialog.restore.dry_run = true;
                    effect = self.start(Job::Restore(dialog.restore.clone()));
                    if effect.is_some() {
                        dialog.step = Step::Preview;
                    }
                }
                Err(error) => self.notice = safe(&error.to_string()).into_owned(),
            },
            (Step::Confirm, KeyCode::Char('y')) => {
                dialog.restore.dry_run = false;
                effect = self.start(Job::Restore(dialog.restore.clone()));
                if effect.is_some() {
                    dialog.step = Step::Restoring;
                }
            }
            (Step::Confirm | Step::Done, key) => dialog.pane.key(key),
            _ => {}
        }
        self.modal = Some(Modal::Restore(dialog));
        effect
    }
}

#[cfg(test)]
pub(super) mod tests {
    use chrono::Utc;

    use super::*;
    use crate::{
        cli::tui::tree::tests::entry,
        domain::{
            manifest::{SourceRoot, Tombstone},
            types::{HostName, SourceName},
        },
    };

    pub fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    pub fn press(app: &mut App, codes: &[KeyCode]) -> Option<Effect> {
        let effect = codes.iter().fold(None, |_, &code| app.on_key(key(code)));
        app.sync_tree();
        app.sync_versions();
        effect
    }

    /// Two snapshots: `notes.txt` changes, and `old.txt` is deleted between them.
    pub fn loaded() -> App {
        let first = SnapshotId::at(Utc::now());
        let manifest = |id, files, deleted| {
            let sources = vec![SourceRoot { name: SourceName::parse("docs").unwrap(), path: "/docs".into() }];
            Manifest::new(HostName::parse("h").unwrap(), id, sources, files, deleted)
        };
        let old = entry("docs", "old.txt", 3);
        let manifests = vec![
            manifest(first, vec![entry("docs", "notes.txt", 1), old.clone()], vec![]),
            manifest(
                first.next(),
                vec![entry("docs", "notes.txt", 2)],
                vec![Tombstone { file: old, deleted_at: Utc::now() }],
            ),
        ];
        let mut app = App::new(String::new());
        app.start(Job::Load);
        app.on_reply(Reply::Loaded(manifests));
        app.sync_tree();
        app
    }

    fn paths(app: &App) -> Vec<&str> {
        app.tree.rows().iter().map(|row| row.path.as_str()).collect()
    }

    #[test]
    fn the_tree_follows_the_snapshot_and_the_versions_the_file() {
        let mut app = loaded();
        assert_eq!(paths(&app), ["docs", "docs/notes.txt"]);
        press(&mut app, &[KeyCode::Down]);
        assert_eq!(paths(&app), ["docs", "docs/notes.txt", "docs/old.txt"]);

        press(&mut app, &[KeyCode::Tab, KeyCode::Down]);
        assert_eq!(app.versions_of.as_deref(), Some("docs/notes.txt"));
        assert_eq!(app.versions.iter().map(|row| row.ver).collect::<Vec<_>>(), [Some(0), Some(1)]);
    }

    #[test]
    fn a_restore_asks_for_the_folder_shows_a_dry_run_and_asks_again() {
        let mut app = loaded();
        let newest = app.manifest().unwrap().id;
        press(&mut app, &[KeyCode::Tab, KeyCode::Down, KeyCode::Char('r'), KeyCode::Tab]);
        for _ in 0..TARGET.len() {
            press(&mut app, &[KeyCode::Backspace]);
        }
        press(&mut app, &[KeyCode::Char('/'), KeyCode::Char('x')]);
        let Some(Effect::Run(Job::Restore(preview), _)) = press(&mut app, &[KeyCode::Enter]) else { panic!() };
        let wanted = Restore {
            snapshot: newest,
            path: "docs/notes.txt".into(),
            deleted: false,
            to: "/x".into(),
            overwrite: true,
            dry_run: true,
        };
        assert_eq!(preview, wanted);

        assert!(press(&mut app, &[KeyCode::Char('y')]).is_none(), "nothing to confirm before the dry run is shown");
        app.on_reply(Reply::Report { text: "Would restore 1 file".into(), warnings: vec![] });
        let Some(Effect::Run(Job::Restore(real), _)) = press(&mut app, &[KeyCode::Char('y')]) else { panic!() };
        assert_eq!(real, Restore { dry_run: false, ..wanted });
        app.on_reply(Reply::Report { text: "Restored 1 file".into(), warnings: vec![] });
        press(&mut app, &[KeyCode::Enter]);
        assert!(app.modal.is_none());
    }

    #[test]
    fn a_relative_target_is_not_accepted() {
        let mut app = loaded();
        press(&mut app, &[KeyCode::Tab, KeyCode::Char('r')]);
        for _ in 0..TARGET.len() {
            press(&mut app, &[KeyCode::Backspace]);
        }
        assert!(press(&mut app, &[KeyCode::Char('x'), KeyCode::Enter]).is_none());
        assert!(app.notice.contains("absolute"), "{}", app.notice);
    }

    #[test]
    fn deleted_files_and_older_versions_can_be_chosen() {
        let mut app = loaded();
        press(&mut app, &[KeyCode::Char('D'), KeyCode::Down]);
        assert_eq!(paths(&app), ["docs", "docs/old.txt"]);
        press(&mut app, &[KeyCode::Char('r')]);
        let Some(Modal::Restore(dialog)) = app.modal.take() else { panic!() };
        assert!(dialog.restore.deleted);

        press(&mut app, &[KeyCode::Char('D'), KeyCode::Down, KeyCode::Tab, KeyCode::Down, KeyCode::Char('r')]);
        let Some(Modal::Restore(dialog)) = &app.modal else { panic!("{}", app.notice) };
        assert_eq!(dialog.restore.snapshot, app.snapshots[0].id, "the older snapshot");
        assert!(!dialog.restore.deleted);
    }

    #[test]
    fn a_backup_asks_first_and_only_one_job_runs() {
        let mut app = loaded();
        assert!(press(&mut app, &[KeyCode::Char('3'), KeyCode::Char('b'), KeyCode::Char('n')]).is_none());
        assert!(app.running.is_none());
        let started = press(&mut app, &[KeyCode::Char('b'), KeyCode::Char('y')]);
        let Some(Effect::Run(Job::Backup, interrupt)) = started else { panic!() };

        assert!(press(&mut app, &[KeyCode::Char('d')]).is_none());
        assert!(app.notice.contains("Still backing up"));
        press(&mut app, &[KeyCode::Char('q')]);
        assert!(matches!(app.modal, Some(Modal::ConfirmQuit)));
        press(&mut app, &[KeyCode::Char('n'), KeyCode::Esc]);
        assert!(interrupt.check().is_err(), "Esc stops the job");

        app.on_reply(Reply::Failed { code: Code::Interrupted, message: "stopped by Ctrl-C".into() });
        assert_eq!(app.backup.lines, ["Stopped."]);
        assert!(matches!(press(&mut app, &[KeyCode::Char('q')]), Some(Effect::Quit)));
    }

    #[test]
    fn a_finished_backup_reloads_and_status_is_read_when_it_is_shown() {
        let mut app = loaded();
        press(&mut app, &[KeyCode::Char('3'), KeyCode::Char('b'), KeyCode::Char('y')]);
        let next = app.on_reply(Reply::Report { text: "Snapshot written.".into(), warnings: vec!["w".into()] });
        assert!(matches!(next, Some(Effect::Run(Job::Load, _))));
        assert_eq!(app.backup.lines, ["Snapshot written.", "warning: w"]);

        assert!(press(&mut app, &[KeyCode::Char('2')]).is_none(), "the reload is still running");
        let next = app.on_reply(Reply::Loaded(vec![]));
        assert!(matches!(next, Some(Effect::Run(Job::Status, _))));
    }
}
