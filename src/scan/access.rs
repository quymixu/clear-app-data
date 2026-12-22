//! Read directory metadata on an elevated deep-scan worker. No file contents or ACL changes.
use super::{drives::offline, *};
use std::{
    mem::{offset_of, size_of, size_of_val},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_FILES, ERROR_SUCCESS, GetLastError, LUID},
    Security::{
        AdjustTokenPrivileges, ImpersonateSelf, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
        RevertToSelf, SE_BACKUP_NAME, SE_PRIVILEGE_ENABLED, SecurityImpersonation,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
    },
    Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_FULL_DIR_INFO, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FileFullDirectoryInfo,
        GetFileInformationByHandleEx,
    },
    System::Threading::{GetCurrentThread, OpenThreadToken},
};

pub fn admin() -> bool {
    // SAFETY: only queries the current identity.
    unsafe { IsUserAnAdmin() != 0 }
}

fn enable_backup() -> io::Result<()> {
    let mut luid = LUID::default();
    let mut handle = null_mut();
    // SAFETY: the worker has just impersonated itself, never another user. The owned
    // handle closes on every return. The process token is never modified.
    unsafe {
        if LookupPrivilegeValueW(null(), SE_BACKUP_NAME, &mut luid) == 0
            || OpenThreadToken(GetCurrentThread(), TOKEN_ADJUST_PRIVILEGES, 1, &mut handle) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(handle);
        let request = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        if AdjustTokenPrivileges(
            token.as_raw_handle(),
            0,
            &request,
            0,
            null_mut(),
            null_mut(),
        ) == 0
            || GetLastError() != ERROR_SUCCESS
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn open_directory(dir: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(dir)
}

pub(super) fn list(
    dir: &Path,
    cancel: &AtomicBool,
    add: impl FnMut(OsString, u32, u64),
) -> io::Result<()> {
    // SAFETY: this runs only on a dedicated, non-impersonating directory worker.
    // Restore its normal identity before parsing entries or invoking the callback.
    if unsafe { ImpersonateSelf(SecurityImpersonation) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let file = enable_backup().and_then(|_| open_directory(dir));
    // SAFETY: never return to the worker with an altered thread token.
    if unsafe { RevertToSelf() } == 0 {
        std::process::abort();
    }
    enumerate(&file?, cancel, &mut vec![0u64; 8192], add)
}

fn enumerate(
    file: &fs::File,
    cancel: &AtomicBool,
    buf: &mut [u64],
    mut add: impl FnMut(OsString, u32, u64),
) -> io::Result<()> {
    let md = file.metadata()?;
    if !md.is_dir() || offline(&md) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    while !cancel.load(Ordering::Relaxed) {
        // SAFETY: a live directory handle and an aligned, writable buffer in bytes.
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileFullDirectoryInfo,
                buf.as_mut_ptr().cast(),
                size_of_val(buf) as u32,
            )
        } == 0
        {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                break;
            }
            return Err(error);
        }
        entries(buf, &mut add)?;
    }
    Ok(())
}

fn entries(mut buf: &[u64], add: &mut impl FnMut(OsString, u32, u64)) -> io::Result<()> {
    const NAME: usize = offset_of!(FILE_FULL_DIR_INFO, FileName);
    loop {
        let available = size_of_val(buf);
        if available < size_of::<FILE_FULL_DIR_INFO>() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: u64 storage ensures 8-byte alignment and contains the complete header.
        let entry = unsafe { &*buf.as_ptr().cast::<FILE_FULL_DIR_INFO>() };
        let next = entry.NextEntryOffset as usize;
        let bytes = entry.FileNameLength as usize;
        let end = if next == 0 { available } else { next };
        if end > available
            || !next.is_multiple_of(8)
            || bytes == 0
            || !bytes.is_multiple_of(2)
            || NAME + bytes > end
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: FileName is a variable-length, non-terminated UTF-16 field. The
        // checked range is within this record and starts at a WCHAR boundary.
        let name = unsafe {
            std::slice::from_raw_parts(buf.as_ptr().cast::<u8>().add(NAME).cast::<u16>(), bytes / 2)
        };
        let name = OsString::from_wide(name);
        if name != "." && name != ".." {
            if Path::new(&name).file_name() != Some(&name) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            add(name, entry.FileAttributes, entry.EndOfFile.max(0) as u64);
        }
        if next == 0 {
            return Ok(());
        }
        buf = &buf[next / 8..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_listing_matches_file_names_attributes_and_sizes() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let expected: BTreeMap<_, _> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                let md = e.metadata().unwrap();
                (e.file_name(), (md.is_dir(), md.len()))
            })
            .collect();
        let mut actual = BTreeMap::new();
        let file = open_directory(&dir).unwrap();
        // A small page forces multiple calls on the same directory handle.
        enumerate(
            &file,
            &AtomicBool::new(false),
            &mut [0; 48],
            |name, attrs, size| {
                let directory =
                    attrs & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY != 0;
                assert!(actual.insert(name, (directory, size)).is_none());
            },
        )
        .unwrap();
        assert_eq!(actual, expected);
        enumerate(
            &open_directory(&dir).unwrap(),
            &AtomicBool::new(true),
            &mut [0; 48],
            |_, _, _| panic!("cancelled"),
        )
        .unwrap();
    }

    #[test]
    fn truncated_and_misaligned_directory_records_are_rejected() {
        for (offset, size) in [(0, 0), (4, 2), (72, 18), (0, 3), (0, 400), (240, 8)] {
            let mut data = [0_u64; 16];
            data[0] = offset;
            data[offset_of!(FILE_FULL_DIR_INFO, FileNameLength) / 8] |= size << 32;
            assert_eq!(
                entries(&data, &mut |_, _, _| panic!("invalid entry accepted"))
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidData
            );
        }
    }
}
