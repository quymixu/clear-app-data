use crate::{
    catalog::{App, product_info},
    names::*,
    registry,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsString,
    fs, io,
    os::windows::{ffi::OsStringExt, fs::MetadataExt},
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::{
    Win32::{System::Com::CoTaskMemFree, UI::Shell::*},
    core::GUID,
};

mod access;
mod drives;
mod electron;
mod evidence;
pub use access::admin;
pub(crate) use drives::drive_location;
pub use drives::{DriveProgress, ScanIssue};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Reset,
    Cache,
    Deep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Place {
    #[serde(rename = "RoamingAppData")]
    Roaming,
    #[serde(rename = "LocalAppData")]
    Local,
    #[serde(rename = "LocalLowAppData")]
    Low,
    ProgramData,
    UserRegistry,
    MachineRegistry,
    #[serde(rename = "ProfileData")]
    Profile,
    #[serde(rename = "AppCache")]
    Cache,
    #[serde(rename = "Temporary")]
    Temp,
    FoundFolder,
    FoundFile,
    Package,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub path: PathBuf,
    pub place: Place,
    pub value: Option<String>,
    pub profile: Option<PathBuf>,
    pub size: Option<u64>,
    pub reason: Reason,
    pub review: bool,
    pub auto: bool,
}
impl Item {
    pub fn strength(&self) -> u8 {
        if self.reason == Reason::Exact
            && (matches!(self.place, Place::Temp | Place::Profile)
                || self.place == Place::Cache
                    && self
                        .path
                        .parent()
                        .is_some_and(|p| leaf(p).eq_ignore_ascii_case(".cache")))
        {
            2
        } else {
            self.reason.strength()
        }
    }
    pub fn registry(&self) -> bool {
        matches!(self.place, Place::UserRegistry | Place::MachineRegistry)
    }
    pub fn folder(&self) -> bool {
        !self.registry() && self.place != Place::FoundFile
    }
    pub fn directory(&self) -> Option<&Path> {
        if self.place == Place::FoundFile {
            self.path.parent()
        } else {
            self.folder().then_some(&self.path)
        }
    }
    pub fn discovery(&self) -> bool {
        matches!(self.place, Place::FoundFolder | Place::FoundFile)
    }
    pub fn machine(&self) -> bool {
        matches!(self.place, Place::ProgramData | Place::MachineRegistry)
    }
    pub fn text(&self) -> String {
        let mut out = self.path.to_string_lossy().into_owned();
        if let Some(value) = &self.value {
            out.push_str("  ›  ");
            out.push_str(value)
        }
        out
    }
    pub fn target(&self) -> (Place, &Path, Option<&str>, Option<&Path>, Reason, bool) {
        (
            self.place,
            &self.path,
            self.value.as_deref(),
            self.profile.as_deref(),
            self.reason,
            self.review,
        )
    }
}

#[derive(Clone, Debug)]
pub struct Roots {
    pub roaming: PathBuf,
    pub local: PathBuf,
    pub low: PathBuf,
    pub machine: PathBuf,
    pub home: PathBuf,
    pub documents: Option<PathBuf>,
    pub(crate) personal: Vec<PathBuf>,
    pub own: PathBuf,
    pub drives: Option<Vec<PathBuf>>,
}
pub(crate) fn known(id: &GUID) -> io::Result<PathBuf> {
    let mut p = null_mut();
    // SAFETY: the OS sets p to a null-terminated allocation, freed once after copying.
    unsafe {
        let hr = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut p);
        if hr < 0 || p.is_null() {
            CoTaskMemFree(p.cast());
            return Err(io::Error::other("Known folder unavailable"));
        }
        let mut len = 0;
        while *p.add(len) != 0 {
            len += 1
        }
        let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(p, len)));
        CoTaskMemFree(p.cast());
        if !clean_local(&path) {
            return Err(io::Error::other("A local Windows profile is required"));
        }
        Ok(path)
    }
}
impl Roots {
    pub fn detect() -> io::Result<Self> {
        let local = known(&FOLDERID_LocalAppData)?;
        let portable = std::env::current_exe()?.with_file_name("ClearAppData");
        let own = if portable.is_dir() {
            portable
        } else {
            local.join("Clear App Data")
        };
        Ok(Self {
            own,
            local,
            roaming: known(&FOLDERID_RoamingAppData)?,
            low: known(&FOLDERID_LocalAppDataLow)?,
            machine: known(&FOLDERID_ProgramData)?,
            home: known(&FOLDERID_Profile)?,
            documents: known(&FOLDERID_Documents).ok(),
            personal: [
                FOLDERID_Desktop,
                FOLDERID_Downloads,
                FOLDERID_Pictures,
                FOLDERID_Music,
                FOLDERID_Videos,
                FOLDERID_SavedGames,
            ]
            .iter()
            .filter_map(|id| known(id).ok())
            .collect(),
            drives: None,
        })
    }
    pub fn bases(&self) -> [(Place, PathBuf); 9] {
        [
            (Place::Roaming, self.roaming.clone()),
            (Place::Local, self.local.clone()),
            (Place::Low, self.low.clone()),
            (Place::ProgramData, self.machine.clone()),
            (Place::Profile, self.home.join(".config")),
            (Place::Profile, self.home.join(r".local\share")),
            (Place::Profile, self.home.join(r".local\state")),
            (Place::Cache, self.home.join(".cache")),
            (Place::Temp, self.local.join("Temp")),
        ]
    }
    pub fn storage(&self, profile: &Path) -> PathBuf {
        self.local
            .join("Programs")
            .join(profile.file_name().unwrap_or_default())
    }
    pub(crate) fn package_stores(&self, app: &App) -> impl Iterator<Item = PathBuf> {
        app.package_family().into_iter().flat_map(|family| {
            let root = self.local.join("Packages").join(family);
            ["LocalState", "RoamingState", "LocalCache", "TempState"].map(|name| root.join(name))
        })
    }
    pub(crate) fn personal_folders(&self) -> impl Iterator<Item = &PathBuf> {
        self.documents.iter().chain(&self.personal)
    }
    pub(crate) fn allows(&self, path: &Path) -> bool {
        clean_local(path)
            && !overlaps(path, &self.own)
            && !overlaps(path, &self.local.join("Clear App Data"))
            && !self.personal_folders().any(|dir| within(dir, path))
            && !self.bases().iter().any(|(_, base)| within(base, path))
    }
}
pub fn link(m: &fs::Metadata) -> bool {
    m.file_attributes() & 0x400 != 0
}
pub fn ancestors(p: &Path) -> io::Result<()> {
    if !clean_local(p) {
        return Err(io::Error::other("Invalid path"));
    }
    for parent in p.ancestors() {
        match fs::symlink_metadata(parent) {
            Ok(md) if link(&md) => return Err(io::Error::other("Linked path")),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
    }
    Ok(())
}
pub fn leaf(p: &Path) -> &str {
    p.file_name().and_then(|v| v.to_str()).unwrap_or("")
}
fn children(p: &Path) -> Vec<String> {
    if ancestors(p).is_err() {
        return vec![];
    }
    let Ok(iter) = fs::read_dir(p) else {
        return vec![];
    };
    iter.flatten()
        .filter(|e| e.metadata().is_ok_and(|m| m.is_dir() && !link(&m)))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}
pub fn storage_points(profile: &Path, folder: &Path) -> bool {
    ancestors(folder).is_ok() && configured_storage(profile).is_some_and(|p| same(&p, folder))
}
fn configured_storage(profile: &Path) -> Option<PathBuf> {
    ancestors(profile).ok()?;
    for name in [
        "storage.json",
        "settings.json",
        "config.json",
        "app_settings.json",
    ] {
        let file = profile.join(name);
        if !fs::symlink_metadata(&file)
            .is_ok_and(|m| m.is_file() && !drives::offline(&m) && (1..=262144).contains(&m.len()))
        {
            continue;
        }
        let input = fs::read(&file).ok()?;
        let input = input.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&input);
        let doc = serde_json::from_slice::<serde_json::Value>(input).ok()?;
        let serde_json::Value::Object(fields) = doc else {
            continue;
        };
        for (field, value) in fields {
            let Some(s) = value.as_str() else { continue };
            let key = field.to_ascii_lowercase().replace(['_', '-'], "");
            if (name == "storage.json" && key == "directory") || storage_field(&key) {
                let path = PathBuf::from(clean(s));
                return clean_local(&path).then_some(path);
            }
        }
    }
    None
}
pub(crate) fn storage_field(key: &str) -> bool {
    matches!(
        key,
        "datadir"
            | "datadirectory"
            | "datapath"
            | "storagedir"
            | "storagedirectory"
            | "storagepath"
    )
}
pub fn binary(p: &Path) -> bool {
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "exe" | "dll" | "com" | "msi" | "msix" | "bat" | "cmd" | "ps1" | "lnk" | "sys" | "scr"
    )
}

pub fn measure(folder: &Path, data_only: bool, cancel: &AtomicBool) -> io::Result<u64> {
    ancestors(folder)?;
    let mut stack = vec![folder.to_owned()];
    let mut total = 0u64;
    while let Some(path) = stack.pop() {
        let entries = match fs::read_dir(&path) {
            Err(e) if !data_only && e.kind() == io::ErrorKind::PermissionDenied => continue,
            other => other?,
        };
        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let (e, m) = match entry.and_then(|e| e.metadata().map(|m| (e, m))) {
                Err(e) if !data_only && e.kind() == io::ErrorKind::PermissionDenied => continue,
                other => other?,
            };
            if !data_only && link(&m) {
                continue;
            }
            if data_only
                && (link(&m)
                    || e.file_name().eq_ignore_ascii_case(".git")
                    || (m.is_file() && binary(&e.path())))
            {
                return Err(io::Error::other("Link, program file or project"));
            }
            if m.is_dir() {
                stack.push(e.path())
            } else {
                total = total.saturating_add(m.len())
            }
        }
    }
    Ok(total)
}

fn cache_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "cache"
            | "media_cache"
            | "code cache"
            | "gpucache"
            | "shadercache"
            | "grshadercache"
            | "dawngraphitecache"
            | "dawnwebgpucache"
            | "graphitedawncache"
            | "gpupersistentcache"
    )
}
fn web_profile(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "default"
        || n.strip_prefix("profile ")
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}
fn web_data(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "user data" | "user_data" | "ebwebview" | "webcache" | "cefcache"
    )
}
fn browser_data(dir: &Path) -> Option<&Path> {
    let web = dir.parent()?;
    let owner = web.parent()?;
    (leaf(web).eq_ignore_ascii_case("web")
        && leaf(dir).eq_ignore_ascii_case(leaf(owner))
        && dir.join("Local State").is_file())
    .then_some(owner)
}
fn browser_profile(path: &Path) -> bool {
    web_profile(leaf(path))
        || (path.parent().and_then(browser_data).is_some() && path.join("Preferences").is_file())
}
fn caches(owner: &Path) -> Vec<PathBuf> {
    fn visit(root: &Path, top: bool, out: &mut Vec<PathBuf>) {
        for name in children(root) {
            let p = root.join(&name);
            if cache_name(&name) {
                out.push(p)
            } else if browser_profile(&p) {
                out.extend(
                    children(&p)
                        .into_iter()
                        .filter(|n| cache_name(n))
                        .map(|n| p.join(n)),
                )
            } else if top && web_data(&name) {
                visit(&p, false, out)
            } else if top && name.eq_ignore_ascii_case("web") {
                let dir = p.join(leaf(root));
                if ancestors(&dir).is_ok() && browser_data(&dir).is_some() {
                    visit(&dir, false, out);
                }
            } else if top && name.eq_ignore_ascii_case("Profiles") {
                for profile in children(&p) {
                    let sub = p.join(profile);
                    out.extend(
                        children(&sub)
                            .into_iter()
                            .filter(|n| n.eq_ignore_ascii_case("cache2"))
                            .map(|n| sub.join(n)),
                    )
                }
            }
        }
    }
    let mut out = Vec::new();
    visit(owner, true, &mut out);
    out
}
pub fn cache_owner(path: &Path) -> Option<&Path> {
    let parent = path.parent()?;
    if leaf(path).eq_ignore_ascii_case("cache2") {
        let profiles = parent.parent()?;
        return if leaf(profiles).eq_ignore_ascii_case("Profiles") {
            profiles.parent()
        } else {
            None
        };
    }
    if !cache_name(leaf(path)) {
        return None;
    }
    let owner = if browser_profile(parent) {
        parent.parent()?
    } else if leaf(parent).to_ascii_lowercase().starts_with("profile ") {
        // An unrecognized browser profile is not a publisher's app directory.
        return None;
    } else {
        parent
    };
    if let Some(root) = browser_data(owner) {
        Some(root)
    } else if web_data(leaf(owner)) {
        owner.parent()
    } else {
        Some(owner)
    }
}
// Packaged desktop apps can have private, redirected AppData profiles.
fn redirected_profiles(store: &Path) -> impl Iterator<Item = PathBuf> {
    ["Local", "LocalLow", "Roaming"]
        .into_iter()
        .filter(|_| leaf(store).eq_ignore_ascii_case("LocalCache"))
        .map(|name| store.join(name))
}
pub(crate) fn package_cache(store: &Path, owner: &Path) -> bool {
    same(store, owner)
        || owner
            .parent()
            .is_some_and(|p| redirected_profiles(store).any(|base| same(&base, p)))
}
pub fn skip_base(name: &str) -> bool {
    matches!(
        compact(name).as_str(),
        "temp"
            | "tmp"
            | "packages"
            | "programs"
            | "crashdumps"
            | "d3dscache"
            | "virtualstore"
            | "packagecache"
            | "installer"
            | "connecteddevicesplatform"
            | "comms"
            | "history"
            | "publishers"
            | "fonts"
            | "squirreltemp"
            | "crashpad"
            | "windows"
            | "clearappdata"
    )
}

// A configured subdirectory may belong to its own installation, never to another one.
fn compatible(path: &Path, install: &Path, portable: bool) -> bool {
    !within(install, path) && (portable || !within(path, install))
}

// Installations may use a shorter company name than the Registry entry.
fn vendor_profile_name(app: &App, product: &str) -> Option<(String, String)> {
    let install = app.storage_base()?;
    let publisher = compact(leaf(install.parent()?));
    let product = compact(product);
    let exe = compact(app.exe.file_stem()?.to_str()?);
    (publisher.len() >= 4
        && !protected(&publisher)
        && !generic(&publisher)
        && normalize(&app.publisher)
            .split_whitespace()
            .any(|s| s == publisher)
        && within(&app.exe, install)
        && product == exe
        && !generic(&product)
        && !protected(&product)
        && product.len() >= 5
        && compact(&app.name).starts_with(&product))
    .then_some((publisher, product))
}

pub struct Context<'a> {
    pub app: &'a App,
    pub apps: &'a [App],
    pub roots: &'a Roots,
    pub mode: Mode,
    pub names: Names,
    pub other: HashSet<String>,
    pub shared: bool,
    pub cancel: &'a AtomicBool,
    programs: Vec<(&'a Path, bool)>,
    packages: Option<PathBuf>,
    aliases: Vec<(String, Reason)>,
    vendor_profile: Option<(String, String)>,
    pub(crate) configured: std::cell::RefCell<Vec<PathBuf>>,
    observed: std::cell::RefCell<Vec<PathBuf>>,
}
impl<'a> Context<'a> {
    pub fn new(
        app: &'a App,
        apps: &'a [App],
        roots: &'a Roots,
        mode: Mode,
        cancel: &'a AtomicBool,
    ) -> Self {
        let names = Names::new(app);
        let mut vendor_profile = None;
        let mut aliases = if clean_local(&app.exe)
            && ancestors(&app.exe).is_ok()
            && fs::symlink_metadata(&app.exe).is_ok_and(|m| m.is_file() && !drives::offline(&m))
            && let Some((product, company)) = product_info(&app.exe)
        {
            if mode == Mode::Deep && company.eq_ignore_ascii_case(&app.publisher) {
                vendor_profile = vendor_profile_name(app, &product);
            }
            names.data_names(app, &product)
        } else {
            Vec::new()
        };
        let mut other = HashSet::new();
        let mut shared = names.publisher.is_empty();
        let mut programs = Vec::new();
        for a in apps.iter().chain([app]) {
            programs.extend(a.folders().map(|dir| (dir, a.id == app.id)));
            if a.id == app.id {
                continue;
            }
            let n = Names::new(a);
            aliases.retain(|(_, reason)| {
                *reason != Reason::Vendor
                    || !n.publisher.iter().any(|p| names.publisher.contains(p))
            });
            other.extend(n.primary().map(str::to_string));
            shared = shared
                || n.publisher.first() == names.publisher.first()
                    && compact(&a.name) != compact(&app.name);
        }
        programs.sort_unstable();
        programs.dedup();
        aliases.retain(|(key, _)| !other.contains(key));
        vendor_profile = vendor_profile.filter(|(_, product)| !other.contains(product));
        Self {
            app,
            apps,
            roots,
            mode,
            names,
            other,
            shared,
            cancel,
            programs,
            packages: app
                .package_family()
                .and_then(|_| fs::canonicalize(roots.local.join("Packages")).ok()),
            aliases,
            vendor_profile,
            configured: Default::default(),
            observed: Default::default(),
        }
    }
    pub fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    pub fn safe_folder(&self, path: &Path) -> bool {
        self.allowed_location(path, false) && ancestors(path).is_ok()
    }
    fn allowed_location(&self, path: &Path, portable: bool) -> bool {
        self.roots.allows(path)
            // A virtualized AppData path can refer to the same data as LocalCache.
            && !self.packages.as_ref().is_some_and(|base| {
                !within(path, &self.roots.local.join("Packages"))
                    && fs::canonicalize(path).is_ok_and(|real| real.starts_with(base))
            })
            && self
                .programs
                .iter()
                .all(|(dir, own)| compatible(path, dir, portable && *own))
    }
    fn alias(&self, key: &str) -> Option<Reason> {
        self.aliases.iter().find(|(k, _)| k == key).map(|(_, r)| *r)
    }
    // Some installers register only an icon. Accept an abbreviated edition
    // under its publisher when the corresponding EXE confirms the company.
    pub(crate) fn vendor_product(&self, child: &str) -> bool {
        if self.mode != Mode::Deep || self.shared || !self.app.exe.as_os_str().is_empty() {
            return false;
        }
        let Some(base) = self.app.storage_base() else {
            return false;
        };
        let title = normalize(&self.app.name);
        let Some((stem, edition)) = title.split_once(' ') else {
            return false;
        };
        let name = normalize(child);
        if stem.len() < 3
            || generic(stem)
            || protected(stem)
            || edition.contains(' ')
            || normalize(leaf(base)) != title
            || self.other.contains(stem)
            || !(name == stem
                || name.split_once(' ').is_some_and(|(word, abbr)| {
                    word == stem && abbr.len() >= 3 && edition.starts_with(abbr)
                }))
        {
            return false;
        }
        let exe = base.join(format!("{stem}.exe"));
        ancestors(&exe).is_ok()
            && fs::symlink_metadata(&exe).is_ok_and(|m| m.is_file() && !drives::offline(&m))
            && product_info(&exe)
                .is_some_and(|(_, company)| company.eq_ignore_ascii_case(&self.app.publisher))
    }
    fn folder_match(&self, name: &str, family: bool) -> Option<Reason> {
        if let Some((domain, pair)) = name.split_once('.')
            && !domain.is_empty()
            && domain.bytes().all(|b| b.is_ascii_alphabetic())
            && let Some((publisher, product)) = pair.split_once('.')
            && !product.contains('.')
            && self.names.publisher.contains(&compact(publisher))
            && self.names.primary().any(|id| id == compact(product))
        {
            return Some(Reason::Product);
        }
        if !self.aliases.is_empty()
            && let Some(reason) = self.alias(&alphanumeric(name))
        {
            return Some(reason);
        }
        let reason = self.names.matches(name, family)?;
        if matches!(reason, Reason::Family | Reason::Prefix | Reason::Contains) {
            let key = compact(name);
            if self.names.primary().any(|id| data_suffix(&key, id)) {
                return Some(Reason::Prefix);
            }
            if !self.names.vendor(name) {
                return None;
            }
        }
        Some(reason)
    }
    fn collect(&self, place: Place, path: PathBuf, reason: Reason, items: &mut Vec<Item>) {
        if !self.safe_folder(&path) {
            return;
        }
        let reason = if self.other.contains(&compact(leaf(&path))) {
            if !reason.exact()
                || (reason == Reason::Exact
                    && matches!(place, Place::Profile | Place::Temp | Place::Cache))
            {
                return;
            }
            Reason::Family
        } else {
            reason
        };
        self.observed.borrow_mut().push(path.clone());
        let mut linked = false;
        if matches!(place, Place::Roaming | Place::Local)
            && matches!(reason, Reason::Exact | Reason::Exe)
            && (path.parent() == Some(&self.roots.roaming)
                || path.parent() == Some(&self.roots.local))
        {
            let target = self.roots.storage(&path);
            if target.is_dir()
                && self.safe_folder(&target)
                && storage_points(&path, &target)
                && let Ok(n) = measure(&target, true, self.cancel)
            {
                linked = true;
                self.observed.borrow_mut().push(target.clone());
                if self.mode == Mode::Cache {
                    for cache in caches(&target) {
                        self.add(
                            items,
                            Place::Cache,
                            cache,
                            Reason::Config,
                            Some(path.clone()),
                            true,
                        )
                    }
                } else {
                    items.push(Item {
                        path: target,
                        place: Place::Local,
                        reason: Reason::Config,
                        profile: Some(path.clone()),
                        size: Some(n),
                        review: true,
                        auto: false,
                        value: None,
                    })
                }
            }
        }
        if self.mode == Mode::Cache && place != Place::Cache {
            for cache in caches(&path) {
                self.add(items, Place::Cache, cache, reason, None, linked)
            }
        } else {
            self.add(items, place, path, reason, None, linked)
        }
    }
    fn add(
        &self,
        out: &mut Vec<Item>,
        place: Place,
        path: PathBuf,
        reason: Reason,
        profile: Option<PathBuf>,
        linked: bool,
    ) {
        let review = linked
            || self.app.manual()
            || self.mode == Mode::Deep
            || matches!(reason, Reason::Product | Reason::Vendor);
        let auto = !review
            && reason.strength() == 3
            && !matches!(place, Place::ProgramData | Place::Temp | Place::Profile)
            && !(place == Place::Cache
                && path.parent() == Some(self.roots.home.join(".cache").as_path()));
        out.push(Item {
            path,
            place,
            reason,
            profile,
            size: None,
            review,
            auto,
            value: None,
        })
    }
    // Keep an embedded user profile separate from the binaries beside it,
    // including after its cache has been cleared.
    fn portable_profile(&self, items: &mut Vec<Item>) {
        let Some(base) = self.app.storage_base() else {
            return;
        };
        if !self.app.exe.parent().is_some_and(|dir| same(dir, base))
            || !self
                .names
                .matches(leaf(base), false)
                .is_some_and(Reason::exact)
        {
            return;
        }
        for name in children(base) {
            if self.stopped() {
                return;
            }
            let id = alphanumeric(&name);
            if !id.ends_with("data") {
                continue;
            }
            let container = base.join(&name);
            let profiles = if id == "userdata" {
                vec![container]
            } else {
                children(&container)
                    .into_iter()
                    .filter(|child| alphanumeric(child) == "userdata")
                    .map(|child| container.join(child))
                    .collect()
            };
            for dir in profiles {
                if !self.allowed_location(&dir, true) {
                    continue;
                }
                self.observed.borrow_mut().push(dir.clone());
                if self.mode == Mode::Cache {
                    for path in caches(&dir) {
                        self.add(items, Place::FoundFolder, path, Reason::Install, None, true);
                    }
                } else {
                    self.add(items, Place::FoundFolder, dir, Reason::Install, None, true);
                }
            }
        }
    }
    fn folders(&self, items: &mut Vec<Item>) {
        for store in self.roots.package_stores(self.app) {
            if self.stopped() {
                return;
            }
            if self.safe_folder(&store)
                && fs::read_dir(&store).is_ok_and(|mut entries| entries.next().is_some())
            {
                // LocalCache can contain persistent settings. Only named cache
                // subfolders and the temporary store belong in cache mode.
                self.observed.borrow_mut().push(store.clone());
                if self.mode == Mode::Cache && leaf(&store) != "TempState" {
                    let profiles = redirected_profiles(&store).flat_map(|base| {
                        children(&base).into_iter().map(move |name| base.join(name))
                    });
                    for profile in std::iter::once(store.clone()).chain(profiles) {
                        for cache in caches(&profile) {
                            self.add(items, Place::Cache, cache, Reason::Package, None, false);
                        }
                    }
                } else {
                    self.add(items, Place::Package, store, Reason::Package, None, false);
                }
            }
        }
        if self.names.empty() {
            return;
        }
        if let Some(path) = electron::profile(self) {
            self.collect(Place::Roaming, path, Reason::AppProfile, items);
        }
        self.portable_profile(items);
        for (place, base) in self.roots.bases() {
            if self.stopped() {
                return;
            }
            if self.app.package_family().is_some() && place == Place::ProgramData {
                continue;
            }
            let special = matches!(place, Place::Profile | Place::Cache | Place::Temp);
            if self.mode == Mode::Cache
                && (place == Place::ProgramData || (special && place != Place::Cache))
            {
                continue;
            }
            for name in children(&base) {
                if self.stopped() {
                    return;
                }
                let path = base.join(&name);
                let direct = self.folder_match(&name, true);
                if special {
                    if let Some(r) = direct
                        && !matches!(r, Reason::Prefix | Reason::Contains)
                    {
                        self.collect(place, path, r, items);
                    }
                    continue;
                }
                if skip_base(&name) {
                    continue;
                }
                let vendor = self.names.vendor(&name);
                if let Some((publisher, product)) = &self.vendor_profile
                    && !vendor
                    && publisher == &compact(&name)
                {
                    for child in children(&path) {
                        if compact(&child) == *product {
                            self.collect(place, path.join(child), Reason::ByVendor, items);
                        }
                    }
                }
                if direct == Some(Reason::Exact) && !(vendor && self.shared) {
                    self.collect(place, path, Reason::Exact, items);
                    continue;
                }
                if vendor {
                    let folders = children(&path);
                    for child in &folders {
                        if let Some(reason) = self
                            .folder_match(child, false)
                            .or_else(|| self.vendor_product(child).then_some(Reason::ByVendor))
                        {
                            self.collect(
                                place,
                                path.join(child),
                                if reason == Reason::Exact {
                                    Reason::ByVendor
                                } else {
                                    reason
                                },
                                items,
                            )
                        }
                    }
                    if direct.is_some()
                        && !self.shared
                        && folders.is_empty()
                        && !publisher_keys(&name).first().is_some_and(|p| protected(p))
                    {
                        self.collect(place, path, Reason::Vendor, items)
                    }
                } else if let Some(reason) = direct {
                    self.collect(place, path, reason, items)
                }
            }
        }
    }
}
pub fn scan(app: &App, apps: &[App], roots: &Roots, mode: Mode, cancel: &AtomicBool) -> Vec<Item> {
    scan_with_progress(app, apps, roots, mode, cancel, &|_| {}).0
}
pub fn scan_with_progress(
    app: &App,
    apps: &[App],
    roots: &Roots,
    mode: Mode,
    cancel: &AtomicBool,
    progress: &dyn Fn(DriveProgress),
) -> (Vec<Item>, Vec<PathBuf>) {
    let ctx = Context::new(app, apps, roots, mode, cancel);
    let items = scan_targets(&ctx, None, progress);
    if ctx.stopped() {
        return (vec![], vec![]);
    }
    (items, ctx.observed.into_inner())
}
pub(crate) fn scan_targets(
    ctx: &Context<'_>,
    selected: Option<&[Item]>,
    progress: &dyn Fn(DriveProgress),
) -> Vec<Item> {
    if ctx.stopped() || (ctx.names.empty() && ctx.app.package_family().is_none()) {
        return vec![];
    }
    let mut found = Vec::new();
    ctx.folders(&mut found);
    // Only publisher matches depend on size when rechecking the selection.
    found.retain_mut(|item| {
        let vendor = item.reason == Reason::Vendor;
        if item.size.is_none() && (selected.is_none() || vendor) && !ctx.stopped() {
            item.size = measure(&item.path, false, ctx.cancel).ok();
        }
        if ctx.mode == Mode::Deep {
            if electron::verified_profile(ctx, item) {
                item.reason = Reason::AppProfile;
            } else if evidence::profile(ctx, item) {
                item.reason = Reason::ProfileLog;
            }
        }
        !vendor || item.size != Some(0)
    });
    if ctx.mode != Mode::Cache && !ctx.names.empty() && !ctx.stopped() {
        registry::scan(ctx, &mut found)
    }
    let mut grouped = BTreeMap::new();
    for mut i in found {
        // A packaged app can share its display name with a separate desktop app.
        if ctx.app.package_family().is_some()
            && matches!(i.reason, Reason::Exact | Reason::ByVendor)
        {
            i.reason = Reason::ExternalName;
            i.review = true;
            i.auto = false;
        }
        let key = (
            i.path.to_string_lossy().to_uppercase(),
            i.value.as_deref().unwrap_or("").to_uppercase(),
        );
        if grouped
            .get(&key)
            .is_none_or(|old: &Item| i.strength() > old.strength())
        {
            grouped.insert(key, i);
        }
    }
    let mut items: Vec<_> = grouped.into_values().collect();
    items.sort_by_key(|i| (i.place, std::cmp::Reverse(i.strength())));
    if ctx.mode == Mode::Deep
        && !ctx.stopped()
        && selected.is_none_or(|rows| rows.iter().any(Item::discovery))
    {
        drives::discover(ctx, &mut items, selected, progress);
    }
    items
}

#[cfg(test)]
mod vendor_tests {
    use super::*;
    #[test]
    fn shortened_company_requires_product_and_install_directory() {
        let mut app = App {
            name: "Paper Studio 4 Trial".into(),
            install: r"C:\Programs\Northstar\Paper Studio 4 Trial".into(),
            exe: r"C:\Programs\Northstar\Paper Studio 4 Trial\bin\PaperStudio.exe".into(),
            publisher: "Example Northstar Corporation".into(),
            ..Default::default()
        };
        assert_eq!(
            vendor_profile_name(&app, "Paper Studio"),
            Some(("northstar".into(), "paperstudio".into()))
        );
        assert!(vendor_profile_name(&app, "Paper").is_none());
        app.publisher = "Another Corporation".into();
        assert!(vendor_profile_name(&app, "Paper Studio").is_none());
    }
}
