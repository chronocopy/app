//! The throw-away files in `tmp/` that `repo speedtest` writes and reads back.

use std::{
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use anyhow::{Result, ensure};

use super::Repo;
use crate::{
    domain::failure::{Code, Failure},
    infra::{
        files::{Removal, Temporary, for_chunks},
        sys,
    },
};

const CHUNK: usize = 1 << 20;
const PAGE: usize = 4096;

/// Content for the test files. A NAS that compresses or deduplicates cannot flatter the speeds with it: it
/// is random, and every page of every file is different.
pub struct Noise {
    block: Vec<u8>,
    files: AtomicU64,
}

impl Noise {
    pub fn new(seed: u64) -> Self {
        let mut block = vec![0; CHUNK];
        blake3::Hasher::new().update(&seed.to_le_bytes()).finalize_xof().fill(&mut block);
        Self { block, files: AtomicU64::new(0) }
    }
}

/// Numbers the pages of `chunk` from `first` on, over their first bytes.
fn stamp(chunk: &mut [u8], first: u64) {
    for (number, page) in (first..).zip(chunk.chunks_mut(PAGE)) {
        page.iter_mut().zip(number.to_le_bytes()).for_each(|(byte, stamp)| *byte = stamp);
    }
}

/// A test file in `tmp/`, deleted when dropped. `cleanup` removes what a killed run leaves there.
pub struct Scratch {
    path: PathBuf,
    size: u64,
    _removal: Removal,
}

fn failed(action: &str, path: &Path, error: impl std::fmt::Display) -> anyhow::Error {
    Failure::new(
        Code::Repository,
        format!("cannot {action} {}: {error}", path.display()),
        "Check the NAS connection and its free space, then run the test again.",
    )
    .into()
}

impl Repo {
    /// Writes a new test file and flushes it to the server, as a backup does. `go_on` is asked before each
    /// chunk, and its error stops the write.
    pub fn write_scratch(&self, size: u64, noise: &Noise, go_on: &dyn Fn() -> Result<()>) -> Result<Scratch> {
        let path = self.temporary();
        let temporary = Temporary::create(&path).map_err(|error| failed("create", &path, error))?;
        let failed = |error: io::Error| failed("write", &path, error);
        sys::no_cache(&temporary.file);

        let first_page = noise.files.fetch_add(1, Ordering::Relaxed) << 32;
        let mut chunk = noise.block[..size.min(CHUNK as u64) as usize].to_vec();
        let mut written = 0;
        while written < size {
            go_on()?;
            let length = (size - written).min(chunk.len() as u64) as usize;
            stamp(&mut chunk[..length], first_page + written / PAGE as u64);
            (&temporary.file).write_all(&chunk[..length]).map_err(failed)?;
            written += length as u64;
        }
        sys::sync(&temporary.file).map_err(failed)?;
        // Closed: all the files of a test are held at once, and a terminal allows only 256 open ones.
        let removal = temporary.close();
        Ok(Scratch { path, size, _removal: removal })
    }
}

impl Scratch {
    /// Reads the whole file back from the server.
    pub fn read(&self, go_on: &dyn Fn() -> Result<()>) -> Result<()> {
        let failed = |error: io::Error| failed("read", &self.path, error);
        let mut file = File::open(&self.path).map_err(failed)?;
        sys::no_cache(&file);
        let mut read = 0;
        for_chunks(&mut file, failed, |chunk| {
            read += chunk.len() as u64;
            go_on()
        })?;
        ensure!(
            read == self.size,
            self::failed("read", &self.path, format!("{read} of {} bytes came back", self.size))
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, fs};

    use chrono::Utc;

    use super::*;

    #[test]
    fn every_page_of_every_file_differs_and_the_file_goes_when_dropped() {
        let folder = tempfile::tempdir().unwrap();
        let repo = Repo::init(&folder.path().join("repo"), Utc::now()).unwrap();
        let noise = Noise::new(1);
        let size = 2 * CHUNK as u64 + 100;
        let files = [0, 1].map(|_| repo.write_scratch(size, &noise, &|| Ok(())).unwrap());

        let mut pages = BTreeSet::new();
        for file in &files {
            file.read(&|| Ok(())).unwrap();
            let content = fs::read(&file.path).unwrap();
            assert_eq!(content.len() as u64, size);
            pages.extend(content.chunks(PAGE).map(<[u8]>::to_vec));
        }
        assert_eq!(pages.len(), 2 * size.div_ceil(PAGE as u64) as usize);

        let paths = files.each_ref().map(|file| file.path.clone());
        drop(files);
        assert!(paths.iter().all(|path| !path.exists()));
    }

    #[test]
    fn a_stopped_write_leaves_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let repo = Repo::init(&folder.path().join("repo"), Utc::now()).unwrap();
        assert!(repo.write_scratch(10, &Noise::new(1), &|| anyhow::bail!("stop")).is_err());
        assert_eq!(fs::read_dir(repo.root().join("tmp")).unwrap().count(), 0);
    }
}
