use crate::{
    catalog::{App, require_current},
    files::*,
    legacy,
    names::{Reason, clean_local},
    process,
    registry::{self, Snapshot},
    scan::*,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use winreg::RegKey;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Folder,
    RegistryKey,
    RegistryValue,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Entry {
    pub kind: Kind,
    pub location: Place,
    pub original_path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_profile: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_name: Option<String>,
    pub stored_as: String,
    pub size_bytes: Option<u64>,
    pub file_count: Option<u64>,
    pub folder_sha256: Option<String>,
    pub registry_sha256: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Manifest {
    #[serde(default = "first_version")]
    pub format_version: u8,
    pub app_name: String,
    pub app_id: Option<String>,
    pub app_version: Option<String>,
    pub created_at: String,
    pub entries: Vec<Entry>,
}
fn first_version() -> u8 {
    1
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    pub folder: PathBuf,
    pub manifest: Manifest,
    pub bytes: u64,
}
impl Backup {
    pub fn app(&self, apps: &[App]) -> App {
        if let Some(id) = &self.manifest.app_id {
            if let Some(app) = apps.iter().find(|a| &a.id == id) {
                return app.clone();
            }
            if let Some(source) = id.strip_prefix("lookup:") {
                let mut app = App::lookup(&self.manifest.app_name);
                let path = Path::new(source);
                if clean_local(path)
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                {
                    app.id = id.clone();
                    app.exe = path.to_owned();
                }
                return app;
            }
        }
        apps.iter()
            .find(|a| a.name == self.manifest.app_name)
            .cloned()
            .unwrap_or_else(|| App::lookup(&self.manifest.app_name))
    }
    pub fn date(&self, english: bool) -> String {
        if let Ok(d) = OffsetDateTime::parse(&self.manifest.created_at, &Rfc3339) {
            let dt =
                d.to_offset(time::UtcOffset::local_offset_at(d).unwrap_or(time::UtcOffset::UTC));
            if english {
                format!(
                    "{} {}, {}  {:02}:{:02}",
                    dt.month(),
                    dt.day(),
                    dt.year(),
                    dt.hour(),
                    dt.minute()
                )
            } else {
                format!(
                    "{:02}/{:02}/{:04}  {:02}:{:02}",
                    dt.day(),
                    dt.month() as u8,
                    dt.year(),
                    dt.hour(),
                    dt.minute()
                )
            }
        } else {
            self.manifest.created_at.clone()
        }
    }
}
impl Entry {
    pub fn display(&self) -> String {
        self.item().text()
    }
    pub fn machine(&self) -> bool {
        matches!(self.location, Place::ProgramData | Place::MachineRegistry)
    }
    fn item(&self) -> Item {
        Item {
            path: self.original_path.clone(),
            place: self.location,
            value: self.value_name.clone(),
            profile: self.storage_profile.clone(),
            size: self.size_bytes,
            reason: Reason::Exact,
            review: true,
            auto: false,
        }
    }
    fn valid(&self, v: u8) -> bool {
        let item = self.item();
        if item.folder() != (self.kind == Kind::Folder)
            || (self.kind == Kind::RegistryValue) != item.value.is_some()
            || (item.value.is_some() && v == 1)
            || (item.profile.is_some() && (!item.folder() || v == 1))
        {
            return false;
        }
        if item.folder() {
            if !clean_local(&item.path) || item.profile.as_ref().is_some_and(|p| !clean_local(p)) {
                return false;
            }
        } else if registry::parts(&item.path, item.place, item.value.as_deref()).is_err() {
            return false;
        }
        let Some(rest) = self.stored_as.strip_prefix("item-") else {
            return false;
        };
        let number = if item.folder() {
            rest
        } else {
            let Some(stem) = rest.strip_suffix(if v == 1 { ".reg" } else { ".json" }) else {
                return false;
            };
            stem
        };
        let hash = if item.folder() {
            self.folder_sha256.as_ref()
        } else {
            self.registry_sha256.as_ref()
        };
        number.len() >= 2
            && number.bytes().all(|c| c.is_ascii_digit())
            && (v == 1
                || (hash.is_some()
                    && (!item.folder()
                        || (self.file_count.is_some() && self.size_bytes.is_some()))))
            && hash.is_none_or(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
    }
    fn matches(&self, stats: &Stats) -> bool {
        self.size_bytes.is_none_or(|n| n == stats.bytes)
            && self.file_count.is_none_or(|c| c == stats.count)
            && self
                .folder_sha256
                .as_ref()
                .is_none_or(|s| s.eq_ignore_ascii_case(&stats.digest))
    }
    fn registry_data(&self, stored: &Path) -> io::Result<Vec<u8>> {
        let data = read(stored)?;
        if self
            .registry_sha256
            .as_ref()
            .is_some_and(|hash| !hash.eq_ignore_ascii_case(&sha(&data)))
        {
            return Err(invalid());
        }
        Ok(data)
    }
    fn verify_copy(&self, folder: &Path) -> io::Result<()> {
        let path = folder.join("items").join(&self.stored_as);
        if self.kind == Kind::Folder {
            if !self.matches(&inspect(&path, None, self.storage_profile.is_some())?) {
                return Err(invalid());
            }
        } else {
            self.registry_data(&path)?;
        }
        Ok(())
    }
}
fn parse_manifest(data: &[u8]) -> io::Result<Manifest> {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let manifest: Manifest = serde_json::from_slice(data).map_err(|_| invalid())?;
    let mut paths = HashSet::new();
    let mut files = HashSet::new();
    if !matches!(manifest.format_version, 1 | 2)
        || manifest.app_name.trim().is_empty()
        || manifest.entries.is_empty()
        || OffsetDateTime::parse(&manifest.created_at, &Rfc3339).is_err()
        || !manifest.entries.iter().all(|e| {
            e.valid(manifest.format_version)
                && files.insert(e.stored_as.to_ascii_lowercase())
                && paths.insert((
                    e.original_path.to_string_lossy().to_uppercase(),
                    e.value_name.as_ref().map(|v| v.to_uppercase()),
                ))
        })
    {
        return Err(invalid());
    }
    Ok(manifest)
}
pub fn root(roots: &Roots) -> PathBuf {
    roots.own.join("Backups")
}
fn load(roots: &Roots, dir: &Path) -> io::Result<Backup> {
    check(
        dir.parent() == Some(root(roots).as_path())
            && !leaf(dir).starts_with('.')
            && clean_local(dir),
    )?;
    ancestors(dir)?;
    let manifest = parse_manifest(&read(&dir.join("backup.json"))?)?;
    let bytes = measure(dir, false, &AtomicBool::new(false)).unwrap_or_default();
    Ok(Backup {
        folder: dir.to_owned(),
        manifest,
        bytes,
    })
}
pub fn list(roots: &Roots) -> io::Result<Vec<Backup>> {
    let base = root(roots);
    ancestors(&base)?;
    if !base.try_exists()? {
        return Ok(vec![]);
    }
    let mut backups: Vec<_> = fs::read_dir(base)?
        .flatten()
        .filter_map(|e| load(roots, &e.path()).ok())
        .collect();
    backups.sort_by_cached_key(|b| {
        std::cmp::Reverse(OffsetDateTime::parse(&b.manifest.created_at, &Rfc3339).ok())
    });
    Ok(backups)
}
pub fn forget(roots: &Roots, backup: &Backup) -> io::Result<()> {
    let current = load(roots, &backup.folder)?;
    check(current == *backup)?;
    purge_reserved(&backup.folder, &root(roots))
}
fn folder_name(root: &Path, when: OffsetDateTime, name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .take(50)
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let prefix = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02} {}",
        when.year(),
        when.month() as u8,
        when.day(),
        when.hour(),
        when.minute(),
        when.second(),
        safe.trim()
    );
    let prefix = prefix.trim_end_matches([' ', '.']);
    let mut candidate = root.join(prefix);
    let mut n = 1;
    while candidate.exists() {
        n += 1;
        candidate = root.join(format!("{prefix} ({n})"))
    }
    candidate
}
#[derive(Default, Debug)]
pub struct Report {
    pub changed: usize,
    pub failed: Vec<Failure>,
    pub backup: Option<PathBuf>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Backup,
    Remove,
    Restore,
}
#[derive(Debug)]
pub struct Failure {
    pub path: String,
    pub stage: Stage,
    pub error: io::Error,
}
impl Report {
    fn record(&mut self, item: &Item, stage: Stage, result: io::Result<()>) {
        match result {
            Ok(()) => self.changed += 1,
            Err(error) => self.failed.push(Failure {
                path: item.text(),
                stage,
                error,
            }),
        }
    }
}
struct Pending(PathBuf);
impl Drop for Pending {
    fn drop(&mut self) {
        if self.0.exists()
            && let Some(parent) = self.0.parent()
        {
            let _ = purge_reserved(&self.0, parent);
        }
    }
}
struct Saved {
    item: Item,
    folder: Option<Stats>,
    registry: Option<Snapshot>,
}
fn sha(data: &[u8]) -> String {
    format!("{:X}", Sha256::digest(data))
}
pub struct Engine<'a> {
    pub roots: &'a Roots,
    pub apps: &'a [App],
    pub admin: bool,
}
impl Engine<'_> {
    fn authority(&self, item: &Item) -> io::Result<()> {
        if item.machine() && !self.admin {
            return Err(io::Error::from_raw_os_error(740));
        }
        if !item.folder() {
            registry::parts(&item.path, item.place, item.value.as_deref())?;
        }
        Ok(())
    }
    fn prepare(
        &self,
        app: &App,
        item: &Item,
        pending: Option<&Pending>,
        i: usize,
        hive: &RegKey,
    ) -> io::Result<(Saved, Entry)> {
        self.authority(item)?;
        let stored_as = format!(
            "item-{:02}{}",
            i + 1,
            if item.folder() { "" } else { ".json" }
        );
        let file = pending.map(|p| p.0.join("items").join(&stored_as));
        let mut entry = Entry {
            kind: if item.folder() {
                Kind::Folder
            } else if item.value.is_some() {
                Kind::RegistryValue
            } else {
                Kind::RegistryKey
            },
            original_path: item.path.clone(),
            location: item.place,
            value_name: item.value.clone(),
            storage_profile: item.profile.clone(),
            stored_as,
            file_count: None,
            size_bytes: None,
            folder_sha256: None,
            registry_sha256: None,
        };
        let mut saved = Saved {
            item: item.clone(),
            folder: None,
            registry: None,
        };
        if item.folder() {
            allowed_folder(item, self.roots, self.apps, false)?;
            if let Some(file) = file {
                let stats = inspect(&item.path, Some(&file), item.profile.is_some())?;
                entry.size_bytes = Some(stats.bytes);
                entry.file_count = Some(stats.count);
                entry.folder_sha256 = Some(stats.digest.clone());
                saved.folder = Some(stats)
            } else {
                preflight(&item.path, item.profile.is_some())?
            }
        } else {
            let snapshot = registry::capture(hive, item, Some(app))?;
            if let Some(file) = file {
                let data = serde_json::to_vec(&snapshot)?;
                create(&file, &data)?;
                entry.registry_sha256 = Some(sha(&data));
                entry.size_bytes = Some(data.len() as u64)
            }
            saved.registry = Some(snapshot)
        }
        Ok((saved, entry))
    }
    fn closed(&self, app: &App) -> io::Result<()> {
        require_current(app, self.apps)?;
        if !process::running(app, self.apps, self.roots, &[])?.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "Application is running",
            ));
        }
        Ok(())
    }
    pub fn reset(
        &self,
        app: &App,
        mode: Mode,
        chosen: &[Item],
        backup: bool,
        progress: &dyn Fn(usize, usize, &str),
    ) -> io::Result<Report> {
        self.closed(app)?;
        let fresh = scan(app, self.apps, self.roots, mode, &AtomicBool::new(false));
        check(!chosen.is_empty() && chosen.iter().all(|i| fresh.iter().any(|f| i.target_eq(f))))?;
        self.apply(app, chosen, backup, progress, &registry::hive)
    }
    fn apply(
        &self,
        app: &App,
        chosen: &[Item],
        backup: bool,
        progress: &dyn Fn(usize, usize, &str),
        hive: &dyn Fn(Place) -> RegKey,
    ) -> io::Result<Report> {
        let mut report = Report::default();
        let mut items = chosen.to_vec();
        items.sort_by_key(|i| i.profile.is_none());
        let mut profiles: HashSet<_> = items.iter().filter_map(|i| i.profile.clone()).collect();
        let base = root(self.roots);
        let pending = if backup {
            ancestors(&base)?;
            fs::create_dir_all(&base)?;
            let dir = sibling(&base.join("backup"), "pending")?;
            fs::create_dir(&dir)?;
            let p = Pending(dir);
            fs::create_dir(p.0.join("items"))?;
            Some(p)
        } else {
            None
        };
        let mut saved = Vec::new();
        let mut entries = Vec::new();
        let total = items.len() * 2;
        for (i, item) in items.iter().enumerate() {
            progress(i, total, &item.text());
            match self.prepare(app, item, pending.as_ref(), i, &hive(item.place)) {
                Ok((s, entry)) => {
                    saved.push(s);
                    entries.push(entry)
                }
                Err(e) => {
                    if let Some(p) = &pending {
                        let parent = p.0.join("items");
                        let file = parent.join(format!(
                            "item-{:02}{}",
                            i + 1,
                            if item.folder() { "" } else { ".json" }
                        ));
                        if file.try_exists()? {
                            if item.folder() {
                                purge_reserved(&file, &parent)?
                            } else {
                                fs::remove_file(file)?
                            }
                        }
                    }
                    report.record(
                        item,
                        if backup { Stage::Backup } else { Stage::Remove },
                        Err(e),
                    )
                }
            }
        }
        if saved.is_empty() {
            return Ok(report);
        }
        let published = if let Some(p) = pending {
            let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
            let manifest = Manifest {
                format_version: 2,
                app_name: app.name.clone(),
                app_version: Some(app.version.clone()),
                app_id: Some(app.id.clone()),
                created_at: now.format(&Rfc3339).map_err(|_| invalid())?,
                entries,
            };
            let data = serde_json::to_vec_pretty(&manifest)?;
            parse_manifest(&data)?;
            create(&p.0.join("backup.json"), &data)?;
            let dir = folder_name(&base, now, &app.name);
            commit(&p.0, &dir)?;
            report.backup = Some(dir.clone());
            Some((dir, manifest))
        } else {
            None
        };
        self.closed(app)?;
        let mut manifest_file = None;
        for (n, s) in saved.iter().enumerate() {
            let item = &s.item;
            progress(items.len() + n, total, &item.text());
            if let Some((dir, manifest)) = &published {
                let verified = (|| {
                    // Keep the verified manifest open without write/delete sharing until the last item.
                    if manifest_file.is_none() {
                        let mut file = file_read(&dir.join("backup.json"))?;
                        let mut bytes = Vec::new();
                        file.read_to_end(&mut bytes)?;
                        if parse_manifest(&bytes)? != *manifest {
                            return Err(invalid());
                        }
                        manifest_file = Some(file);
                    }
                    manifest.entries[n].verify_copy(dir)
                })();
                if let Err(error) = verified {
                    report.record(item, Stage::Backup, Err(error));
                    continue;
                }
            }
            let result = (|| {
                if item.folder() {
                    check(!profiles.contains(&item.path))?;
                    allowed_folder(item, self.roots, self.apps, false)?;
                    remove_data(&item.path, s.folder.as_ref(), item.profile.is_some())?;
                    if let Some(owner) = &item.profile {
                        profiles.remove(owner);
                    }
                    Ok(())
                } else {
                    registry::remove(
                        &hive(item.place),
                        item,
                        app,
                        s.registry.as_ref().ok_or_else(invalid)?,
                    )
                }
            })();
            report.record(item, Stage::Remove, result)
        }
        progress(total, total, "");
        Ok(report)
    }
    pub fn restore(
        &self,
        backup: &Backup,
        progress: &dyn Fn(usize, usize, &str),
    ) -> io::Result<Report> {
        self.restore_in(backup, progress, &registry::hive)
    }
    fn restore_in(
        &self,
        backup: &Backup,
        progress: &dyn Fn(usize, usize, &str),
        hive: &dyn Fn(Place) -> RegKey,
    ) -> io::Result<Report> {
        let current = load(self.roots, &backup.folder)?;
        check(current.manifest == backup.manifest)?;
        let app = backup.app(self.apps);
        self.closed(&app)?;
        let mut entries = current.manifest.entries;
        entries.sort_by_key(|e| e.storage_profile.is_some());
        let mut report = Report::default();
        let mut failed_profiles = HashSet::new();
        for (i, e) in entries.iter().enumerate() {
            let item = e.item();
            progress(i, entries.len(), &item.text());
            let result = (|| {
                self.authority(&item)?;
                let stored = current.folder.join("items").join(&e.stored_as);
                ancestors(&stored)?;
                if item.folder() {
                    check(
                        !item
                            .profile
                            .as_ref()
                            .is_some_and(|p| failed_profiles.contains(p)),
                    )?;
                    allowed_folder(&item, self.roots, self.apps, true)?;
                    restore_folder(&item, &stored, &|s| e.matches(s))
                } else {
                    let data = e.registry_data(&stored)?;
                    let snap = if current.manifest.format_version == 1 {
                        legacy::parse(&item, &data)?
                    } else {
                        serde_json::from_slice(&data).map_err(|_| invalid())?
                    };
                    registry::restore(&hive(item.place), &item, &snap, &app)
                }
            })();
            if result.is_err() && item.folder() {
                failed_profiles.insert(item.path.clone());
            }
            report.record(&item, Stage::Restore, result)
        }
        progress(entries.len(), entries.len(), "");
        Ok(report)
    }
}
