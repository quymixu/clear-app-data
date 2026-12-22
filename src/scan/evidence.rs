use super::*;
use std::io::Read;

pub(super) fn metadata_json(file: &Path) -> Option<serde_json::Value> {
    ancestors(file).ok()?;
    let md = fs::symlink_metadata(file).ok()?;
    if !md.is_file() || drives::offline(&md) || !(1..=262144).contains(&md.len()) {
        return None;
    }
    let bytes = fs::read(file).ok()?;
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes)).ok()
}

// Only structured project roots or output directories count. A path mentioned
// in a prompt, a recent-file list or an arbitrary string proves nothing.
fn workspace_paths(value: &serde_json::Value, output: bool, visit: &mut impl FnMut(&str)) {
    use serde_json::Value;
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let field = key.to_ascii_lowercase().replace(['-', '_'], "");
                let paths = matches!(
                    field.as_str(),
                    "workspaceroot"
                        | "workspacedirectory"
                        | "workspacepath"
                        | "workspaceroots"
                        | "projectroot"
                        | "projectdirectory"
                        | "projectpath"
                        | "projectroots"
                        | "rootpaths"
                        | "outputdirectory"
                        | "outputdirectories"
                ) || field.split(':').any(|s| s.ends_with("outputdirectories"));
                if field == "workspaces"
                    && let Some(entries) = child.as_object()
                {
                    for entry in entries.values() {
                        if let Some(path) = entry.get("path").and_then(Value::as_str) {
                            visit(path);
                        }
                    }
                }
                workspace_paths(child, paths || (output && child.is_string()), visit);
            }
        }
        Value::Array(entries) => {
            for entry in entries {
                workspace_paths(entry, output, visit);
            }
        }
        Value::String(path) if output => visit(path),
        _ => {}
    }
}

// Inspect the same profile metadata when rechecking a single selected row.
// A configured document path may label a matching result, never create one.
pub(super) fn workspaces(ctx: &Context<'_>, items: &[Item]) -> Vec<PathBuf> {
    let mut linked = Vec::new();
    let Some(docs) = &ctx.roots.documents else {
        return linked;
    };
    if ctx.app.manual() {
        return linked;
    }
    let packages = items
        .iter()
        .filter(|i| i.reason == Reason::AppProfile)
        .filter_map(|i| leaf(&i.path).strip_suffix("-desktop"));
    for name in ctx.names.primary().chain(packages) {
        if ctx.stopped()
            || name.len() < 3
            || generic(name)
            || protected(name)
            || ctx.other.contains(name)
        {
            continue;
        }
        let home = ctx.roots.home.join(format!(".{name}"));
        if !home.is_dir() || !ctx.safe_folder(&home) {
            continue;
        }
        let mut matched = false;
        for file in [
            home.join(format!(".{name}-global-state.json")),
            home.join("workspace.json"),
            home.join(r"storages\workspace.json"),
            home.join("settings.json"),
        ] {
            let Some(state) = metadata_json(&file) else {
                continue;
            };
            workspace_paths(&state, false, &mut |raw| {
                let path = PathBuf::from(clean(raw));
                if !clean_local(&path) {
                    return;
                }
                let Some(root) = path
                    .ancestors()
                    .find(|p| p.parent().is_some_and(|d| same(d, docs)))
                else {
                    return;
                };
                let key = compact(leaf(root));
                if ctx.names.primary().any(|id| id == key) && !ctx.other.contains(&key) {
                    matched = true;
                    if !linked.iter().any(|p| same(p, root)) {
                        linked.push(root.to_owned());
                    }
                }
            });
        }
        if matched {
            linked.push(home);
        }
    }
    linked
}

// Inspect only a bounded sample of local files. Never use a path from a log as a target.
fn samples(
    ctx: &Context<'_>,
    dir: &Path,
    extensions: &[&str],
    mut inspect: impl FnMut(&[u8]) -> bool,
) -> bool {
    if ctx.stopped()
        || ancestors(dir).is_err()
        || !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir() && !drives::offline(&m))
    {
        return false;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let mut buf = Vec::new();
    entries
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|ext| extensions.iter().any(|s| ext.eq_ignore_ascii_case(s)))
        })
        .take(16)
        .take_while(|_| !ctx.stopped())
        .any(|entry| {
            if !entry
                .metadata()
                .is_ok_and(|m| m.is_file() && !drives::offline(&m))
            {
                return false;
            }
            buf.clear();
            fs::File::open(entry.path())
                .and_then(|f| f.take(64 * 1024).read_to_end(&mut buf))
                .is_ok()
                && inspect(&buf)
        })
}

pub(super) fn profile(ctx: &Context<'_>, item: &Item) -> bool {
    if !matches!(item.place, Place::Local | Place::Roaming | Place::Low)
        || !matches!(item.reason, Reason::Vendor | Reason::Product)
        || ctx.app.manual()
        || ctx.shared
        || (item.reason == Reason::Vendor
            && ctx.alias(&alphanumeric(leaf(&item.path))) != Some(Reason::Vendor))
    {
        return false;
    }
    let Some(install) = ctx.app.storage_base() else {
        return false;
    };
    let prefix = |p: &Path| format!("{}\\", p.display()).to_lowercase();
    let paths = [prefix(install), prefix(&item.path)];
    // Both path components must occur in the same record, including the trailing separator.
    ["log", "logs"].iter().any(|dir| {
        samples(ctx, &item.path.join(dir), &["log"], |bytes| {
            let text = String::from_utf8_lossy(bytes)
                .replace('/', "\\")
                .to_lowercase();
            text.lines().any(|line| {
                paths.iter().all(|path| {
                    line.match_indices(path).any(|(pos, _)| {
                        pos == 0 || line[..pos].ends_with([' ', '\t', '"', '\'', '[', '(', '='])
                    })
                })
            })
        })
    })
}

pub(super) fn mark_shared(ctx: &Context<'_>, stores: &[PathBuf], items: &mut [Item]) {
    let Some(docs) = &ctx.roots.documents else {
        return;
    };
    let mut folders = items
        .iter_mut()
        .filter(|i| i.folder() && within(&i.path, docs))
        .peekable();
    if folders.peek().is_none() {
        return;
    }

    // A shared subfolder explains a result, but never adds a new deletion target.
    let mut shared = Vec::new();
    for store in stores {
        if !ctx.allowed_location(store, true) {
            continue;
        }
        samples(ctx, &store.join("config"), &["json", "config"], |bytes| {
            let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
            if let Ok(serde_json::Value::Object(fields)) = serde_json::from_slice(bytes) {
                for (key, value) in fields {
                    if let Some(field) = key.rsplit('.').next()
                        && field.to_ascii_lowercase().starts_with("shared")
                        && let Some(s) = value.as_str()
                    {
                        let path = PathBuf::from(clean(s));
                        if clean_local(&path) && within(&path, docs) {
                            shared.push(path);
                        }
                    }
                }
            }
            false
        });
    }
    for item in folders {
        if shared.iter().any(|p| within(p, &item.path)) {
            item.reason = Reason::SharedFolder;
        }
    }
}
