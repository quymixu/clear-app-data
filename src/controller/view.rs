use super::*;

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
    }
}
fn why(l: Lang, i: &Item, admin: bool) -> String {
    let reason = match i.reason {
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
        Reason::Prefix => l.tr(
            "Tên gần giống, cần kiểm tra",
            "Similar name, check before clearing",
        ),
        Reason::Contains => l.tr(
            "Chứa tên ứng dụng, cần kiểm tra",
            "Contains the app name, please check",
        ),
        Reason::ByVendor => l.tr(
            "Trùng tên trong thư mục nhà phát hành",
            "Exact name under the publisher",
        ),
        Reason::Vendor => l.tr(
            "Khớp nhà phát hành, cần kiểm tra",
            "Publisher match, please check",
        ),
        Reason::Executable => l.tr("Trỏ đến tệp chạy", "Points to the executable"),
        Reason::Install => l.tr(
            "Trỏ đến thư mục cài đặt",
            "Points to the installation folder",
        ),
    };
    let mut text = format!("{}   ·   {reason}", place(l, i.place));
    if i.machine() {
        let note = if admin {
            l.tr("Dùng chung cả máy", "Shared by all users")
        } else {
            l.tr("Cần quyền quản trị", "Requires administrator")
        };
        text.push_str("   ·   ");
        text.push_str(note);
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
            v.notice = if self.live.issue.is_some() {
                l.tr(
                    "Không đóng được. Kiểm tra quyền quản trị.",
                    "Could not close the app. Check administrator access.",
                )
                .into()
            } else if self.live.rows.iter().any(|p| p.verified) {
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
            button = Some(if !self.live.rows.iter().any(|p| p.verified) {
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
        } else if !self.admin
            && if self.history {
                self.saved()
                    .is_some_and(|b| b.manifest.entries.iter().any(|e| e.machine()))
            } else {
                self.choice.rows.iter().any(|(i, _)| i.machine())
            }
        {
            v.warn = true;
            v.notice = l
                .tr(
                    "Các mục dùng chung cần quyền quản trị.",
                    "Shared items require administrator access.",
                )
                .into();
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
        let can_elevate = if self.history {
            self.saved()
                .is_some_and(|b| b.manifest.entries.iter().any(|e| e.machine()))
        } else {
            self.choice.rows.iter().any(|(i, _)| i.machine())
                || self.live.issue.is_some()
                || self.live.error.is_some()
        };
        let denied = self.outcome.as_ref().is_some_and(|o| {
            o.report
                .failed
                .iter()
                .any(|failure| matches!(failure.error.raw_os_error(), Some(5 | 740)))
        });
        if !self.admin && (can_elevate || denied) {
            v.add(
                ADMIN,
                area(w - 379, 12, 125, 34),
                l.tr("Quyền quản trị", "Run as admin"),
                Kind::Weak,
                true,
            );
        }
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
            v.help = l.tr(
                "Tìm trong danh sách hoặc thả tệp .exe, .lnk vào đây.\nĐể tìm dữ liệu sau khi gỡ cài đặt, nhập tên rồi nhấn Enter.",
                "Search the list or drop an .exe or .lnk file here.\nFor an uninstalled app, type its name and press Enter.",
            ).into();
            return;
        };
        v.selected = self
            .visible
            .iter()
            .position(|&i| self.catalog[i].id == a.id);
        v.title = a.name.clone();
        v.large_icon = icon(a);
        let install = a.install.to_string_lossy();
        let mut detail = vec![a.publisher.as_str(), a.version.as_str(), install.as_ref()];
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
        for (i, (id, mode, label)) in [
            (RESET, Mode::Reset, l.tr("Dữ liệu ứng dụng", "App data")),
            (CACHE, Mode::Cache, l.tr("Bộ nhớ đệm", "Cache")),
            (DEEP, Mode::Deep, l.tr("Quét sâu", "Deep scan")),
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
        self.banner(v);
        let y = if v.notice.is_empty() { 249 } else { 301 };
        v.results = area(x + 15, y, width - 30, h - y - 110);
        let available = self.choice.available(self.admin);
        let count = self.choice.count();
        let all = available != 0 && available == count;
        v.add(
            ALL,
            area(x + 22, y - 39, 154, 31),
            l.tr("Chọn tất cả", "Select all"),
            Kind::Check(all, !all && count != 0),
            available != 0,
        );
        let rows = &self.choice.rows;
        v.items = rows
            .iter()
            .map(|(i, on)| Row {
                title: i.text(),
                checked: *on,
                disabled: i.machine() && !self.admin,
                sub: why(l, i, self.admin),
                size: if i.folder() {
                    l.size(i.size)
                } else {
                    String::new()
                },
                warn: i.machine() || i.reason == Reason::Family || i.reason.strength() == 1,
                open: i.folder(),
                ..Default::default()
            })
            .collect();
        if !self.scanned {
            v.empty = l.tr("Đang tìm dữ liệu…", "Scanning for data…").into()
        } else {
            v.total = l.items(rows.len());
            if rows.iter().any(|(i, _)| i.folder()) {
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
        v.footer = if count == 0 {
            l.tr("Chưa chọn mục nào", "Nothing selected").to_owned()
        } else {
            let bytes = size(rows.iter().filter(|(_, on)| *on).map(|(i, _)| i));
            match l {
                Lang::Vi => format!("Đã chọn {count} mục   ·   {}", l.size(bytes)),
                Lang::En => format!("{count} selected   ·   {}", l.size(bytes)),
            }
        };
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
            self.scanned && self.loaded && self.live.clear() && count > 0,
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
