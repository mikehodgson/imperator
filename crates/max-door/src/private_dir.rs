use std::io;
use std::path::Path;

#[cfg(unix)]
pub(crate) fn create(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn create(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;

    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    if path[..path.len() - 1].contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"));
    }
    with_acl(|attributes| {
        // SAFETY: the path and security descriptor remain valid through directory creation.
        if unsafe { CreateDirectoryW(path.as_ptr(), attributes) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    })
}

#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn with_acl<T>(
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
