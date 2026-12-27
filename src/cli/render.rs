//! The text form of each report.

use std::{fmt::Write, time::Duration};

use chrono::{DateTime, FixedOffset};

use crate::{
    commands::{
        Count, FileInfo, FolderTotal, Freshness, Report,
        backup::{BackupReport, FileChange},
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
        schedule::{
            ScheduleInstallReport, ScheduleLogReport, ScheduleStatusReport, ScheduleUninstallReport, Scheduler,
        },
        speedtest::{Measured, SpeedtestReport},
        status::StatusReport,
    },
    domain::{
        duration,
        schedule::{Hour, LABEL, RunOutcome, Upkeep},
        size,
        types::Store,
    },
    infra::{
        config::default_path,
        mount::{How, Notice, Why},
        repo::lock::Operation,
    },
};

pub trait Text: Report {
    fn text(&self) -> String;
}

/// One line of text into a `String`. Everything on the line goes through `safe`, because it holds
/// file names and these may hold control characters.
macro_rules! line {
    ($out:expr) => {
        $out.push('\n')
    };
    ($out:expr, $($arg:tt)*) => {
        { let _ = writeln!($out, "{}", safe(&format!($($arg)*))); }
    };
}

/// One step of the connection to the share, as the line that `verbose = true` prints after the time.
pub(super) fn notice(notice: &Notice) -> String {
    let secs = |took: &Duration| format!("{:.1}s", took.as_secs_f32());
    match notice {
        Notice::Connecting(address) => format!("connecting to {address}"),
        Notice::Retry { attempt, error, pause } => {
            format!("attempt {attempt} failed ({error}), retrying in {}s", pause.as_secs())
        }
        Notice::Connected { point, took, how: How::Existing } => {
            format!("already mounted at {}, using it (found in {})", point.display(), secs(took))
        }
        Notice::Connected { point, took, how: How::Mounted(attempt) } => {
            format!("connected in {}, attempt {attempt}, at {}", secs(took), point.display())
        }
        Notice::Disconnecting => "disconnecting".into(),
        Notice::Disconnected { took } => format!("disconnected in {}", secs(took)),
        Notice::Kept { point, why } => {
            let why = match why {
                Why::NoMount => "--no-mount",
                Why::NotOurs => "not mounted by chronocopy",
                Why::InUse => "another run is using it",
            };
            format!("left mounted at {} ({why})", point.display())
        }
    }
}

/// A name or message with control characters shown as `?`, so that a file name cannot move the
/// cursor, change the terminal or start a line of its own.
pub(super) fn safe(text: &str) -> std::borrow::Cow<'_, str> {
    if text.chars().any(char::is_control) {
        text.chars().map(|c| if c.is_control() { '?' } else { c }).collect::<String>().into()
    } else {
        text.into()
    }
}

/// `12340` as `12,340`.
pub(super) fn number(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

pub(super) fn files(count: u64) -> String {
    format!("{} {}", number(count), if count == 1 { "file" } else { "files" })
}

fn minute(time: &DateTime<FixedOffset>) -> String {
    time.format("%Y-%m-%d %H:%M").to_string()
}

/// `3.4x`, or `-` when nothing is stored.
fn ratio(ratio: Option<f64>) -> String {
    ratio.map_or_else(|| "-".into(), |ratio| format!("{ratio:.1}x"))
}

/// `3d`, or `none` for no snapshot.
fn age(freshness: &Freshness) -> String {
    freshness.age_seconds.map_or_else(
        || "none".into(),
        |seconds| duration::format(std::time::Duration::from_secs(seconds.max(0).unsigned_abs())),
    )
}

fn current_mark(store: Store) -> &'static str {
    match store {
        Store::Object => "",
        Store::Current => "  (current only)",
        Store::Link => "  (link)",
    }
}

fn file_line(out: &mut String, file: &FileInfo, after: &str) {
    let size = size::format(file.size);
    let mark = match &file.link_target {
        Some(target) => format!(" -> {target}"),
        None => current_mark(file.store).into(),
    };
    line!(out, "{size:>10}  {}  {}{mark}{after}", minute(&file.modified), file.key);
}

/// `3 added, 1 changed`, leaving out what there is none of.
fn counted<'a>(groups: impl IntoIterator<Item = (&'a str, usize)>) -> String {
    let some = groups.into_iter().filter(|(_, count)| *count > 0);
    some.map(|(label, count)| format!("{} {label}", number(count as u64))).collect::<Vec<_>>().join(", ")
}

impl Text for BackupReport {
    fn text(&self) -> String {
        let mut out = String::new();
        for source in &self.sources {
            let groups: [(&str, &str, &[FileChange]); 6] = [
                ("+", "added", &source.added),
                ("~", "changed", &source.modified),
                ("-", "deleted", &source.deleted),
                ("p", "permissions changed", &source.permissions_changed),
                ("a", "attributes changed", &source.attributes_changed),
                ("x", "no longer backed up", &source.no_longer_backed_up),
            ];
            let counts = counted(groups.iter().map(|(_, label, list)| (*label, list.len())));
            if counts.is_empty() {
                continue;
            }
            line!(out, "{}: {counts}", source.name);
            if self.dry_run {
                for (mark, _, list) in groups {
                    for file in list {
                        let size = size::format(file.size);
                        line!(out, "  {mark} {size:>10}  {}{}", file.path, current_mark(file.store));
                    }
                }
            }
        }
        let (history, current) = (self.transfer.history, self.transfer.current_only);
        let verb = if self.dry_run { "To transfer" } else { "Copied" };
        line!(
            out,
            "{verb}: {}, {} (history {}, current only {})",
            files(history.files + current.files),
            size::format(history.bytes + current.bytes),
            size::format(history.bytes),
            size::format(current.bytes),
        );
        match self.snapshot {
            Some(id) => line!(out, "Snapshot {id} written."),
            None if !self.dry_run => line!(out, "Nothing changed, no snapshot written."),
            None => {}
        }
        out
    }
}

/// A path below the home folder starts with `~`.
fn short(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(&home) {
        Some(rest) if !home.is_empty() && rest.starts_with('/') => format!("~{rest}"),
        _ => path.into(),
    }
}

impl Text for StatusReport {
    fn text(&self) -> String {
        let mut out = String::new();
        let names = self.sources.iter().map(|s| s.name.chars().count()).max().unwrap_or(0).max(5);
        let paths = self.sources.iter().map(|s| short(&s.path).chars().count()).max().unwrap_or(0);
        let width = names + paths + 1;
        line!(out, "{:<w$} {:>9} {:>10}   pending", "Local sources", "files", "size", w = width + 2);
        for source in &self.sources {
            let pending = match (source.skipped, source.pending.files) {
                (true, _) => "skipped".into(),
                (_, 0) => "none".into(),
                (_, count) => format!("{}, {}", files(count), size::format(source.pending.bytes)),
            };
            line!(
                out,
                "  {:<names$} {:<paths$} {:>9} {:>10}   {pending}",
                source.name,
                short(&source.path),
                number(source.local.files),
                size::format(source.local.bytes),
            );
        }
        let total = self.local_total;
        line!(out, "  {:<width$} {:>9} {:>10}", "total", number(total.files), size::format(total.bytes));
        line!(out);

        let nas = &self.nas;
        line!(out, "NAS {} (host {})", nas.repository, nas.host);
        let row = |out: &mut String, label: &str, value: String| line!(out, "  {label:<30} {value}");
        let latest = nas.latest_snapshot.map_or_else(|| "none".into(), |t| minute(&t));
        let latest = format!("{latest} ({} ago)", age(&self.freshness));
        row(&mut out, "latest snapshot", format!("{latest:<26} {}", size::format(nas.latest_bytes)));
        for (label, bytes) in [
            ("older versions (history)", nas.history_bytes),
            ("deleted files (kept)", nas.deleted_bytes),
            ("other hosts", nas.other_hosts_bytes),
            ("repository total", nas.total_bytes),
            ("NAS free space", nas.free_bytes),
        ] {
            row(&mut out, label, format!("{:<26} {}", "", size::format(bytes)));
        }
        if let (Some(time), Some(days)) = (&nas.oldest_snapshot, nas.oldest_snapshot_age_days) {
            row(&mut out, "oldest snapshot", format!("{} ({days} days)", time.format("%Y-%m-%d")));
        }
        row(&mut out, "dedup ratio", format!("{:<26} {}", "", ratio(nas.dedup.ratio)));
        line!(out);
        line!(out, "{}", self.scheduler.text());
        out
    }
}

impl Text for CheckReport {
    fn text(&self) -> String {
        let mut out = String::new();
        let lists = [("REPAIRED", &self.repaired), ("MISSING", &self.missing), ("DAMAGED", &self.damaged)];
        for (label, problems) in lists {
            for problem in problems {
                line!(out, "{label}  {}", problem.stored);
                for user in &problem.used_by {
                    line!(out, "         used by {user}");
                }
            }
        }
        for manifest in &self.unreadable {
            line!(out, "UNREADABLE  {manifest}");
        }
        let how = if self.quick { "existence and size" } else { "content" };
        let bad = self.missing.len() + self.damaged.len() + self.unreadable.len();
        let mut verdict = if bad == 0 { "all good".into() } else { format!("{bad} problems") };
        if !self.repaired.is_empty() {
            verdict = format!("{} repaired, {verdict}", number(self.repaired.len() as u64));
        }
        let checked = self.checked;
        let manifests = self.manifests;
        line!(
            out,
            "Checked {how} of {}, {}, and {manifests} manifests: {verdict}.",
            files(checked.files),
            size::format(checked.bytes)
        );
        out
    }
}

impl Text for CleanupReport {
    fn text(&self) -> String {
        let mut out = String::new();
        for id in &self.snapshots_removed {
            line!(out, "snapshot      {id}");
        }
        for file in &self.deleted_files_expired {
            line!(out, "deleted file  {file}");
        }
        let verb = if self.dry_run { "Would remove" } else { "Removed" };
        line!(
            out,
            "{verb} {} snapshots and {} expired deleted files (keeping {} days); {} stored files, {}.",
            self.snapshots_removed.len(),
            self.deleted_files_expired.len(),
            self.keep_days,
            number(self.freed.files),
            size::format(self.freed.bytes),
        );
        out
    }
}

impl Text for CompressReport {
    fn text(&self) -> String {
        let mut out = String::new();
        for id in &self.snapshots_removed {
            line!(out, "snapshot      {id}");
        }
        for file in &self.files {
            line!(out, "old version   {file}");
        }
        let verb = if self.dry_run { "Would remove" } else { "Removed" };
        line!(
            out,
            "{verb} {} snapshots and {} file versions that only they held (today and {} days before stay whole); \
             {} stored files, {}.",
            self.snapshots_removed.len(),
            self.versions_removed,
            self.after_days,
            number(self.freed.files),
            size::format(self.freed.bytes),
        );
        out
    }
}

impl Text for PurgeReport {
    fn text(&self) -> String {
        let mut out = String::new();
        if self.files.is_empty() {
            line!(out, "No file matches.");
            return out;
        }
        for file in &self.files {
            line!(out, "{file}");
        }
        let verb = if self.dry_run { "Would remove" } else { "Removing" };
        line!(
            out,
            "{verb} {} from {} snapshots, freeing {}.",
            files(self.files.len() as u64),
            self.snapshots_touched,
            size::format(self.freed.bytes),
        );
        out
    }
}

impl Text for HostsReport {
    fn text(&self) -> String {
        let mut out = String::new();
        if self.hosts.is_empty() {
            line!(out, "No host has backed up to this repository yet.");
            return out;
        }
        let width = self.hosts.iter().map(|host| host.name.len()).max().unwrap_or(0).max(4);
        line!(out, "{:<width$} {:>9}  latest snapshot", "host", "snapshots");
        for host in &self.hosts {
            let latest = host.latest.map_or_else(|| "none".into(), |t| minute(&t));
            let mine = if host.this_mac { "  (this Mac)" } else { "" };
            line!(out, "{:<width$} {:>9}  {latest}{mine}", host.name, number(host.snapshots as u64));
        }
        out
    }
}

impl Text for ListReport {
    fn text(&self) -> String {
        let mut out = String::new();
        if self.snapshots.is_empty() {
            line!(out, "No snapshots for host {} yet.", self.host);
            return out;
        }
        line!(out, "{:<5} {:<21} {:<17} {:>9} {:>10} {:>10}", "", "snapshot", "local time", "files", "size", "new");
        for s in &self.snapshots {
            line!(
                out,
                "{:<5} {:<21} {:<17} {:>9} {:>10} {:>10}",
                s.index,
                s.id,
                minute(&s.time),
                number(s.files as u64),
                size::format(s.bytes),
                size::format(s.new_bytes),
            );
        }
        let latest = self.freshness.latest.map_or_else(|| "none".into(), |t| minute(&t));
        line!(out);
        line!(out, "latest snapshot  {latest} ({} ago)", age(&self.freshness));
        line!(
            out,
            "stored           {} for {} of snapshots, dedup {}",
            size::format(self.stored_bytes),
            size::format(self.dedup.logical_bytes),
            ratio(self.dedup.ratio),
        );
        out
    }
}

impl Text for LsReport {
    fn text(&self) -> String {
        let mut out = String::new();
        if let Some(id) = self.snapshot {
            line!(out, "Snapshot {id}");
        }
        for source in self.sources.iter().flatten() {
            line!(out, "source {}", source.name);
            folder_lines(&mut out, &source.folders, source.total);
        }
        for listed in &self.files {
            let deleted = listed.deleted_at.map(|t| format!("  deleted {}", minute(&t))).unwrap_or_default();
            file_line(&mut out, &listed.file, &deleted);
        }
        match &self.sources {
            Some(sources) => {
                let count = sources.iter().map(|source| source.total.files).sum();
                let bytes = sources.iter().map(|source| source.total.bytes).sum();
                line!(out, "{}, {} in total", files(count), size::format(bytes));
            }
            None => {
                let bytes = self.files.iter().map(|f| f.file.size).sum();
                line!(out, "{}, {}", files(self.files.len() as u64), size::format(bytes));
            }
        }
        out
    }
}

impl Text for VersionsReport {
    fn text(&self) -> String {
        let mut out = String::new();
        if self.files.is_empty() {
            line!(out, "No file matches.");
        }
        for versions in &self.files {
            line!(out, "{}", versions.key);
            line!(out, "  {:<4} {:<18} {:<20} {:<10} {:<18} hash", "ver", "snapshot", "change", "size", "modified");
            for row in &versions.rows {
                let ver = row.ver.map(|n| format!("~{n}")).unwrap_or_default();
                let change = row.change.label();
                let details = row.file.as_ref().map(|file| {
                    let note = match (file.store, row.restorable) {
                        (Store::Object, _) => String::new(),
                        (Store::Current, true) => "  current only".into(),
                        (Store::Current, false) => "  current only, overwritten".into(),
                        (Store::Link, _) => format!("  -> {}", file.link_target.as_deref().unwrap_or_default()),
                    };
                    let size = size::format(file.size);
                    format!("{size:<10} {:<18} {}{note}", minute(&file.modified), file.hash.get(..8).unwrap_or(""))
                });
                let text = format!("  {ver:<4} {:<18} {change:<20} {}", minute(&row.time), details.unwrap_or_default());
                line!(out, "{}", text.trim_end());
            }
        }
        out
    }
}

impl Text for ChangesReport {
    fn text(&self) -> String {
        let mut out = String::new();
        match self.from {
            Some(from) => line!(out, "Changes from {from} to {}", self.to),
            None => line!(out, "Changes up to {}", self.to),
        }
        let groups = [
            ("+", "added", &self.added),
            ("~", "changed", &self.modified),
            ("-", "deleted", &self.deleted),
            ("x", "no longer backed up", &self.no_longer_backed_up),
        ];
        for (mark, _, list) in groups {
            for file in list {
                let size = size::format(file.size);
                line!(out, "{mark} {size:>10}  {}{}", file.key, current_mark(file.store));
            }
        }
        let counts = counted(groups.iter().map(|(_, label, list)| (*label, list.len())));
        if counts.is_empty() {
            line!(out, "No changes.");
        } else {
            line!(out, "{counts}.");
        }
        out
    }
}

impl Text for RestoreReport {
    fn text(&self) -> String {
        let mut out = String::new();
        if self.dry_run {
            self.files.iter().for_each(|file| file_line(&mut out, file, ""));
            self.folders.iter().for_each(|folder| line!(out, "{:>10}  {folder}/", "folder"));
        }
        let verb = if self.dry_run { "Would restore" } else { "Restored" };
        let folders = match self.folders.len() {
            0 => String::new(),
            1 => " and 1 folder".into(),
            count => format!(" and {} folders", number(count as u64)),
        };
        let (count, size) = (files(self.files.len() as u64), size::format(self.bytes));
        line!(out, "{verb} {count}, {size}{folders} into {}.", self.to);
        if !self.latest_copy_only.is_empty() {
            line!(out, "Large files keep no history, so these are their latest copy:");
            for file in &self.latest_copy_only {
                line!(out, "  {file}");
            }
        }
        out
    }
}

impl Text for InitReport {
    fn text(&self) -> String {
        format!("Repository created at {}.\n", self.repository)
    }
}

impl Text for SpeedtestReport {
    fn text(&self) -> String {
        let mut out = String::new();
        line!(out, "Large file: {}, 1 stream", size::format(self.large.file_size));
        speeds(&mut out, &self.large, false);
        line!(out);
        let small = &self.small;
        let each = size::format(small.file_size);
        line!(out, "Small files: {} × {each}, {} at a time", number(small.files), self.jobs);
        speeds(&mut out, small, true);
        out
    }
}

/// A line for each round and one for the average, with files per second where there are many.
fn speeds(out: &mut String, measured: &Measured, per_file: bool) {
    let cell = |bytes_per_second: u64, seconds: f64| {
        let speed = format!("{}/s", size::format(bytes_per_second));
        if !per_file {
            return speed;
        }
        let rate = (measured.files as f64 / seconds.max(1e-9)).round() as u64;
        format!("{speed} ({} files/s)", number(rate))
    };
    let width = if per_file { 28 } else { 14 };
    line!(out, "  {:<9}{:<width$}read", "round", "write");
    let rounds = (1..).zip(&measured.runs).map(|(round, speed)| (round.to_string(), speed));
    for (label, speed) in rounds.chain([("average".to_string(), &measured.average)]) {
        let write = cell(speed.write_bytes_per_second, speed.write_seconds);
        let read = cell(speed.read_bytes_per_second, speed.read_seconds);
        line!(out, "  {label:<9}{write:<width$}{read}");
    }
}

impl Text for ConfigInitReport {
    fn text(&self) -> String {
        // The commands that follow need `--config` unless the file is in the usual place.
        let usual = default_path().is_ok_and(|path| path.display().to_string() == self.path);
        let config = if usual { String::new() } else { format!(" --config '{}'", self.path) };
        format!(
            "Created {}\nNext: set `repo` (or `[smb]`) and the `folders` or [[source]] entries with\n  \
             chronocopy{config} config edit\nthen run\n  chronocopy{config} config check\n  chronocopy{config} repo init\n",
            self.path
        )
    }
}

impl Text for ConfigPathReport {
    fn text(&self) -> String {
        format!("{}\n", self.path)
    }
}

impl Text for ConfigEditReport {
    fn text(&self) -> String {
        format!("Edited {}\n", self.path)
    }
}

impl Text for ConfigReport {
    fn text(&self) -> String {
        let mut out = String::new();
        line!(out, "repository  {}", self.repository);
        line!(out, "host        {}", self.host);
        line!(out, "jobs        {}", self.jobs);
        for source in &self.sources {
            line!(out, "source      {}  {}", source.name, source.path);
            if !source.include.is_empty() {
                line!(out, "  include   {}", source.include.join("  "));
            }
            if !source.exclude.is_empty() {
                line!(out, "  exclude   {}", source.exclude.join("  "));
            }
            if source.gitignore {
                line!(out, "  gitignore obeyed");
            }
            if !source.gitignore_keep.is_empty() {
                line!(out, "  keep      {}", source.gitignore_keep.join("  "));
            }
        }
        let limits: String = self
            .limits_by_extension
            .iter()
            .map(|(extension, limit)| format!(", .{extension} {}", size::format(*limit)))
            .collect();
        line!(out, "large files over {}{limits} keep no history", size::format(self.default_limit));
        let keep = self.keep_days.map_or_else(|| "not set".into(), |days| format!("{days} days"));
        let daily = self.compress_after_days.map_or_else(String::new, |days| format!(", daily after {days} days"));
        line!(out, "retention   {keep}{daily}");
        if self.connected {
            line!(out, "Connected: the repository is readable and writable.");
        }
        out
    }
}

/// The folders of one source with their totals, then the source's own.
fn folder_lines(out: &mut String, folders: &[FolderTotal], total: Count) {
    for folder in folders {
        let name = folder.path.as_ref().map(|path| format!("{path}/  ")).unwrap_or_default();
        let here = if folder.direct_only { " directly here" } else { "" };
        let count = files(folder.total.files);
        line!(out, "{:>10}  {name}({count}{here})", size::format(folder.total.bytes));
    }
    line!(out, "  {}, {}", files(total.files), size::format(total.bytes));
    line!(out);
}

impl Text for EvaluateReport {
    fn text(&self) -> String {
        let mut out = String::new();
        for source in &self.sources {
            line!(out, "source {}  {}", source.name, source.path);
            if let Some(reason) = &source.skipped {
                line!(out, "  skipped: {reason}");
                continue;
            }
            for file in &source.files {
                line!(out, "{:>10}  {}{}", size::format(file.size), file.path, current_mark(file.store));
            }
            folder_lines(&mut out, source.folders.as_deref().unwrap_or_default(), source.total);
        }
        line!(out, "{}, {} in total", files(self.total.files), size::format(self.total.bytes));
        out
    }
}

impl Text for ScheduleInstallReport {
    fn text(&self) -> String {
        let upkeep: Vec<_> = self
            .maintain
            .iter()
            .map(|upkeep| match upkeep {
                Upkeep::Compress => "`compress` once a day",
                Upkeep::Cleanup => "`cleanup` once a week",
            })
            .collect();
        let maintenance = self.maintain_hour.map_or_else(String::new, |hour| {
            let (hour, upkeep) = (hour.get(), upkeep.join(" and "));
            format!("After the backup, from {hour:02}:00 on, it runs {upkeep}, deleting from the NAS without asking.\n")
        });
        if self.dry_run {
            return format!("Would write {}:\n\n{}{maintenance}", self.plist, self.agent);
        }
        let often = match self.every_hours {
            1 => "every hour".into(),
            hours => format!("every {hours} hours"),
        };
        let program = self.command.first().map(String::as_str).unwrap_or_default();
        format!(
            "Installed {}\n\
             {program} now backs up {often}; the output goes to {}\n{maintenance}\n\
             Run it now: launchctl kickstart gui/$(id -u)/{LABEL}\n\
             If the log says that a source was skipped, give chronocopy Full Disk Access under\n\
             System Settings → Privacy & Security.\n",
            self.plist, self.log,
        )
    }
}

impl Scheduler {
    fn text(&self) -> String {
        let file = short(&self.plist);
        let (with, flag) = self.maintain_hour.map(Hour::get).map_or_else(Default::default, |hour| {
            (format!(", with maintenance from {hour:02}:00"), format!(" --maintain {hour}"))
        });
        match (self.installed, self.loaded) {
            (true, true) => format!("Scheduler installed and loaded{with} ({file})"),
            (true, false) => {
                format!("Scheduler installed but not loaded; run `chronocopy schedule install{flag}` to load it")
            }
            (false, false) => "Scheduler not installed; run `chronocopy schedule install`".into(),
            (false, true) => {
                "Scheduler loaded, but the agent file is missing; run `chronocopy schedule install` again".into()
            }
        }
    }
}

impl Text for ScheduleStatusReport {
    fn text(&self) -> String {
        format!("{}\n", self.scheduler.text())
    }
}

impl Text for ScheduleLogReport {
    fn text(&self) -> String {
        let mut out = String::new();
        let file = short(&self.log);
        if !self.exists {
            line!(out, "No scheduled run has written a log yet ({file} does not exist).");
            line!(out, "Run `chronocopy schedule status` to see whether it is installed.");
        } else if self.total_runs == 0 {
            line!(out, "The log {file} is empty.");
        } else if self.runs.is_empty() {
            line!(out, "None of the {} runs in {file} ended in an error.", self.total_runs);
        }
        for (index, run) in self.runs.iter().enumerate() {
            if index > 0 {
                line!(out);
            }
            let start = run
                .started
                .as_ref()
                .map_or_else(|| "(no start time)".into(), |time| time.format("%Y-%m-%d %H:%M:%S").to_string());
            match run.outcome {
                RunOutcome::Ok => line!(out, "--- {start}"),
                RunOutcome::Warnings => line!(out, "--- {start}  warnings"),
                RunOutcome::Failed => line!(out, "--- {start}  failed"),
            }
            run.output.lines().for_each(|output| line!(out, "{output}"));
        }
        out
    }
}

impl Text for ScheduleUninstallReport {
    fn text(&self) -> String {
        if self.removed { format!("Removed {}\n", self.plist) } else { "Nothing is scheduled.\n".into() }
    }
}

impl Text for PsReport {
    fn text(&self) -> String {
        let mut out = String::new();
        if self.local.is_empty() {
            line!(out, "No other chronocopy is running on this Mac.");
        } else {
            line!(out, "This Mac");
            line!(out, "  {:<6} {:<17} command", "pid", "started");
            for run in &self.local {
                line!(out, "  {:<6} {:<17} {}", run.pid, minute(&run.started_at), run.command);
            }
        }
        let Some(locks) = &self.repository else { return out };
        line!(out);
        if locks.is_empty() {
            line!(out, "No host holds a lock in the repository.");
        } else {
            line!(out, "Repository locks");
            for lock in locks {
                let host = lock.host.as_deref().unwrap_or("?");
                let operation = match lock.operation {
                    Operation::Backup => "backup",
                    Operation::Maintenance => "maintenance",
                };
                let pid = lock.pid.map_or_else(|| "?".into(), |pid| pid.to_string());
                let since = lock.since.as_ref().map_or_else(|| "?".into(), minute);
                let stale = if lock.stale { "  stale" } else { "" };
                line!(out, "  {host:<16} {operation:<12} pid {pid:<6} since {since}{stale}");
            }
        }
        if locks.iter().any(|lock| lock.stale) {
            line!(out, "A stale lock was left by a crashed run. Clear it with `chronocopy backup --break-lock`.");
        }
        line!(out, "Other hosts' check, diff, status and restore take no lock and are not shown.");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::schedule::LogRun;

    #[test]
    fn a_hostile_file_name_cannot_forge_lines_or_move_the_cursor() {
        use crate::{
            commands::{Count, purge::PurgeReport},
            domain::types::{FileKey, RelPath, SourceName},
        };

        let key =
            FileKey::new(SourceName::parse("docs").unwrap(), RelPath::parse("a\n[100%] forged\x1b[2J\rb").unwrap());
        let report = PurgeReport {
            dry_run: true,
            files: vec![key],
            snapshots_touched: 1,
            freed: Count::default(),
            warnings: vec![],
        };
        let text = report.text();
        assert!(text.contains("docs/a?[100%] forged?[2J?b"), "{text:?}");
        assert_eq!(text.lines().count(), 2, "{text:?}");
        assert!(!text.contains(['\x1b', '\r']));
        assert_eq!(safe("plain, with ünïcode"), "plain, with ünïcode");
    }

    #[test]
    fn thousands_are_separated() {
        assert_eq!(number(0), "0");
        assert_eq!(number(999), "999");
        assert_eq!(number(12340), "12,340");
        assert_eq!(number(1_000_000), "1,000,000");
    }

    #[test]
    fn the_log_text_marks_runs_that_went_wrong() {
        let run = |outcome, output: &str| LogRun { started: None, outcome, output: output.into() };
        let report = ScheduleLogReport {
            log: "/x/log".into(),
            exists: true,
            total_runs: 2,
            runs: vec![run(RunOutcome::Ok, "fine"), run(RunOutcome::Failed, "error: no\nsecond \x1b[31mline")],
            warnings: vec![],
        };
        assert_eq!(
            report.text(),
            "--- (no start time)\nfine\n\n--- (no start time)  failed\nerror: no\nsecond ?[31mline\n"
        );
        let none = ScheduleLogReport { runs: vec![], ..report };
        assert!(none.text().contains("None of the 2 runs"), "{}", none.text());
    }

    #[test]
    fn the_scheduler_text_tells_what_to_do() {
        let scheduler = |installed, loaded, hour: Option<&str>| {
            let maintain_hour = hour.map(|hour| hour.parse().unwrap());
            Scheduler { plist: "/x/a.plist".into(), installed, loaded, maintain_hour }
        };
        let text = |installed, loaded| scheduler(installed, loaded, None).text();
        assert!(scheduler(true, true, Some("9")).text().contains("with maintenance from 09:00"));
        assert!(scheduler(true, false, Some("13")).text().contains("schedule install --maintain 13"));
        assert!(text(true, true).contains("installed and loaded") && text(true, true).contains("/x/a.plist"));
        assert!(text(true, false).contains("not loaded") && text(true, false).contains("schedule install"));
        assert!(text(false, false).contains("not installed"));
        assert!(text(false, true).contains("file is missing"));
    }
}
