//! End-to-end storage tests. Every write targets a private directory or an application hive.
use super::*;
use std::{
    env,
    fs::OpenOptions,
    os::windows::fs::OpenOptionsExt,
    time::{Duration, UNIX_EPOCH},
};
use winreg::enums::*;

// TEMP can use an 8.3 alias, while Windows reports the long profile path.
fn fixture_parent() -> PathBuf {
    let dir = env::temp_dir().canonicalize().unwrap();
    let path = dir.to_str().unwrap();
    PathBuf::from(path.strip_prefix(r"\\?\").unwrap_or(path))
}

struct Fixture {
    root: PathBuf,
    roots: Roots,
    app: App,
}
impl Fixture {
    fn new() -> Self {
        let root = sibling(&fixture_parent().join("case"), "test").unwrap();
        fs::create_dir(&root).unwrap();
        let first = root.join("First");
        let roots = Roots {
            home: first.join("Profile"),
            documents: Some(first.join(r"Profile\Documents")),
            personal: vec![
                first.join(r"Profile\Desktop"),
                root.join(r"Second\My downloads"),
            ],
            own: first.join("Private"),
            roaming: first.join("Roaming"),
            local: first.join("Local"),
            low: first.join("Low"),
            machine: first.join("Machine"),
            drives: Some(vec![first.clone(), root.join("Second")]),
        };
        let install = first.join(r"Installed\Silverleaf");
        let app = App {
            id: "fixture-id".into(),
            name: "Silverleaf".into(),
            exe: install.join("Silverleaf.exe"),
            install,
            ..Default::default()
        };
        write(&app.exe, b"keep");
        Self { root, roots, app }
    }
    fn engine(&self) -> Engine<'_> {
        Engine {
            roots: &self.roots,
            apps: std::slice::from_ref(&self.app),
            admin: false,
        }
    }
    fn profile(&self) -> PathBuf {
        self.roots.local.join(&self.app.name)
    }
    fn folders(&self, mode: Mode) -> Vec<Item> {
        scan(
            &self.app,
            self.engine().apps,
            &self.roots,
            mode,
            &AtomicBool::new(false),
        )
        .into_iter()
        .filter(Item::folder)
        .collect()
    }
    fn reset(&self, mode: Mode, backup: bool) -> Report {
        let items = self.folders(mode);
        assert!(!items.is_empty());
        self.engine()
            .reset(&self.app, mode, &items, backup, &silent)
            .unwrap()
    }
    fn backup(&self) -> Backup {
        let mut all = list(&self.roots).unwrap();
        assert_eq!(all.len(), 1);
        all.pop().unwrap()
    }
    fn hive(&self) -> RegKey {
        let h = RegKey::load_app_key_with_flags(
            self.root.join("test.hiv"),
            KEY_READ | KEY_WRITE,
            REG_PROCESS_APPKEY,
        )
        .unwrap();
        h.create_subkey("CurrentUser").unwrap();
        h.create_subkey("LocalMachine").unwrap();
        h
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let parent = fixture_parent();
        assert_eq!(self.root.parent(), Some(parent.as_path()));
        assert!(leaf(&self.root).starts_with(".cad-test-"));
        let _ = purge_reserved(&self.root, &parent);
    }
}
fn write(path: &Path, data: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap()
}
fn silent(_: usize, _: usize, _: &str) {}

fn packaged_fixture() -> (Fixture, PathBuf) {
    let mut f = Fixture::new();
    let family = "Northstar.Silverleaf_0abc123456789";
    f.app.id = format!("appx:{family}");
    f.app.publisher = "Northstar LLC".into();
    f.app.name = "Paper Studio".into();
    f.app.exe = PathBuf::new();
    let install = f.root.join(r"First\WindowsApps\Northstar.Silverleaf_1.0");
    fs::create_dir_all(install.parent().unwrap()).unwrap();
    fs::rename(&f.app.install, &install).unwrap();
    f.app.install = install;
    let package = f.roots.local.join("Packages").join(family);
    (f, package)
}

#[test]
fn package_identity_finds_the_profile_even_when_the_display_name_changed() {
    let (f, package) = packaged_fixture();
    assert!(f.app.filter("paper"));
    assert!(f.app.filter("northstar silverleaf"));
    assert!(!f.app.filter("abc123"));
    let roaming = f.roots.roaming.join("Silverleaf");
    write(&roaming.join("preferences"), b"external");
    let state = package.join("LocalState");
    write(&state.join("data.bin"), b"mine");
    let other = package
        .parent()
        .unwrap()
        .join(r"Elsewhere.Silverleaf_x\LocalState\Silverleaf");
    for dir in [
        package.join("Settings"),
        package.join("SystemAppData"),
        other.clone(),
        f.app.install.join("Silverleaf"),
    ] {
        write(&dir.join("keep"), b"untouched");
    }
    for mode in [Mode::Reset, Mode::Deep] {
        let rows = f.folders(mode);
        assert_eq!(rows.len(), 2, "{rows:?}");
        let external = rows.iter().find(|i| i.path == roaming).unwrap();
        assert_eq!(external.reason, Reason::ExternalName);
        assert!(external.review && !external.auto);
        let target = rows.iter().find(|i| i.path == state).unwrap();
        assert_eq!(target.reason, Reason::Package);
        assert_eq!(target.size, Some(4));
        for invalid in [&package, &other, &f.app.install, &package.join("Settings")] {
            let mut fake = target.clone();
            fake.path = invalid.clone();
            assert!(allowed_data(&fake, &f.roots, f.engine().apps, &f.app, true).is_err());
        }
    }
}

#[test]
fn package_display_name_does_not_confirm_an_unrelated_desktop_profile() {
    let (f, package) = packaged_fixture();
    let external = f.roots.local.join(r"Northstar\Paper Studio");
    write(&external.join("settings"), b"personal");
    write(&package.join(r"LocalState\item"), b"app");
    let rows = f.folders(Mode::Deep);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|i| i.reason == Reason::Package));
    assert!(
        rows.iter()
            .any(|i| i.path == external && i.reason == Reason::ExternalName && !i.auto)
    );
}

#[test]
fn package_reset_and_restore_preserve_the_windows_store_and_other_families() {
    let (f, package) = packaged_fixture();
    let state = package.join("LocalState");
    write(&state.join("profile").join("data"), b"old");
    write(&state.join("prefs"), b"original");
    let created = fs::metadata(&state).unwrap().created().unwrap();
    let peer = package
        .parent()
        .unwrap()
        .join(r"Other.Silverleaf_x\LocalState\prefs");
    write(&peer, b"other");
    write(&package.join("Settings").join("settings.dat"), b"windows");
    done(f.reset(Mode::Reset, true), 1);
    assert!(state.is_dir() && f.folders(Mode::Reset).is_empty());
    write(&state.join("new"), b"replacement");
    done(f.engine().restore(&f.backup(), &silent).unwrap(), 1);
    assert_eq!(fs::metadata(&state).unwrap().created().unwrap(), created);
    assert!(!state.join("new").exists());
    assert_eq!(
        fs::read(state.join("profile").join("data")).unwrap(),
        b"old"
    );
    assert_eq!(fs::read(state.join("prefs")).unwrap(), b"original");
    assert_eq!(fs::read(peer).unwrap(), b"other");
    assert_eq!(
        fs::read(package.join("Settings").join("settings.dat")).unwrap(),
        b"windows"
    );
}

#[test]
fn package_clear_rolls_back_files_when_a_later_file_is_locked() {
    let (f, package) = packaged_fixture();
    let state = package.join("LocalState");
    write(&state.join("a"), b"first");
    write(&state.join("b"), b"locked");
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(state.join("b"))
        .unwrap();
    let report = f.reset(Mode::Reset, false);
    assert_eq!(report.changed, 0);
    assert_eq!(report.failed.len(), 1);
    drop(lock);
    assert_eq!(fs::read(state.join("a")).unwrap(), b"first");
    assert_eq!(fs::read(state.join("b")).unwrap(), b"locked");
    assert_eq!(fs::read_dir(&package).unwrap().count(), 1);
}

#[test]
fn package_cache_uses_browser_profiles_without_erasing_the_whole_local_cache() {
    let (f, package) = packaged_fixture();
    let cache = package.join("LocalCache");
    let redirected = cache.join(r"Roaming\Silverleaf");
    let physical = f.roots.roaming.join("Silverleaf");
    let temp = package.join("TempState");
    write(&temp.join("a.tmp"), b"temp");
    write(&cache.join("options"), b"keep");
    for profile in [&physical, &redirected] {
        let web = profile.join(r"web\Silverleaf");
        write(&web.join("Local State"), b"state");
        write(&web.join(r"Browser\Preferences"), b"keep");
        write(&web.join(r"Browser\Code Cache\script"), b"cache");
        write(&web.join(r"Default\GPUCache\shader"), b"cache");
        write(&web.join(r"Unrelated\Cache\file"), b"keep");
    }
    let rows = f.folders(Mode::Cache);
    assert_eq!(rows.len(), 5, "{rows:?}");
    assert!(!rows.iter().any(|item| item.path == cache));
    done(f.reset(Mode::Cache, true), 5);
    assert!(f.folders(Mode::Cache).is_empty() && temp.is_dir());
    assert_eq!(fs::read(cache.join("options")).unwrap(), b"keep");
    assert!(
        redirected
            .join(r"web\Silverleaf\Unrelated\Cache\file")
            .exists()
    );
    done(f.engine().restore(&f.backup(), &silent).unwrap(), 5);
    assert_eq!(f.folders(Mode::Cache).len(), 5);
}

#[test]
fn deep_scan_finds_data_beyond_standard_locations() {
    let f = Fixture::new();
    let profile = f.profile();
    let hidden = f.roots.home.join(".silverleaf");
    let separate = f.root.join(r"Second\data\somewhere\Silverleaf");
    let custom = f.root.join(r"Second\profiles\custom-id");
    write(&hidden.join("prefs.json"), b"hidden");
    write(&separate.join("settings.db"), b"data");
    write(&custom.join("prefs"), b"configured");
    config(&profile, "settings.json", "dataDir", &custom);
    let normal = f.folders(Mode::Reset);
    assert_eq!(normal.len(), 1);
    assert_eq!(normal[0].path, profile);
    let deep = f.folders(Mode::Deep);
    for path in [&hidden, &separate, &custom, &profile] {
        assert_eq!(
            deep.iter().filter(|i| &i.path == path).count(),
            1,
            "{path:?}"
        );
    }
    assert_eq!(deep.len(), 4);
    assert!(deep.iter().all(|i| !i.auto));
    assert_eq!(
        deep.iter().find(|i| i.path == custom).unwrap().reason,
        Reason::Config
    );
}

#[test]
fn redirected_personal_folders_are_never_bulk_storage() {
    let f = Fixture::new();
    for dir in f.roots.personal_folders() {
        let project = dir.join("work");
        write(&project.join("keep"), b"personal");
        config(&f.app.install, "settings.json", "storagePath", dir);
        assert!(!f.roots.allows(dir));
        assert!(!f.folders(Mode::Deep).iter().any(|i| &i.path == dir));
        config(&f.app.install, "settings.json", "storagePath", &project);
        let rows = f.folders(Mode::Deep);
        let row = rows.iter().find(|i| i.path == project).unwrap();
        assert_eq!(row.reason, Reason::Workspace);
        assert!(row.review && !row.auto);
    }
}

#[test]
fn documents_needs_a_direct_name_publisher_or_storage_link() {
    let mut f = Fixture::new();
    f.app.publisher = "Northstar LLC".into();
    let docs = f.roots.documents.as_ref().unwrap();
    let direct = docs.join("Silverleaf");
    let nested = docs.join(r"Northstar\Silverleaf");
    let linked = docs.join(r"Project\save\private");
    let unrelated = docs.join(r"Project\libraries\Silverleaf");
    for path in [&direct, &nested, &linked, &unrelated] {
        write(&path.join("prefs"), b"test");
    }
    write(&docs.join(r"Project\Silverleaf.settings"), b"keep");
    config(&f.app.install, "settings.json", "dataDir", &linked);
    let hits = scan(
        &f.app,
        f.engine().apps,
        &f.roots,
        Mode::Deep,
        &AtomicBool::new(false),
    );
    assert_eq!(hits.len(), 3, "{hits:?}");
    for path in [direct, nested, linked] {
        assert!(hits.iter().any(|i| i.path == path && !i.auto));
    }
}

#[test]
fn short_executable_and_shared_words_do_not_claim_foreign_profiles() {
    let mut f = Fixture::new();
    f.app.name = "Northstar Silver Studio Edit".into();
    f.app.publisher = "Northstar Corporation".into();
    f.app.install = f.app.install.with_file_name("Northstar SS Edit");
    f.app.exe = f.app.install.join("Edit.exe");
    write(&f.app.exe, b"keep");
    let profile = f.roots.roaming.join("Edit");
    let hidden = f.roots.home.join(".ssedit");
    for dir in [
        profile.clone(),
        hidden.clone(),
        f.roots.local.join("Editor"),
        f.roots.roaming.join("Other Studio Setup"),
        f.roots.local.join(r"Northstar\Silver Studio"),
        f.roots.local.join(r"Northstar\Silver Studio Edit Remote"),
        f.roots.local.join(r"Other\Edit Cache"),
        f.roots.home.join(r".another\plugins\Silver Studio Edit"),
        f.roots.local.join(r"Other\Silver Studio Edit"),
        f.roots.home.join(r"Work\edit"),
    ] {
        write(&dir.join("prefs"), b"keep");
    }
    write(&profile.join(r"Code Cache\entry"), b"cache");
    write(&f.roots.home.join(r"Work\edit.settings"), b"unrelated");
    write(&f.roots.home.join(r"Work\edit.json"), b"unrelated");
    write(&f.roots.home.join(r"Work\ssedit\library"), b"unrelated");
    let normal = f.folders(Mode::Reset);
    assert_eq!(normal.len(), 1, "{normal:?}");
    assert_eq!(normal[0].path, profile);
    let deep = scan(
        &f.app,
        f.engine().apps,
        &f.roots,
        Mode::Deep,
        &AtomicBool::new(false),
    );
    assert_eq!(deep.len(), 2, "{deep:?}");
    assert!(deep.iter().any(|i| i.path == hidden && !i.auto && i.review));
    assert!(deep.iter().any(|i| i.path == profile));
}

#[test]
fn embedded_profile_and_sidecar_are_separate_from_the_program() {
    let f = Fixture::new();
    let parent = f.app.install.join("ClientData");
    let dir = parent.join("user_data");
    let first = dir.join("cache");
    let media = dir.join("media_cache");
    let keep = dir.join("prefs");
    let library = parent.join("module.dll");
    let sidecar = f.app.exe.with_extension("settings");
    let unrelated = f.app.install.join(r"OtherData\Settings\Cache\file");
    for file in [
        first.join("a"),
        media.join("b"),
        keep.clone(),
        sidecar.clone(),
        unrelated.clone(),
        library.clone(),
    ] {
        write(&file, b"sample");
    }
    let cache = f.folders(Mode::Cache);
    assert_eq!(cache.len(), 2, "{cache:?}");
    assert!(
        cache
            .iter()
            .all(|i| (i.path == first || i.path == media) && !i.auto && i.review)
    );
    let data = f.folders(Mode::Reset);
    assert_eq!(data.len(), 1);
    assert_eq!(data[0].path, dir);
    assert!(data[0].review && !data[0].auto);
    let deep = scan(
        &f.app,
        f.engine().apps,
        &f.roots,
        Mode::Deep,
        &AtomicBool::new(false),
    );
    assert_eq!(deep.len(), 2, "{deep:?}");
    assert!(
        deep.iter()
            .any(|i| i.path == sidecar && i.reason == Reason::AppProfile && !i.auto)
    );
    assert!(deep.iter().any(|i| i.path == dir && !i.auto));
    done(f.reset(Mode::Cache, true), 2);
    assert!(!first.exists() && !media.exists() && keep.exists() && unrelated.exists());
    for mode in [Mode::Reset, Mode::Deep] {
        assert!(f.folders(mode).iter().any(|i| i.path == dir));
    }
    let copy = f.backup();
    done(f.engine().restore(&copy, &silent).unwrap(), 2);
    assert_eq!(fs::read(first.join("a")).unwrap(), b"sample");
    assert_eq!(fs::read(media.join("b")).unwrap(), b"sample");
    forget(&f.roots, &copy).unwrap();
    done(
        f.engine()
            .reset(&f.app, Mode::Deep, &deep, true, &silent)
            .unwrap(),
        2,
    );
    assert!(!dir.exists() && !sidecar.exists() && f.app.exe.is_file() && unrelated.exists());
    assert_eq!(fs::read(library).unwrap(), b"sample");
    done(f.engine().restore(&f.backup(), &silent).unwrap(), 2);
    assert_eq!(fs::read(keep).unwrap(), b"sample");
    assert_eq!(fs::read(sidecar).unwrap(), b"sample");
}

#[test]
fn qualified_profile_requires_both_publisher_and_product() {
    let mut f = Fixture::new();
    f.app.publisher = "Northstar LLC".into();
    let profile = f.roots.local.join("com.northstar.silver-leaf");
    let cache = profile.join(r"EBWebView\Default\GPUCache");
    write(&cache.join("entry"), b"cache");
    write(
        &f.roots.local.join(r"com.elsewhere.silverleaf\prefs"),
        b"keep",
    );
    write(
        &f.roots.local.join(r"com.northstar.silverleafplus\prefs"),
        b"keep",
    );
    let items = f.folders(Mode::Reset);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].path, profile);
    assert!(items[0].review && !items[0].auto);
    let rows = f.folders(Mode::Cache);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, cache);
}

#[test]
fn deep_profile_requires_a_single_log_record_linking_both_paths() {
    let mut f = Fixture::new();
    f.app.publisher = "Northstar LLC".into();
    let profile = f.roots.roaming.join("com.northstar.silverleaf");
    let log = profile.join(r"logs\engine.log");
    let extra = f.root.join(r"Second\Unrelated");
    write(&extra.join("keep"), b"private");
    config(&profile, "settings.json", "dataDir", &extra);
    let install = f.app.install.display();
    let home = profile.display();
    for record in [
        format!("{install}\\engine.exe\n{home}\\cache"),
        format!("{install}2\\engine.exe {home}\\cache"),
        format!("{install}\\engine.exe {home}2\\cache"),
        format!("prefix{install}\\engine.exe {home}\\cache"),
    ] {
        write(&log, record.as_bytes());
        assert_eq!(f.folders(Mode::Deep)[0].reason, Reason::Product);
    }
    let record = format!("[{install}/engine.exe] {home}/cache").to_uppercase();
    write(&log, record.as_bytes());
    let rows = f.folders(Mode::Deep);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].reason, Reason::ProfileLog);
    assert!(!rows[0].auto && rows[0].review);
    assert_eq!(f.folders(Mode::Reset)[0].reason, Reason::Product);
    let peer = App {
        id: "peer".into(),
        name: "Other".into(),
        publisher: f.app.publisher.clone(),
        ..Default::default()
    };
    let shared = scan(
        &f.app,
        &[peer],
        &f.roots,
        Mode::Deep,
        &AtomicBool::new(false),
    );
    assert!(!shared.iter().any(|i| i.reason == Reason::ProfileLog));
    write(&log, b"rotated");
    assert!(
        f.engine()
            .reset(&f.app, Mode::Deep, &rows, false, &silent)
            .is_err()
    );
    assert!(log.is_file() && extra.join("keep").is_file());
}

#[test]
fn configured_shares_only_label_matching_document_folders() {
    let f = Fixture::new();
    let docs = f.roots.documents.as_ref().unwrap();
    let folder = docs.join("Silverleaf");
    let other = docs.join("Silverleaf2");
    let store = f.app.install.join("vault");
    write(&folder.join(r"Pictures\photo.png"), b"private");
    write(&other.join("keep"), b"keep");
    config(&f.app.install, "settings.json", "dataDir", &store);
    config(&store, r"config\user.config", "paths.sharedFiles", &other);
    let find = || {
        f.folders(Mode::Deep)
            .into_iter()
            .find(|i| i.path == folder)
            .unwrap()
    };
    assert_eq!(find().reason, Reason::Exact);
    config(
        &store,
        r"config\user.config",
        "paths.sharedFiles",
        &folder.join("Pictures"),
    );
    let item = find();
    assert_eq!(item.reason, Reason::SharedFolder);
    assert!(item.review && !item.auto);
    assert!(!f.folders(Mode::Deep).iter().any(|i| i.path == other));
    let flag = AtomicBool::new(false);
    let ctx = Context::new(&f.app, &[], &f.roots, Mode::Deep, &flag);
    let checked = scan_targets(&ctx, Some(std::slice::from_ref(&item)), &|_| {});
    assert!(checked.iter().any(|i| i.target() == item.target()));
}

#[test]
fn workspace_evidence_identifies_project_roots_but_never_claims_a_namesake() {
    let (f, _) = packaged_fixture();
    let docs = f.roots.documents.as_ref().unwrap();
    let workspace = docs.join("Silverleaf");
    let project = docs.join("Paper Studio");
    let personal = f.roots.home.join(r"Desktop\tools\Silverleaf");
    let unrelated = docs.join("personal");
    for dir in [&workspace, &project, &personal, &unrelated] {
        write(&dir.join("keep"), b"private");
    }
    let home = f.roots.home.join(".silverleaf");
    let state = home.join(".silverleaf-global-state.json");
    let metadata = serde_json::json!({
        "client:thread-output-directories:123": {"a":workspace.join("date").join("draft")},
        "local-projects":{"id":{"rootPaths":[project.join("task"), unrelated.clone()]}},
        "recent":[personal.clone()]
    });
    write(&state, &serde_json::to_vec(&metadata).unwrap());
    let rows = f.folders(Mode::Deep);
    for dir in [&workspace, &project, &home] {
        let item = rows.iter().find(|i| &i.path == dir).unwrap();
        assert_eq!(item.reason, Reason::Workspace);
        assert!(item.review && !item.auto);
        let cancel = AtomicBool::new(false);
        let ctx = Context::new(&f.app, f.engine().apps, &f.roots, Mode::Deep, &cancel);
        let fresh = scan_targets(&ctx, Some(std::slice::from_ref(item)), &|_| {});
        assert!(fresh.iter().any(|i| i.target() == item.target()));
    }
    assert!(
        rows.iter()
            .any(|i| i.path == personal && i.reason == Reason::Exact)
    );
    assert!(!rows.iter().any(|i| i.path == unrelated));
    let stale = rows.iter().find(|i| i.path == workspace).unwrap();
    let negative = serde_json::json!({
        "recent":[workspace.clone()], "message":project.clone(),
        "workspacePath":docs.join("Silverleaf2"), "projectRoot":personal.clone()
    });
    write(&state, &serde_json::to_vec(&negative).unwrap());
    assert!(
        !f.folders(Mode::Deep)
            .iter()
            .any(|i| i.reason == Reason::Workspace)
    );
    assert!(
        f.engine()
            .reset(
                &f.app,
                Mode::Deep,
                std::slice::from_ref(stale),
                false,
                &silent
            )
            .is_err()
    );
    assert!(workspace.join("keep").exists() && personal.join("keep").exists());
}

fn scoped_fixture() -> (Fixture, PathBuf, PathBuf) {
    let mut f = Fixture::new();
    f.app.version = "1.2.3".into();
    f.app.publisher = "Northstar LLC".into();
    let manifest = f.app.install.join(r"resources\app\package.json");
    write(&manifest, br#"{"name":"@northstar/leaf-desktop","author":{"name":"Northstar LLC"},"version":"1.2.3","main":"lib/main.js"}"#);
    let profile = f.roots.roaming.join(r"@northstar\leaf-desktop");
    for file in [
        "Local State",
        "Preferences",
        r"GPUCache\item",
        r"Code Cache\file",
    ] {
        write(&profile.join(file), b"test");
    }
    (f, profile, manifest)
}

#[test]
fn scoped_profile_is_rechecked_and_cache_or_data_can_be_restored() {
    let (f, profile, _) = scoped_fixture();
    let sibling = profile.with_file_name("other").join("keep");
    write(&sibling, b"private");
    let workspace = f.roots.documents.as_ref().unwrap().join("silverleaf");
    let shared = workspace.join("default-workspace");
    fs::create_dir_all(&shared).unwrap();
    let home = f.roots.home.join(".leaf");
    let config = home.join(r"storages\workspace.json");
    write(
        &config,
        &serde_json::to_vec(&serde_json::json!({"tables":{"workspaces":{"one":{"path":shared}}}}))
            .unwrap(),
    );
    let deep = f.folders(Mode::Deep);
    assert!(
        deep.iter()
            .any(|i| i.path == profile && i.reason == Reason::AppProfile)
    );
    for dir in [&workspace, &home] {
        assert!(
            deep.iter()
                .any(|i| &i.path == dir && i.reason == Reason::Workspace && !i.auto)
        );
    }
    assert_eq!(f.folders(Mode::Cache).len(), 2);
    done(f.reset(Mode::Cache, true), 2);
    assert!(profile.join("Preferences").exists() && f.folders(Mode::Cache).is_empty());
    let copy = f.backup();
    done(f.engine().restore(&copy, &silent).unwrap(), 2);
    forget(&f.roots, &copy).unwrap();
    let rows = f.folders(Mode::Reset);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, profile);
    done(f.reset(Mode::Reset, true), 1);
    assert!(!profile.exists() && config.exists() && sibling.exists());
    done(f.engine().restore(&f.backup(), &silent).unwrap(), 1);
    assert_eq!(f.folders(Mode::Cache).len(), 2);
    assert!(profile.join("Preferences").exists() && shared.exists());
}

#[test]
fn scoped_profile_rejects_conflicts_traversal_and_unverified_manifests() {
    let (mut f, profile, manifest) = scoped_fixture();
    let original = fs::read_to_string(&manifest).unwrap();
    let current = f.folders(Mode::Reset);
    assert_eq!(current.len(), 1);
    for (from, to) in [
        ("1.2.3", "0.0.0"),
        ("Northstar LLC", "Elsewhere"),
        ("leaf-desktop", "../leaf-desktop"),
        ("leaf-desktop", ".."),
        ("leaf-desktop", "leaf-desktop/extra"),
    ] {
        write(&manifest, original.replace(from, to).as_bytes());
        assert!(f.folders(Mode::Reset).is_empty());
    }
    assert!(
        f.engine()
            .reset(&f.app, Mode::Reset, &current, false, &silent)
            .is_err()
    );
    assert!(profile.join("Preferences").exists());
    write(&manifest, original.as_bytes());
    let mut other = f.app.clone();
    other.id = "another".into();
    other.install = other.install.with_file_name("other");
    other.exe = other.install.join("Alt.exe");
    write(&other.exe, b"keep");
    write(
        &other.install.join(r"resources\app\package.json"),
        original.as_bytes(),
    );
    let all = [f.app.clone(), other];
    assert!(
        !scan(&f.app, &all, &f.roots, Mode::Reset, &AtomicBool::new(false))
            .iter()
            .any(|i| i.path == profile)
    );
    fs::remove_file(profile.join("Local State")).unwrap();
    assert!(f.folders(Mode::Reset).is_empty());
    f.app = App::lookup("Silverleaf");
    assert!(f.folders(Mode::Reset).is_empty());
}

#[test]
fn deep_scan_ignores_unrelated_nested_temp_names() {
    let f = Fixture::new();
    let temp = f.roots.local.join("Temp");
    let direct = temp.join("Silverleaf");
    let unrelated = temp.join(r"build\src\Silverleaf");
    for dir in [&direct, &unrelated] {
        write(&dir.join("sample"), b"data");
    }
    let rows = f.folders(Mode::Deep);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, direct);
}

#[test]
fn deep_scan_finds_portable_settings_but_not_the_install_folder() {
    let mut f = Fixture::new();
    f.app.exe = f.app.exe.with_extension("EXE");
    let ini = f.app.install.join("SILVERLEAF.ini");
    let cfg = f.app.install.join("Silverleaf.EXE.config");
    let target = f.root.join(r"Second\Other\custom-id");
    write(&f.app.exe, b"executable");
    write(&ini, b"setting");
    write(&cfg, b"another");
    write(&f.app.install.join("DifferentApp.db"), b"unrelated");
    config(&f.app.install, "settings.json", "storage_path", &target);
    write(&target.join("notes"), b"data");
    let rows = scan(
        &f.app,
        f.engine().apps,
        &f.roots,
        Mode::Deep,
        &AtomicBool::new(false),
    );
    let hits: Vec<_> = rows.into_iter().filter(Item::discovery).collect();
    assert_eq!(hits.len(), 3, "{hits:?}");
    for file in [ini, cfg] {
        assert!(
            hits.iter()
                .any(|i| i.path == file && i.place == Place::FoundFile)
        );
    }
    assert!(
        hits.iter()
            .any(|i| i.path == target && i.reason == Reason::Config)
    );
    assert!(hits.iter().all(|i| !i.auto && i.review));
    done(
        f.engine()
            .reset(&f.app, Mode::Deep, &hits, true, &silent)
            .unwrap(),
        3,
    );
    assert!(hits.iter().all(|i| !i.path.exists()));
    assert_eq!(fs::read(&f.app.exe).unwrap(), b"executable");
    assert_eq!(
        fs::read(f.app.install.join("DifferentApp.db")).unwrap(),
        b"unrelated"
    );
    let copy = f.backup();
    done(f.engine().restore(&copy, &silent).unwrap(), 3);
    assert_eq!(
        fs::read(f.app.install.join("SILVERLEAF.ini")).unwrap(),
        b"setting"
    );
    assert_eq!(
        fs::read(f.app.install.join("Silverleaf.EXE.config")).unwrap(),
        b"another"
    );
    assert_eq!(fs::read(target.join("notes")).unwrap(), b"data");
    forget(&f.roots, &copy).unwrap();
    let portable = f.app.install.join("Data");
    write(&portable.join("prefs"), b"user data");
    config(&f.app.install, "settings.json", "storage_path", &portable);
    let folders = f.folders(Mode::Deep);
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].path, portable);
    assert!(folders[0].discovery() && !folders[0].auto);
    assert!(f.folders(Mode::Reset).is_empty());
    done(f.reset(Mode::Deep, true), 1);
    assert!(!portable.exists() && f.app.exe.is_file());
    done(f.engine().restore(&f.backup(), &silent).unwrap(), 1);
    assert_eq!(fs::read(portable.join("prefs")).unwrap(), b"user data");
}

#[test]
fn deep_scan_clears_and_restores_files_and_folders_alongside_standard_data() {
    let f = Fixture::new();
    let nested = f.roots.home.join(r"work\Silverleaf");
    let prefs = nested.join(r"data\Silverleaf\Silverleaf.ini");
    let loose = f.root.join(r"Second\game\Silverleaf.db");
    let normal = f.profile().join("settings");
    write(&prefs, b"123");
    write(&nested.join("another"), b"4567");
    write(&loose, b"db");
    write(&normal, b"normal");
    for unrelated in [
        f.roots.home.join(r"Projects\SilverleafPlus\prefs"),
        f.roots.home.join(r"work\Silverleaf.txt"),
        f.roots.home.join(r"work\.git\Silverleaf\settings"),
        f.root.join(r"Second\$Recycle.Bin\Silverleaf\prefs"),
        f.root.join(r"Second\download\Silverleaf.exe"),
    ] {
        write(&unrelated, b"not app data");
    }
    let rows = scan(
        &f.app,
        f.engine().apps,
        &f.roots,
        Mode::Deep,
        &AtomicBool::new(false),
    );
    let hits: Vec<_> = rows.iter().filter(|i| i.discovery()).cloned().collect();
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert!(hits.iter().any(|i| i.path == nested && i.size == Some(7)));
    assert!(hits.iter().any(|i| i.path == loose && i.size == Some(2)));
    for hit in &hits {
        assert!(!hit.auto && hit.review);
    }
    assert!(
        f.engine()
            .reset(&f.app, Mode::Reset, &hits, true, &silent)
            .is_err()
    );
    assert!(normal.is_file() && prefs.is_file() && loose.is_file());
    done(
        f.engine()
            .reset(&f.app, Mode::Deep, &rows, true, &silent)
            .unwrap(),
        3,
    );
    assert!(!normal.exists() && !nested.exists() && !loose.exists());
    assert!(loose.parent().unwrap().is_dir());
    assert!(
        f.roots
            .home
            .join(r"work\.git\Silverleaf\settings")
            .is_file()
    );
    let copy = f.backup();
    assert_eq!(
        copy.manifest
            .entries
            .iter()
            .filter(|e| e.kind == Kind::File)
            .count(),
        1
    );
    write(&loose, b"new");
    done(f.engine().restore(&copy, &silent).unwrap(), 3);
    assert_eq!(fs::read(normal).unwrap(), b"normal");
    assert_eq!(fs::read(loose).unwrap(), b"db");
    assert_eq!(fs::read(prefs).unwrap(), b"123");
    forget(&f.roots, &copy).unwrap();
    assert!(list(&f.roots).unwrap().is_empty());
}

#[test]
fn selected_project_round_trips_and_an_unselected_file_stays_put() {
    let f = Fixture::new();
    let folder = f.roots.home.join(r"Documents\Silverleaf");
    let head = folder.join(r"project\.git\HEAD");
    let source = folder.join(r"project\main.rs");
    let db = f.root.join(r"Second\config\Silverleaf.db");
    write(&head, b"ref");
    write(&source, b"source");
    write(&db, b"settings");
    let chosen = f.folders(Mode::Deep);
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0].size, Some(9));
    done(
        f.engine()
            .reset(&f.app, Mode::Deep, &chosen, true, &silent)
            .unwrap(),
        1,
    );
    assert!(!folder.exists());
    assert_eq!(fs::read(&db).unwrap(), b"settings");
    let copy = f.backup();
    done(f.engine().restore(&copy, &silent).unwrap(), 1);
    assert_eq!(fs::read(&head).unwrap(), b"ref");
    assert_eq!(fs::read(&source).unwrap(), b"source");
    forget(&f.roots, &copy).unwrap();
    let rows = scan(
        &f.app,
        f.engine().apps,
        &f.roots,
        Mode::Deep,
        &AtomicBool::new(false),
    );
    let file = rows.into_iter().find(|i| i.path == db).unwrap();
    done(
        f.engine()
            .reset(&f.app, Mode::Deep, &[file], false, &silent)
            .unwrap(),
        1,
    );
    assert!(!db.exists() && db.parent().unwrap().is_dir());
    assert!(source.is_file() && head.is_file() && list(&f.roots).unwrap().is_empty());
}

#[test]
fn stale_or_redirected_drive_file_cannot_replace_another_target() {
    let f = Fixture::new();
    let path = f.root.join(r"Second\test\Silverleaf.ini");
    let other = path.with_file_name("Other.ini");
    write(&path, b"settings");
    write(&other, b"untouched");
    let rows = scan(
        &f.app,
        f.engine().apps,
        &f.roots,
        Mode::Deep,
        &AtomicBool::new(false),
    );
    assert_eq!(rows.len(), 1);
    let mut stale = rows.clone();
    stale[0].path = other.clone();
    assert!(
        f.engine()
            .reset(&f.app, Mode::Deep, &stale, false, &silent)
            .is_err()
    );
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    let failed = f
        .engine()
        .reset(&f.app, Mode::Deep, &rows, true, &silent)
        .unwrap();
    assert_eq!((failed.changed, failed.failed.len()), (0, 1));
    assert!(failed.backup.is_none());
    drop(lock);
    done(
        f.engine()
            .reset(&f.app, Mode::Deep, &rows, true, &silent)
            .unwrap(),
        1,
    );
    let copy = f.backup();
    let mut modified = copy.manifest.clone();
    modified.entries[0].original_path = other.clone();
    write(
        &copy.folder.join("backup.json"),
        &serde_json::to_vec(&modified).unwrap(),
    );
    let failed = f.engine().restore(&f.backup(), &silent).unwrap();
    assert_eq!((failed.changed, failed.failed.len()), (0, 1));
    assert_eq!(fs::read(other).unwrap(), b"untouched");
    write(
        &copy.folder.join("backup.json"),
        &serde_json::to_vec(&copy.manifest).unwrap(),
    );
    write(&path.join("keep"), b"directory");
    assert_eq!(f.engine().restore(&copy, &silent).unwrap().changed, 0);
    assert_eq!(fs::read(path.join("keep")).unwrap(), b"directory");
}

#[test]
fn drive_scan_can_be_interrupted_and_reports_unavailable_roots() {
    let f = Fixture::new();
    write(&f.roots.home.join(r".silverleaf\state"), b"abc");
    let flag = AtomicBool::new(false);
    let progress = std::cell::RefCell::new(DriveProgress::default());
    let run = |report: &dyn Fn(DriveProgress)| {
        scan_with_progress(&f.app, f.engine().apps, &f.roots, Mode::Deep, &flag, report)
    };
    let (rows, _) = run(&|p| *progress.borrow_mut() = p);
    assert_eq!(rows.iter().filter(|i| i.discovery()).count(), 1);
    assert_eq!(progress.borrow().issues.len(), 1);
    assert_eq!(progress.borrow().issues[0].path, f.root.join("Second"));
    assert_eq!(
        progress.borrow().issues[0].error.kind(),
        io::ErrorKind::NotFound
    );
    let (rows, watch) = run(&|p| {
        if p.drive == f.root.join("Second") {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    });
    assert!(rows.is_empty() && watch.is_empty());
}

#[test]
fn cancelling_a_scan_does_not_return_partial_candidates() {
    let f = Fixture::new();
    write(&f.profile().join("settings"), b"unchanged");
    let cancel = AtomicBool::new(true);
    for mode in [Mode::Cache, Mode::Reset, Mode::Deep] {
        let (items, watched) =
            scan_with_progress(&f.app, f.engine().apps, &f.roots, mode, &cancel, &|_| {});
        assert!(items.is_empty() && watched.is_empty());
    }
    assert_eq!(
        fs::read(f.profile().join("settings")).unwrap(),
        b"unchanged"
    );
}

#[test]
fn backup_reader_accepts_a_utf8_bom_and_checks_each_file() {
    let f = Fixture::new();
    write(&f.profile().join("settings"), b"roundtrip");
    done(f.reset(Mode::Reset, true), 1);
    let copy = f.backup();
    let file = copy.folder.join("backup.json");
    let original = fs::read(&file).unwrap();
    let mut with_bom = b"\xef\xbb\xbf".to_vec();
    with_bom.extend(original);
    fs::write(&file, with_bom).unwrap();
    let reopened = f.backup();
    assert_eq!(copy.manifest, reopened.manifest);
    done(f.engine().restore(&reopened, &silent).unwrap(), 1);
    assert_eq!(
        fs::read(f.profile().join("settings")).unwrap(),
        b"roundtrip"
    );
}
fn done(report: Report, n: usize) {
    assert!(report.failed.is_empty(), "{report:?}");
    assert_eq!(report.changed, n);
}
fn config(profile: &Path, file: &str, field: &str, target: &Path) {
    let data = serde_json::to_vec(&serde_json::json!({(field):target})).unwrap();
    write(&profile.join(file), &data)
}
fn registry_item(path: &str, value: Option<&str>) -> Item {
    Item {
        path: path.into(),
        place: Place::UserRegistry,
        profile: None,
        value: value.map(String::from),
        size: None,
        reason: Reason::Exact,
        review: false,
        auto: false,
    }
}
fn open_hive(hive: &RegKey, place: Place) -> RegKey {
    hive.open_subkey_with_flags(
        if place == Place::MachineRegistry {
            "LocalMachine"
        } else {
            "CurrentUser"
        },
        KEY_READ | KEY_WRITE,
    )
    .unwrap()
}

#[test]
fn storage_modes_round_trip() {
    for (file, key, mode) in [
        ("storage.json", "directory", Mode::Reset),
        ("app_settings.json", "data-directory", Mode::Reset),
        ("settings.json", "dataDir", Mode::Deep),
        ("config.json", "storage_path", Mode::Cache),
    ] {
        let f = Fixture::new();
        let profile = f.profile();
        let storage = f.roots.storage(&profile);
        config(&profile, file, key, &storage);
        let cache = storage.join(r"cache\image.bin");
        let data = storage.join("ghi chú.json");
        write(&cache, &[3; 82003]);
        write(&data, "Hà Nội 🐱".as_bytes());
        let before = f.folders(mode);
        let only_cache = mode == Mode::Cache;
        assert_eq!(before.len(), if only_cache { 1 } else { 2 });
        assert!(before.iter().all(|i| !i.auto && i.review));
        assert!(before.iter().any(|i| i.path
            == if only_cache {
                storage.join("cache")
            } else {
                storage.clone()
            }));
        done(f.reset(mode, true), before.len());
        assert!(!cache.exists());
        assert_eq!(data.exists(), only_cache);
        assert_eq!(profile.exists(), only_cache);
        assert!(f.folders(mode).is_empty());
        let backup = f.backup();
        done(f.engine().restore(&backup, &silent).unwrap(), before.len());
        assert_eq!(fs::read_to_string(data).unwrap(), "Hà Nội 🐱");
        assert_eq!(fs::read(cache).unwrap(), vec![3; 82003]);
        assert_eq!(fs::read(&f.app.exe).unwrap(), b"keep");
        assert_eq!(f.folders(mode), before);
        forget(&f.roots, &backup).unwrap();
        assert!(list(&f.roots).unwrap().is_empty());
    }
}
#[test]
fn configuration_is_ordered_and_accepts_utf8_bom() {
    let f = Fixture::new();
    let profile = f.profile();
    let store = f.roots.storage(&profile);
    write(&profile.join("storage.json"), b"[]");
    let json = serde_json::json!({"storage_path":store,"dataDir":f.app.install});
    write(
        &profile.join("settings.json"),
        format!("\u{feff}{json}").as_bytes(),
    );
    assert!(storage_points(&profile, &store));
    write(&profile.join("storage.json"), b"{invalid");
    assert!(!storage_points(&profile, &store));
}
#[test]
fn changed_storage_requires_review_again() {
    let f = Fixture::new();
    let profile = f.profile();
    let store = f.roots.storage(&profile);
    write(&profile.join("prefs"), b"pref");
    let initial = f.folders(Mode::Reset);
    assert!(initial[0].auto);
    write(&store.join("file"), b"store");
    config(&profile, "storage.json", "directory", &store);
    let reviewed = f.folders(Mode::Reset);
    assert_eq!(reviewed.len(), 2);
    assert!(!reviewed.iter().any(|i| i.target() == initial[0].target()));
    assert!(
        f.engine()
            .reset(&f.app, Mode::Reset, &initial, false, &silent)
            .is_err()
    );
    assert!(profile.exists() && store.exists());
    config(&profile, "storage.json", "directory", &f.app.install);
    assert!(
        f.engine()
            .reset(&f.app, Mode::Reset, &reviewed, false, &silent)
            .is_err()
    );
    assert_eq!(fs::read(store.join("file")).unwrap(), b"store");
    for ext in [
        "exe", "dll", "msi", "msix", "cmd", "ps1", "lnk", "com", "bat",
    ] {
        config(&profile, "storage.json", "directory", &store);
        let binary = store.join(format!("extra.{ext}"));
        write(&binary, b"keep");
        assert_eq!(f.folders(Mode::Reset).len(), 1, "{ext}");
        fs::remove_file(binary).unwrap();
    }
}
#[test]
fn linked_copy_failure_keeps_the_profile() {
    let f = Fixture::new();
    let profile = f.profile();
    let store = f.roots.storage(&profile);
    config(&profile, "storage.json", "directory", &store);
    let file = store.join("protected.bin");
    write(&file, b"keep");
    let _lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    let r = f.reset(Mode::Reset, true);
    assert_eq!(r.changed, 0);
    assert_eq!(r.failed.len(), 2);
    assert!(profile.join("storage.json").exists() && file.exists());
}
#[test]
fn only_cache_leaves_are_removed() {
    let f = Fixture::new();
    let p = f.profile();
    let cache = [
        r"Cache",
        r"GPUCache",
        r"Code Cache",
        r"EBWebView\Default\GPUCache",
        r"CefCache\Default\Code Cache",
        r"WebCache\Profile 5\Cache",
        r"User Data\Default\Code Cache",
        r"Profiles\work\cache2",
    ];
    let keep = [
        "prefs.json",
        r"Settings\Cache\data",
        r"Profile -1\Cache\x",
        r"User Data\Default\Network\Cookies",
        r"User Data\Default\IndexedDB\saved",
    ];
    for name in cache {
        write(&p.join(name).join("entry"), b"cache")
    }
    for name in keep {
        write(&p.join(name), b"keep")
    }
    let items = f.folders(Mode::Cache);
    assert_eq!(items.len(), cache.len());
    assert!(items.iter().all(|i| i.auto && i.place == Place::Cache));
    done(f.reset(Mode::Cache, true), cache.len());
    for name in cache {
        assert!(!p.join(name).exists())
    }
    for name in keep {
        assert_eq!(fs::read(p.join(name)).unwrap(), b"keep")
    }
    done(
        f.engine().restore(&f.backup(), &silent).unwrap(),
        cache.len(),
    );
    assert_eq!(items, f.folders(Mode::Cache))
}
#[test]
fn empty_publisher_folder_is_excluded_on_scan_and_recheck() {
    let mut f = Fixture::new();
    let dir = f.profile();
    f.app.publisher = f.app.name.clone();
    f.app.name.push_str(" Editor");
    let file = dir.join("prefs");
    write(&file, b"data");
    let rows = f.folders(Mode::Reset);
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].reason, rows[0].size), (Reason::Vendor, Some(4)));
    fs::remove_file(file).unwrap();
    assert!(f.folders(Mode::Reset).is_empty());
    assert!(
        f.engine()
            .reset(&f.app, Mode::Reset, &rows, false, &silent)
            .is_err()
    );
    assert!(dir.is_dir());
}
#[test]
fn manual_and_shared_names_do_not_claim_another_app() {
    let mut f = Fixture::new();
    let name = f.app.name.clone();
    for dir in [r".config", r".local\share", r".local\state", r".cache"] {
        write(&f.roots.home.join(dir).join(&name).join("test"), b"foo")
    }
    write(&f.roots.local.join("Temp").join(&name).join("x"), b"temp");
    write(
        &f.roots.home.join("Documents").join(&name).join("x"),
        b"private",
    );
    write(&f.profile().join("first"), b"data");
    let mut other = f.app.clone();
    other.id = "different".into();
    let apps = [f.app.clone(), other];
    let shared = scan(
        &f.app,
        &apps,
        &f.roots,
        Mode::Reset,
        &AtomicBool::new(false),
    );
    let folders = shared.iter().filter(|i| i.folder()).collect::<Vec<_>>();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].reason, Reason::Family);
    f.app = App::lookup(&name);
    let rows = f.folders(Mode::Reset);
    assert_eq!(rows.len(), 6);
    assert!(rows.iter().all(|i| !i.auto));
    assert_eq!(f.folders(Mode::Cache).len(), 1);
}
#[test]
fn keep_unselected_folders_and_preserve_file_metadata() {
    let f = Fixture::new();
    let p = f.profile().join("đọc.txt");
    write(&p, b"saved");
    let neighbor = f.roots.roaming.join("Silverleaf").join("keep.txt");
    write(&neighbor, b"new");
    fs::create_dir_all(f.profile().join("empty")).unwrap();
    let old = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let file = OpenOptions::new().write(true).open(&p).unwrap();
    file.set_modified(old).unwrap();
    let mut perm = file.metadata().unwrap().permissions();
    perm.set_readonly(true);
    file.set_permissions(perm).unwrap();
    drop(file);
    let items = f
        .folders(Mode::Reset)
        .into_iter()
        .filter(|r| r.place == Place::Local)
        .collect::<Vec<_>>();
    done(
        f.engine()
            .reset(&f.app, Mode::Reset, &items, true, &silent)
            .unwrap(),
        1,
    );
    assert_eq!(fs::read(neighbor).unwrap(), b"new");
    assert!(!p.exists());
    done(f.engine().restore(&f.backup(), &silent).unwrap(), 1);
    let metadata = fs::metadata(&p).unwrap();
    assert!(metadata.permissions().readonly());
    assert_eq!(metadata.modified().unwrap(), old);
    assert!(f.profile().join("empty").is_dir());
    assert_eq!(fs::read(&p).unwrap(), b"saved");
}
#[test]
fn skip_an_incomplete_backup_but_restore_other_entries() {
    for damage in ["missing", "same-size", "renamed", "empty directory"] {
        let f = Fixture::new();
        let live = f.profile().join("prefs");
        write(&live, b"original");
        let neighbor = f.roots.roaming.join(&f.app.name).join("roam");
        write(&neighbor, b"healthy");
        done(f.reset(Mode::Reset, true), 2);
        let b = f.backup();
        let entry = b
            .manifest
            .entries
            .iter()
            .find(|e| e.location == Place::Local)
            .unwrap();
        let stored = b.folder.join("items").join(&entry.stored_as).join("prefs");
        match damage {
            "missing" => fs::remove_file(&stored).unwrap(),
            "same-size" => write(&stored, b"modified"),
            "renamed" => fs::rename(&stored, stored.with_file_name("other")).unwrap(),
            _ => fs::create_dir(stored.with_file_name("added")).unwrap(),
        }
        write(&live, b"latest");
        let r = f.engine().restore(&b, &silent).unwrap();
        assert_eq!(r.changed, 1, "{damage}: {r:?}");
        assert_eq!(r.failed.len(), 1);
        assert_eq!(r.failed[0].stage, Stage::Restore);
        assert_eq!(fs::read(live).unwrap(), b"latest");
        assert_eq!(fs::read(neighbor).unwrap(), b"healthy");
    }
}
#[test]
fn lock_or_change_during_backup_preserves_data() {
    let f = Fixture::new();
    let file = f.profile().join("data");
    write(&file, b"original");
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    let r = f.reset(Mode::Reset, true);
    assert_eq!(r.changed, 0);
    assert_eq!(r.failed[0].stage, Stage::Backup);
    assert!(r.backup.is_none());
    drop(lock);
    assert_eq!(fs::read(&file).unwrap(), b"original");
    let items = f.folders(Mode::Reset);
    let r = f
        .engine()
        .reset(&f.app, Mode::Reset, &items, true, &|step, total, _| {
            if step == total / 2 {
                write(&file, b"replaced")
            }
        })
        .unwrap();
    assert_eq!(r.changed, 0);
    assert_eq!(r.failed[0].stage, Stage::Remove);
    assert_eq!(fs::read(&file).unwrap(), b"replaced");
    assert_eq!(
        fs::read(f.backup().folder.join(r"items\item-01\data")).unwrap(),
        b"original"
    );
}
#[test]
fn no_backup_and_machine_access_are_distinct() {
    let f = Fixture::new();
    write(&f.profile().join("prefs"), b"personal");
    let file = f.roots.machine.join("Silverleaf").join("global");
    write(&file, b"shared");
    let r = f.reset(Mode::Reset, false);
    assert_eq!(r.changed, 1);
    assert!(r.backup.is_none());
    assert_eq!(r.failed.len(), 1);
    assert_eq!(r.failed[0].error.raw_os_error(), Some(740));
    assert_eq!(fs::read(file).unwrap(), b"shared");
    assert!(!f.profile().exists());
    assert!(!root(&f.roots).exists());
}

fn reg_scan(f: &Fixture, h: &RegKey, mode: Mode) -> Vec<Item> {
    let flag = AtomicBool::new(false);
    let ctx = Context::new(&f.app, f.engine().apps, &f.roots, mode, &flag);
    let mut items = Vec::new();
    registry::scan_view(
        &ctx,
        &mut items,
        h,
        Place::UserRegistry,
        "HKEY_CURRENT_USER",
        "Software",
    );
    items
}
#[test]
fn registry_key_round_trip_and_tamper_detection() {
    let f = Fixture::new();
    let hive = f.hive();
    let get = |place| open_hive(&hive, place);
    let user = get(Place::UserRegistry);
    let path = r"Software\Silverleaf";
    {
        let k = user.create_subkey(path).unwrap().0;
        k.set_value("language", &"Tiếng Việt").unwrap();
        k.set_value("level", &(u32::MAX - 1)).unwrap();
        k.set_value("count", &(u64::MAX - 2)).unwrap();
        k.set_value(
            "list",
            &vec![String::from("Hà Nội"), String::from("English")],
        )
        .unwrap();
        k.set_raw_value(
            "folder",
            &winreg::RegValue {
                vtype: REG_EXPAND_SZ,
                bytes: "%TEMP%"
                    .encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>()
                    .into(),
            },
        )
        .unwrap();
        k.create_subkey("Nested")
            .unwrap()
            .0
            .set_raw_value(
                "binary",
                &winreg::RegValue {
                    vtype: REG_BINARY,
                    bytes: vec![0, 4, 0, 255].into(),
                },
            )
            .unwrap();
    }
    let rows = reg_scan(&f, &user, Mode::Reset);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].value, None);
    let original = registry::capture(&user, &rows[0], None).unwrap();
    done(
        f.engine()
            .apply(&f.app, &rows, true, &silent, &get)
            .unwrap(),
        1,
    );
    assert!(user.open_subkey(path).is_err());
    let b = f.backup();
    done(f.engine().restore_in(&b, &silent, &get).unwrap(), 1);
    assert_eq!(original, registry::capture(&user, &rows[0], None).unwrap());
    write(
        &b.folder
            .join("items")
            .join(&b.manifest.entries[0].stored_as),
        b"{}",
    );
    let r = f.engine().restore_in(&b, &silent, &get).unwrap();
    assert_eq!((r.changed, r.failed.len()), (0, 1));
    assert_eq!(original, registry::capture(&user, &rows[0], None).unwrap());
}
#[test]
fn only_registry_storage_linked_to_the_selected_executable_is_used() {
    let f = Fixture::new();
    let hive = f.hive();
    let user = open_hive(&hive, Place::UserRegistry);
    let target = f.root.join(r"Second\unrelated-id");
    let key = user.create_subkey(r"Software\CustomName").unwrap().0;
    key.set_value("DataDirectory", &target.as_os_str()).unwrap();
    key.set_value("DownloadPath", &f.roots.home.as_os_str())
        .unwrap();
    let flag = AtomicBool::new(false);
    let paths = |mode, place| {
        let ctx = Context::new(&f.app, f.engine().apps, &f.roots, mode, &flag);
        let mut items = Vec::new();
        let prefix = if place == Place::UserRegistry {
            "HKEY_CURRENT_USER"
        } else {
            "HKEY_LOCAL_MACHINE"
        };
        registry::scan_view(&ctx, &mut items, &user, place, prefix, "Software");
        assert!(items.is_empty());
        ctx.configured.into_inner()
    };
    key.set_value("ExecutablePath", &f.app.exe.as_os_str())
        .unwrap();
    for place in [Place::UserRegistry, Place::MachineRegistry] {
        assert!(paths(Mode::Reset, place).is_empty());
        assert_eq!(paths(Mode::Deep, place), std::slice::from_ref(&target));
    }
    key.set_value("ExecutablePath", &f.root.join("Other.exe").as_os_str())
        .unwrap();
    assert!(paths(Mode::Deep, Place::UserRegistry).is_empty());
    assert!(paths(Mode::Deep, Place::MachineRegistry).is_empty());
}

#[test]
fn missing_install_location_uses_matching_executables_and_registry_storage() {
    let mut f = Fixture::new();
    let dir = f.app.install.with_file_name("Silverleaf7");
    f.app.install.clear();
    f.app.name = "Silverleaf 7 Studio".into();
    f.app.publisher = "Northstar International Co., Limited".into();
    f.app.exe = dir.join("engine.exe");
    f.app.uninstall = dir.join("remove.exe");
    write(&f.app.exe, b"program");
    write(&f.app.uninstall, b"installer");
    let store = dir.join("vault");
    write(&store.join("disk.img"), b"data");
    write(&dir.join("other").join("keep"), b"keep");
    let hive = f.hive();
    let user = open_hive(&hive, Place::UserRegistry);
    let key = user
        .create_subkey(r"Software\Northstar\Silverleaf7")
        .unwrap()
        .0;
    key.set_value("InstallDir", &format!("{}\\", dir.display()))
        .unwrap();
    key.set_value("DataDir", &store.as_os_str()).unwrap();
    key.set_value("Version", &"7.2").unwrap();
    let flag = AtomicBool::new(false);
    let scan = |app: &App, apps: &[App], selected: Option<&[Item]>| {
        let ctx = Context::new(app, apps, &f.roots, Mode::Deep, &flag);
        let mut rows = vec![];
        registry::scan_view(
            &ctx,
            &mut rows,
            &user,
            Place::UserRegistry,
            "HKEY_CURRENT_USER",
            "Software",
        );
        assert!(rows.is_empty());
        scan_targets(&ctx, selected, &|_| {})
            .into_iter()
            .filter(Item::discovery)
            .collect::<Vec<_>>()
    };
    let rows = scan(&f.app, f.engine().apps, None);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, store);
    assert_eq!((rows[0].reason, rows[0].size), (Reason::Config, Some(4)));
    assert!(rows[0].review && !rows[0].auto);
    let recheck = || scan(&f.app, f.engine().apps, Some(&rows));
    assert_eq!(recheck()[0].target(), rows[0].target());
    let mut changed = f.app.clone();
    changed.install = f.root.join("Elsewhere");
    assert!(scan(&changed, &[], None).is_empty());
    changed.install.clear();
    changed.uninstall = f.root.join("Other").join("remove.exe");
    assert!(scan(&changed, &[], None).is_empty());
    let neighbor = App {
        id: "other".into(),
        install: store.clone(),
        ..Default::default()
    };
    assert!(scan(&f.app, &[neighbor], None).is_empty());
    key.set_value("DataDir", &dir.as_os_str()).unwrap();
    assert!(recheck().is_empty());
    key.set_value("DataDir", &store.as_os_str()).unwrap();
    key.set_value("InstallDir", &f.root.join("Other").as_os_str())
        .unwrap();
    assert!(recheck().is_empty());
    key.set_value("InstallDir", &dir.as_os_str()).unwrap();
    assert_eq!(recheck()[0].target(), rows[0].target());
    let get = |place| open_hive(&hive, place);
    done(
        f.engine()
            .apply(&f.app, &rows, true, &silent, &get)
            .unwrap(),
        1,
    );
    assert!(!store.exists() && f.app.exe.is_file() && f.app.uninstall.is_file());
    assert!(dir.join("other").join("keep").is_file());
    done(
        f.engine().restore_in(&f.backup(), &silent, &get).unwrap(),
        1,
    );
    assert_eq!(fs::read(store.join("disk.img")).unwrap(), b"data");
}

#[test]
fn deep_scan_can_clear_one_settings_branch_without_touching_setup() {
    let f = Fixture::new();
    let hive = f.hive();
    let user = open_hive(&hive, Place::UserRegistry);
    let key = user.create_subkey(r"Software\Silverleaf").unwrap().0;
    let setup = key.create_subkey("Setup").unwrap().0;
    setup.set_value("Version", &"1").unwrap();
    let prefs = key.create_subkey("General").unwrap().0;
    prefs.set_value("Theme", &"Blue").unwrap();
    drop(prefs);
    key.create_subkey("Options")
        .unwrap()
        .0
        .set_value("InstallPath", &"system")
        .unwrap();
    let rows = reg_scan(&f, &user, Mode::Deep);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].path.ends_with(r"Silverleaf\General"));
    let get = |place| open_hive(&hive, place);
    done(
        f.engine()
            .apply(&f.app, &rows, true, &silent, &get)
            .unwrap(),
        1,
    );
    assert!(key.open_subkey("General").is_err());
    assert_eq!(setup.get_value::<String, _>("Version").unwrap(), "1");
    done(
        f.engine().restore_in(&f.backup(), &silent, &get).unwrap(),
        1,
    );
    assert_eq!(
        key.open_subkey("General")
            .unwrap()
            .get_value::<String, _>("Theme")
            .unwrap(),
        "Blue"
    );
}

#[test]
fn installer_components_and_library_references_are_not_preferences() {
    let f = Fixture::new();
    let h = f.hive();
    let user = open_hive(&h, Place::UserRegistry);
    let key = user.create_subkey(r"Software\Silverleaf").unwrap().0;
    for (child, field) in [
        ("Shared", "InterfaceDLL"),
        ("Components", "Environment"),
        ("Setup", "Links"),
    ] {
        key.create_subkey(child)
            .unwrap()
            .0
            .set_value(field, &"registered")
            .unwrap();
        for mode in [Mode::Reset, Mode::Deep] {
            assert!(reg_scan(&f, &user, mode).is_empty());
        }
        key.delete_subkey_all(child).unwrap();
    }
    key.set_value("KeepShortcuts", &1u32).unwrap();
    key.set_value("ShortcutName", &"App").unwrap();
    key.set_value("Theme", &"Dark").unwrap();
    let rows = reg_scan(&f, &user, Mode::Deep);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].value.as_deref(), Some("Theme"));
}

#[test]
fn a_short_edition_name_alone_cannot_claim_a_publisher_profile() {
    let mut f = Fixture::new();
    f.app.name = "Silverleaf Professional 4.1".into();
    f.app.publisher = "Northstar LLC".into();
    f.app.install = f.app.install.with_file_name(&f.app.name);
    f.app.exe.clear();
    write(&f.app.install.join("silverleaf.exe"), b"no version data");
    write(
        &f.roots.roaming.join(r"Northstar\Silverleaf Pro\prefs"),
        b"keep",
    );
    let h = f.hive();
    let user = open_hive(&h, Place::UserRegistry);
    user.create_subkey(r"Software\Northstar\Silverleaf")
        .unwrap()
        .0
        .set_value("Theme", &"Blue")
        .unwrap();
    assert!(reg_scan(&f, &user, Mode::Deep).is_empty());
    assert!(f.folders(Mode::Deep).is_empty());
}

#[test]
fn deep_scan_removes_only_selected_preferences() {
    let f = Fixture::new();
    let hive = f.hive();
    let get = |place| open_hive(&hive, place);
    let user = get(Place::UserRegistry);
    let key = user.create_subkey(r"Software\UnrelatedName").unwrap().0;
    key.set_value("ExecutablePath", &f.app.exe.to_str().unwrap())
        .unwrap();
    key.set_value("Theme", &"Blue").unwrap();
    key.set_value("Zoom", &125u32).unwrap();
    key.set_value("InstallVersion", &"12").unwrap();
    key.set_value("DownloadPath", &r"C:\Example").unwrap();
    assert!(reg_scan(&f, &user, Mode::Reset).is_empty());
    let entries = reg_scan(&f, &user, Mode::Deep);
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .all(|i| i.reason == Reason::Executable && !i.auto)
    );
    let selected = entries
        .into_iter()
        .filter(|i| i.value.as_deref() == Some("Theme"))
        .collect::<Vec<_>>();
    done(
        f.engine()
            .apply(&f.app, &selected, true, &silent, &get)
            .unwrap(),
        1,
    );
    assert!(key.get_raw_value("Theme").is_err());
    assert_eq!(key.get_value::<u32, _>("Zoom").unwrap(), 125);
    assert_eq!(key.get_value::<String, _>("InstallVersion").unwrap(), "12");
    key.set_value("Zoom", &150u32).unwrap();
    done(
        f.engine().restore_in(&f.backup(), &silent, &get).unwrap(),
        1,
    );
    assert_eq!(key.get_value::<String, _>("Theme").unwrap(), "Blue");
    assert_eq!(key.get_value::<u32, _>("Zoom").unwrap(), 150);
    let r = f
        .engine()
        .apply(
            &f.app,
            &selected,
            true,
            &|n, t, _| {
                if n == t / 2 {
                    key.set_value("ExecutablePath", &r"C:\Other\Other.exe")
                        .unwrap()
                }
            },
            &get,
        )
        .unwrap();
    assert_eq!(r.changed, 0);
    assert_eq!(key.get_value::<String, _>("Theme").unwrap(), "Blue");
}

#[test]
fn manual_scan_finds_nested_registry_leftover_after_uninstall() {
    let f = Fixture::new();
    let hive = f.hive();
    let user = open_hive(&hive, Place::UserRegistry);
    let key = user.create_subkey(r"Software\Acme\Silverleaf").unwrap().0;
    key.set_value("DisplayName", &"Silverleaf").unwrap();
    key.set_value("InstallLocation", &r"C:\Missing\Silverleaf")
        .unwrap();
    let app = App::lookup("Silverleaf");
    let flag = AtomicBool::new(false);
    let ctx = Context::new(&app, &[], &f.roots, Mode::Reset, &flag);
    let mut rows = Vec::new();
    registry::scan_view(
        &ctx,
        &mut rows,
        &user,
        Place::UserRegistry,
        "HKEY_CURRENT_USER",
        "Software",
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].path,
        PathBuf::from(r"HKEY_CURRENT_USER\Software\Acme\Silverleaf")
    );
    assert_eq!(rows[0].value, None);
    assert_eq!(rows[0].reason, Reason::Exact);
    assert!(!rows[0].auto);
}

#[test]
fn invalid_or_ambiguous_registry_ownership_is_ignored() {
    let f = Fixture::new();
    let hive = f.hive();
    let h = open_hive(&hive, Place::UserRegistry);
    let key = h.create_subkey(r"Software\Silverleaf").unwrap().0;
    key.set_value("Theme", &"Dark").unwrap();
    key.set_value("InstallLocation", &99u32).unwrap();
    assert!(reg_scan(&f, &h, Mode::Deep).is_empty());
    for bad in ["", r"..\Bad", r"C:\Other", r"C:\"] {
        key.set_value("InstallLocation", &bad).unwrap();
        assert!(reg_scan(&f, &h, Mode::Deep).is_empty(), "{bad}");
    }
    key.set_value("InstallLocation", &f.app.install.to_str().unwrap())
        .unwrap();
    let rows = reg_scan(&f, &h, Mode::Deep);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].reason, Reason::Install);
    let shares = [
        f.app.clone(),
        App {
            id: "second".into(),
            name: "Second".into(),
            install: f.app.install.clone(),
            ..Default::default()
        },
    ];
    let flag = AtomicBool::new(false);
    let ctx = Context::new(&f.app, &shares, &f.roots, Mode::Deep, &flag);
    let mut rows = vec![];
    registry::scan_view(
        &ctx,
        &mut rows,
        &h,
        Place::UserRegistry,
        "HKEY_CURRENT_USER",
        "Software",
    );
    assert!(rows.is_empty());
}
#[test]
fn machine_registry_views_remain_separate_in_a_private_hive() {
    let f = Fixture::new();
    let hive = f.hive();
    let get = |place| open_hive(&hive, place);
    let machine = get(Place::MachineRegistry);
    let run = f.engine();
    let cancel = AtomicBool::new(false);
    let ctx = Context::new(&f.app, run.apps, &f.roots, Mode::Reset, &cancel);
    let mut rows = vec![];
    let mut keys = vec![];
    for (prefix, tag) in [(r"SOFTWARE", "64"), (r"SOFTWARE\WOW6432Node", "32")] {
        let sub = format!(r"{prefix}\Silverleaf");
        let (key, _) = machine.create_subkey(&sub).unwrap();
        key.set_value("View", &tag).unwrap();
        keys.push(sub);
        registry::scan_view(
            &ctx,
            &mut rows,
            &machine,
            Place::MachineRegistry,
            "HKEY_LOCAL_MACHINE",
            prefix,
        );
    }
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.machine() && !row.auto));
    let denied = run.apply(&f.app, &rows, true, &silent, &get).unwrap();
    assert_eq!((denied.changed, denied.failed.len()), (0, 2));
    assert!(denied.backup.is_none());
    let admin = Engine { admin: true, ..run };
    done(
        admin
            .apply(&f.app, &rows[1..], true, &silent, &get)
            .unwrap(),
        1,
    );
    assert!(machine.open_subkey(&keys[1]).is_err());
    assert!(machine.open_subkey(&keys[0]).is_ok());
    let backup = f.backup();
    assert_eq!(run.restore_in(&backup, &silent, &get).unwrap().changed, 0);
    done(admin.restore_in(&backup, &silent, &get).unwrap(), 1);
    for (path, expected) in keys.iter().zip(["64", "32"]) {
        let key = machine.open_subkey(path).unwrap();
        assert_eq!(key.get_value::<String, _>("View").unwrap(), expected);
    }
}

#[test]
fn registry_paths_and_value_types_are_bound_to_their_location() {
    for path in [
        r"HKLM\Software\Silverleaf",
        r"HKCU\Software\Policies\Silverleaf",
        r"HKCU\Software\Silverleaf\..\Other",
        r"HKCU\Software",
        r"HKCU\System\Example",
        r"HKCU\Software\\Silverleaf",
    ] {
        assert!(
            registry::parts(Path::new(path), Place::UserRegistry, None).is_err(),
            "{path}"
        )
    }
    let path = Path::new(r"HKCU\Software\Silverleaf");
    for name in [
        "",
        "LaunchPath",
        "InstallFolder",
        "ProductKey",
        "SerialNumber",
        "Service",
        "RunOnce",
        "AppID",
        "Credential",
        "PrivateKey",
    ] {
        assert!(
            registry::parts(path, Place::UserRegistry, Some(name)).is_err(),
            "{name}"
        )
    }
    assert!(registry::parts(path, Place::UserRegistry, Some("Zoom")).is_ok());
    assert!(
        registry::parts(
            Path::new(r"HKLM\SOFTWARE\WOW6432Node\Silverleaf"),
            Place::MachineRegistry,
            None
        )
        .is_ok()
    );
}
#[test]
fn legacy_registry_copy_is_scoped_to_the_declared_key() {
    let f = Fixture::new();
    let hive = f.hive();
    let h = open_hive(&hive, Place::UserRegistry);
    let path = r"HKEY_CURRENT_USER\Software\Silverleaf";
    let item = registry_item(path, None);
    let export = |tag: &str| {
        format!("\u{feff}Windows Registry Editor Version 5.00\r\n\r\n[{tag}]\r\n\"n\"=dword:00000008\r\n\"note\"=\"Hà Nội\"\r\n\"data\"=hex:00,01,\\\r\n  ff\r\n").encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()
    };
    for other in [
        r"HKEY_CURRENT_USER\Software\Neighbor",
        r"HKEY_LOCAL_MACHINE\Software\Silverleaf",
        r"HKEY_CURRENT_USER\Software\SilverleafOther",
    ] {
        assert!(legacy::parse(&item, &export(other)).is_err());
    }
    let snapshot = legacy::parse(&item, &export(path)).unwrap();
    registry::restore(&h, &item, &snapshot, &f.app).unwrap();
    let key = h.open_subkey(r"Software\Silverleaf").unwrap();
    assert_eq!(key.get_value::<u32, _>("n").unwrap(), 8);
    assert_eq!(key.get_value::<String, _>("note").unwrap(), "Hà Nội");
    assert_eq!(
        key.get_raw_value("data").unwrap().bytes.as_ref(),
        &[0, 1, 255]
    );
}
#[test]
fn projects_wrong_labels_and_overlapping_installs_are_preserved() {
    let f = Fixture::new();
    let dir = f.profile();
    write(&dir.join(".git").join("HEAD"), b"keep");
    for save in [false, true] {
        let r = f.reset(Mode::Reset, save);
        assert_eq!(r.changed, 0);
        assert_eq!(r.failed.len(), 1);
        assert!(r.backup.is_none());
    }
    fs::remove_file(dir.join(r".git\HEAD")).unwrap();
    fs::remove_dir(dir.join(".git")).unwrap();
    let mut i = f.folders(Mode::Reset).pop().unwrap();
    for (rel, place) in [
        (r"Silverleaf", Place::Roaming),
        (r"Programs\Silverleaf", Place::Local),
        (r"Silverleaf\Settings\Cache", Place::Cache),
        (r"Silverleaf\User Data\Default\Network", Place::Cache),
        (r"Temp\Silverleaf\Cache", Place::Cache),
        (r"Silverleaf\Profile -1\Cache", Place::Cache),
        (r"Silverleaf\User Data\Profile -1\Cache", Place::Cache),
        (r"Silverleaf\..\Other", Place::Local),
        (r"Silverleaf\Profiles\work:other\cache2", Place::Cache),
        (r"Silverleaf\bad.", Place::Local),
    ] {
        i.path = f.roots.local.join(rel);
        i.place = place;
        assert!(
            allowed_data(&i, &f.roots, f.engine().apps, &f.app, true).is_err(),
            "{rel}"
        );
    }
    let mut neighbor = f.app.clone();
    neighbor.id = "neighbor".into();
    neighbor.install = dir.join("Editors");
    let installed = [f.app.clone(), neighbor];
    assert!(
        scan(
            &f.app,
            &installed,
            &f.roots,
            Mode::Reset,
            &AtomicBool::new(false)
        )
        .iter()
        .all(|i| !i.folder())
    );
}
#[test]
fn process_ownership_is_scoped_to_an_app() {
    let f = Fixture::new();
    let app = &f.app;
    let helper = app.install.join("worker.exe");
    let copy = f.profile().join(r"bin\worker.exe");
    write(&helper, b"same");
    write(&copy, b"same");
    assert!(process::can_manage(app, &copy, &[], &f.roots));
    write(&copy, b"diff");
    assert!(!process::can_manage(app, &copy, &[], &f.roots));
    let mut other = app.clone();
    other.id = "other".into();
    other.exe = app.install.join("other.exe");
    let shared = [app.clone(), other.clone()];
    assert!(process::can_manage(app, &app.exe, &shared, &f.roots));
    assert!(!process::can_manage(app, &other.exe, &shared, &f.roots));
    assert!(!process::can_manage(app, &helper, &shared, &f.roots));
    let mut portable = App::lookup(&app.name);
    portable.exe = app.exe.clone();
    assert!(process::can_manage(&portable, &app.exe, &[], &f.roots));
    assert!(!process::can_manage(&portable, &helper, &[], &f.roots));
    let manual = App::lookup(&app.name);
    assert!(process::can_manage(
        &manual,
        &f.profile().join("Silverleaf.exe"),
        &[],
        &f.roots
    ));
    assert!(!process::can_manage(
        &manual,
        &f.profile().join("SilverleafTools.exe"),
        &[],
        &f.roots
    ));
    for folder in [
        f.roots.local.clone(),
        f.roots.home.clone(),
        env::temp_dir(),
        PathBuf::from(r"C:\Downloads"),
    ] {
        let a = App {
            install: folder.clone(),
            ..app.clone()
        };
        assert!(!process::can_manage(
            &a,
            &folder.join("unrelated.exe"),
            &[],
            &f.roots
        ));
    }
    let own = env::current_exe().unwrap();
    let a = App {
        exe: own.clone(),
        ..app.clone()
    };
    assert!(!process::can_manage(&a, &own, &[], &f.roots));
}
#[test]
fn stale_manifests_and_unexpected_storage_paths_are_rejected() {
    let f = Fixture::new();
    write(&f.profile().join("note"), b"keep");
    done(f.reset(Mode::Reset, true), 1);
    let saved = f.backup();
    let mut data = serde_json::to_value(&saved.manifest).unwrap();
    for invalid in [
        "..",
        "item-1",
        r"..\item-01",
        r"item-01\sub",
        "item-01:stream",
    ] {
        data["Entries"][0]["StoredAs"] = invalid.into();
        assert!(parse_manifest(&serde_json::to_vec(&data).unwrap()).is_err());
    }
    let mut dup = saved.manifest.clone();
    dup.entries.push(dup.entries[0].clone());
    assert!(parse_manifest(&serde_json::to_vec(&dup).unwrap()).is_err());
    let mut changed = saved.manifest.clone();
    changed.app_name = "Other".into();
    write(
        &saved.folder.join("backup.json"),
        &serde_json::to_vec(&changed).unwrap(),
    );
    assert!(f.engine().restore(&saved, &silent).is_err());
    assert!(!f.profile().exists());
}

#[test]
fn damaged_backup_before_removal_keeps_the_original() {
    for manifest in [false, true] {
        let f = Fixture::new();
        let file = f.profile().join("prefs");
        write(&file, b"original");
        let rows = f.folders(Mode::Reset);
        let r = f
            .engine()
            .reset(&f.app, Mode::Reset, &rows, true, &|step, total, _| {
                if step == total / 2 {
                    let b = f.backup();
                    let stored = if manifest {
                        b.folder.join("backup.json")
                    } else {
                        b.folder.join(r"items\item-01\prefs")
                    };
                    write(&stored, b"modified");
                }
            })
            .unwrap();
        assert_eq!(r.changed, 0);
        assert_eq!(r.failed[0].stage, Stage::Backup);
        assert_eq!(fs::read(file).unwrap(), b"original");
    }
}

#[test]
fn locked_file_does_not_leave_a_partial_reset_without_backup() {
    let f = Fixture::new();
    let first = f.profile().join("a");
    let last = f.profile().join("z");
    write(&first, b"first");
    write(&last, b"last");
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&last)
        .unwrap();
    let report = f.reset(Mode::Reset, false);
    drop(lock);
    assert_eq!(report.changed, 0);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(fs::read(first).unwrap(), b"first");
    assert_eq!(fs::read(last).unwrap(), b"last");
}

#[test]
fn registry_restore_preserves_preferences_now_owned_by_another_app() {
    let f = Fixture::new();
    let hive = f.hive();
    let get = |place| open_hive(&hive, place);
    let user = get(Place::UserRegistry);
    let key = user.create_subkey(r"Software\SharedEditor").unwrap().0;
    key.set_value("ExecutablePath", &f.app.exe.as_os_str())
        .unwrap();
    key.set_value("Theme", &"Original").unwrap();
    let rows = reg_scan(&f, &user, Mode::Deep);
    assert_eq!(rows.len(), 1);
    done(
        f.engine()
            .apply(&f.app, &rows, true, &silent, &get)
            .unwrap(),
        1,
    );
    key.set_value("ExecutablePath", &r"C:\Other\Editor.exe")
        .unwrap();
    key.set_value("Theme", &"New").unwrap();
    let r = f.engine().restore_in(&f.backup(), &silent, &get).unwrap();
    assert_eq!(r.changed, 0);
    assert_eq!(r.failed.len(), 1);
    assert_eq!(key.get_value::<String, _>("Theme").unwrap(), "New");
}

#[test]
fn a_registry_copy_must_be_restorable_before_clearing() {
    let f = Fixture::new();
    let hive = f.hive();
    let get = |place| open_hive(&hive, place);
    let user = get(Place::UserRegistry);
    let path = r"Software\Silverleaf\Page/Layout";
    user.create_subkey(path)
        .unwrap()
        .0
        .set_value("Scale", &125u32)
        .unwrap();
    let items = reg_scan(&f, &user, Mode::Reset);
    assert_eq!(items.len(), 1);
    let r = f
        .engine()
        .apply(&f.app, &items, true, &silent, &get)
        .unwrap();
    if r.changed == 1 {
        done(
            f.engine().restore_in(&f.backup(), &silent, &get).unwrap(),
            1,
        );
    }
    assert_eq!(
        user.open_subkey(path)
            .unwrap()
            .get_value::<u32, _>("Scale")
            .unwrap(),
        125
    );
}
