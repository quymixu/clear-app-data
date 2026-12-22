use crate::names::{clean, clean_local, compact, exe_path, generic, protected, same};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use windows::{
    ApplicationModel::{Package, PackageSignatureKind},
    Management::Deployment::{PackageManager, PackageTypes},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        GetDriveTypeW, GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    },
    System::Environment::ExpandEnvironmentStringsW,
};
use winreg::{RegKey, enums::*};

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub install: PathBuf,
    pub exe: PathBuf,
    pub uninstall: PathBuf,
}
impl App {
    pub fn package_family(&self) -> Option<&str> {
        self.id.strip_prefix("appx:")
    }
    pub(crate) fn package_name(&self) -> Option<&str> {
        self.package_family()?.split_once('_').map(|(name, _)| name)
    }
    pub fn manual(&self) -> bool {
        self.id.starts_with("lookup:")
    }
    pub fn lookup(name: &str) -> Self {
        let name = name.trim().to_string();
        Self {
            id: format!("lookup:{name}"),
            name,
            ..Default::default()
        }
    }
    pub fn folders(&self) -> impl Iterator<Item = &Path> {
        [
            Some(self.install.as_path()),
            self.exe.parent(),
            self.uninstall.parent(),
        ]
        .into_iter()
        .flatten()
        .filter(|p| clean_local(p))
    }
    // This only corroborates storage paths. It never changes process ownership.
    pub(crate) fn storage_base(&self) -> Option<&Path> {
        if self.package_family().is_some() {
            return None;
        }
        let inferred = self.install.as_os_str().is_empty();
        let dir = if inferred {
            let dir = self.exe.parent()?;
            if !same(dir, self.uninstall.parent()?) || same(&self.exe, &self.uninstall) {
                return None;
            }
            dir
        } else {
            &self.install
        };
        let key = compact(dir.file_name()?.to_str()?);
        (clean_local(dir) && !protected(&key) && !(inferred && generic(&key))).then_some(dir)
    }
    pub fn label(&self) -> String {
        if let Some(name) = self.package_name() {
            format!("MSIX · {name}")
        } else if self.publisher.is_empty() {
            self.version.clone()
        } else {
            self.publisher.clone()
        }
    }
    pub fn filter(&self, search: &str) -> bool {
        if search.is_empty() {
            return true;
        }
        let name = self.name.to_lowercase();
        let publisher = self.publisher.to_lowercase();
        let package = self.package_name().unwrap_or_default().to_ascii_lowercase();
        let exe = self
            .exe
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        search.split_whitespace().all(|term| {
            name.contains(term)
                || publisher.contains(term)
                || exe.contains(term)
                || package.contains(term)
        })
    }
}
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub(crate) fn product_info(exe: &Path) -> Option<(String, String)> {
    let path = wide(exe.to_str()?);
    // SAFETY: the path is terminated and the version block is sized in bytes.
    let bytes = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut()) };
    if bytes == 0 {
        return None;
    }
    let mut block = vec![0u16; (bytes as usize).div_ceil(2)];
    // SAFETY: the buffer has the requested writable capacity for the call.
    if unsafe { GetFileVersionInfoW(path.as_ptr(), 0, bytes, block.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let query = |key: &str| {
        let mut ptr = std::ptr::null_mut();
        let mut len = 0;
        // SAFETY: both outputs are live. Only read ranges inside the owned block.
        if unsafe {
            VerQueryValueW(
                block.as_ptr().cast(),
                wide(key).as_ptr(),
                &mut ptr,
                &mut len,
            )
        } == 0
        {
            return None;
        }
        let start = ptr.addr().checked_sub(block.as_ptr().addr())? / 2;
        Some((block.get(start..)?, len as usize))
    };
    // Translation lengths are bytes, string lengths are UTF-16 code units.
    let (table, bytes) = query(r"\VarFileInfo\Translation")?;
    let (languages, _) = table.get(..bytes / 2)?.as_chunks::<2>();
    languages.iter().find_map(|[lang, code]| {
        let field = |key: &str| {
            let (value, len) = query(&format!(r"\StringFileInfo\{lang:04x}{code:04x}\{key}"))?;
            let value = String::from_utf16(value.get(..len)?).ok()?;
            let value = value.trim_end_matches('\0').trim();
            (!value.is_empty()).then(|| value.to_owned())
        };
        Some((
            field("ProductName")?,
            field("CompanyName").unwrap_or_default(),
        ))
    })
}
pub fn expand(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let input = wide(s);
    // SAFETY: input is terminated and the output buffer is sized with the same API.
    unsafe {
        let size = ExpandEnvironmentStringsW(input.as_ptr(), std::ptr::null_mut(), 0);
        if size == 0 || size > 32768 {
            return s.to_string();
        }
        let mut out = vec![0; size as usize];
        let written = ExpandEnvironmentStringsW(input.as_ptr(), out.as_mut_ptr(), size);
        if written == 0 || written > size {
            return s.to_string();
        }
        String::from_utf16(&out[..(written - 1) as usize]).unwrap_or_else(|_| s.to_owned())
    }
}
pub fn string(key: &RegKey, name: &str) -> String {
    text_value(key, name).unwrap_or_default()
}
pub(crate) fn text_value(key: &RegKey, name: &str) -> Option<String> {
    let value = key.get_raw_value(name).ok()?;
    if !matches!(value.vtype, REG_SZ | REG_EXPAND_SZ) {
        return None;
    }
    let (words, trailing) = value.bytes.as_chunks::<2>();
    if !trailing.is_empty() {
        return None;
    }
    let data: Vec<_> = words.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let raw = String::from_utf16(&data).ok()?;
    let v = raw.trim_end_matches('\0').trim();
    if v.contains('\0') {
        return None;
    }
    Some(if value.vtype == REG_EXPAND_SZ {
        expand(v)
    } else {
        v.to_owned()
    })
}
fn missing(path: &Path) -> bool {
    if !clean_local(path) || path.to_string_lossy().contains('%') {
        return false;
    }
    let root = wide(&path.to_string_lossy()[..3]);
    // SAFETY: root is a terminated drive string validated by clean_local.
    unsafe {
        if GetDriveTypeW(root.as_ptr()) != 3 {
            return false;
        }
    }
    matches!(path.try_exists(), Ok(false))
}

const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
fn entry(key: &RegKey, id: String) -> Option<App> {
    static UPDATE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^(security )?update for |\(kb\d+\)").unwrap());
    let name = string(key, "DisplayName");
    if name.is_empty() || key.get_value::<u32, _>("SystemComponent").ok() == Some(1) {
        return None;
    }
    if !string(key, "ParentKeyName").is_empty()
        || matches!(
            string(key, "ReleaseType").as_str(),
            "Update" | "Hotfix" | "Security Update" | "Service Pack"
        )
        || UPDATE.is_match(&name.to_lowercase())
    {
        return None;
    }
    let cmd = string(key, "UninstallString");
    let app = App {
        id,
        name,
        publisher: string(key, "Publisher"),
        version: string(key, "DisplayVersion"),
        install: clean(&string(key, "InstallLocation")).into(),
        exe: exe_path(&string(key, "DisplayIcon")).into(),
        uninstall: exe_path(&cmd).into(),
    };
    if key.get_value::<u32, _>("WindowsInstaller").ok() != Some(1)
        && (cmd.is_empty() || !app.uninstall.as_os_str().is_empty())
    {
        let mut seen = HashSet::new();
        let paths: Vec<_> = [&app.install, &app.exe, &app.uninstall]
            .into_iter()
            .filter(|p| {
                !p.as_os_str().is_empty() && seen.insert(p.to_string_lossy().to_uppercase())
            })
            .collect();
        if paths.len() >= 2 && paths.iter().all(|p| missing(p)) {
            return None;
        }
    }
    Some(app)
}
pub fn installed() -> Vec<App> {
    let mut apps = Vec::new();
    let mut seen = HashSet::new();
    for (hive, view, scope) in [
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY, "HKLM64"),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY, "HKLM32"),
        (HKEY_CURRENT_USER, KEY_WOW64_64KEY, "HKCU"),
    ] {
        let Ok(root) = RegKey::predef(hive).open_subkey_with_flags(UNINSTALL, KEY_READ | view)
        else {
            continue;
        };
        for child in root.enum_keys().flatten() {
            let Ok(key) = root.open_subkey_with_flags(&child, KEY_READ | view) else {
                continue;
            };
            if let Some(app) = entry(&key, format!(r"{scope}\{child}"))
                && seen.insert((
                    app.name.to_uppercase(),
                    app.version.clone(),
                    app.publisher.clone(),
                    app.install.to_string_lossy().to_uppercase(),
                ))
            {
                apps.push(app)
            }
        }
    }
    // Catalog and action workers each own their WinRT apartment.
    // SAFETY: release all WinRT objects on this thread before balancing initialization.
    if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok() {
        add_packages(&mut apps);
        unsafe { RoUninitialize() };
    }
    apps.sort_by_cached_key(|a| a.name.to_lowercase());
    apps
}

fn add_packages(apps: &mut Vec<App>) {
    let Ok(packages) = PackageManager::new().and_then(|manager| {
        manager.FindPackagesByUserSecurityIdWithPackageTypes(&HSTRING::new(), PackageTypes::Main)
    }) else {
        return;
    };
    let mut seen = HashSet::new();
    for package in packages {
        if let Some(app) = packaged_app(&package)
            && seen.insert(app.id.to_ascii_lowercase())
        {
            apps.push(app);
        }
    }
}

fn packaged_app(package: &Package) -> Option<App> {
    if package.SignatureKind().ok()? == PackageSignatureKind::System || package.IsStub().ok()? {
        return None;
    }
    // A main package can also be a codec or a shell extension without an app.
    let entries = package.GetAppListEntries().ok()?;
    let first = entries.GetAt(0).ok()?;
    let id = package.Id().ok()?;
    let family = id.FamilyName().ok()?;
    let version = id.Version().ok()?;
    let name = if entries.Size().ok()? == 1 {
        first.DisplayInfo().and_then(|info| info.DisplayName())
    } else {
        package.DisplayName()
    };
    let name = name
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| id.Name().ok())?;
    Some(App {
        id: format!("appx:{family}"),
        name: name.to_string_lossy(),
        publisher: package
            .PublisherDisplayName()
            .unwrap_or_default()
            .to_string_lossy(),
        version: format!(
            "{}.{}.{}.{}",
            version.Major, version.Minor, version.Build, version.Revision
        ),
        install: package.InstalledPath().ok()?.to_string_lossy().into(),
        ..Default::default()
    })
}
pub fn require_current(app: &App, all: &[App]) -> io::Result<()> {
    if !app.manual() && !all.iter().any(|other| other == app) {
        return Err(io::Error::other("Application registration changed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_updates_and_confirmed_stale_installs_are_filtered() {
        let dir = std::env::temp_dir();
        let fixture = crate::files::sibling(&dir.join("catalog"), "test").unwrap();
        std::fs::create_dir(&fixture).unwrap();
        let file = fixture.join("catalog.hiv");
        let h = RegKey::load_app_key_with_flags(&file, KEY_READ | KEY_WRITE, REG_PROCESS_APPKEY)
            .unwrap();
        let read = || entry(&h, "fixture".into());
        assert!(read().is_none());
        h.set_value("DisplayName", &"Update for Product (KB12345)")
            .unwrap();
        assert!(read().is_none());
        h.set_value("DisplayName", &"Ứng dụng thử").unwrap();
        h.set_value("SystemComponent", &1u32).unwrap();
        assert!(read().is_none());
        h.delete_value("SystemComponent").unwrap();
        let missing = file.with_extension("missing");
        h.set_value("DisplayIcon", &missing.join("Editor.exe").as_os_str())
            .unwrap();
        assert!(read().is_some());
        h.set_value("InstallLocation", &missing.as_os_str())
            .unwrap();
        assert!(read().is_none());
        h.set_value("WindowsInstaller", &1u32).unwrap();
        let app = read().unwrap();
        assert!(app.filter("ứng editor"));
        assert!(!app.filter("ứng other"));
        assert!(require_current(&app, &[]).is_err());
        drop(h);
        crate::files::purge_reserved(&fixture, &dir).unwrap();
    }
}
