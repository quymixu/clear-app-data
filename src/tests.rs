//! End-to-end storage tests. Every write targets a private directory or an application hive.
use super::*;
use std::{
    env,
    fs::OpenOptions,
    os::windows::fs::OpenOptionsExt,
    time::{Duration, UNIX_EPOCH},
};
use winreg::enums::*;

struct Fixture {
    root: PathBuf,
    roots: Roots,
    app: App,
}
impl Fixture {
    fn new() -> Self {
        let root = sibling(&env::temp_dir().join("case"), "test").unwrap();
        fs::create_dir(&root).unwrap();
        let roots = Roots {
            home: root.join("Profile"),
            own: root.join("Private"),
            roaming: root.join("Roaming"),
            local: root.join("Local"),
            low: root.join("Low"),
            machine: root.join("Machine"),
        };
        let install = root.join(r"Installed\Silverleaf");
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
        assert_eq!(self.root.parent(), Some(env::temp_dir().as_path()));
        assert!(leaf(&self.root).starts_with(".cad-test-"));
        let _ = purge_reserved(&self.root, &env::temp_dir());
    }
}
fn write(path: &Path, data: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap()
}
fn silent(_: usize, _: usize, _: &str) {}
#[test]
fn cancelling_a_scan_does_not_return_partial_candidates() {
    let f = Fixture::new();
    write(&f.profile().join("settings"), b"unchanged");
    let cancel = AtomicBool::new(true);
    for mode in [Mode::Cache, Mode::Reset, Mode::Deep] {
        let (items, watched) = scan_observed(&f.app, f.engine().apps, &f.roots, mode, &cancel);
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
    assert!(!reviewed.iter().any(|i| i.target_eq(&initial[0])));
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
            allowed_folder(&i, &f.roots, f.engine().apps, true).is_err(),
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
