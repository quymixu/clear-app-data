use crate::{catalog::App, names::*, registry};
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

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Reset,
    Cache,
    Deep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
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
    pub fn folder(&self) -> bool {
        !matches!(self.place, Place::UserRegistry | Place::MachineRegistry)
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
    pub fn target_eq(&self, other: &Self) -> bool {
        self.place == other.place
            && self.path == other.path
            && self.value == other.value
            && self.profile == other.profile
            && self.reason == other.reason
            && self.review == other.review
    }
}

#[derive(Clone, Debug)]
pub struct Roots {
    pub roaming: PathBuf,
    pub local: PathBuf,
    pub low: PathBuf,
    pub machine: PathBuf,
    pub home: PathBuf,
    pub own: PathBuf,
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
    if ancestors(profile).is_err() || ancestors(folder).is_err() {
        return false;
    }
    for name in [
        "storage.json",
        "settings.json",
        "config.json",
        "app_settings.json",
    ] {
        let file = profile.join(name);
        if !fs::symlink_metadata(&file)
            .is_ok_and(|m| m.is_file() && !link(&m) && (1..=262144).contains(&m.len()))
        {
            continue;
        }
        let Ok(input) = fs::read(&file) else {
            return false;
        };
        let input = input.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&input);
        let Ok(doc) = serde_json::from_slice::<serde_json::Value>(input) else {
            return false;
        };
        let serde_json::Value::Object(fields) = doc else {
            continue;
        };
        for (field, value) in fields {
            let Some(s) = value.as_str() else { continue };
            let key = field.to_ascii_lowercase().replace(['_', '-'], "");
            if (name == "storage.json" && key == "directory")
                || matches!(
                    key.as_str(),
                    "datadir"
                        | "datadirectory"
                        | "datapath"
                        | "storagedir"
                        | "storagedirectory"
                        | "storagepath"
                )
            {
                let path = PathBuf::from(clean(s));
                return clean_local(&path) && same(&path, folder);
            }
        }
    }
    false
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
        "user data" | "ebwebview" | "webcache"
    )
}
fn caches(owner: &Path) -> Vec<PathBuf> {
    fn visit(root: &Path, top: bool, out: &mut Vec<PathBuf>) {
        for name in children(root) {
            let p = root.join(&name);
            if cache_name(&name) {
                out.push(p)
            } else if web_profile(&name) {
                out.extend(
                    children(&p)
                        .into_iter()
                        .filter(|n| cache_name(n))
                        .map(|n| p.join(n)),
                )
            } else if top && web_data(&name) {
                visit(&p, false, out)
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
    let owner = if web_profile(leaf(parent)) {
        parent.parent()?
    } else if leaf(parent).to_ascii_lowercase().starts_with("profile ") {
        // An unrecognized browser profile is not a publisher's app directory.
        return None;
    } else {
        parent
    };
    if web_data(leaf(owner)) {
        owner.parent()
    } else {
        Some(owner)
    }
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

pub struct Context<'a> {
    pub app: &'a App,
    pub apps: &'a [App],
    pub roots: &'a Roots,
    pub mode: Mode,
    pub names: Names,
    pub other: HashSet<String>,
    pub shared: bool,
    pub cancel: &'a AtomicBool,
    programs: Vec<PathBuf>,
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
        let mut other = HashSet::new();
        let mut shared = names.publisher.is_empty();
        let mut programs = Vec::new();
        for a in apps.iter().chain([app]) {
            programs.extend(a.folders().map(Path::to_path_buf));
            if a.id == app.id {
                continue;
            }
            let n = Names::new(a);
            other.extend(n.primary().map(str::to_string));
            shared |= n.publisher.first() == names.publisher.first()
                && compact(&a.name) != compact(&app.name);
        }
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
            observed: Default::default(),
        }
    }
    pub fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    pub fn safe_folder(&self, path: &Path) -> bool {
        clean_local(path)
            && !overlaps(path, &self.roots.own)
            && !overlaps(path, &self.roots.local.join("Clear App Data"))
            && !self.programs.iter().any(|s| overlaps(path, s))
            && !self
                .roots
                .bases()
                .iter()
                .any(|(_, base)| within(base, path))
            && ancestors(path).is_ok()
    }
    fn collect(&self, place: Place, path: PathBuf, reason: Reason, items: &mut Vec<Item>) {
        if !self.safe_folder(&path) || protected(&compact(leaf(&path))) {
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
                            false,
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
                self.add(items, Place::Cache, cache, reason, None, !linked)
            }
        } else {
            self.add(items, place, path, reason, None, !linked)
        }
    }
    fn add(
        &self,
        out: &mut Vec<Item>,
        place: Place,
        path: PathBuf,
        reason: Reason,
        profile: Option<PathBuf>,
        can_auto: bool,
    ) {
        if self.stopped() {
            return;
        }
        let size = measure(&path, false, self.cancel).ok();
        if reason == Reason::Vendor && size == Some(0) {
            return;
        }
        let review = !can_auto || self.app.manual() || self.mode == Mode::Deep || profile.is_some();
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
            size,
            review,
            auto,
            value: None,
        })
    }
    fn folders(&self, items: &mut Vec<Item>) {
        for (place, base) in self.roots.bases() {
            if self.stopped() {
                return;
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
                let direct = self.names.matches(&name, true);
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
                if direct == Some(Reason::Exact) && !(vendor && self.shared) {
                    self.collect(place, path, Reason::Exact, items);
                    continue;
                }
                if vendor {
                    let mut found = false;
                    for child in children(&path) {
                        if let Some(reason) = self.names.matches(&child, false) {
                            found = true;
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
                        && !found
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
    scan_observed(app, apps, roots, mode, cancel).0
}
pub fn scan_observed(
    app: &App,
    apps: &[App],
    roots: &Roots,
    mode: Mode,
    cancel: &AtomicBool,
) -> (Vec<Item>, Vec<PathBuf>) {
    let ctx = Context::new(app, apps, roots, mode, cancel);
    if ctx.names.empty() {
        return (vec![], vec![]);
    }
    let mut found = Vec::new();
    ctx.folders(&mut found);
    if mode != Mode::Cache && !ctx.stopped() {
        registry::scan(&ctx, &mut found)
    }
    let mut grouped = BTreeMap::new();
    for i in found {
        let key = (
            i.path.to_string_lossy().to_uppercase(),
            i.value.as_deref().unwrap_or("").to_uppercase(),
        );
        let entry = grouped.entry(key).or_insert_with(|| i.clone());
        if i.strength() > entry.strength() {
            *entry = i
        }
    }
    let mut items: Vec<_> = grouped.into_values().collect();
    items.sort_by_key(|i| (i.place, std::cmp::Reverse(i.strength())));
    (items, ctx.observed.into_inner())
}
