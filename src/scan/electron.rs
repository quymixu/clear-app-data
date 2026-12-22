use super::*;

fn profile_files(dir: &Path, preferences: &str) -> bool {
    ["Local State", preferences].iter().all(|name| {
        let file = dir.join(name);
        ancestors(&file).is_ok()
            && fs::symlink_metadata(file).is_ok_and(|md| md.is_file() && !drives::offline(&md))
    })
}

fn matches_identity(app: &App, reason: Reason, name: &str, product: &str, company: &str) -> bool {
    let Some(stem) = app.exe.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let product = normalize(product);
    let key = product.replace(' ', "");
    let title = compact(&app.name);
    let publishers = publisher_keys(company);
    if company.is_empty()
        || !company.eq_ignore_ascii_case(&app.publisher)
        || protected(&key)
        || generic(&key)
        || !(title == key || publishers.iter().any(|p| title == format!("{p}{key}")))
    {
        return false;
    }
    match reason {
        Reason::Exe => {
            name.eq_ignore_ascii_case(stem)
                && product.split_whitespace().next_back() == Some(compact(stem).as_str())
        }
        Reason::Prefix => compact(stem) == key && compact(name) == format!("{key}data"),
        Reason::Product => name
            .split_once('.')
            .and_then(|(_, rest)| rest.split_once('.'))
            .is_some_and(|(vendor, id)| {
                publishers.contains(&compact(vendor)) && compact(id) == key
            }),
        _ => false,
    }
}

pub(super) fn verified_profile(ctx: &Context<'_>, item: &Item) -> bool {
    let app = ctx.app;
    let root = match item.place {
        Place::Local => &ctx.roots.local,
        Place::Roaming => &ctx.roots.roaming,
        _ => return false,
    };
    let name = leaf(&item.path);
    if !matches!(item.reason, Reason::Exe | Reason::Prefix | Reason::Product)
        || item.path.parent() != Some(root)
        || app.manual()
        || app.package_family().is_some()
        || ctx.other.contains(&compact(name))
        || ancestors(&app.exe).is_err()
        || !fs::symlink_metadata(&app.exe).is_ok_and(|md| md.is_file() && !drives::offline(&md))
    {
        return false;
    }
    let Some((product, company)) = crate::catalog::product_info(&app.exe) else {
        return false;
    };
    !ctx.other.contains(&compact(&product))
        && matches_identity(app, item.reason, name, &product, &company)
        && if item.reason == Reason::Product {
            profile_files(&item.path.join("EBWebView"), r"Default\Preferences")
        } else {
            profile_files(&item.path, "Preferences")
        }
}

// Unpacked Electron apps can use their scoped package name as the profile path.
fn manifest(app: &App) -> Option<serde_json::Value> {
    let base = app.storage_base()?;
    if app.manual()
        || ![&app.exe, &app.uninstall].into_iter().any(|exe| {
            exe.parent().is_some_and(|p| same(p, base))
                && fs::symlink_metadata(exe).is_ok_and(|md| md.is_file() && !drives::offline(&md))
        })
    {
        return None;
    }
    evidence::metadata_json(&base.join(r"resources\app\package.json"))
}

pub(super) fn profile(ctx: &Context<'_>) -> Option<PathBuf> {
    let app = ctx.app;
    let doc = manifest(app)?;
    let author = doc.get("author")?;
    let publisher = author.as_str().or_else(|| author.get("name")?.as_str())?;
    if app.version.is_empty()
        || doc.get("version")?.as_str()? != app.version
        || app.publisher.is_empty()
        || !publisher.eq_ignore_ascii_case(&app.publisher)
        || doc.get("main")?.as_str()?.is_empty()
        || doc
            .get("productName")
            .and_then(|s| s.as_str())
            .is_some_and(|s| !s.is_empty())
    {
        return None;
    }

    let name = doc.get("name")?.as_str()?;
    let (scope, package) = name.strip_prefix('@')?.split_once('/')?;
    // Never join a raw manifest path or accept a scope-wide directory.
    for part in [scope, package] {
        if !part.starts_with(|c: char| c.is_ascii_alphanumeric())
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            || protected(&compact(part))
        {
            return None;
        }
    }
    let vendor = scope.split(['-', '_', '.']).next()?;
    let key = compact(package);
    if vendor.len() < 3
        || !normalize(publisher)
            .split_whitespace()
            .any(|word| word.eq_ignore_ascii_case(vendor))
        || skip_base(scope)
        || generic(&key)
        || ctx.other.contains(&key)
    {
        return None;
    }
    let dir = ctx.roots.roaming.join(format!("@{scope}")).join(package);
    if !ctx.safe_folder(&dir) || !profile_files(&dir, "Preferences") {
        return None;
    }
    for other in ctx.apps.iter().filter(|a| a.id != app.id) {
        if ctx.stopped()
            || manifest(other).is_some_and(|m| {
                m.get("name")
                    .and_then(|s| s.as_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case(name))
            })
        {
            return None;
        }
    }
    Some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_identity_requires_a_matching_product_and_publisher() {
        let mut app = App {
            name: "Northstar Paper Studio (User)".into(),
            exe: r"C:\Tools\Studio.exe".into(),
            publisher: "Northstar LLC".into(),
            ..Default::default()
        };
        let check =
            |reason, name, product, company| matches_identity(&app, reason, name, product, company);
        assert!(check(
            Reason::Exe,
            "Studio",
            "Paper Studio",
            "Northstar LLC"
        ));
        assert!(!check(
            Reason::Exe,
            "Studio",
            "Other Studio",
            "Northstar LLC"
        ));
        assert!(!check(Reason::Exe, "Studio", "Paper Studio", "Other LLC"));
        assert!(check(
            Reason::Product,
            "org.northstar.paper-studio",
            "Paper Studio",
            "Northstar LLC"
        ));
        assert!(!check(
            Reason::Product,
            "org.other.paper-studio",
            "Paper Studio",
            "Northstar LLC"
        ));
        app.exe = r"C:\Tools\PaperStudio.exe".into();
        let check =
            |name| matches_identity(&app, Reason::Prefix, name, "Paper Studio", "Northstar LLC");
        assert!(check("PaperStudioData"));
        assert!(!check("PaperStudioDataOld"));
    }
}
