use super::*;

fn read_error(l: Lang, error: &io::Error) -> String {
    let reason = match error.kind() {
        _ if matches!(error.raw_os_error(), Some(32 | 33)) => {
            l.tr("Vị trí đang bị khoá", "Location locked")
        }
        io::ErrorKind::PermissionDenied => {
            l.tr("Windows từ chối truy cập", "Access denied by Windows")
        }
        io::ErrorKind::NotFound => l.tr("Đường dẫn không còn tồn tại", "Path no longer exists"),
        io::ErrorKind::ResourceBusy => l.tr("Vị trí đang được sử dụng", "Location in use"),
        _ => return error.to_string(),
    };
    match error.raw_os_error() {
        Some(code) => format!("{reason} · {} {code}", l.tr("Mã lỗi", "Error")),
        None => reason.to_owned(),
    }
}

fn place(l: Lang, p: Place) -> &'static str {
    match p {
        Place::Roaming => "Roaming",
        Place::Local => "Local",
        Place::Low => "LocalLow",
        Place::ProgramData => "ProgramData",
        Place::UserRegistry => l.tr("Registry cá nhân", "User Registry"),
        Place::MachineRegistry => l.tr("Registry hệ thống", "System Registry"),
        Place::Profile => l.tr("Hồ sơ người dùng", "User profile"),
        Place::Cache => l.tr("Bộ đệm", "Cache"),
        Place::Temp => l.tr("Tệp tạm", "Temporary"),
        Place::FoundFolder => l.tr("Thư mục", "Folder"),
        Place::FoundFile => l.tr("Tệp", "File"),
        Place::Package => "MSIX",
    }
}
fn why(l: Lang, i: &Item) -> String {
    let reason = match i.reason {
        Reason::Package => l.tr("Đúng mã gói ứng dụng", "Matches the package identity"),
        Reason::ExternalName => l.tr(
            "Ngoài vùng dữ liệu của gói, chỉ trùng tên",
            "Outside package storage, name match only",
        ),
        Reason::AppProfile => l.tr("Khớp hồ sơ ứng dụng", "Matches the app profile"),
        Reason::Workspace => l.tr(
            "Khớp cấu hình làm việc, có thể chứa tệp cá nhân",
            "Matches workspace settings, may contain personal files",
        ),
        Reason::Exact if i.discovery() => l.tr(
            "Chỉ khớp tên, có thể là dữ liệu cá nhân",
            "Name only, may contain personal data",
        ),
        Reason::Exact => l.tr("Trùng tên ứng dụng", "Exact app name"),
        Reason::Config => l.tr(
            "Theo cấu hình lưu trữ của ứng dụng",
            "Storage specified by the app",
        ),
        Reason::Family => l.tr(
            "Có thể dùng chung với ứng dụng khác",
            "May be shared with another app",
        ),
        Reason::Reversed => l.tr(
            "Tên trùng khi đổi thứ tự từ",
            "Same words in a different order",
        ),
        Reason::Exe => l.tr("Trùng tên tệp chạy", "Matches the executable name"),
        Reason::Product => l.tr(
            "Trùng tên sản phẩm, cần kiểm tra",
            "Product name match, please check",
        ),
        Reason::Prefix => l.tr(
            "Tên gần giống, cần kiểm tra",
            "Similar name, check before clearing",
        ),
        Reason::Contains => l.tr(
            "Chứa tên ứng dụng, cần kiểm tra",
            "Contains the app name, please check",
        ),
        Reason::ByVendor if i.discovery() => l.tr(
            "Khớp tên ứng dụng và nhà phát hành",
            "Matches the app and publisher names",
        ),
        Reason::ByVendor => l.tr(
            "Trùng tên trong thư mục nhà phát hành",
            "Exact name under the publisher",
        ),
        Reason::Vendor => l.tr(
            "Khớp nhà phát hành, cần kiểm tra",
            "Publisher match, please check",
        ),
        Reason::ProfileLog => l.tr(
            "Nhật ký khớp thư mục cài đặt và hồ sơ",
            "App log matches the installation and profile",
        ),
        Reason::SharedFolder => l.tr(
            "Thư mục chia sẻ với ứng dụng, có thể chứa tệp cá nhân",
            "Shared with the app, may contain personal files",
        ),
        Reason::Executable => l.tr("Trỏ đến tệp chạy", "Points to the executable"),
        Reason::Install if !i.registry() => l.tr(
            "Theo thư mục cài đặt, cần kiểm tra",
            "Based on the installation folder, please check",
        ),
        Reason::Install => l.tr(
            "Trỏ đến thư mục cài đặt",
            "Points to the installation folder",
        ),
    };
    let mut text = format!("{}   ·   {reason}", place(l, i.place));
    if i.machine() {
        text.push_str("   ·   ");
        text.push_str(l.tr("Dùng chung cả máy", "Shared by all users"));
    }
    text
}
fn icon(a: &App) -> Option<PathBuf> {
    (!a.exe.as_os_str().is_empty()).then(|| a.exe.clone())
}
fn app_row(a: &App) -> Row {
    Row {
        title: a.name.clone(),
        sub: a.label(),
        icon: icon(a),
        ..Default::default()
    }
}

pub(super) fn result_rows(rows: &[(Item, bool)], mode: Mode, manual: bool, l: Lang) -> Vec<Row> {
    let mut results: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(source, (i, on))| {
            let open = i.directory().is_some();
            let group = (mode == Mode::Deep).then(|| Group {
                tier: tier(i, manual),
                location: if i.registry() {
                    Location::Registry
                } else {
                    // Filesystem results have already passed clean_local.
                    Location::Drive(
                        char::from(i.path.as_os_str().as_encoded_bytes()[0]).to_ascii_uppercase(),
                    )
                },
            });
            Row {
                source,
                group,
                title: i.text(),
                checked: *on,
                sub: why(l, i),
                size: if open { l.size(i.size) } else { String::new() },
                warn: i.machine() || i.reason.strength() == 1,
                open,
                ..Default::default()
            }
        })
        .collect();
    if mode == Mode::Deep {
        // Only the display order changes. Actions still use the original selection.
        results.sort_by_key(|r| r.group);
    }
    results
}

impl State {
    fn banner(&self, v: &mut View) {
        let l = v.lang;
        let b = v.right();
        let y = if self.history { 153 } else { 208 };
        let mut button = None;
        if let Some(w) = &self.work {
            let verb = match w.kind {
                Job::Reset => l.tr("Đang xử lý", "Clearing data"),
                Job::Restore => l.tr("Đang khôi phục", "Restoring"),
                Job::Forget => l.tr("Đang xoá bản sao lưu", "Deleting backup"),
                Job::Close => l.tr("Đang đóng tiến trình", "Closing processes"),
            };
            v.notice = if w.total == 0 {
                format!("{verb}…")
            } else {
                format!(
                    "{verb}  {}/{}    {}",
                    (w.done + 1).min(w.total),
                    w.total,
                    w.path
                )
            };
        } else if !self.history && self.live.error.is_some() {
            v.warn = true;
            v.notice = l
                .tr(
                    "Chưa kiểm tra được tiến trình đang chạy.",
                    "Could not check running processes.",
                )
                .into();
            button = Some((DETAILS, l.tr("Chi tiết", "Details")));
        } else if !self.history && !self.live.rows.is_empty() {
            v.warn = true;
            let count = self.live.rows.len();
            let verified = self.live.rows.iter().any(|p| p.verified);
            v.notice = if self.live.issue.is_some() {
                l.tr("Không đóng được ứng dụng.", "Could not close the app.")
                    .into()
            } else if verified {
                match l {
                    Lang::Vi => format!("Đóng {count} tiến trình đang chạy trước khi xoá."),
                    Lang::En => format!("Close running processes ({count}) before clearing."),
                }
            } else {
                l.tr(
                    "Chưa xác minh được tiến trình. Hãy đóng thủ công.",
                    "Unverified process. Close the app manually.",
                )
                .into()
            };
            button = Some(if !verified {
                (DETAILS, l.tr("Chi tiết", "Details"))
            } else if self.live.force() {
                (CLOSE, l.tr("Buộc dừng", "End task"))
            } else {
                (CLOSE, l.tr("Đóng ứng dụng", "Close app"))
            });
        } else if let Some(o) = &self.outcome {
            let r = &o.report;
            let total = r.changed + r.failed.len();
            v.warn = !r.failed.is_empty();
            let verb = match o.kind {
                Job::Reset => l.tr("Đã xoá", "Cleared"),
                Job::Restore => l.tr("Đã khôi phục", "Restored"),
                Job::Forget => l.tr("Đã xoá bản sao lưu", "Deleted backup"),
                Job::Close => return,
            };
            v.notice = format!("{verb} {}/{}", r.changed, l.items(total));
            if o.kind == Job::Reset && r.backup.is_none() && r.changed > 0 {
                v.notice
                    .push_str(l.tr("   ·   Không sao lưu", "   ·   No backup"))
            }
            if v.warn {
                button = Some((DETAILS, l.tr("Xem lỗi", "View errors")))
            } else if r.backup.is_some() {
                button = Some((OPEN, l.tr("Mở bản sao lưu", "Open backup")))
            }
        }
        if let Some((id, label)) = button {
            v.add(
                id,
                area(b.x + b.w - 159, y + 6, 132, 31),
                label,
                Kind::Weak,
                true,
            )
        }
    }

    fn build_view(&self) -> View {
        let (w, h, _) = self.window.size();
        let l = self.lang();
        let left = (w * 29 / 100).clamp(260, 372);
        let mut v = View {
            w,
            h,
            left,
            lang: l,
            backups: self.history,
            buttons: vec![],
            apps: vec![],
            items: vec![],
            selected: None,
            search: area(75, 137, left - 87, 23),
            app_list: area(29, 177, left - 22, h - 209),
            results: Box2::default(),
            title: String::new(),
            subtitle: String::new(),
            large_icon: None,
            empty: String::new(),
            help: String::new(),
            total: String::new(),
            footer: String::new(),
            notice: String::new(),
            warn: false,
            working: self.work.as_ref().map(|w| (w.done, w.total)),
        };
        v.add(
            HOME,
            area(233, 0, 135, 57),
            l.tr("Dữ liệu ứng dụng", "App data"),
            Kind::Nav(!self.history),
            true,
        );
        v.add(
            HISTORY,
            area(379, 0, 105, 57),
            l.tr("Bản sao lưu", "Backups"),
            Kind::Nav(self.history),
            true,
        );
        v.add(
            LANGUAGE,
            area(w - 113, 12, 93, 34),
            l.tr("English", "Tiếng Việt"),
            Kind::Weak,
            true,
        );
        let theme = match self.settings.theme {
            Theme::System => l.tr("Theo Windows", "System theme"),
            Theme::Light => l.tr("Sáng", "Light"),
            Theme::Dark => l.tr("Tối", "Dark"),
        };
        v.add(THEME, area(w - 244, 12, 121, 34), theme, Kind::Weak, true);
        if self.history {
            self.backup_view(&mut v)
        } else {
            self.app_view(&mut v)
        }
        if self.work.is_some() {
            for b in &mut v.buttons {
                b.enabled = false
            }
        }
        v
    }

    fn app_view(&self, v: &mut View) {
        let l = v.lang;
        let b = v.right();
        let x = b.x;
        let width = b.w;
        let h = v.h;
        v.apps = self
            .visible
            .iter()
            .map(|&i| app_row(&self.catalog[i]))
            .collect();
        if self.visible.is_empty() && !self.query.trim().is_empty() && self.target.is_none() {
            let valid = manual(&self.query).is_some();
            v.add(
                SEARCH_BY_NAME,
                area(40, 244, v.left - 44, 36),
                if valid {
                    l.tr("Tìm dữ liệu theo tên", "Find data by name")
                } else {
                    l.tr("Nhập tên cụ thể hơn", "Enter a more specific name")
                },
                Kind::Link,
                valid,
            );
        }
        let Some(a) = &self.target else {
            v.empty = if self.loaded {
                l.tr("Chọn ứng dụng để quét", "Choose an app to scan")
            } else {
                l.tr("Đang tải ứng dụng…", "Loading applications…")
            }
            .into();
            v.help = l
                .tr(
                    "Nếu đã gỡ ứng dụng, nhập tên rồi nhấn Enter.",
                    "For an uninstalled app, type its name and press Enter.",
                )
                .into();
            return;
        };
        v.selected = self
            .visible
            .iter()
            .position(|&i| self.catalog[i].id == a.id);
        v.title = a.name.clone();
        v.large_icon = icon(a);
        let install = a.install.to_string_lossy();
        let mut detail = vec![
            a.publisher.as_str(),
            a.version.as_str(),
            a.package_family().unwrap_or(install.as_ref()),
        ];
        if a.manual() {
            detail = vec![
                l.tr("Tìm dữ liệu theo tên", "Looking up data by name"),
                a.exe.to_str().unwrap_or_default(),
            ]
        }
        v.subtitle = detail
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("   ·   ");
        let unit = width - 48;
        let searching = self.mode == Mode::Deep && self.cancel.is_some();
        let deep_label = if searching {
            l.tr("Dừng quét", "Stop scan")
        } else {
            l.tr("Quét sâu", "Deep scan")
        };
        for (i, (id, mode, label)) in [
            (RESET, Mode::Reset, l.tr("Dữ liệu ứng dụng", "App data")),
            (CACHE, Mode::Cache, l.tr("Bộ nhớ đệm", "Cache")),
            (DEEP, Mode::Deep, deep_label),
        ]
        .into_iter()
        .enumerate()
        {
            let j = i as i32;
            v.add(
                id,
                area(
                    x + 24 + unit * j / 3,
                    159,
                    unit * (j + 1) / 3 - unit * j / 3,
                    34,
                ),
                label,
                Kind::Choice(mode == self.mode),
                true,
            );
        }
        if self.show_issues
            && let Some(p) = &self.drive_progress
        {
            v.results = area(x + 15, 249, width - 30, h - 359);
            v.add(
                SCAN_ISSUES,
                area(x + 22, 210, 182, 31),
                l.tr("← Trở lại kết quả", "← Back to results"),
                Kind::Link,
                true,
            );
            v.total = match l {
                Lang::Vi => format!("{} mục không đọc được", p.issues.len()),
                Lang::En => format!("{} unreadable items", p.issues.len()),
            };
            v.items = p
                .issues
                .iter()
                .map(|issue| Row {
                    title: issue.path.display().to_string(),
                    sub: read_error(l, &issue.error),
                    view_only: true,
                    warn: true,
                    ..Default::default()
                })
                .collect();
            v.footer = l
                .tr(
                    "Tất cả các ổ đã quét · Esc để quay lại",
                    "All scanned drives · Esc to return",
                )
                .into();
            return;
        }
        self.banner(v);
        let y = if v.notice.is_empty() { 249 } else { 301 };
        v.results = area(x + 15, y, width - 30, h - y - 110);
        let rows = &self.choice.rows;
        let count = self.choice.count();
        let (selected, eligible) = self.choice.bulk_counts(self.mode, a.manual());
        let all = eligible > 0 && selected == eligible;
        v.add(
            ALL,
            area(x + 22, y - 39, 154, 31),
            l.tr("Chọn tất cả", "Select all"),
            Kind::Check(all, !all && selected != 0),
            eligible > 0,
        );
        v.items = result_rows(rows, self.mode, a.manual(), l);
        if searching {
            v.empty = l
                .tr("Đang quét các ổ đĩa…", "Scanning local drives…")
                .into();
            v.help = l.tr("Nhấn Esc để dừng.", "Press Esc to stop.").into();
            if let Some(p) = &self.drive_progress {
                v.total = format!(
                    "{}  ·  {} {}",
                    p.drive.display(),
                    p.folders,
                    l.tr("thư mục", "folders")
                );
            }
        } else if !self.scanned {
            v.empty = l.tr("Đang tìm dữ liệu…", "Scanning for data…").into()
        } else {
            v.total = l.items(rows.len());
            if rows.iter().any(|(i, _)| i.directory().is_some()) {
                v.total.push_str("   ·   ");
                v.total.push_str(&l.size(size(rows.iter().map(|(i, _)| i))));
            }
            v.empty = l
                .tr("Không tìm thấy dữ liệu phù hợp", "No matching data found")
                .into();
            v.help = l
                .tr(
                    "Thử chế độ khác hoặc nhập tên khác rồi nhấn Enter.",
                    "Try another mode or enter another name and press Enter.",
                )
                .into();
            if rows.is_empty()
                && self
                    .outcome
                    .as_ref()
                    .is_some_and(|o| o.kind == Job::Reset && o.report.failed.is_empty())
            {
                v.empty = l
                    .tr(
                        "Không còn mục nào trong lần quét này",
                        "No items left in this scan",
                    )
                    .into();
                v.help.clear();
            }
        }
        v.add(
            BACKUP,
            area(x + 22, h - 97, width - 234, 30),
            l.tr("Sao lưu trước khi xoá", "Back up before clearing"),
            Kind::Check(self.save, false),
            true,
        );
        v.footer = if count == 0
            && let Some(p) = &self.drive_progress
        {
            if searching {
                String::new()
            } else if p.issues.is_empty() {
                match l {
                    Lang::Vi => format!("{} thư mục · 0 lỗi đọc", p.folders),
                    Lang::En => format!("{} folders · 0 read errors", p.folders),
                }
            } else {
                format!("{} {}", p.folders, l.tr("thư mục", "folders"))
            }
        } else if count == 0 {
            l.tr("Chưa chọn mục nào", "Nothing selected").to_owned()
        } else {
            let bytes = size(rows.iter().filter(|(_, on)| *on).map(|(i, _)| i));
            match l {
                Lang::Vi => format!("Đã chọn {count} mục   ·   {}", l.size(bytes)),
                Lang::En => format!("{count} selected   ·   {}", l.size(bytes)),
            }
        };
        if !searching
            && let Some(p) = &self.drive_progress
            && !p.issues.is_empty()
        {
            let suffix = match (l, count == 0) {
                (Lang::Vi, true) => "mục không đọc được",
                (Lang::Vi, false) => "lỗi đọc",
                (Lang::En, true) => "unreadable items",
                (Lang::En, false) => "read errors",
            };
            let label = format!("{} · {} {suffix} ›", v.footer, p.issues.len());
            v.footer.clear();
            v.add(
                SCAN_ISSUES,
                area(x + 22, h - 64, width - 224, 31),
                &label,
                Kind::Link,
                true,
            );
        }
        let label = if self.mode == Mode::Cache {
            l.tr("Xoá bộ nhớ đệm", "Clear cache")
        } else {
            l.tr("Xoá dữ liệu", "Clear data")
        };
        v.add(
            PRIMARY,
            area(x + width - 194, h - 85, 172, 42),
            label,
            Kind::Delete,
            self.scanned && !searching && self.loaded && self.live.clear() && count > 0,
        );
    }

    fn backup_view(&self, v: &mut View) {
        let l = v.lang;
        let b = v.right();
        let x = b.x;
        let width = b.w;
        let h = v.h;
        v.apps = self
            .backups
            .iter()
            .map(|b| Row {
                title: b.manifest.app_name.clone(),
                sub: l.date(b),
                icon: icon(&b.app(&self.catalog)),
                ..Default::default()
            })
            .collect();
        v.selected = self.current;
        v.app_list = area(29, 131, v.left - 22, h - 221);
        v.add(
            BASEDIR,
            area(39, h - 74, v.left - 42, 36),
            l.tr("Mở thư mục sao lưu", "Open backups folder"),
            Kind::Weak,
            backup::root(&self.roots).is_dir(),
        );
        let Some(saved) = self.saved() else {
            v.empty = if self.history_loading {
                l.tr("Đang tải bản sao lưu…", "Loading backups…")
            } else if self.history_error.is_some() {
                l.tr("Không đọc được bản sao lưu", "Could not read backups")
            } else {
                l.tr("Chưa có bản sao lưu", "No backups yet")
            }
            .into();
            v.help = self.history_error.clone().unwrap_or_else(|| {
                format!(
                    "{}\n{}",
                    l.tr(
                        "Bật “Sao lưu trước khi xoá” để có thể khôi phục.",
                        "Enable “Back up before clearing” to restore your data later."
                    ),
                    backup::root(&self.roots).display()
                )
            });
            return;
        };
        v.title = saved.manifest.app_name.clone();
        v.large_icon = icon(&saved.app(&self.catalog));
        v.subtitle = format!(
            "{}   ·   {}   ·   {}",
            l.date(saved),
            l.items(saved.manifest.entries.len()),
            l.size(Some(saved.bytes))
        );
        self.banner(v);
        let y = if v.notice.is_empty() { 195 } else { 244 };
        v.results = area(x + 15, y, width - 30, h - y - 110);
        v.total = l
            .tr("Các vị trí sẽ được khôi phục", "Locations to restore")
            .into();
        v.items = saved
            .manifest
            .entries
            .iter()
            .map(|e| Row {
                title: e.display(),
                sub: place(l, e.location).into(),
                size: e.size_bytes.map(|n| l.size(Some(n))).unwrap_or_default(),
                warn: e.machine(),
                ..Default::default()
            })
            .collect();
        v.footer = saved.folder.display().to_string();
        v.add(
            OPEN,
            area(x + 21, h - 74, 94, 38),
            l.tr("Mở", "Open"),
            Kind::Weak,
            true,
        );
        v.add(
            FORGET,
            area(x + 125, h - 74, 121, 38),
            l.tr("Xoá bản sao", "Delete backup"),
            Kind::Weak,
            true,
        );
        v.add(
            PRIMARY,
            area(x + width - 174, h - 75, 152, 40),
            l.tr("Khôi phục", "Restore"),
            Kind::Accent,
            self.loaded && !self.history_loading,
        );
    }
    pub fn draw(&self) {
        self.window
            .render(self.build_view(), self.dark, self.work.is_some())
    }
}
impl View {
    fn add(&mut self, id: u32, rect: Box2, label: &str, kind: Kind, enabled: bool) {
        self.buttons.push(Button {
            id,
            rect,
            text: label.to_owned(),
            kind,
            enabled,
        })
    }
}
