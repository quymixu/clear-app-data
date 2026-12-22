use super::*;
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW,
        GetLogicalDrives,
    },
    System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
};

fn local_drives() -> Vec<PathBuf> {
    // SAFETY: GetLogicalDrives has no arguments. Each root is a terminated drive path.
    let mask = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z')
        .filter(|&c| mask & (1 << (c - b'A')) != 0)
        .filter_map(|c| {
            let root = [c as u16, b':' as u16, b'\\' as u16, 0];
            let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
            matches!(kind, DRIVE_FIXED | DRIVE_REMOVABLE)
                .then(|| PathBuf::from(OsString::from_wide(&root[..3])))
        })
        .collect()
}

#[derive(Debug)]
pub struct ScanIssue {
    pub path: PathBuf,
    pub error: io::Error,
}

#[derive(Default, Debug)]
pub struct DriveProgress {
    pub drive: PathBuf,
    pub folders: usize,
    pub recovered: usize,
    pub issues: Vec<ScanIssue>,
}
impl DriveProgress {
    // Paths are sent only with the final result.
    fn tick(&self) -> Self {
        Self {
            drive: self.drive.clone(),
            folders: self.folders,
            recovered: self.recovered,
            issues: Vec::new(),
        }
    }
}

pub(super) fn offline(md: &fs::Metadata) -> bool {
    unavailable(md.file_attributes())
}

fn unavailable(attributes: u32) -> bool {
    attributes
        & (FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
}

fn data_stem(file: &str) -> Option<&str> {
    let (stem, ext) = file.rsplit_once('.')?;
    if ![
        "ini", "cfg", "conf", "config", "json", "toml", "yaml", "yml", "sqlite", "sqlite3", "db",
        "xml", "settings",
    ]
    .iter()
    .any(|e| ext.eq_ignore_ascii_case(e))
    {
        return None;
    }
    Some(match stem.rsplit_once('.') {
        Some((name, ext)) if ext.eq_ignore_ascii_case("exe") => name,
        _ => stem,
    })
}

fn sidecar(app: &App, dir: &Path, stem: &str) -> bool {
    app.exe.parent().is_some_and(|p| same(p, dir))
        && app
            .exe
            .file_stem()
            .is_some_and(|s| same(Path::new(stem), Path::new(s)))
}

pub(crate) fn drive_location(item: &Item, roots: &Roots, apps: &[App], app: &App) -> bool {
    let path = &item.path;
    let Some(dir) = path.parent() else {
        return false;
    };
    let portable = match item.place {
        Place::FoundFile => {
            let Some(stem) = data_stem(leaf(path)) else {
                return false;
            };
            sidecar(app, dir, stem)
        }
        Place::FoundFolder => app.exe.parent().is_some_and(|base| within(dir, base)),
        _ => return false,
    };
    roots.allows(path)
        && apps.iter().chain([app]).all(|a| {
            a.folders()
                .all(|install| compatible(path, install, portable && a.id == app.id))
        })
}

// Only whole app or executable names qualify outside the usual data locations.
// For example, "Editor" must not match "EditorPlus" or a publisher's whole folder.
fn name_matcher<'a>(ctx: &'a Context<'_>) -> impl Fn(&str) -> Option<Reason> + 'a {
    let publishers = &ctx.names.publisher;
    let ids: Vec<_> = ctx
        .names
        .primary()
        .filter(|id| !generic(id) && !(ctx.shared && publishers.iter().any(|p| p == id)))
        .map(|id| {
            let reason = if ctx.other.contains(id) {
                Reason::Family
            } else if ctx.names.matches(id, false) == Some(Reason::Exe) {
                Reason::Exe
            } else {
                Reason::Exact
            };
            (id, reason)
        })
        .collect();
    move |key| {
        for &(id, reason) in &ids {
            if key == id {
                return Some(reason);
            }
            if data_suffix(key, id) {
                return Some(Reason::Prefix);
            }
            if let Some(prefix) = key.strip_suffix(id)
                && publishers.iter().any(|p| p == prefix)
            {
                return Some(Reason::ByVendor);
            }
        }
        None
    }
}

fn hit(path: PathBuf, place: Place, reason: Reason, bytes: u64) -> Item {
    Item {
        path,
        place,
        reason,
        size: Some(bytes),
        value: None,
        profile: None,
        review: true,
        auto: false,
    }
}

// Keep only directory names and potential settings files in memory.
#[derive(Default)]
struct Listing {
    children: Vec<OsString>,
    files: Vec<(OsString, u64)>,
    bytes: u64,
    issues: Vec<ScanIssue>,
    recovered: bool,
}
impl Listing {
    fn add(&mut self, name: OsString, attributes: u32, bytes: u64, count_only: bool) {
        if unavailable(attributes) {
            return;
        }
        if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            if (count_only || !name.eq_ignore_ascii_case(".git"))
                && !name.eq_ignore_ascii_case("$Recycle.Bin")
            {
                self.children.push(name);
            }
        } else if count_only {
            self.bytes = self.bytes.saturating_add(bytes);
        } else if name.to_str().and_then(data_stem).is_some() {
            self.files.push((name, bytes));
        }
    }
}

fn list(dir: &Path, count_only: bool, cancel: &AtomicBool) -> io::Result<Listing> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut result = Listing::default();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied && access::admin() => {
            access::list(dir, cancel, |name, attrs, bytes| {
                result.add(name, attrs, bytes, count_only)
            })?;
            result.recovered = true;
            return Ok(result);
        }
        Err(e) => return Err(e),
    };
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                result.issues.push(ScanIssue {
                    path: dir.to_owned(),
                    error,
                });
                continue;
            }
        };
        match entry.metadata() {
            Ok(md) => result.add(
                entry.file_name(),
                md.file_attributes(),
                md.len(),
                count_only,
            ),
            Err(error) => result.issues.push(ScanIssue {
                path: entry.path(),
                error,
            }),
        }
    }
    Ok(result)
}

type Job = (PathBuf, Option<usize>);

// Limit both concurrent disk reads and the number of outstanding listings.
fn walk(
    root: &Path,
    cancel: &AtomicBool,
    mut visit: impl FnMut(Job, io::Result<Listing>, &mut Vec<Job>),
) {
    use std::{
        sync::{Mutex, mpsc},
        thread,
    };
    let workers = thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let (send, jobs) = mpsc::channel::<Job>();
    let jobs = Mutex::new(jobs);
    let (done, results) = mpsc::channel();
    thread::scope(|scope| {
        for _ in 0..workers {
            let (jobs, done) = (&jobs, done.clone());
            scope.spawn(move || {
                loop {
                    let job = jobs.lock().unwrap().recv();
                    let Ok(job) = job else { break };
                    let listing = list(&job.0, job.1.is_some(), cancel);
                    if done.send((job, listing)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(done);
        let mut stack = vec![(root.to_path_buf(), None)];
        let mut pending = 0;
        while !cancel.load(Ordering::Relaxed) {
            while pending < workers * 2
                && let Some(job) = stack.pop()
            {
                if send.send(job).is_err() {
                    break;
                }
                pending += 1;
            }
            if pending == 0 {
                break;
            }
            let Ok((job, listing)) = results.recv() else {
                break;
            };
            pending -= 1;
            visit(job, listing, &mut stack);
        }
        drop(send);
    });
}

pub(super) fn discover(
    ctx: &Context<'_>,
    items: &mut Vec<Item>,
    selected: Option<&[Item]>,
    report: &dyn Fn(DriveProgress),
) {
    // Recheck only the branches leading to selected paths before clearing.
    let parents = selected.map(|rows| {
        rows.iter()
            .filter(|i| i.discovery())
            .flat_map(|i| i.path.ancestors().skip(1))
            .collect::<HashSet<_>>()
    });
    let visit = |dir: &Path| parents.as_ref().is_none_or(|p| p.contains(dir));
    let drives = ctx.roots.drives.clone().unwrap_or_else(local_drives);
    let mut configured = ctx.configured.take();
    let workspaces = evidence::workspaces(ctx, items);
    let name_match = name_matcher(ctx);
    let system: Vec<_> = [
        FOLDERID_Windows,
        FOLDERID_ProgramFiles,
        FOLDERID_ProgramFilesX86,
        FOLDERID_StartMenu,
        FOLDERID_CommonStartMenu,
        FOLDERID_UserProgramFiles,
    ]
    .iter()
    .filter_map(|id| known(id).ok())
    .collect();
    let mut bases = Vec::from(ctx.roots.bases());
    if let Some(documents) = &ctx.roots.documents {
        bases.push((Place::Profile, documents.clone()));
    }
    let profiles = known(&FOLDERID_UserProfiles)
        .ok()
        .zip(known(&FOLDERID_Profile).ok());
    let install = compact(leaf(&ctx.app.install));
    let exe = compact(
        ctx.app
            .exe
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(""),
    );
    let short = ctx
        .names
        .publisher
        .iter()
        .find_map(|p| install.strip_prefix(p))
        .filter(|id| {
            id.len() > exe.len()
                && id.ends_with(&exe)
                && !generic(&exe)
                && !protected(&exe)
                && !protected(id)
                && !ctx.other.contains(*id)
        });
    // A matching leaf inside someone else's profile or package is not evidence
    // that the selected application owns it. Explicit storage links are separate.
    let standalone = |dir: &Path| {
        if system.iter().any(|base| within(dir, base))
            || profiles
                .as_ref()
                .is_some_and(|(base, home)| within(dir, base) && !within(dir, home))
        {
            return false;
        }
        for (_, base) in bases.iter().rev() {
            if within(dir, base) {
                return same(dir, base)
                    || dir.parent().is_some_and(|p| same(p, base)) && ctx.names.vendor(leaf(dir));
            }
        }
        !dir.ancestors().any(|p| {
            p.parent().is_some_and(|root| same(root, &ctx.roots.home))
                && leaf(p).starts_with('.')
                && !ctx.names.matches(leaf(p), false).is_some_and(Reason::exact)
        })
    };
    let dedicated = ctx.app.exe.parent().filter(|dir| {
        (ctx.app.storage_base().is_some_and(|base| same(dir, base))
            || name_match(&alphanumeric(leaf(dir))).is_some())
            && !protected(&compact(leaf(dir)))
    });
    let match_data = |name: &str, dir: &Path, file: bool| {
        let key = alphanumeric(name);
        let reason = name_match(&key).or_else(|| {
            if file {
                return None;
            }
            if short == Some(&key) && name.starts_with('.') && same(dir, &ctx.roots.home) {
                return Some(Reason::Product);
            }
            ctx.alias(&key)
        })?;
        (!cache_name(name)
            && (reason != Reason::Exe || key.chars().count() >= 5)
            && standalone(dir))
        .then_some(reason)
    };
    for dir in items
        .iter()
        .filter(|i| i.folder() && !i.discovery() && i.reason.exact())
        .map(|i| i.path.as_path())
        .chain(dedicated)
    {
        if drives.iter().any(|d| within(dir, d))
            && let Some(path) = configured_storage(dir)
        {
            configured.push(path);
        }
    }
    let mut covered: Vec<PathBuf> = items
        .iter()
        .filter(|i| i.folder())
        .map(|i| i.path.clone())
        .collect();
    covered.push(ctx.roots.own.clone());
    covered.push(ctx.roots.local.join("Packages"));
    covered.push(ctx.roots.local.join("Clear App Data"));
    let mut state = DriveProgress::default();
    let mut update = Instant::now();
    let first = items.len();
    for root in &drives {
        if ctx.stopped() {
            return;
        }
        if !visit(root) {
            continue;
        }
        state.drive.clone_from(root);
        report(state.tick());
        match fs::symlink_metadata(root) {
            Ok(md) if md.is_dir() && !offline(&md) => (),
            Ok(_) => continue,
            Err(error) => {
                state.issues.push(ScanIssue {
                    path: root.clone(),
                    error,
                });
                continue;
            }
        }
        // The enclosing result owns its subtree. Count each file once.
        walk(root, ctx.cancel, |(dir, owner), listing, stack| {
            if update.elapsed() >= Duration::from_millis(300) {
                report(state.tick());
                update = Instant::now();
            }
            let listing = match listing {
                Ok(listing) => listing,
                Err(error) => {
                    state.issues.push(ScanIssue { path: dir, error });
                    if let Some(n) = owner {
                        items[n].size = None;
                    }
                    return;
                }
            };
            state.folders += 1;
            state.recovered += usize::from(listing.recovered);
            if let Some(n) = owner {
                if !listing.issues.is_empty() {
                    items[n].size = None;
                } else if let Some(bytes) = &mut items[n].size {
                    *bytes = bytes.saturating_add(listing.bytes);
                }
            }
            state.issues.extend(listing.issues);
            for (name, bytes) in listing.files {
                if let Some(stem) = name.to_str().and_then(data_stem) {
                    let portable = sidecar(ctx.app, &dir, stem);
                    let reason = if portable {
                        if name
                            .to_string_lossy()
                            .to_ascii_lowercase()
                            .ends_with(".exe.config")
                            && system.iter().any(|base| within(&dir, base))
                        {
                            continue;
                        }
                        name_match(&alphanumeric(stem)).map(|reason| {
                            if dedicated.is_some_and(|base| same(&dir, base))
                                && Path::new(&name)
                                    .extension()
                                    .is_some_and(|s| s.eq_ignore_ascii_case("settings"))
                                && ctx.app.exe.is_file()
                            {
                                Reason::AppProfile
                            } else {
                                reason
                            }
                        })
                    } else {
                        match_data(stem, &dir, true)
                    };
                    let path = dir.join(&name);
                    if let Some(reason) = reason
                        && ctx.allowed_location(&path, portable)
                    {
                        items.push(hit(path, Place::FoundFile, reason, bytes));
                    }
                }
            }
            for name in listing.children {
                if ctx.stopped() {
                    return;
                }
                let path = dir.join(&name);
                if covered.iter().any(|p| same(&path, p)) {
                    continue;
                }
                let mut parent = owner;
                if owner.is_none() {
                    let reason = if same(&dir, &ctx.roots.home)
                        && workspaces.iter().any(|p| same(&path, p))
                    {
                        Some(Reason::Workspace)
                    } else if configured.iter().any(|p| same(&path, p)) {
                        Some(Reason::Config)
                    } else {
                        name.to_str().and_then(|n| match_data(n, &dir, false))
                    };
                    let portable = reason == Some(Reason::Config)
                        && dedicated.is_some_and(|base| within(&dir, base));
                    if let Some(reason) = reason
                        && ctx.allowed_location(&path, portable)
                        && !items[..first]
                            .iter()
                            .any(|i| i.folder() && overlaps(&path, &i.path))
                    {
                        parent = Some(items.len());
                        items.push(hit(path.clone(), Place::FoundFolder, reason, 0));
                    }
                }
                if visit(&path) {
                    stack.push((path, parent));
                }
            }
        });
    }
    if !ctx.stopped() {
        for item in &mut items[first..] {
            if item.folder()
                && (workspaces.iter().any(|p| same(p, &item.path))
                    || item.reason == Reason::Config
                        && ctx
                            .roots
                            .personal_folders()
                            .any(|dir| within(&item.path, dir)))
            {
                item.reason = Reason::Workspace;
            }
        }
        evidence::mark_shared(ctx, &configured, &mut items[first..]);
        state.issues.sort_by(|a, b| a.path.cmp(&b.path));
        items[first..].sort_by(|a, b| {
            b.strength()
                .cmp(&a.strength())
                .then_with(|| a.path.cmp(&b.path))
        });
        report(state);
    }
}
