//! Platform operations for publishing or staging files with restricted access.

use std::io;
use std::path::Path;

/// Creates a new directory limited to its owner (and SYSTEM on Windows).
///
/// # Errors
/// Returns an error if the directory cannot be created with those restrictions.
#[cfg(unix)]
pub fn create_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

/// Creates a new directory limited to its owner and SYSTEM.
///
/// # Errors
/// Returns an error if the directory cannot be created with that DACL.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn create_dir(path: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;

    let path = wide_path(path)?;
    with_acl(|attributes| {
        // SAFETY: the path and security descriptor remain valid through directory creation.
        if unsafe { CreateDirectoryW(path.as_ptr(), attributes) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    })
}

/// Runs a Windows creation operation with a protected owner/SYSTEM DACL.
/// The callback must not retain or free the pointer.
///
/// # Errors
/// Returns a DACL creation error or the error returned by `create`.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn with_acl<T>(
    create: impl FnOnce(*mut windows_sys::Win32::Security::SECURITY_ATTRIBUTES) -> io::Result<T>,
) -> io::Result<T> {
    use std::mem::size_of;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    let acl: Vec<u16> = "D:P(A;OICI;GA;;;SY)(A;OICI;GA;;;OW)"
        .encode_utf16()
        .chain([0])
        .collect();
    let attributes_size = u32::try_from(size_of::<SECURITY_ATTRIBUTES>())
        .map_err(|_| io::Error::other("SECURITY_ATTRIBUTES size overflow"))?;
    let mut descriptor = null_mut();
    // SAFETY: the ACL is NUL terminated and the output pointer is valid.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            acl.as_ptr(),
            SDDL_REVISION_1,
            &raw mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: attributes_size,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let result = create(&raw mut attributes);
    // SAFETY: ConvertStringSecurityDescriptorToSecurityDescriptorW allocated the descriptor.
    unsafe { LocalFree(descriptor) };
    result
}

/// Replaces a file with a privately staged, flushed file on the same filesystem.
/// On Unix, the replacement must have the same owner and keeps only owner mode bits;
/// on Windows, the OS merges the destination DACL without ignoring merge errors.
///
/// # Errors
/// Returns an error if the replacement cannot be published with these protections.
#[cfg(unix)]
pub fn replace_file(destination: &Path, replacement: &Path) -> io::Result<()> {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let original = fs::metadata(destination)?;
    if original.uid() != fs::metadata(replacement)?.uid() || original.mode() & 0o200 == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "control file must be writable and owned by the account running impcfg",
        ));
    }
    fs::set_permissions(replacement, Permissions::from_mode(original.mode() & 0o700))?;
    fs::rename(replacement, destination)
}

/// Replaces a file with a privately staged, flushed file on the same volume,
/// retaining the destination DACL.
///
/// # Errors
/// Returns an error if the replacement or security metadata merge fails.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn replace_file(destination: &Path, replacement: &Path) -> io::Result<()> {
    use std::ptr::null;
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;

    let destination = wide_path(destination)?;
    let replacement = wide_path(replacement)?;
    // SAFETY: both paths are live, NUL-terminated buffers; optional parameters are null.
    if unsafe {
        ReplaceFileW(
            destination.as_ptr(),
            replacement.as_ptr(),
            null(),
            0,
            null(),
            null(),
        )
    } == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt as _;

    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    if path[..path.len() - 1].contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"));
    }
    Ok(path)
}
