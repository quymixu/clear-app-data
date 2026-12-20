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
    match fs::rename(from, to) {
        Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
            std::thread::sleep(std::time::Duration::from_millis(50));
            ancestors(from)?;
            ancestors(to)?;
            check(!to.try_exists()?)?;
            fs::rename(from, to)
        }
        other => other,
    }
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
pub fn allowed_folder(item: &Item, roots: &Roots, apps: &[App], restoring: bool) -> io::Result<()> {
    let path = &item.path;
    check(item.folder() && item.value.is_none() && clean_local(path))?;
    ancestors(path)?;
    let permitted = |p: &Path| {
        !overlaps(p, &roots.own)
            && !overlaps(p, &roots.local.join("Clear App Data"))
            && !roots.bases().iter().any(|(_, r)| within(r, p))
            && !apps
                .iter()
                .flat_map(App::folders)
                .any(|install| overlaps(p, install))
    };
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
fn safe_entry(entry: &fs::DirEntry, data_only: bool) -> io::Result<fs::Metadata> {
    let md = entry.metadata()?;
    check(
        !link(&md)
            && !entry.file_name().eq_ignore_ascii_case(".git")
            && (!data_only || !md.is_file() || !binary(&entry.path())),
    )?;
    Ok(md)
}
// The digest format and the LIFO traversal match Clear App Data backup format 2.
pub(crate) fn inspect(source: &Path, dest: Option<&Path>, data_only: bool) -> io::Result<Stats> {
    ancestors(source)?;
    check(fs::symlink_metadata(source)?.is_dir())?;
    if let Some(target) = dest {
        ancestors(target)?;
        check(!overlaps(source, target))?;
        fs::create_dir(target)?
    }
    let mut stack = vec![source.to_owned()];
    let mut hash = Sha256::new();
    let mut count = 0;
    let mut bytes = 0;
    let mut buf = vec![0; 81920];
    while let Some(folder) = stack.pop() {
        for e in ordered(&folder)? {
            let md = safe_entry(&e, data_only)?;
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
            let mut input = file_read(&path)?;
            let mut out = if let Some(to) = &output {
                ancestors(to)?;
                Some(File::create_new(to)?)
            } else {
                None
            };
            let mut file_hash = Sha256::new();
            loop {
                let n = input.read(&mut buf)?;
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
            count += 1;
        }
    }
    Ok(Stats {
        count,
        bytes,
        digest: format!("{:X}", hash.finalize()),
    })
}
pub(crate) fn preflight(path: &Path, strict: bool) -> io::Result<()> {
    ancestors(path)?;
    check(fs::symlink_metadata(path)?.is_dir())?;
    let mut stack = vec![path.to_owned()];
    while let Some(dir) = stack.pop() {
        ancestors(&dir)?;
        for entry in fs::read_dir(&dir)? {
            let e = entry?;
            let m = safe_entry(&e, strict)?;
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
        let md = safe_entry(&e, false)?;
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
    preflight(path, false)?;
    purge_children(path)
}
pub(crate) fn remove_data(
    path: &Path,
    expected: Option<&Stats>,
    data_only: bool,
) -> io::Result<()> {
    let temp = sibling(path, "clear")?;
    preflight(path, data_only)?;
    commit(path, &temp)?;
    let result = (|| {
        if let Some(saved) = expected
            && &inspect(&temp, None, data_only)? != saved
        {
            return Err(invalid());
        }
        purge_reserved(&temp, path.parent().ok_or_else(blocked)?)
    })();
    if result.is_err() && !path.exists() && temp.exists() {
        commit(&temp, path)?
    }
    result
}
pub(crate) fn restore_folder(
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
        let stats = inspect(stored, Some(&staging), item.profile.is_some())?;
        if !expected(&stats) {
            return Err(invalid());
        }
        let replace = target.try_exists()?;
        if replace {
            preflight(target, item.profile.is_some())?;
            commit(target, &old)?;
        }
        if let Err(e) = commit(&staging, target) {
            if replace {
                commit(&old, target)?
            }
            return Err(e);
        }
        if replace {
            purge_reserved(&old, parent)?
        }
        Ok(())
    })();
    if staging.exists() {
        let _ = purge_reserved(&staging, parent);
    }
    result
}
