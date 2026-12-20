//! Mounting through the macOS NetFS framework, which takes the password in memory only.

use std::{ffi::CStr, io, mem, path::Path, path::PathBuf, ptr};

use core_foundation::{
    array::{CFArray, CFArrayRef},
    base::{CFType, TCFType, kCFAllocatorDefault},
    boolean::CFBoolean,
    dictionary::{CFMutableDictionary, CFMutableDictionaryRef},
    string::{CFString, CFStringRef},
    url::{CFURL, CFURLCreateWithString, CFURLRef},
};

use super::{c_path, check};

#[link(name = "NetFS", kind = "framework")]
unsafe extern "C" {
    fn NetFSMountURLSync(
        url: CFURLRef,
        mountpath: CFURLRef,
        user: CFStringRef,
        passwd: CFStringRef,
        open_options: CFMutableDictionaryRef,
        mount_options: CFMutableDictionaryRef,
        mountpoints: *mut CFArrayRef,
    ) -> libc::c_int;
}

pub struct SmbMount {
    /// `//user@host/share`
    pub from: String,
    pub on: PathBuf,
}

fn options(entries: &[(&'static str, CFType)]) -> CFMutableDictionary<CFString, CFType> {
    let mut dictionary = CFMutableDictionary::new();
    entries.iter().for_each(|(key, value)| dictionary.add(&CFString::from_static_string(key), value));
    dictionary
}

/// Mounts `url` exactly at `mount_point`: no UI, soft mount.
pub fn mount(url: &str, mount_point: &Path, user: &str, password: &str) -> io::Result<()> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "not a valid URL or mount point");
    let url_string = CFString::new(url);
    // SAFETY: the string is alive for the call; a null result is checked before it is wrapped.
    let url = unsafe {
        let raw = CFURLCreateWithString(kCFAllocatorDefault, url_string.as_concrete_TypeRef(), ptr::null());
        if raw.is_null() {
            return Err(invalid());
        }
        CFURL::wrap_under_create_rule(raw)
    };
    let mount_url = CFURL::from_path(mount_point, true).ok_or_else(invalid)?;
    let (user, password) = (CFString::new(user), CFString::new(password));
    let open = options(&[("UIOption", CFString::from_static_string("NoUI").as_CFType())]);
    let how = options(&[
        ("SoftMount", CFBoolean::true_value().as_CFType()),
        ("MountAtMountDir", CFBoolean::true_value().as_CFType()),
    ]);

    let mut mount_points: CFArrayRef = ptr::null();
    // SAFETY: every reference is alive for the call, and the returned array is released below.
    let status = unsafe {
        NetFSMountURLSync(
            url.as_concrete_TypeRef(),
            mount_url.as_concrete_TypeRef(),
            user.as_concrete_TypeRef(),
            password.as_concrete_TypeRef(),
            open.as_concrete_TypeRef(),
            how.as_concrete_TypeRef(),
            &mut mount_points,
        )
    };
    if !mount_points.is_null() {
        // SAFETY: NetFS returned an array that we own.
        drop(unsafe { CFArray::<CFType>::wrap_under_create_rule(mount_points) });
    }
    match status {
        0 => Ok(()),
        // Positive values are errno codes, negative ones are framework status codes.
        errno if errno > 0 => Err(io::Error::from_raw_os_error(errno)),
        status => Err(io::Error::other(format!("NetFS error {status}"))),
    }
}

pub fn smb_mounts() -> io::Result<Vec<SmbMount>> {
    // SAFETY: a null buffer only asks for the number of mounted file systems.
    let count = unsafe { libc::getfsstat(ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    let count = usize::try_from(count).map_err(|_| io::Error::last_os_error())? + 4;
    // SAFETY: an all-zero `statfs` is valid.
    let mut buffer: Vec<libc::statfs> = vec![unsafe { mem::zeroed() }; count];
    let bytes = libc::c_int::try_from(mem::size_of_val(buffer.as_slice())).map_err(io::Error::other)?;
    // SAFETY: the pointer and byte size describe `buffer`.
    let filled = unsafe { libc::getfsstat(buffer.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
    let filled = usize::try_from(filled).map_err(|_| io::Error::last_os_error())?;

    // SAFETY: the kernel NUL-terminates these fixed-size fields.
    let text = |field: &[libc::c_char]| unsafe { CStr::from_ptr(field.as_ptr()) }.to_string_lossy().into_owned();
    Ok(buffer[..filled]
        .iter()
        .filter(|entry| text(&entry.f_fstypename) == "smbfs")
        .map(|entry| SmbMount { from: text(&entry.f_mntfromname), on: PathBuf::from(text(&entry.f_mntonname)) })
        .collect())
}

pub fn unmount(mount_point: &Path) -> io::Result<()> {
    let path = c_path(mount_point)?;
    // SAFETY: `path` is a NUL-terminated string.
    check(unsafe { libc::unmount(path.as_ptr(), 0) })
}
