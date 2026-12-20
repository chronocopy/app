//! The repository on the share. Nothing else builds paths there, writes or deletes.

pub mod lock;

use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use walkdir::WalkDir;

use crate::{
    domain::{
        failure::{Code, Failure},
        manifest::{FORMAT, Manifest, TOOL_VERSION},
        refs::StoredFile,
        types::{ContentHash, FileKey, FileMode, HostName, RelPath, SnapshotId, SourceName},
    },
    infra::sys,
};

const DESCRIPTOR: &str = "repo.toml";
const SUFFIX: &str = ".json.zst";

#[derive(Debug, Serialize, Deserialize)]
struct Descriptor {
    format: u32,
    created_at: DateTime<Utc>,
    created_by: String,
}

/// Why a file could not be stored. The two sides are handled differently.
#[derive(Debug)]
pub enum CopyError {
    Source(io::Error),
    Destination(io::Error),
    /// The source file changed while it was read.
    Changed,
}

#[derive(Debug, Clone, Copy)]
pub struct Copied {
    pub hash: ContentHash,
    pub size: u64,
}

/// A stored file as found on the share.
#[derive(Debug)]
pub struct Found {
    pub file: StoredFile,
    pub size: u64,
}

const CHUNK: usize = 1 << 20;

/// Reads to the end, handing on one chunk at a time.
fn for_chunks<E>(
    input: &mut File,
    read_failed: impl Fn(io::Error) -> E,
    mut each: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let mut buffer = vec![0; CHUNK];
    loop {
        match input.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(read) => each(&buffer[..read])?,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(read_failed(error)),
        }
    }
}

/// `on_read` is told how many bytes each chunk had.
pub fn hash_file(path: &Path, on_read: impl Fn(u64)) -> io::Result<ContentHash> {
    let mut hasher = blake3::Hasher::new();
    for_chunks(&mut File::open(path)?, std::convert::identity, |chunk| {
        hasher.update(chunk);
        on_read(chunk.len() as u64);
        Ok(())
    })?;
    Ok(hasher.finalize().into())
}

pub fn mtime_nanos(metadata: &fs::Metadata) -> i64 {
    use std::os::unix::fs::MetadataExt;
    metadata.mtime().saturating_mul(1_000_000_000).saturating_add(metadata.mtime_nsec())
}

pub fn system_time(nanos: i64) -> SystemTime {
    let offset = Duration::from_nanos(nanos.unsigned_abs());
    if nanos >= 0 { UNIX_EPOCH + offset } else { UNIX_EPOCH - offset }
}

/// Copies `source` into `target`, hashing on the way. `accept` sees the result before anything is
/// renamed into place, so a half-written or unwanted file never appears under `target`.
pub fn copy_atomic(
    source: &Path,
    temporary: &Path,
    target: &Path,
    mtime: i64,
    mode: Option<FileMode>,
    on_copied: &dyn Fn(u64),
    accept: impl FnOnce(&Copied) -> bool,
) -> Result<Copied, CopyError> {
    use CopyError::{Changed, Destination, Source};

    let mut input = File::open(source).map_err(Source)?;
    let guard = Temporary::create(temporary).map_err(Destination)?;
    let permit = |bits| guard.file.set_permissions(fs::Permissions::from_mode(bits)).map_err(Destination);
    // Private until complete, so a secret is never readable more widely than its original.
    if mode.is_some() {
        permit(0o600)?;
    }
    let mut output = &guard.file;
    let mut hasher = blake3::Hasher::new();
    let mut size = 0;
    for_chunks(&mut input, Source, |chunk| {
        hasher.update(chunk);
        output.write_all(chunk).map_err(Destination)?;
        size += chunk.len() as u64;
        on_copied(chunk.len() as u64);
        Ok(())
    })?;
    let copied = Copied { hash: hasher.finalize().into(), size };
    if !accept(&copied) {
        return Err(Changed);
    }
    sys::sync(&guard.file).map_err(Destination)?;
    // Some servers refuse to set times; the manifest is what counts.
    let _ = guard.file.set_modified(system_time(mtime));
    if let Some(mode) = mode {
        permit(mode.bits())?;
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(Destination)?;
    }
    guard.persist(target).map_err(Destination)?;
    Ok(copied)
}

/// A file that is deleted again unless it is renamed into place.
struct Temporary {
    path: Option<PathBuf>,
    file: File,
}

impl Temporary {
    fn create(path: &Path) -> io::Result<Self> {
        let file = File::options().write(true).create_new(true).open(path)?;
        Ok(Self { path: Some(path.into()), file })
    }

    fn persist(mut self, target: &Path) -> io::Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        fs::rename(path, target)?;
        self.path = None;
        Ok(())
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = fs::remove_file(path);
        }
    }
}

/// Servers may change the case or Unicode form of a name. Comparing folded names means a file that
/// is still referenced is never mistaken for an orphan.
fn folded(file: &StoredFile) -> StoredFile {
    let fold = |text: &str| text.nfc().collect::<String>().to_lowercase().nfc().collect::<String>();
    let StoredFile::Current(host, key) = file else { return file.clone() };
    let parts = (
        HostName::parse(&fold(host.as_str())),
        SourceName::parse(&fold(key.source.as_str())),
        RelPath::parse(&fold(key.path.as_str())),
    );
    match parts {
        (Ok(host), Ok(source), Ok(path)) => StoredFile::Current(host, FileKey::new(source, path)),
        _ => file.clone(),
    }
}

/// The entries of `files` that `live` does not need.
pub fn orphans<'a, 'b>(found: &'a [Found], live: impl Iterator<Item = &'b StoredFile>) -> Vec<&'a Found> {
    let live: BTreeSet<StoredFile> = live.map(folded).collect();
    found.iter().filter(|found| !live.contains(&folded(&found.file))).collect()
}

#[derive(Debug, Clone)]
pub struct Repo {
    root: PathBuf,
}

impl Repo {
    /// Refuses a folder without `repo.toml`, so an unmounted share is never written to.
    pub fn open(root: &Path) -> Result<Self> {
        let path = root.join(DESCRIPTOR);
        let text = fs::read_to_string(&path).map_err(|error| {
            Failure::new(
                Code::Repository,
                format!("no repository at {} ({error})", root.display()),
                "Check that the share is mounted, or create the repository with `chronocopy init`.",
            )
        })?;
        let descriptor: Descriptor = toml::from_str(&text).with_context(|| format!("invalid {}", path.display()))?;
        ensure!(
            descriptor.format <= FORMAT,
            Failure::new(
                Code::Repository,
                format!("this repository was created by {} in a newer format", descriptor.created_by),
                "Update chronocopy.",
            )
        );
        Ok(Self { root: root.into() })
    }

    /// Creates the layout. The parent must exist: a missing one usually means an unmounted share.
    pub fn init(root: &Path, now: DateTime<Utc>) -> Result<Self> {
        if root.join(DESCRIPTOR).exists() {
            bail!(Failure::new(
                Code::Repository,
                format!("{} is already a repository", root.display()),
                "Nothing to do.",
            ));
        }
        match fs::create_dir(root) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                let hint = "Mount the share and make sure the parent folder exists.";
                bail!(Failure::new(Code::Repository, format!("cannot create {}: {error}", root.display()), hint));
            }
            _ => {}
        }
        let repo = Self { root: root.into() };
        for folder in ["objects", "current", "snapshots", "inventory", "locks", "tmp"] {
            fs::create_dir_all(root.join(folder)).with_context(|| format!("cannot create {folder}"))?;
        }
        let descriptor =
            Descriptor { format: FORMAT, created_at: now, created_by: format!("chronocopy {TOOL_VERSION}") };
        repo.write(&root.join(DESCRIPTOR), toml::to_string(&descriptor)?.as_bytes())?;
        Ok(repo)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn check_writable(&self) -> Result<()> {
        let probe = self.temporary();
        Temporary::create(&probe)
            .map(drop)
            .with_context(|| format!("the repository {} is not writable", self.root.display()))
    }

    pub fn free_space(&self) -> io::Result<u64> {
        sys::free_space(&self.root)
    }

    /// A new, unused path in `tmp/`, unique across the Macs that share the repository.
    fn temporary(&self) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let number = COUNTER.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        self.root.join("tmp").join(format!("{}-{stamp}-{number}", std::process::id()))
    }

    fn write(&self, target: &Path, bytes: &[u8]) -> Result<()> {
        let attempt = || {
            let temporary = Temporary::create(&self.temporary())?;
            (&temporary.file).write_all(bytes)?;
            sys::sync(&temporary.file)?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            temporary.persist(target)
        };
        attempt().with_context(|| format!("cannot write {}", target.display()))
    }

    pub fn path_of(&self, file: &StoredFile) -> PathBuf {
        match file {
            StoredFile::Object(hash) => {
                let hex = hash.hex();
                self.root.join("objects").join(&hex[..2]).join(&hex[2..4]).join(&hex)
            }
            StoredFile::Current(host, key) => {
                self.root.join("current").join(host.as_str()).join(key.source.as_str()).join(key.path.as_str())
            }
        }
    }

    pub fn has(&self, file: &StoredFile, size: u64) -> bool {
        fs::metadata(self.path_of(file)).is_ok_and(|m| m.is_file() && m.len() == size)
    }

    pub fn put(
        &self,
        source: &Path,
        file: &StoredFile,
        mtime: i64,
        on_copied: &dyn Fn(u64),
        accept: impl FnOnce(&Copied) -> bool,
    ) -> Result<Copied, CopyError> {
        copy_atomic(source, &self.temporary(), &self.path_of(file), mtime, None, on_copied, accept)
    }

    /// Whether the current copy is still the one written for a file of this size and time. An
    /// interrupted run can have replaced it since the manifest was written.
    pub fn holds_current(&self, file: &StoredFile, size: u64, mtime: i64) -> bool {
        fs::metadata(self.path_of(file)).is_ok_and(|m| m.len() == size && same_time(mtime_nanos(&m), mtime))
    }

    pub fn set_mtime(&self, file: &StoredFile, mtime: i64) {
        // Some servers refuse; the file is then simply copied again next time.
        let _ = File::options().write(true).open(self.path_of(file)).and_then(|f| f.set_modified(system_time(mtime)));
    }

    /// Stores content that was hashed beforehand, refusing anything else.
    pub fn put_object(
        &self,
        source: &Path,
        hash: ContentHash,
        mtime: i64,
        on_copied: &dyn Fn(u64),
        accept: impl FnOnce(&Copied) -> bool,
    ) -> Result<Copied, CopyError> {
        self.put(source, &StoredFile::Object(hash), mtime, on_copied, |copied| copied.hash == hash && accept(copied))
    }

    /// Everything stored under `objects/` and `current/`.
    pub fn stored_files(&self) -> Result<Vec<Found>> {
        let mut found = Vec::new();
        for folder in ["objects", "current"] {
            let base = self.root.join(folder);
            for entry in WalkDir::new(&base).min_depth(1) {
                let entry = entry.with_context(|| format!("cannot list {}", base.display()))?;
                if !entry.file_type().is_file() {
                    continue;
                }
                let relative = entry.path().strip_prefix(&base).ok().and_then(Path::to_str);
                let file = match (folder, relative) {
                    ("objects", _) => {
                        entry.file_name().to_str().and_then(|n| ContentHash::parse(n).ok()).map(StoredFile::Object)
                    }
                    (_, Some(relative)) => parse_current(relative),
                    _ => None,
                };
                // Anything that is not ours stays where it is.
                if let Some(file) = file {
                    found.push(Found { file, size: entry.metadata()?.len() });
                }
            }
        }
        Ok(found)
    }

    pub fn remove(&self, file: &StoredFile) -> Result<()> {
        let path = self.path_of(file);
        ignore_missing(fs::remove_file(&path)).with_context(|| format!("cannot delete {}", path.display()))?;
        // Tidy up emptied folders; removing a folder that still has content fails harmlessly.
        let top = self.root.join(match file {
            StoredFile::Object(_) => "objects",
            StoredFile::Current(..) => "current",
        });
        let _ = path.ancestors().skip(1).take_while(|folder| *folder != top).try_for_each(fs::remove_dir);
        Ok(())
    }

    /// Removes leftovers of interrupted runs. Only safe while no backup can be running.
    pub fn clear_temporary(&self) -> Result<()> {
        for entry in fs::read_dir(self.root.join("tmp"))? {
            ignore_missing(fs::remove_file(entry?.path()))?;
        }
        Ok(())
    }

    /// Hosts that have snapshots or an inventory, sorted.
    pub fn hosts(&self) -> Result<Vec<HostName>> {
        let mut hosts = BTreeSet::new();
        for folder in ["snapshots", "inventory"] {
            let folder = self.root.join(folder);
            for entry in fs::read_dir(&folder).with_context(|| format!("cannot list {}", folder.display()))? {
                let name = entry?.file_name();
                let name = name.to_str().map(|n| n.strip_suffix(SUFFIX).unwrap_or(n));
                hosts.extend(name.filter(|n| !n.starts_with('.')).and_then(|n| HostName::parse(n).ok()));
            }
        }
        Ok(hosts.into_iter().collect())
    }

    /// Oldest first.
    pub fn snapshot_ids(&self, host: &HostName) -> Result<Vec<SnapshotId>> {
        let folder = self.root.join("snapshots").join(host.as_str());
        let entries = match fs::read_dir(&folder) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(vec![]),
            entries => entries.with_context(|| format!("cannot list {}", folder.display()))?,
        };
        let mut ids = Vec::new();
        for entry in entries {
            let name = entry?.file_name();
            ids.extend(name.to_str().and_then(|n| n.strip_suffix(SUFFIX)).and_then(|n| SnapshotId::parse(n).ok()));
        }
        ids.sort();
        Ok(ids)
    }

    fn snapshot_path(&self, host: &HostName, id: SnapshotId) -> PathBuf {
        self.root.join("snapshots").join(host.as_str()).join(format!("{id}{SUFFIX}"))
    }

    fn inventory_path(&self, host: &HostName) -> PathBuf {
        self.root.join("inventory").join(format!("{host}{SUFFIX}"))
    }

    fn read_manifest(&self, path: &Path, host: &HostName) -> Result<Manifest> {
        let read = || -> Result<Manifest> {
            let bytes = zstd::decode_all(File::open(path)?)?;
            let mut manifest: Manifest = serde_json::from_slice(&bytes)?;
            manifest.check_format()?;
            // The folder it lives in is authoritative.
            manifest.host = host.clone();
            Ok(manifest)
        };
        read().with_context(|| {
            Failure::new(
                Code::Repository,
                format!("cannot read manifest {}", path.display()),
                "Run `chronocopy check` to find damaged data.",
            )
        })
    }

    pub fn load(&self, host: &HostName, id: SnapshotId) -> Result<Manifest> {
        self.read_manifest(&self.snapshot_path(host, id), host)
    }

    /// All snapshots of a host, oldest first.
    pub fn manifests(&self, host: &HostName) -> Result<Vec<Manifest>> {
        self.snapshot_ids(host)?.into_iter().map(|id| self.load(host, id)).collect()
    }

    /// The last known state of a host: its inventory, or the newest snapshot if that is newer
    /// (a run stopped between writing the two) or the inventory is missing.
    pub fn inventory(&self, host: &HostName) -> Result<Option<Manifest>> {
        let inventory = self.inventory_file(host)?;
        match self.snapshot_ids(host)?.last() {
            Some(&newest) if inventory.as_ref().is_none_or(|i| i.id < newest) => self.load(host, newest).map(Some),
            _ => Ok(inventory),
        }
    }

    /// The inventory itself, if it exists.
    pub fn inventory_file(&self, host: &HostName) -> Result<Option<Manifest>> {
        let path = self.inventory_path(host);
        path.try_exists()?.then(|| self.read_manifest(&path, host)).transpose()
    }

    pub fn has_snapshot(&self, host: &HostName, id: SnapshotId) -> Result<bool> {
        Ok(self.snapshot_path(host, id).try_exists()?)
    }

    fn encode(manifest: &Manifest) -> Result<Vec<u8>> {
        Ok(zstd::encode_all(serde_json::to_vec(manifest)?.as_slice(), 3)?)
    }

    pub fn save_snapshot(&self, manifest: &Manifest) -> Result<()> {
        self.write(&self.snapshot_path(&manifest.host, manifest.id), &Self::encode(manifest)?)
    }

    pub fn save_inventory(&self, manifest: &Manifest) -> Result<()> {
        self.write(&self.inventory_path(&manifest.host), &Self::encode(manifest)?)
    }

    pub fn delete_snapshot(&self, host: &HostName, id: SnapshotId) -> Result<()> {
        ignore_missing(fs::remove_file(self.snapshot_path(host, id)))
            .with_context(|| format!("cannot delete snapshot {id}"))
    }
}

/// Servers keep times with less precision than APFS.
pub fn same_time(a: i64, b: i64) -> bool {
    a.abs_diff(b) < 1_000_000
}

fn parse_current(relative: &str) -> Option<StoredFile> {
    let (host, rest) = relative.split_once('/')?;
    let (source, path) = rest.split_once('/')?;
    let key = FileKey::new(SourceName::parse(source).ok()?, RelPath::parse(path).ok()?);
    Some(StoredFile::Current(HostName::parse(host).ok()?, key))
}

fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_form_of_a_referenced_file_is_not_an_orphan() {
        let current = |path: &str| {
            StoredFile::Current(
                HostName::parse("h").unwrap(),
                FileKey::new(SourceName::parse("s").unwrap(), RelPath::parse(path).unwrap()),
            )
        };
        // Precomposed and decomposed "é", and a different case.
        let found = [Found { file: current("Caf\u{65}\u{301}.MOV"), size: 1 }, Found { file: current("x"), size: 1 }];
        let live = [current("caf\u{e9}.mov")];
        let orphaned: Vec<_> = orphans(&found, live.iter()).iter().map(|f| f.file.clone()).collect();
        assert_eq!(orphaned, [current("x")]);
    }
}
