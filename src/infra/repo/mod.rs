//! The repository on the share. Nothing else builds paths there, writes or deletes.

pub mod lock;
pub mod speedtest;

use std::{
    collections::{BTreeSet, HashMap},
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::{
    domain::{
        failure::{Code, Failure},
        manifest::{FORMAT, Manifest, TOOL_VERSION},
        refs::{self, StoredFile},
        types::{ContentHash, FileKey, HostName, Jobs, RelPath, SnapshotId, SourceName},
    },
    infra::{
        files::{Copied, CopyError, Temporary, copy_atomic, mtime_nanos, same_time, system_time},
        parallel, sys,
    },
};

const DESCRIPTOR: &str = "repo.toml";
const SUFFIX: &str = ".json.zst";

#[derive(Debug, Serialize, Deserialize)]
struct Descriptor {
    format: u32,
    created_at: DateTime<Utc>,
    created_by: String,
}

/// A stored file as found on the share.
#[derive(Debug)]
pub struct Found {
    pub file: StoredFile,
    pub size: u64,
}

/// The last known state of a host.
#[derive(Debug)]
pub struct Latest {
    pub manifest: Manifest,
    /// The inventory is missing or behind it, as after a run that stopped between writing the two.
    pub inventory_behind: bool,
}

/// Servers may change the case or Unicode form of a name. Comparing folded names means a file that
/// is still referenced is never mistaken for an orphan.
fn folded(file: &StoredFile) -> StoredFile {
    let fold = refs::fold;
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
                "Check that the share is mounted, or create the repository with `chronocopy repo init`.",
            )
        })?;
        let descriptor: Descriptor = toml::from_str(&text).with_context(|| format!("invalid {}", path.display()))?;
        if descriptor.format != FORMAT {
            let newer = descriptor.format > FORMAT;
            let hint = if newer {
                "Update chronocopy."
            } else {
                "Create a new repository in another folder with `chronocopy repo init`."
            };
            let age = if newer { "a newer" } else { "an older" };
            let message = format!("this repository was created by {} in {age} format", descriptor.created_by);
            bail!(Failure::new(Code::Repository, message, hint));
        }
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
        self.write_atomic(target, bytes).with_context(|| format!("cannot write {}", target.display()))
    }

    fn write_atomic(&self, target: &Path, bytes: &[u8]) -> io::Result<()> {
        let temporary = Temporary::create(&self.temporary())?;
        (&temporary.file).write_all(bytes)?;
        sys::sync(&temporary.file)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        temporary.persist(target)?;
        // Makes the rename durable where the share allows it; some servers refuse to sync a folder.
        if let Some(parent) = target.parent() {
            let _ = File::open(parent).and_then(|folder| folder.sync_all());
        }
        Ok(())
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
        let target = self.path_of(file);
        copy_atomic(source, &self.temporary(), &target, mtime, None, on_copied, |copied, _| accept(copied))
    }

    /// Stores a value that is held in memory, such as a large extended attribute, under its hash.
    pub fn put_bytes(&self, hash: ContentHash, bytes: &[u8]) -> io::Result<()> {
        if ContentHash::from(blake3::hash(bytes)) != hash {
            return Err(io::Error::new(ErrorKind::InvalidInput, "the content does not have the hash it is stored as"));
        }
        self.write_atomic(&self.path_of(&StoredFile::Object(hash)), bytes)
    }

    /// The content of an object of `size` bytes, checked against its hash.
    pub fn read_object(&self, hash: ContentHash, size: u64) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        File::open(self.path_of(&StoredFile::Object(hash)))?.take(size.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != size || ContentHash::from(blake3::hash(&bytes)) != hash {
            return Err(io::Error::new(ErrorKind::InvalidData, "the stored copy is damaged, run `chronocopy check`"));
        }
        Ok(bytes)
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

    /// Which of `files` are on the share, as `stored_files` would report them, without listing the whole
    /// repository, which takes many minutes over SMB. Like that listing, it never goes through a symlink.
    pub fn find<'a>(&self, files: impl IntoIterator<Item = &'a StoredFile>) -> Result<Vec<Found>> {
        let mut found = Vec::new();
        // Many files share folders, and each look is a round trip to the server.
        let mut real = HashMap::new();
        let mut is_folder = |folder: &Path| {
            *real.entry(folder.to_path_buf()).or_insert_with(|| fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()))
        };
        for file in files {
            let path = self.path_of(file);
            let metadata = match fs::symlink_metadata(&path) {
                Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => continue,
                metadata => metadata.with_context(|| format!("cannot look at {}", path.display()))?,
            };
            let mut folders = path.ancestors().skip(1).take_while(|folder| *folder != self.root);
            if metadata.is_file() && folders.all(&mut is_folder) {
                found.push(Found { file: file.clone(), size: metadata.len() });
            }
        }
        Ok(found)
    }

    /// Deletes stored files, `jobs` at a time, and then the folders that this emptied, trying each folder once
    /// however many files left it. The first file that cannot be deleted ends the run.
    pub fn remove_all(&self, files: &[&StoredFile], jobs: Jobs) -> Result<()> {
        parallel::run(jobs, files.len(), |index| {
            let path = self.path_of(files[index]);
            ignore_missing(fs::remove_file(&path)).with_context(|| format!("cannot delete {}", path.display()))
        })?;

        let mut emptied = BTreeSet::new();
        for file in files {
            let top = self.root.join(match file {
                StoredFile::Object(_) => "objects",
                StoredFile::Current(..) => "current",
            });
            let path = self.path_of(file);
            emptied.extend(path.ancestors().skip(1).take_while(|folder| *folder != top).map(Path::to_path_buf));
        }
        // A folder sorts before what is in it, so this goes from the inside out. Removing a folder that still
        // has content fails harmlessly.
        emptied.iter().rev().for_each(|folder| {
            let _ = fs::remove_dir(folder);
        });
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
    pub fn manifests(&self, host: &HostName, jobs: Jobs) -> Result<Vec<Manifest>> {
        self.load_all(host, &self.snapshot_ids(host)?, jobs)
    }

    /// The snapshots `ids`, in that order, read `jobs` at a time: each takes a few round trips.
    pub fn load_all(&self, host: &HostName, ids: &[SnapshotId], jobs: Jobs) -> Result<Vec<Manifest>> {
        parallel::run(jobs, ids.len(), |index| self.load(host, ids[index]))
    }

    /// The last known state of a host: its inventory, or the newest snapshot if that is newer
    /// (a run stopped between writing the two) or the inventory is missing.
    pub fn latest(&self, host: &HostName) -> Result<Option<Latest>> {
        let inventory = self.inventory_file(host)?;
        match self.snapshot_ids(host)?.last() {
            Some(&newest) if inventory.as_ref().is_none_or(|i| i.id < newest) => {
                Ok(Some(Latest { manifest: self.load(host, newest)?, inventory_behind: true }))
            }
            _ => Ok(inventory.map(|manifest| Latest { manifest, inventory_behind: false })),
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

    /// With a content checksum, so a truncated or damaged manifest is refused instead of half-read.
    fn encode(manifest: &Manifest) -> Result<Vec<u8>> {
        let mut encoder = zstd::Encoder::new(Vec::new(), 3)?;
        encoder.include_checksum(true)?;
        encoder.write_all(&serde_json::to_vec(manifest)?)?;
        Ok(encoder.finish()?)
    }

    /// Writes a new snapshot and then the inventory, which hold the same bytes and so are encoded once.
    pub fn publish(&self, manifest: &Manifest) -> Result<()> {
        let bytes = Self::encode(manifest)?;
        self.write(&self.snapshot_path(&manifest.host, manifest.id), &bytes)?;
        self.write(&self.inventory_path(&manifest.host), &bytes)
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

    fn repository() -> (tempfile::TempDir, Repo) {
        let folder = tempfile::tempdir().unwrap();
        let repo = Repo::init(&folder.path().join("repo"), Utc::now()).unwrap();
        (folder, repo)
    }

    #[test]
    fn only_our_own_files_are_listed_and_deleted() {
        let (_folder, repo) = repository();
        let hash = ContentHash::from(blake3::hash(b"x"));
        let object = StoredFile::Object(hash);
        let key = FileKey::new(SourceName::parse("docs").unwrap(), RelPath::parse("a/b.txt").unwrap());
        let current = StoredFile::Current(HostName::parse("h").unwrap(), key);
        for file in [&object, &current] {
            let path = repo.path_of(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "x").unwrap();
        }
        let root = repo.root();
        // Things that a share or a person leaves around, and that are not ours.
        fs::write(root.join("objects/readme.txt"), "x").unwrap();
        fs::write(root.join("objects/._junk"), "x").unwrap();
        fs::write(root.join("current/loose-file"), "x").unwrap();

        let found: Vec<_> = repo.stored_files().unwrap().into_iter().map(|found| found.file).collect();
        assert_eq!(found, [object.clone(), current.clone()]);

        let remove = |file: &StoredFile| repo.remove_all(&[file], Jobs::default()).unwrap();
        remove(&current);
        assert!(!root.join("current/h").exists(), "emptied folders are tidied up");
        assert!(root.join("current/loose-file").exists() && root.join("objects/readme.txt").exists());
        remove(&object);
        remove(&object);
        assert!(root.join("objects").exists() && root.join("current").exists());
    }

    #[test]
    fn many_files_are_removed_at_once_and_only_emptied_folders_go_with_them() {
        let (_folder, repo) = repository();
        let current = |path: String| {
            let key = FileKey::new(SourceName::parse("docs").unwrap(), RelPath::parse(&path).unwrap());
            StoredFile::Current(HostName::parse("h").unwrap(), key)
        };
        let put = |file: &StoredFile| {
            let path = repo.path_of(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        };
        let mut doomed: Vec<_> = (0..50).map(|n| current(format!("gone/{}/f{n}", n % 3))).collect();
        doomed.extend((0..50u32).map(|n| StoredFile::Object(blake3::hash(&n.to_le_bytes()).into())));
        doomed.extend((0..10).map(|n| current(format!("shared/deep/f{n}"))));
        doomed.iter().for_each(put);
        let kept = current("shared/kept".into());
        put(&kept);
        // One that is already gone does not stop the others.
        doomed.push(current("never/there".into()));

        repo.remove_all(&doomed.iter().collect::<Vec<_>>(), Jobs::new(8).unwrap()).unwrap();

        let left: Vec<_> = repo.stored_files().unwrap().into_iter().map(|found| found.file).collect();
        assert_eq!(left, [kept]);
        let entries = |folder: &str| fs::read_dir(repo.root().join(folder)).unwrap().count();
        assert_eq!((entries("objects"), entries("current/h/docs"), entries("current/h/docs/shared")), (0, 1, 1));
    }

    #[test]
    fn named_files_are_found_but_never_through_a_symlink() {
        let (folder, repo) = repository();
        let current = |path: &str| {
            let key = FileKey::new(SourceName::parse("docs").unwrap(), RelPath::parse(path).unwrap());
            StoredFile::Current(HostName::parse("h").unwrap(), key)
        };
        let outside = folder.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("x"), "not ours").unwrap();
        fs::create_dir_all(repo.root().join("current/h/docs")).unwrap();
        fs::write(repo.path_of(&current("there")), "x").unwrap();
        std::os::unix::fs::symlink(&outside, repo.root().join("current/h/docs/link")).unwrap();
        std::os::unix::fs::symlink(outside.join("x"), repo.path_of(&current("linked file"))).unwrap();

        let asked = ["there", "gone", "there/below a file", "link/x", "linked file"].map(current);
        let found: Vec<_> = repo.find(&asked).unwrap().into_iter().map(|found| found.file).collect();
        assert_eq!(found, [current("there")]);
    }

    #[test]
    fn a_truncated_or_damaged_manifest_is_refused() {
        let (_folder, repo) = repository();
        let host = HostName::parse("h").unwrap();
        let entry = |n: u32| {
            let text = format!(
                r#"{{"source":"docs","path":"f{n}.txt","size":1,"mtime":0,"hash":"{}","store":"object","attributes":{{}}}}"#,
                blake3::hash(&n.to_le_bytes()).to_hex()
            );
            serde_json::from_str(&text).unwrap()
        };
        let manifest =
            Manifest::new(host.clone(), SnapshotId::at(Utc::now()), vec![], (0..200).map(entry).collect(), vec![]);
        repo.save_snapshot(&manifest).unwrap();
        let id = manifest.id;
        assert_eq!(repo.load(&host, id).unwrap(), manifest);

        let path = repo.snapshot_path(&host, id);
        let good = fs::read(&path).unwrap();
        fs::write(&path, &good[..good.len() - 7]).unwrap();
        assert!(repo.load(&host, id).is_err(), "truncated");
        for at in [good.len() / 2, good.len() - 1] {
            let mut flipped = good.clone();
            flipped[at] ^= 0x01;
            fs::write(&path, flipped).unwrap();
            assert!(repo.load(&host, id).is_err(), "bit flipped at {at}");
        }
    }

    #[test]
    fn manifests_read_at_once_come_back_oldest_first_and_a_damaged_one_fails() {
        let (_folder, repo) = repository();
        let host = HostName::parse("h").unwrap();
        let mut id = SnapshotId::at(Utc::now());
        let ids: Vec<_> = (0..40)
            .map(|_| {
                id = id.next();
                repo.save_snapshot(&Manifest::new(host.clone(), id, vec![], vec![], vec![])).unwrap();
                id
            })
            .collect();
        let jobs = Jobs::new(8).unwrap();
        let read: Vec<_> = repo.manifests(&host, jobs).unwrap().into_iter().map(|manifest| manifest.id).collect();
        assert_eq!(read, ids);

        fs::write(repo.snapshot_path(&host, ids[7]), "damaged").unwrap();
        fs::write(repo.snapshot_path(&host, ids[20]), "damaged").unwrap();
        let error = format!("{:#}", repo.manifests(&host, jobs).unwrap_err());
        assert!(error.contains(&ids[7].to_string()), "{error}");
    }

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
