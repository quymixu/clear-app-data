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
fn refresh_keeps_choices_only_for_the_same_target() {
    let mut choice = Selection::default();
    let mut item = local_item();
    choice.replace(vec![item.clone()], false, false);
    assert_eq!(choice.count(), 1);
    item.size = Some(12);
    choice.replace(vec![item.clone()], true, false);
    assert_eq!(choice.count(), 1);
    choice.toggle_all(false);
    choice.replace(vec![item.clone()], true, false);
    assert_eq!(choice.count(), 0);
    choice.toggle_all(false);
    item.auto = false;
    item.review = true;
    choice.replace(vec![item], true, false);
    assert_eq!(choice.count(), 0);
}

#[test]
fn select_all_respects_permissions_and_partial_selection() {
    let system = Item {
        place: Place::ProgramData,
        path: r"C:\ProgramData\Silverleaf".into(),
        auto: false,
        ..local_item()
    };
    let mut choice = Selection::default();
    let items = vec![local_item(), system];
    choice.replace(items.clone(), false, false);
    assert_eq!((choice.count(), choice.available(false)), (1, 1));
    choice.toggle_all(false);
    assert_eq!(choice.count(), 0);
    choice.toggle_all(false);
    assert!(!choice.rows[1].1);
    choice.replace(items, true, true);
    assert_eq!((choice.count(), choice.available(true)), (1, 2));
    choice.toggle_all(true);
    assert_eq!(choice.count(), 2);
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
fn elevation_only_reopens_the_selected_view() {
    use super::actions::resume_args;
    let id = r"lookup:C:\Dữ liệu\Example App.exe";
    for (mode, suffix) in [
        (Mode::Reset, ""),
        (Mode::Cache, " --cache"),
        (Mode::Deep, " --deep"),
    ] {
        assert_eq!(resume_args(id, mode), format!("--select \"{id}\"{suffix}"));
    }
    for invalid in ["lookup:End\\", "bad\"name", "bad\0name"] {
        assert!(resume_args(invalid, Mode::Reset).is_empty());
    }
}
