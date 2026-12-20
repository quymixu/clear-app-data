use clear_app_data::backup::{Backup, Failure, Stage};
use clear_app_data::{
    catalog::{App, wide},
    names::{clean_local, same, within},
    scan::{Roots, ancestors},
};
use serde::{Deserialize, Serialize};
use std::{
    env,
    ffi::OsString,
    fs, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::*,
    System::{
        Registry::{
            REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, REG_NOTIFY_THREAD_AGNOSTIC,
            RegNotifyChangeKeyValue,
        },
        Threading::{CreateEventW, WaitForSingleObject},
    },
    UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
};
use winreg::{RegKey, enums::*};

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
    #[default]
    #[serde(other)]
    System,
}
impl Theme {
    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }
    pub fn dark(self) -> bool {
        match self {
            Self::Dark => true,
            Self::Light => false,
            Self::System => {
                RegKey::predef(HKEY_CURRENT_USER)
                    .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
                    .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
                    .ok()
                    == Some(0)
            }
        }
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub enum Lang {
    #[serde(rename = "en")]
    En,
    #[default]
    #[serde(rename = "vi", other)]
    Vi,
}
impl Lang {
    pub fn tr<'a>(self, vn: &'a str, en: &'a str) -> &'a str {
        if matches!(self, Self::Vi) { vn } else { en }
    }
    pub fn flip(self) -> Self {
        match self {
            Self::Vi => Self::En,
            Self::En => Self::Vi,
        }
    }
    pub fn date(self, b: &Backup) -> String {
        b.date(matches!(self, Self::En))
    }
    pub fn items(self, n: usize) -> String {
        format!(
            "{n} {}",
            self.tr("mục", if n == 1 { "item" } else { "items" })
        )
    }
    pub fn failure(self, failure: &Failure) -> String {
        let e = &failure.error;
        let restore = failure.stage == Stage::Restore;
        let message = match e.raw_os_error() {
            Some(32 | 33) => self.tr("Tệp đang được sử dụng.", "The file is in use."),
            Some(740) => self.tr("Cần quyền quản trị.", "Administrator access is required."),
            Some(5) => self.tr("Windows từ chối truy cập.", "Access denied by Windows."),
            _ => match e.kind() {
                io::ErrorKind::NotFound if restore => self.tr(
                    "Thiếu dữ liệu trong bản sao lưu.",
                    "Data is missing from the backup.",
                ),
                io::ErrorKind::InvalidData if restore => self.tr(
                    "Bản sao lưu thiếu dữ liệu hoặc đã bị thay đổi.",
                    "The backup is incomplete or has changed.",
                ),
                io::ErrorKind::InvalidData => self.tr(
                    "Dữ liệu đã thay đổi hoặc không hợp lệ.",
                    "The data changed or is invalid.",
                ),
                io::ErrorKind::PermissionDenied => self.tr(
                    "Vị trí được bảo vệ hoặc không đủ quyền.",
                    "This location is protected or access was denied.",
                ),
                _ => {
                    return if failure.stage == Stage::Backup {
                        format!(
                            "{} {e}",
                            self.tr(
                                "Không sao lưu được nên vẫn giữ nguyên.",
                                "Backup failed. The original was kept."
                            )
                        )
                    } else {
                        e.to_string()
                    };
                }
            },
        };
        let mut result = message.to_string();
        if failure.stage == Stage::Backup {
            result.push_str(self.tr(
                " Không sao lưu được nên vẫn giữ nguyên.",
                " Backup failed. The original was kept.",
            ))
        }
        result
    }
    pub fn size(self, n: Option<u64>) -> String {
        let Some(mut value) = n.map(|n| n as f64) else {
            return self.tr("Chưa rõ", "Unknown").into();
        };
        let mut unit = 0;
        while value >= 1024.0 && unit < 4 {
            unit += 1;
            value /= 1024.0
        }
        let s = format!("{value:.1}");
        let number = s
            .strip_suffix(".0")
            .unwrap_or(&s)
            .replace('.', self.tr(",", "."));
        format!("{} {}", number, ["B", "KB", "MB", "GB", "TB"][unit])
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Settings {
    pub language: Lang,
    pub theme: Theme,
}
impl Settings {
    pub fn load(roots: &Roots) -> Self {
        let path = roots.own.join("settings.json");
        ancestors(&path)
            .ok()
            .and_then(|_| fs::read(&path).ok())
            .and_then(|v| {
                serde_json::from_slice(v.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&v)).ok()
            })
            .unwrap_or_default()
    }
    pub fn save(&self, roots: &Roots) -> io::Result<()> {
        let path = roots.own.join("settings.json");
        ancestors(&path)?;
        fs::create_dir_all(&roots.own)?;
        let scratch = roots
            .own
            .join(format!(".settings-{}.tmp", std::process::id()));
        use std::io::Write;
        let mut f = fs::File::create_new(&scratch)?;
        let result = (|| {
            f.write_all(&serde_json::to_vec(self)?)?;
            f.sync_all()?;
            drop(f);
            fs::rename(&scratch, path)
        })();
        if result.is_err() && scratch.is_file() && ancestors(&scratch).is_ok() {
            let _ = fs::remove_file(scratch);
        }
        result
    }
}
pub fn admin() -> bool {
    // SAFETY: queries the current token without modifying it.
    unsafe { IsUserAnAdmin() != 0 }
}
pub fn open(path: &Path) -> io::Result<()> {
    ancestors(path)?;
    if !path.is_dir() {
        return Err(io::ErrorKind::NotFound.into());
    }
    let arg: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: open an already checked directory. No executable arguments or shell expansion.
    let code = unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            arg.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if code <= 32 {
        Err(io::Error::from_raw_os_error(code as i32))
    } else {
        Ok(())
    }
}
pub fn elevate(owner: HWND, arguments: &str) -> io::Result<bool> {
    let exe: Vec<_> = env::current_exe()?
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let verb = wide("runas");
    let args = wide(arguments);
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        hwnd: owner,
        lpVerb: verb.as_ptr(),
        lpFile: exe.as_ptr(),
        lpParameters: args.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // SAFETY: all strings and the owning window outlive this call on the UI STA.
    if unsafe { ShellExecuteExW(&mut request) } != 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
        Ok(false)
    } else {
        Err(error)
    }
}
fn shortcut(file: &Path) -> windows::core::Result<PathBuf> {
    use windows::{
        Win32::{
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ},
            UI::Shell::{IShellLinkW, ShellLink},
        },
        core::{Interface, PCWSTR},
    };
    let path: Vec<_> = file.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: called on the GUI STA. Load and GetPath only read the shortcut; it is never invoked.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let persist: IPersistFile = link.cast()?;
        persist.Load(PCWSTR(path.as_ptr()), STGM_READ)?;
        let mut target = vec![0u16; 32768];
        link.GetPath(&mut target, null_mut(), 0)?;
        let end = target.iter().position(|c| *c == 0).unwrap_or(target.len());
        Ok(OsString::from_wide(&target[..end]).into())
    }
}
pub fn dropped(path: &Path, apps: &[App]) -> Option<App> {
    if !clean_local(path) {
        return None;
    }
    let path = if path.extension()?.eq_ignore_ascii_case("lnk") {
        shortcut(path).ok()?
    } else {
        path.to_owned()
    };
    if !clean_local(&path) || !path.extension()?.eq_ignore_ascii_case("exe") || !path.is_file() {
        return None;
    }
    let mut matched = apps
        .iter()
        .filter(|a| same(&a.exe, &path) || within(&path, &a.install));
    if let Some(a) = matched.next()
        && matched.next().is_none()
    {
        return Some(a.clone());
    }
    let mut app = App::lookup(path.file_stem()?.to_str()?);
    app.id = format!("lookup:{}", path.display());
    app.exe = path;
    Some(app)
}
pub fn take_drop(drop: HDROP) -> Option<PathBuf> {
    // SAFETY: Windows owns the HDROP until DragFinish. Copy one complete local path.
    unsafe {
        let out = if DragQueryFileW(drop, u32::MAX, null_mut(), 0) == 1 {
            let len = DragQueryFileW(drop, 0, null_mut(), 0);
            let mut data = vec![0; len as usize + 1];
            let n = DragQueryFileW(drop, 0, data.as_mut_ptr(), len + 1);
            (n == len).then(|| PathBuf::from(OsString::from_wide(&data[..n as usize])))
        } else {
            None
        };
        DragFinish(drop);
        out
    }
}
pub struct Changes {
    dirs: Vec<HANDLE>,
    reg: Vec<(RegKey, HANDLE)>,
}
impl Changes {
    pub fn new() -> Self {
        let mut watch = Self {
            dirs: vec![],
            reg: vec![],
        };
        for (root, view) in [
            (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
            (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
            (HKEY_CURRENT_USER, KEY_WOW64_64KEY),
        ] {
            let Ok(k) = RegKey::predef(root).open_subkey_with_flags(
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
                KEY_NOTIFY | view,
            ) else {
                continue;
            };
            // SAFETY: create an unnamed auto-reset event, kept alive with its key.
            let h = unsafe { CreateEventW(null(), 0, 0, null()) };
            if h.is_null() {
                continue;
            }
            if Self::arm(&k, h) {
                watch.reg.push((k, h))
            }
            // SAFETY: a failed registration has no owner.
            else {
                unsafe {
                    CloseHandle(h);
                }
            }
        }
        watch
    }
    fn arm(k: &RegKey, h: HANDLE) -> bool {
        // SAFETY: both the key and event belong to this Changes instance.
        unsafe {
            RegNotifyChangeKeyValue(
                k.raw_handle(),
                1,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC,
                h,
                1,
            ) == 0
        }
    }
    pub fn clear(&mut self) {
        // SAFETY: each notification handle is removed from the vector once.
        for h in self.dirs.drain(..) {
            unsafe {
                FindCloseChangeNotification(h);
            }
        }
    }
    pub fn watch(&mut self, roots: &Roots, observed: &[PathBuf]) {
        self.clear();
        let bases = roots.bases();
        let mut paths = std::collections::HashSet::new();
        for (p, recursive) in bases
            .iter()
            .map(|(_, p)| (p, false))
            .chain(observed.iter().map(|p| (p, true)))
        {
            if !paths.insert(p.clone()) || ancestors(p).is_err() || !p.is_dir() {
                continue;
            }
            let path: Vec<_> = p.as_os_str().encode_wide().chain([0]).collect();
            let flags = FILE_NOTIFY_CHANGE_DIR_NAME
                | if recursive {
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_LAST_WRITE
                        | FILE_NOTIFY_CHANGE_SIZE
                } else {
                    0
                };
            // SAFETY: path is terminated. The resulting watcher has a single owner.
            let h = unsafe { FindFirstChangeNotificationW(path.as_ptr(), recursive as i32, flags) };
            if h != INVALID_HANDLE_VALUE && !h.is_null() {
                self.dirs.push(h)
            }
        }
    }
    pub fn take(&self) -> (bool, bool) {
        let (mut catalog, mut dirs) = (false, false);
        // SAFETY: zero-timeout probes on events owned by this GUI thread.
        unsafe {
            for (k, h) in &self.reg {
                if WaitForSingleObject(*h, 0) == WAIT_OBJECT_0 {
                    catalog = true;
                    Self::arm(k, *h);
                }
            }
            for h in &self.dirs {
                if WaitForSingleObject(*h, 0) == WAIT_OBJECT_0 {
                    dirs = true;
                    FindNextChangeNotification(*h);
                }
            }
        }
        (catalog, dirs)
    }
}
impl Drop for Changes {
    fn drop(&mut self) {
        self.clear();
        // SAFETY: close keys before releasing their asynchronous notification handles.
        for (k, h) in self.reg.drain(..) {
            drop(k);
            unsafe {
                CloseHandle(h);
            }
        }
    }
}
