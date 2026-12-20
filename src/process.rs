use crate::{
    catalog::App,
    names::*,
    scan::{Roots, ancestors, known, leaf},
};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;
use std::{
    env,
    ffi::OsString,
    fs, io,
    mem::{size_of, zeroed},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
    time::Instant,
};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesCommon,
    FOLDERID_ProgramFilesX86, FOLDERID_Windows,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Diagnostics::ToolHelp::*, RemoteDesktop::ProcessIdToSessionId, Threading::*},
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Running {
    pub pid: u32,
    pub path: PathBuf,
    pub created: u64,
    pub verified: bool,
    pub window: bool,
}
struct Owned(HANDLE);
impl Owned {
    fn open(pid: u32, flags: u32) -> io::Result<Self> {
        // SAFETY: requests only the rights needed for this operation. Owned closes the handle.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | flags, 0, pid) };
        if h.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(h))
        }
    }
    fn image(&self) -> Option<PathBuf> {
        let mut buf = [0u16; 2048];
        let mut n = buf.len() as u32;
        // SAFETY: the length describes buf in UTF-16 code units.
        if unsafe { QueryFullProcessImageNameW(self.0, 0, buf.as_mut_ptr(), &mut n) } == 0 {
            return None;
        }
        Some(OsString::from_wide(&buf[..n as usize]).into())
    }
    fn created(&self) -> u64 {
        let (mut start, mut exit, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: all four pointers are writable for the duration of the call.
        if unsafe { GetProcessTimes(self.0, &mut start, &mut exit, &mut kernel, &mut user) } == 0 {
            return 0;
        }
        u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime)
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: handle was acquired once and is never transferred.
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn session(pid: u32) -> Option<u32> {
    let mut value = 0;
    // SAFETY: Windows writes one DWORD into value.
    (unsafe { ProcessIdToSessionId(pid, &mut value) } != 0).then_some(value)
}
fn window(pid: u32) -> HWND {
    struct Search {
        pid: u32,
        hwnd: HWND,
    }
    unsafe extern "system" fn callback(hwnd: HWND, param: LPARAM) -> i32 {
        // SAFETY: EnumWindows calls synchronously with the address of Search.
        unsafe {
            let s = &mut *(param as *mut Search);
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, &mut owner);
            if owner == s.pid && IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
                s.hwnd = hwnd;
                return 0;
            }
            1
        }
    }
    let mut s = Search {
        pid,
        hwnd: null_mut(),
    };
    // SAFETY: s stays live for the full synchronous enumeration.
    unsafe {
        EnumWindows(Some(callback), &mut s as *mut Search as isize);
    }
    s.hwnd
}
static SYSTEM: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    known(&FOLDERID_Windows)
        .ok()
        .or_else(|| env::var_os("WINDIR").map(PathBuf::from))
});
static SHARED: LazyLock<Vec<PathBuf>> = LazyLock::new(|| {
    [
        FOLDERID_Desktop,
        FOLDERID_Documents,
        FOLDERID_ProgramFiles,
        FOLDERID_ProgramFilesX86,
        FOLDERID_ProgramFilesCommon,
    ]
    .iter()
    .filter_map(|id| known(id).ok())
    .chain([env::temp_dir()])
    .chain(env::var_os("PUBLIC").map(PathBuf::from))
    .collect()
});
fn folder<'a>(a: &'a App, roots: &Roots) -> Option<&'a Path> {
    if a.manual() {
        return None;
    }
    let dir = if !a.install.as_os_str().is_empty() {
        a.install.as_path()
    } else {
        a.exe.parent()?
    };
    if !clean_local(dir)
        || protected(&compact(leaf(dir)))
        || SYSTEM.as_ref().is_some_and(|p| within(dir, p))
        || SHARED.iter().any(|p| same(dir, p))
        || [
            &roots.home,
            &roots.local,
            &roots.roaming,
            &roots.machine,
            &roots.own,
        ]
        .iter()
        .any(|p| same(dir, p))
    {
        return None;
    }
    Some(dir)
}
fn app_profile(path: &Path, roots: &Roots, keys: &Names) -> bool {
    [&roots.local, &roots.roaming].into_iter().any(|base| {
        let Some(owner) = path
            .ancestors()
            .find(|d| d.parent().is_some_and(|p| same(p, base)))
        else {
            return false;
        };
        matches!(
            keys.matches(leaf(owner), true),
            Some(Reason::Exact | Reason::Reversed | Reason::Family)
        )
    })
}
fn lookup(path: &Path, roots: &Roots, keys: &Names) -> bool {
    app_profile(path, roots, keys)
        && matches!(
            keys.matches(
                path.file_stem().and_then(|s| s.to_str()).unwrap_or(""),
                true
            ),
            Some(Reason::Exact | Reason::Family | Reason::Exe)
        )
}
fn copy_matches(a: &Path, b: &Path) -> bool {
    fn digest(p: &Path) -> io::Result<[u8; 32]> {
        ancestors(p)?;
        let mut file = fs::File::open(p)?;
        let mut hash = Sha256::new();
        io::copy(&mut file, &mut hash)?;
        Ok(hash.finalize().into())
    }
    let Ok((x, y)) = fs::metadata(a).and_then(|m| Ok((m, fs::metadata(b)?))) else {
        return false;
    };
    x.len() > 0
        && x.len() == y.len()
        && digest(a).is_ok_and(|left| digest(b).is_ok_and(|right| left == right))
}
pub fn can_manage(app: &App, path: &Path, apps: &[App], roots: &Roots) -> bool {
    if !clean_local(path)
        || SYSTEM.as_ref().is_none_or(|p| within(path, p))
        || env::current_exe().is_ok_and(|p| same(path, &p))
    {
        return false;
    }
    let exact = same(&app.exe, path);
    let shared = |file: &Path| {
        apps.iter().filter(|a| a.id != app.id).any(|a| {
            same(&a.exe, file) || (!exact && folder(a, roots).is_some_and(|p| within(file, p)))
        })
    };
    if shared(path) {
        return false;
    }
    if exact {
        return true;
    }
    if app.manual() {
        return app.exe.as_os_str().is_empty() && lookup(path, roots, &Names::new(app));
    }
    let Some(dir) = folder(app, roots) else {
        return false;
    };
    if within(path, dir) {
        return true;
    }
    if !app_profile(path, roots, &Names::new(app)) {
        return false;
    }
    let original = dir.join(leaf(path));
    !shared(&original) && copy_matches(&original, path)
}
pub fn running(
    app: &App,
    apps: &[App],
    roots: &Roots,
    previous: &[Running],
) -> io::Result<Vec<Running>> {
    let mut list = Vec::new();
    let me = std::process::id();
    let Some(own) = session(me) else {
        return Err(io::Error::last_os_error());
    };
    let program = folder(app, roots);
    let keys = Names::new(app);
    let name = compact(&app.name);
    // SAFETY: read-only snapshot of processes; no pointers or threads are opened by enumeration.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let snap = Owned(raw);
    // SAFETY: zero is a valid initial value for all fields, dwSize is set before use.
    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: snapshot is live and entry is sized for PROCESSENTRY32W.
    let mut ok = unsafe { Process32FirstW(snap.0, &mut entry) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    while ok != 0 {
        let pid = entry.th32ProcessID;
        // SAFETY: copy pid first, entry is writable for the next record.
        ok = unsafe { Process32NextW(snap.0, &mut entry) };
        if pid == 0 || pid == me || session(pid) != Some(own) {
            continue;
        }
        let Ok(handle) = Owned::open(pid, 0) else {
            continue;
        };
        let Some(path) = handle.image() else { continue };
        let exact = same(&path, &app.exe);
        let known = exact || program.is_some_and(|p| within(&path, p));
        let same_name = !known
            && !app.manual()
            && compact(path.file_stem().and_then(|v| v.to_str()).unwrap_or("")) == name;
        if !known
            && !same_name
            && !(if app.manual() {
                app.exe.as_os_str().is_empty() && lookup(&path, roots, &keys)
            } else {
                program.is_some() && app_profile(&path, roots, &keys)
            })
        {
            continue;
        }
        let created = handle.created();
        let cached = previous
            .iter()
            .find(|p| !known && p.pid == pid && p.created == created && p.path == path);
        let verified = created != 0
            && cached.map_or_else(|| can_manage(app, &path, apps, roots), |r| r.verified);
        if !verified
            && !exact
            && ((!known && !same_name)
                || apps.iter().any(|a| a.id != app.id && same(&a.exe, &path)))
        {
            continue;
        }
        list.push(Running {
            pid,
            created,
            verified,
            window: verified && !window(pid).is_null(),
            path,
        })
    }
    list.sort_by_key(|p| p.pid);
    Ok(list)
}
pub fn close(
    app: &App,
    apps: &[App],
    roots: &Roots,
    shown: &[Running],
    force: bool,
) -> io::Result<()> {
    let start = Instant::now();
    let me = std::process::id();
    let own = session(me).ok_or_else(io::Error::last_os_error)?;
    let mut failure = None;
    for p in shown {
        if !p.verified
            || p.created == 0
            || p.pid == me
            || session(p.pid) != Some(own)
            || !can_manage(app, &p.path, apps, roots)
        {
            continue;
        }
        let h = match Owned::open(
            p.pid,
            PROCESS_SYNCHRONIZE | if force { PROCESS_TERMINATE } else { 0 },
        ) {
            Ok(h) => h,
            Err(e) => {
                if e.raw_os_error() != Some(87) {
                    failure = Some(e)
                }
                continue;
            }
        };
        if h.created() != p.created || !h.image().is_some_and(|f| same(&f, &p.path)) {
            continue;
        }
        // SAFETY: PID, creation time, session, path and ownership were rechecked on this handle.
        let sent = unsafe {
            if force {
                TerminateProcess(h.0, 1)
            } else {
                let hw = window(p.pid);
                let mut pid = 0;
                if hw.is_null()
                    || !p.window
                    || GetWindowThreadProcessId(hw, &mut pid) == 0
                    || pid != p.pid
                {
                    continue;
                }
                PostMessageW(hw, WM_CLOSE, 0, 0)
            }
        };
        if sent == 0 {
            failure = Some(io::Error::last_os_error());
            continue;
        }
        let budget = 2000u128.saturating_sub(start.elapsed().as_millis()) as u32;
        // SAFETY: a live process handle with SYNCHRONIZE, with a shared two-second bound.
        if budget > 0 {
            unsafe {
                WaitForSingleObject(h.0, budget);
            }
        }
    }
    failure.map_or(Ok(()), Err)
}
