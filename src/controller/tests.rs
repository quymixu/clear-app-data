use super::*;

fn local_item() -> Item {
    Item {
        place: Place::Local,
        path: r"C:\Profile\Local\Silverleaf".into(),
        profile: None,
        value: None,
        size: Some(9),
        reason: Reason::Exact,
        review: false,
        auto: true,
    }
}

#[test]
fn package_identity_is_distinct_from_personal_name_matches() {
    let app = App {
        id: "appx:Northstar.Silverleaf_0abc123456789".into(),
        name: "Paper Studio".into(),
        ..Default::default()
    };
    assert!(app.filter("silverleaf") && app.filter("paper"));
    assert!(app.label().contains("Northstar.Silverleaf"));
    let mut choice = Selection::default();
    let package = Item {
        place: Place::Package,
        reason: Reason::Package,
        auto: false,
        ..local_item()
    };
    let personal = Item {
        place: Place::FoundFolder,
        auto: false,
        ..local_item()
    };
    choice.replace(vec![package, personal], false);
    choice.toggle_all(Mode::Deep, false);
    assert!(choice.rows[0].1 && !choice.rows[1].1);
}

#[test]
fn refresh_keeps_choices_only_for_the_same_target() {
    let mut choice = Selection::default();
    let mut item = local_item();
    choice.replace(vec![item.clone()], false);
    assert_eq!(choice.count(), 1);
    item.size = Some(12);
    choice.replace(vec![item.clone()], true);
    assert_eq!(choice.count(), 1);
    choice.toggle_all(Mode::Reset, false);
    choice.replace(vec![item.clone()], true);
    assert_eq!(choice.count(), 0);
    choice.toggle_all(Mode::Reset, false);
    item.auto = false;
    item.review = true;
    choice.replace(vec![item], true);
    assert_eq!(choice.count(), 0);
}

#[test]
fn refresh_keeps_registry_values_distinct() {
    let mut choice = Selection::default();
    let mut item = Item {
        place: Place::UserRegistry,
        path: r"HKCU\Software\Silverleaf".into(),
        value: Some("Theme".into()),
        auto: false,
        ..local_item()
    };
    choice.replace(vec![item.clone()], false);
    choice.toggle_all(Mode::Reset, false);
    let selected = item.clone();
    item.value = Some("Language".into());
    choice.replace(vec![item, selected], true);
    assert!(!choice.rows[0].1 && choice.rows[1].1);
}

#[test]
fn select_all_includes_shared_items_and_toggles_partial_selection() {
    let system = Item {
        place: Place::ProgramData,
        path: r"C:\ProgramData\Silverleaf".into(),
        auto: false,
        ..local_item()
    };
    let mut choice = Selection::default();
    let items = vec![local_item(), system];
    choice.replace(items, false);
    assert_eq!(choice.count(), 1);
    choice.toggle_all(Mode::Reset, false);
    assert_eq!(choice.count(), 2);
    choice.toggle_all(Mode::Reset, false);
    assert_eq!(choice.count(), 0);
}

#[test]
fn deep_select_all_preserves_manual_name_matches_across_reordering() {
    let file = Item {
        place: Place::FoundFile,
        path: r"E:\Data\Silverleaf.ini".into(),
        auto: false,
        review: true,
        ..local_item()
    };
    let folder = Item {
        place: Place::FoundFolder,
        path: r"E:\Data\.silverleaf".into(),
        ..file.clone()
    };
    assert_eq!(file.directory(), Some(Path::new(r"E:\Data")));
    assert_eq!(folder.directory(), Some(folder.path.as_path()));
    let mut items = vec![
        Item {
            path: r"HKLM\Software\Silverleaf".into(),
            place: Place::MachineRegistry,
            size: None,
            ..file.clone()
        },
        Item {
            place: Place::Cache,
            path: r"C:\Profile\.cache\Silverleaf".into(),
            ..file.clone()
        },
        Item {
            reason: Reason::Config,
            path: r"E:\Storage\Profile".into(),
            ..folder.clone()
        },
        file,
        folder,
    ];
    let mut selected = Selection::default();
    selected.replace(items.clone(), false);
    assert_eq!(selected.bulk_counts(Mode::Deep, false), (0, 2));
    selected.toggle_all(Mode::Deep, false);
    assert_eq!(selected.count(), 2);
    assert!(selected.rows[0].1 && selected.rows[2].1);
    selected.rows[4].1 = true;
    assert_eq!(selected.bulk_counts(Mode::Deep, false), (2, 2));
    assert_eq!(
        size(selected.rows.iter().filter(|(_, on)| *on).map(|(i, _)| i)),
        Some(18)
    );
    selected.toggle_all(Mode::Deep, false);
    assert_eq!(selected.count(), 1);
    items.reverse();
    selected.replace(items, true);
    assert!(selected.rows[0].1);
    assert_eq!(selected.bulk_counts(Mode::Deep, false), (0, 2));
    selected.rows[2].1 = true;
    assert_eq!(selected.bulk_counts(Mode::Deep, false), (1, 2));
    selected.toggle_all(Mode::Deep, false);
    assert_eq!(selected.count(), 3);
    assert!(selected.rows[0].1 && selected.rows[2].1 && selected.rows[4].1);
}

#[test]
fn name_only_results_disable_bulk_selection_only_in_deep_scan() {
    let mut choice = Selection::default();
    choice.replace(
        vec![Item {
            auto: false,
            ..local_item()
        }],
        false,
    );
    assert_eq!(choice.bulk_counts(Mode::Deep, true), (0, 0));
    choice.toggle_all(Mode::Deep, true);
    assert_eq!(choice.count(), 0);
    choice.rows[0].1 = true;
    choice.toggle_all(Mode::Deep, true);
    assert_eq!(choice.count(), 1);
    for mode in [Mode::Reset, Mode::Cache] {
        choice.toggle_all(mode, true);
        assert_eq!(choice.count(), 0);
        choice.toggle_all(mode, true);
        assert_eq!(choice.count(), 1);
    }
}

#[test]
fn deep_select_all_includes_workspace_only_results_and_keeps_the_warning() {
    let mut choice = Selection::default();
    let item = Item {
        place: Place::FoundFolder,
        reason: Reason::Workspace,
        auto: false,
        review: true,
        ..local_item()
    };
    choice.replace(vec![item], false);
    assert_eq!(choice.bulk_counts(Mode::Deep, false), (0, 1));
    choice.toggle_all(Mode::Deep, false);
    assert_eq!(choice.bulk_counts(Mode::Deep, false), (1, 1));
    assert!(needs_review(&choice.rows[0].0, false));
    choice.toggle_all(Mode::Deep, false);
    assert_eq!(choice.count(), 0);
}

#[test]
fn deep_groups_keep_original_targets_and_separate_name_matches() {
    let found = Item {
        place: Place::FoundFolder,
        path: r"f:\Tools\Silverleaf".into(),
        review: true,
        auto: false,
        ..local_item()
    };
    let rows = [
        (found.clone(), true),
        (
            Item {
                place: Place::UserRegistry,
                path: r"HKEY_CURRENT_USER\Software\Silverleaf".into(),
                ..found.clone()
            },
            false,
        ),
        (
            Item {
                reason: Reason::Config,
                path: r"F:\Storage\Settings".into(),
                ..found.clone()
            },
            false,
        ),
        (local_item(), false),
        (
            Item {
                reason: Reason::SharedFolder,
                path: r"F:\Shared\Silverleaf".into(),
                ..found.clone()
            },
            true,
        ),
        (
            Item {
                reason: Reason::Workspace,
                path: r"C:\Profile\Documents\Silverleaf".into(),
                ..found
            },
            false,
        ),
    ];
    for lang in [Lang::Vi, Lang::En] {
        let deep = view::result_rows(&rows, Mode::Deep, false, lang);
        assert_eq!(
            deep.iter().map(|r| r.source).collect::<Vec<_>>(),
            [3, 2, 1, 5, 4, 0]
        );
        for r in &deep {
            let (item, checked) = &rows[r.source];
            assert_eq!(
                (r.title.as_str(), r.checked),
                (item.text().as_str(), *checked)
            );
            let expected = match r.source {
                0 => Tier::NameOnly,
                4 | 5 => Tier::Workspace,
                _ => Tier::Confirmed,
            };
            assert_eq!(r.group.unwrap().tier, expected);
            assert_eq!(
                in_select_all(item, Mode::Deep, false),
                expected != Tier::NameOnly
            );
        }
        assert!(deep[1].group.unwrap().location == Location::Drive('F'));
        assert!(deep[2].group.unwrap().location == Location::Registry);
        assert!(deep[3].group.unwrap().location == Location::Drive('C'));
        assert!(deep[4].group.unwrap().location == Location::Drive('F'));
        assert!(deep[5].group.unwrap().location == Location::Drive('F'));
        for mode in [Mode::Reset, Mode::Cache] {
            let plain = view::result_rows(&rows, mode, false, lang);
            assert!(
                plain
                    .iter()
                    .enumerate()
                    .all(|(i, r)| r.source == i && r.group.is_none())
            );
        }
    }
}

#[test]
fn deep_bulk_toggles_workspaces_and_preserves_manual_name_matches_across_refresh() {
    let mut selection = Selection::default();
    let rows = [
        Reason::Workspace,
        Reason::AppProfile,
        Reason::SharedFolder,
        Reason::Exact,
    ]
    .into_iter()
    .map(|reason| Item {
        path: PathBuf::from(format!(r"C:\Data\{reason:?}")),
        reason,
        place: Place::FoundFolder,
        auto: false,
        ..local_item()
    })
    .collect::<Vec<_>>();
    selection.replace(rows.clone(), false);
    assert_eq!(selection.count(), 0);
    selection.rows[0].1 = true;
    selection.rows[3].1 = true;
    assert_eq!(selection.bulk_counts(Mode::Deep, false), (1, 3));
    selection.toggle_all(Mode::Deep, false);
    assert_eq!(selection.bulk_counts(Mode::Deep, false), (3, 3));
    assert_eq!(selection.count(), 4);

    let mut changed = rows;
    changed[0].reason = Reason::Exact;
    selection.replace(changed, true);
    assert!(!selection.rows[0].1);
    assert_eq!(selection.bulk_counts(Mode::Deep, false), (2, 2));
    selection.toggle_all(Mode::Deep, false);
    assert_eq!(selection.count(), 1);
    assert!(selection.rows[3].1);
}

#[test]
fn lookup_and_weak_or_shared_names_require_review() {
    let mut item = local_item();
    assert!(needs_review(&item, true));
    for reason in [Reason::Family, Reason::Product, Reason::Prefix, Reason::Exe] {
        item.reason = reason;
        assert_eq!(tier(&item, false), Tier::NameOnly);
    }
    item.reason = Reason::Install;
    assert!(needs_review(&item, false));
    item.place = Place::UserRegistry;
    assert!(!needs_review(&item, false));
    item.place = Place::Roaming;
    item.reason = Reason::ProfileLog;
    assert!(in_select_all(&item, Mode::Deep, false));
    item.place = Place::FoundFolder;
    item.reason = Reason::SharedFolder;
    assert!(in_select_all(&item, Mode::Deep, false));
    assert!(needs_review(&item, false));
    assert_eq!(tier(&item, false), Tier::Workspace);
    item.reason = Reason::Workspace;
    assert_eq!(tier(&item, true), Tier::Workspace);
    item.reason = Reason::Config;
    assert_eq!(tier(&item, true), Tier::Workspace);
    assert_eq!(tier(&item, false), Tier::Confirmed);
}

#[test]
fn a_reused_pid_needs_a_new_close_request() {
    let mut live = Live::default();
    let mut app = Running {
        pid: 17,
        created: 31,
        verified: true,
        window: true,
        path: r"C:\Sample\Editor.exe".into(),
    };
    live.update(Ok(vec![app.clone()]));
    assert!(!live.force());
    live.asked.insert((app.pid, app.created));
    assert!(live.force());
    app.created += 1;
    live.update(Ok(vec![app]));
    assert!(!live.force() && live.asked.is_empty());
    live.update(Err(io::ErrorKind::PermissionDenied.into()));
    assert!(!live.clear());
    live.update(Ok(vec![]));
    assert!(live.clear());
}

#[test]
fn preferences_are_interoperable_with_the_desktop_format() {
    let settings: Settings = serde_json::from_str(r#"{"Language":"en","Theme":"Dark"}"#).unwrap();
    assert!(matches!(settings.language, Lang::En));
    assert_eq!(settings.theme, Theme::Dark);
    let partial: Settings = serde_json::from_str(r#"{"Theme":"Light"}"#).unwrap();
    assert!(matches!(partial.language, Lang::Vi));
    assert_eq!(partial.theme, Theme::Light);
    assert_eq!(
        serde_json::to_string(&Settings::default()).unwrap(),
        r#"{"Language":"vi","Theme":"System"}"#
    );
}

#[test]
fn manual_lookup_requires_a_specific_name() {
    for name in [
        " ",
        "AB",
        "Temp",
        "System32",
        "Windows",
        "AppData",
        "Clear App Data",
    ] {
        assert!(manual(name).is_none());
    }
    assert_eq!(
        manual("  Ứng dụng thử  ").unwrap().id,
        "lookup:Ứng dụng thử"
    );
}

#[test]
fn application_requires_administrator_at_startup() {
    let manifest = include_str!(concat!(env!("OUT_DIR"), "/app.manifest"));
    assert!(
        manifest.contains(
            r#"<requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>"#
        )
    );
}
