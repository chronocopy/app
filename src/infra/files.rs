//! Local-file primitives: hashing, times and the atomic copy that backup, restore and the repository share.

use std::{
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use xattr::FileExt;

use crate::{
    domain::{
        attributes::{self, Attributes, Value},
        types::{ContentHash, FileMode},
    },
    infra::sys,
};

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

const CHUNK: usize = 1 << 20;

/// Reads to the end, handing on one chunk at a time.
pub(crate) fn for_chunks<E>(
    input: &mut File,
    read_failed: impl Fn(io::Error) -> E,
    mut each: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    // A small file does not need a megabyte; a file that grows meanwhile is simply read in more rounds.
    let wanted = input.metadata().map_or(CHUNK as u64, |metadata| metadata.len());
    let mut buffer = vec![0; wanted.clamp(1, CHUNK as u64) as usize];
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

/// The extended attributes of `path` itself, never of what a link points to. A file system that has none is
/// not an error.
pub fn read_attributes(path: &Path) -> io::Result<Attributes> {
    let names = match xattr::list(path) {
        // Two numbers on macOS, one on Linux, so they cannot be two patterns.
        Err(error) if error.raw_os_error().is_some_and(|code| [libc::ENOTSUP, libc::EOPNOTSUPP].contains(&code)) => {
            return Ok(Attributes::default());
        }
        names => names?,
    };
    names
        .filter_map(|name| name.into_string().ok())
        .filter(|name| attributes::is_recorded(name))
        // One that is gone again by now is simply not there.
        .filter_map(|name| read_attribute(path, &name).map(|value| value.map(|v| (name, Value::of(v)))).transpose())
        .collect::<io::Result<Vec<_>>>()
        .map(|values| values.into_iter().collect())
}

pub fn read_attribute(path: &Path, name: &str) -> io::Result<Option<Vec<u8>>> {
    match xattr::get(path, name)? {
        // macOS hands this one out in parts, and the first part would pass for the whole.
        Some(_) if name == "com.apple.ResourceFork" => fs::read(path.join("..namedfork/rsrc")).map(Some),
        value => Ok(value),
    }
}

/// Sets attributes on an open file. Returns what could not be set.
pub fn set_attributes(file: &File, values: &[(String, Vec<u8>)]) -> Vec<String> {
    values
        .iter()
        .filter_map(|(name, value)| {
            let error = file.set_xattr(name, value).err()?;
            Some(format!("cannot set the attribute {name}: {error}"))
        })
        .collect()
}

/// Like `set_attributes` for a folder. With `keep`, one that the folder has already stays as it is.
pub fn set_folder_attributes(folder: &Path, values: &[(String, Vec<u8>)], keep: bool) -> Vec<String> {
    values
        .iter()
        .filter(|(name, _)| !(keep && matches!(xattr::get(folder, name), Ok(Some(_)))))
        .filter_map(|(name, value)| {
            let error = xattr::set(folder, name, value).err()?;
            Some(format!("cannot set the attribute {name}: {error}"))
        })
        .collect()
}

/// Makes a link to `target` under another name first, so that what is at `path` is replaced whole.
pub fn link_atomic(target: &str, temporary: &Path, path: &Path) -> io::Result<()> {
    symlink(target, temporary)?;
    let removal = Removal(Some(temporary.into()));
    fs::rename(temporary, path)?;
    removal.disarm();
    Ok(())
}

/// Copies `source` into `target`, hashing on the way. `accept` sees the result before anything is
/// renamed into place, so a half-written or unwanted file never appears under `target`. It also gets the
/// complete file, still under its temporary name, to add to it.
pub fn copy_atomic(
    source: &Path,
    temporary: &Path,
    target: &Path,
    mtime: i64,
    mode: Option<FileMode>,
    on_copied: &dyn Fn(u64),
    accept: impl FnOnce(&Copied, &File) -> bool,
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
    if !accept(&copied, &guard.file) {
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
pub struct Temporary {
    // Before `removal`, so that it is closed first: a share that has just refused the data refuses to delete
    // a file that is still open, and the file would stay behind.
    pub file: File,
    removal: Removal,
}

impl Temporary {
    pub fn create(path: &Path) -> io::Result<Self> {
        let file = File::options().write(true).create_new(true).open(path)?;
        Ok(Self { file, removal: Removal(Some(path.into())) })
    }

    /// Closes the file and keeps only the duty to delete it, for holding many files at once.
    pub fn close(self) -> Removal {
        self.removal
    }

    pub fn persist(mut self, target: &Path) -> io::Result<()> {
        let Some(path) = &self.removal.0 else { return Ok(()) };
        fs::rename(path, target)?;
        self.removal.0 = None;
        Ok(())
    }
}

/// Deletes the file at its path when dropped.
pub struct Removal(Option<PathBuf>);

impl Removal {
    /// Keeps the file after all.
    fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for Removal {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

/// Servers keep times with less precision than APFS.
pub fn same_time(a: i64, b: i64) -> bool {
    a.abs_diff(b) < 1_000_000
}

#[cfg(test)]
mod tests {
    use super::*;

    const MTIME: i64 = 1_700_000_000_000_000_000;

    #[test]
    fn a_rejected_copy_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let (source, temporary, target) =
            (folder.path().join("source"), folder.path().join("temporary"), folder.path().join("out/target"));
        fs::write(&source, "content").unwrap();
        let result = copy_atomic(&source, &temporary, &target, MTIME, None, &|_| {}, |_, _| false);
        assert!(matches!(result, Err(CopyError::Changed)), "{result:?}");
        assert!(!target.exists() && !temporary.exists());
    }

    #[test]
    fn a_missing_source_is_the_sources_fault() {
        let folder = tempfile::tempdir().unwrap();
        let (temporary, target) = (folder.path().join("temporary"), folder.path().join("target"));
        let result = copy_atomic(&folder.path().join("nope"), &temporary, &target, MTIME, None, &|_| {}, |_, _| true);
        assert!(matches!(result, Err(CopyError::Source(_))), "{result:?}");
        assert!(!target.exists() && !temporary.exists());
    }

    #[test]
    fn an_existing_target_is_replaced_whole_with_its_mode_and_time() {
        let folder = tempfile::tempdir().unwrap();
        let (source, temporary, target) =
            (folder.path().join("source"), folder.path().join("temporary"), folder.path().join("target"));
        fs::write(&source, "new").unwrap();
        fs::write(&target, "old and much longer").unwrap();
        let counted = std::cell::Cell::new(0);
        let on_copied = |bytes| counted.set(counted.get() + bytes);
        let mode = Some(0o640.into());
        let copied = copy_atomic(&source, &temporary, &target, MTIME, mode, &on_copied, |_, _| true).unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        assert_eq!((copied.size, counted.get()), (3, 3));
        assert_eq!(copied.hash, blake3::hash(b"new").into());
        let metadata = fs::metadata(&target).unwrap();
        assert_eq!(metadata.permissions().mode() & 0o777, 0o640);
        assert!(same_time(mtime_nanos(&metadata), MTIME));
        assert!(!temporary.exists());
    }
}
