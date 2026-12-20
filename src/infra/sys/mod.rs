//! The system calls that have no safe wrapper in `std`. All `unsafe` code lives below this folder.
#![allow(unsafe_code)]

#[cfg(target_os = "macos")]
pub mod netfs;

use std::{ffi::CString, fs::File, io, mem, os::fd::AsRawFd, os::unix::ffi::OsStrExt, path::Path};

pub fn host_name() -> io::Result<String> {
    let mut buffer = [0u8; 256];
    // SAFETY: the pointer and length describe `buffer`, which outlives the call.
    check(unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) })?;
    let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
    Ok(String::from_utf8_lossy(&buffer[..end]).into_owned())
}

pub fn user_id() -> u32 {
    // SAFETY: `getuid` takes no arguments and cannot fail.
    unsafe { libc::getuid() }
}

/// Bytes available to this user on the file system holding `path`.
pub fn free_space(path: &Path) -> io::Result<u64> {
    let path = c_path(path)?;
    // SAFETY: an all-zero `statvfs` is valid, and `path` is a NUL-terminated string.
    let stats = unsafe {
        let mut stats: libc::statvfs = mem::zeroed();
        check(libc::statvfs(path.as_ptr(), &mut stats))?;
        stats
    };
    #[allow(clippy::useless_conversion)] // the field widths differ between platforms
    Ok(u64::from(stats.f_bavail) * u64::from(stats.f_frsize))
}

/// Columns of the terminal on stderr.
pub fn terminal_width() -> Option<usize> {
    // SAFETY: an all-zero `winsize` is valid, and the request only writes into it.
    let size = unsafe {
        let mut size: libc::winsize = mem::zeroed();
        check(libc::ioctl(libc::STDERR_FILENO, libc::TIOCGWINSZ, &mut size)).ok()?;
        size
    };
    Some(usize::from(size.ws_col)).filter(|&columns| columns > 0)
}

/// Flushes a file to the server. SMB mounts reject the full sync that `std` asks for on macOS.
pub fn sync(file: &File) -> io::Result<()> {
    file.sync_all().or_else(|_| {
        // SAFETY: the descriptor is owned by `file`, which outlives the call.
        check(unsafe { libc::fsync(file.as_raw_fd()) })
    })
}

fn check(result: libc::c_int) -> io::Result<()> {
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)
}
