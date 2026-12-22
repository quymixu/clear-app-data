use crate::{catalog::App, names::*, scan::*};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

pub(crate) fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid or changed data")
}
pub(crate) fn blocked() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "Protected location")
}
pub(crate) fn check(ok: bool) -> io::Result<()> {
    if ok { Ok(()) } else { Err(blocked()) }
}
pub(crate) fn sibling(path: &Path, tag: &str) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let name = format!(
        ".cad-{tag}-{}-{}-{}",
        std::process::id(),
        time::OffsetDateTime::now_utc().unix_timestamp_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let result = path.parent().ok_or_else(blocked)?.join(name);
    ancestors(&result)?;
    check(!result.try_exists()?)?;
    Ok(result)
}
pub(crate) fn commit(from: &Path, to: &Path) -> io::Result<()> {
    ancestors(from)?;
    ancestors(to)?;
    check(from.parent() == to.parent() && !to.try_exists()?)?;
    fs::rename(from, to)
}
pub(crate) fn file_read(path: &Path) -> io::Result<File> {
    ancestors(path)?;
    check(fs::symlink_metadata(path)?.is_file())?;
    OpenOptions::new().read(true).share_mode(1).open(path)
}
pub(crate) fn create(path: &Path, bytes: &[u8]) -> io::Result<()> {
    ancestors(path)?;
    let mut f = File::create_new(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}
pub(crate) fn read(path: &Path) -> io::Result<Vec<u8>> {
    let mut f = file_read(path)?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn folder_shape(path: &Path, base: &Path, two_levels: bool) -> bool {
    if !clean_local(path) || protected(&compact(leaf(path))) {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    if same(parent, base) {
        return true;
    }
    two_levels && parent.parent().is_some_and(|p| same(p, base)) && !skip_base(leaf(parent))
}
pub(crate) fn allowed_data(
    item: &Item,
    roots: &Roots,
    apps: &[App],
    app: &App,
    restoring: bool,
) -> io::Result<()> {
    let path = &item.path;
    check(!item.registry() && item.value.is_none())?;
    ancestors(path)?;
    let permitted = |p: &Path| {
        roots.allows(p)
            && !apps
                .iter()
                .flat_map(App::folders)
                .any(|install| overlaps(p, install))
    };
    if within(path, &roots.local.join("Packages")) {
        return check(
            item.profile.is_none()
                && roots.package_stores(app).any(|store| {
                    let matches = match item.place {
                        Place::Package => same(path, &store),
                        Place::Cache => {
                            cache_owner(path).is_some_and(|owner| package_cache(&store, owner))
                        }
                        _ => false,
                    };
                    matches && store.is_dir() && permitted(&store)
                }),
        );
    }
    if item.discovery() {
        return check(item.profile.is_none() && drive_location(item, roots, apps, app));
    }
    check(permitted(path))?;
    if let Some(profile) = &item.profile {
        let storage = roots.storage(profile);
        check(
            (folder_shape(profile, &roots.local, false)
                || folder_shape(profile, &roots.roaming, false))
                && permitted(profile)
                && permitted(&storage),
        )?;
        check(match item.place {
            Place::Local => same(&storage, path),
            Place::Cache => cache_owner(path).is_some_and(|p| same(&storage, p)),
            _ => false,
        })?;
        check(storage_points(profile, &storage))?;
        if storage.try_exists()? {
            measure(&storage, true, &AtomicBool::new(false))?;
        } else {
            check(restoring)?
        }
        return Ok(());
    }
    if item.place == Place::Cache
        && let Some(owner) = cache_owner(path)
    {
        check(
            [&roots.local, &roots.roaming, &roots.low]
                .iter()
                .any(|base| folder_shape(owner, base, true))
                && !within(owner, &roots.local.join("Temp"))
                && permitted(owner),
        )?;
        return Ok(());
    }
    check(roots.bases().into_iter().any(|(loc, base)| {
        loc == item.place
            && folder_shape(
                path,
                &base,
                matches!(
                    loc,
                    Place::Roaming | Place::Local | Place::Low | Place::ProgramData
                ),
            )
            && !(loc == Place::Local && within(path, &roots.local.join("Temp")))
    }))
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub(crate) struct Stats {
    pub count: u64,
    pub bytes: u64,
    pub digest: String,
}
fn ordered(dir: &Path) -> io::Result<Vec<fs::DirEntry>> {
    ancestors(dir)?;
    let mut files = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    files.sort_by_cached_key(|e| e.file_name().encode_wide().collect::<Vec<_>>());
    Ok(files)
}
fn safe_entry(entry: &fs::DirEntry, item: Option<&Item>) -> io::Result<fs::Metadata> {
    let md = entry.metadata()?;
    check(!link(&md))?;
    if let Some(item) = item {
        check(item.discovery() || !entry.file_name().eq_ignore_ascii_case(".git"))?;
        check(item.profile.is_none() || !md.is_file() || !binary(&entry.path()))?;
    }
    Ok(md)
}
fn inspect_file(
    path: &Path,
    dest: Option<&Path>,
    buf: &mut [u8],
    hash: &mut Sha256,
) -> io::Result<u64> {
    let mut input = file_read(path)?;
    let mut out = if let Some(to) = dest {
        ancestors(to)?;
        Some(File::create_new(to)?)
    } else {
        None
    };
    let mut file_hash = Sha256::new();
    let mut bytes = 0;
    loop {
        let n = input.read(buf)?;
        if n == 0 {
            break;
        }
        if let Some(f) = out.as_mut() {
            f.write_all(&buf[..n])?
        }
        file_hash.update(&buf[..n]);
        bytes += n as u64
    }
    if let Some(mut f) = out {
        use std::os::windows::fs::FileTimesExt;
        let md = input.metadata()?;
        f.flush()?;
        f.set_times(
            fs::FileTimes::new()
                .set_created(md.created()?)
                .set_accessed(md.accessed()?)
                .set_modified(md.modified()?),
        )?;
        f.set_permissions(md.permissions())?
    }
    hash.update(file_hash.finalize());
    Ok(bytes)
}
// The digest format and the LIFO traversal match Clear App Data backup format 2.
pub(crate) fn inspect(source: &Path, dest: Option<&Path>, item: &Item) -> io::Result<Stats> {
    let mut buf = vec![0; 81920];
    let mut hash = Sha256::new();
    if item.discovery() {
        // Unlike standard app folders, these destinations are not fixed by the profile.
        hash.update(item.path.as_os_str().as_encoded_bytes());
        hash.update([0]);
    }
    if item.place == Place::FoundFile {
        let bytes = inspect_file(source, dest, &mut buf, &mut hash)?;
        return Ok(Stats {
            count: 1,
            bytes,
            digest: format!("{:X}", hash.finalize()),
        });
    }
    ancestors(source)?;
    check(fs::symlink_metadata(source)?.is_dir())?;
    if let Some(target) = dest {
        ancestors(target)?;
        check(!overlaps(source, target))?;
        fs::create_dir(target)?
    }
    let mut stack = vec![source.to_owned()];
    let mut count = 0;
    let mut bytes = 0;
    while let Some(folder) = stack.pop() {
        for e in ordered(&folder)? {
            let md = safe_entry(&e, Some(item))?;
            let path = e.path();
            let relative = path.strip_prefix(source).map_err(|_| blocked())?;
            let text = relative.to_str().ok_or_else(invalid)?;
            check(clean_local(&path))?;
            let output = dest.map(|d| d.join(relative));
            hash.update(if md.is_dir() { b"D" } else { b"F" });
            hash.update(text.as_bytes());
            hash.update([0]);
            if md.is_dir() {
                if let Some(to) = output {
                    ancestors(&to)?;
                    fs::create_dir(&to)?
                }
                stack.push(path);
                continue;
            }
            bytes += inspect_file(&path, output.as_deref(), &mut buf, &mut hash)?;
            count += 1;
        }
    }
    Ok(Stats {
        count,
        bytes,
        digest: format!("{:X}", hash.finalize()),
    })
}
pub(crate) fn preflight(path: &Path, item: Option<&Item>) -> io::Result<()> {
    ancestors(path)?;
    if item.is_some_and(|i| i.place == Place::FoundFile) {
        return check(fs::symlink_metadata(path)?.is_file());
    }
    check(fs::symlink_metadata(path)?.is_dir())?;
    let mut stack = vec![path.to_owned()];
    while let Some(dir) = stack.pop() {
        ancestors(&dir)?;
        for entry in fs::read_dir(&dir)? {
            let e = entry?;
            let m = safe_entry(&e, item)?;
            check(clean_local(&e.path()))?;
            if m.is_dir() {
                stack.push(e.path())
            }
        }
    }
    Ok(())
}
// On Windows this toggles FILE_ATTRIBUTE_READONLY, never ACLs or Unix mode bits.
#[cfg_attr(windows, allow(clippy::permissions_set_readonly_false))]
fn writable(path: &Path) -> io::Result<()> {
    let md = fs::symlink_metadata(path)?;
    check(!link(&md))?;
    let mut perm = md.permissions();
    if perm.readonly() {
        perm.set_readonly(false);
        fs::set_permissions(path, perm)?
    }
    Ok(())
}
fn purge_children(dir: &Path) -> io::Result<()> {
    ancestors(dir)?;
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        let md = safe_entry(&e, None)?;
        if md.is_dir() {
            purge_children(&e.path())?
        } else {
            writable(&e.path())?;
            fs::remove_file(e.path())?
        }
    }
    writable(dir)?;
    fs::remove_dir(dir)
}
pub(crate) fn purge_reserved(path: &Path, parent: &Path) -> io::Result<()> {
    check(path.parent() == Some(parent) && clean_local(path) && parent.is_absolute())?;
    preflight(path, None)?;
    purge_children(path)
}
pub(crate) fn discard(item: &Item, path: &Path, parent: &Path) -> io::Result<()> {
    if item.folder() {
        purge_reserved(path, parent)
    } else {
        check(path.parent() == Some(parent))?;
        ancestors(path)?;
        writable(path)?;
        fs::remove_file(path)
    }
}
// Keep the Windows-created package directory and its permissions in place.
fn transfer(item: &Item, from: &Path, to: &Path) -> io::Result<()> {
    if item.place != Place::Package {
        return commit(from, to);
    }
    ancestors(to)?;
    check(from.parent() == to.parent())?;
    let entries = ordered(from)?;
    let staging = from == item.path;
    if staging {
        fs::create_dir(to)?;
    } else {
        check(to == item.path && fs::read_dir(to)?.next().is_none())?;
    }
    for (i, entry) in entries.iter().enumerate() {
        let target = to.join(entry.file_name());
        let result = target
            .try_exists()
            .and_then(|exists| check(!exists))
            .and_then(|_| fs::rename(entry.path(), target));
        if let Err(e) = result {
            for moved in entries[..i].iter().rev() {
                check(!moved.path().try_exists()?)?;
                fs::rename(to.join(moved.file_name()), moved.path())?;
            }
            if staging {
                fs::remove_dir(to)?;
            }
            return Err(e);
        }
    }
    if !staging {
        fs::remove_dir(from)?;
    }
    Ok(())
}
pub(crate) fn remove_data(item: &Item, expected: Option<&Stats>) -> io::Result<()> {
    let path = &item.path;
    let temp = sibling(path, "clear")?;
    preflight(path, Some(item))?;
    transfer(item, path, &temp)?;
    let result = (|| {
        if let Some(saved) = expected
            && &inspect(&temp, None, item)? != saved
        {
            return Err(invalid());
        }
        discard(item, &temp, path.parent().ok_or_else(blocked)?)
    })();
    if result.is_err() && temp.exists() && (item.place == Place::Package || !path.exists()) {
        transfer(item, &temp, path)?
    }
    result
}
pub(crate) fn restore_data(
    item: &Item,
    stored: &Path,
    expected: &impl Fn(&Stats) -> bool,
) -> io::Result<()> {
    let target = &item.path;
    let parent = target.parent().ok_or_else(blocked)?;
    ancestors(parent)?;
    fs::create_dir_all(parent)?;
    let staging = sibling(target, "restore")?;
    let old = sibling(target, "old")?;
    let result = (|| {
        let stats = inspect(stored, Some(&staging), item)?;
        if !expected(&stats) {
            return Err(invalid());
        }
        let replace = target.try_exists()?;
        if replace {
            preflight(target, Some(item))?;
            transfer(item, target, &old)?;
        }
        if let Err(e) = transfer(item, &staging, target) {
            if replace {
                transfer(item, &old, target)?
            }
            return Err(e);
        }
        if replace {
            discard(item, &old, parent)?
        }
        Ok(())
    })();
    if staging.exists() {
        let _ = discard(item, &staging, parent);
    }
    result
}
