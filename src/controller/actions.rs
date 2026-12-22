use super::*;

fn preview(paths: impl Iterator<Item = String>) -> String {
    let mut paths = paths.take(9).collect::<Vec<_>>();
    if paths.len() > 8 {
        paths[8] = "…".into()
    }
    paths.join("\n")
}
fn process_list(shown: &[Running]) -> String {
    let mut groups = std::collections::BTreeMap::<&Path, Vec<String>>::new();
    for process in shown {
        groups
            .entry(&process.path)
            .or_default()
            .push(process.pid.to_string());
    }
    groups
        .into_iter()
        .map(|(path, ids)| format!("PID {}   {}", ids.join(", "), path.display()))
        .collect::<Vec<_>>()
        .join("\n")
}
impl State {
    pub(super) fn error(&self, e: &io::Error) {
        let l = self.lang();
        let headline = match e.kind() {
            io::ErrorKind::ResourceBusy => l.tr(
                "Ứng dụng vẫn đang chạy.",
                "The application is still running.",
            ),
            io::ErrorKind::PermissionDenied => l.tr(
                "Vị trí được bảo vệ hoặc không đủ quyền.",
                "This location is protected or access was denied.",
            ),
            io::ErrorKind::InvalidData => l.tr(
                "Dữ liệu đã thay đổi hoặc không hợp lệ.",
                "The data changed or is invalid.",
            ),
            _ => l.tr(
                "Không thể hoàn tất thao tác.",
                "The operation could not be completed.",
            ),
        };
        self.window
            .popup("Clear App Data", &format!("{headline}\n\n{e}"), false);
    }
    fn show_dir(&self, path: &Path) {
        if let Err(e) = platform::open(path) {
            self.error(&e)
        }
    }
    fn details(&self) {
        let l = self.lang();
        let mut lines = Vec::new();
        if let Some(e) = &self.live.error
            && !self.history
        {
            lines.push(e.clone())
        }
        if !self.history && !self.live.rows.is_empty() {
            if let Some(e) = &self.live.issue {
                lines.push(e.clone())
            }
            for p in &self.live.rows {
                lines.push(format!(
                    "{}  ·  PID {}  {}",
                    p.path.display(),
                    p.pid,
                    if p.verified {
                        ""
                    } else {
                        l.tr("(chưa xác minh)", "(unverified)")
                    }
                ));
            }
        }
        if let Some(o) = &self.outcome {
            for failure in &o.report.failed {
                lines.push(format!("{}\n{}", failure.path, l.failure(failure)))
            }
            if let Some(path) = &o.report.backup {
                lines.push(format!(
                    "{}\n{}",
                    l.tr("Bản sao lưu", "Backup"),
                    path.display()
                ))
            }
        }
        if !lines.is_empty() {
            self.window
                .popup("Clear App Data", &lines.join("\n\n"), false);
        }
    }
    fn begin(&mut self, kind: Job) {
        self.cancel_scan();
        if kind != Job::Close {
            self.changes.clear();
        }
        self.generation += 1;
        self.live.checking = false;
        self.work = Some(Work {
            kind,
            done: 0,
            total: 0,
            path: String::new(),
        });
        self.outcome = None;
    }
    fn run(
        &mut self,
        kind: Job,
        f: impl FnOnce(&Engine<'_>, &dyn Fn(usize, usize, &str)) -> io::Result<Report> + Send + 'static,
    ) {
        self.begin(kind);
        let (roots, mail) = (self.roots.clone(), self.mail.clone());
        thread::spawn(move || {
            let apps = catalog::installed();
            let engine = Engine {
                roots: &roots,
                apps: &apps,
                admin: scan::admin(),
            };
            let result = f(&engine, &|n, max, path| {
                mail.post(Answer::Progress(n, max, path.to_owned()))
            });
            mail.post(Answer::Finished(result));
        });
    }
    fn clear(&mut self) {
        let Some(app) = self.target.clone() else {
            return;
        };
        if !self.live.clear() || !self.scanned {
            return;
        }
        let items: Vec<_> = self
            .choice
            .rows
            .iter()
            .filter(|(_, on)| *on)
            .map(|(i, _)| i.clone())
            .collect();
        if items.is_empty() {
            return;
        }
        let l = self.lang();
        let save = self.save;
        let mode = self.mode;
        let title = format!(
            "{} {}?",
            l.tr("Xoá dữ liệu của", "Clear data for"),
            app.name
        );
        let mut prompt = format!(
            "{}  ·  {}\n\n{}",
            l.items(items.len()),
            l.size(size(items.iter())),
            preview(items.iter().map(Item::text))
        );
        prompt.push_str("\n\n");
        if save {
            prompt.push_str(&format!(
                "{}\n{}",
                l.tr("Sao lưu trước khi xoá tại", "Back up before clearing to"),
                backup::root(&self.roots).display()
            ))
        } else {
            prompt.push_str(l.tr(
                "Không sao lưu. Dữ liệu sẽ bị xoá vĩnh viễn.",
                "No backup. This permanently deletes the selected data.",
            ))
        }
        if items
            .iter()
            .any(|i| i.reason == Reason::Family || i.machine())
        {
            prompt.push_str(l.tr(
                "\nCó mục có thể dùng chung với ứng dụng hoặc người dùng khác.",
                "\nSome items may be shared with other apps or users.",
            ))
        }
        if mode == Mode::Deep {
            let review = items
                .iter()
                .filter(|i| needs_review(i, app.manual()))
                .count();
            if review > 0 {
                prompt.push_str(&match l {
                    Lang::Vi => format!("\nCó {review} mục cần kiểm tra, có thể chứa dữ liệu cá nhân."),
                    Lang::En => format!("\nSelected items needing review: {review}. These may contain personal data."),
                });
            }
        }
        prompt.push_str(l.tr("\n\nTiếp tục xoá?", "\n\nContinue clearing?"));
        if self.window.popup(&title, &prompt, true) {
            self.run(Job::Reset, move |engine, progress| {
                engine.reset(&app, mode, &items, save, progress)
            })
        }
    }
    fn change_backup(&mut self, forget: bool) {
        let Some(saved) = self.saved().cloned() else {
            return;
        };
        let l = self.lang();
        let title = format!(
            "{} {}?",
            if forget {
                l.tr("Xoá bản sao lưu của", "Delete backup for")
            } else {
                l.tr("Khôi phục", "Restore")
            },
            saved.manifest.app_name
        );
        let prompt = if forget {
            format!(
                "{}\n{}\n\n{}",
                l.date(&saved),
                saved.folder.display(),
                l.tr(
                    "Xoá vĩnh viễn bản sao lưu này?",
                    "Permanently delete this backup?"
                )
            )
        } else {
            let paths = preview(saved.manifest.entries.iter().map(|entry| entry.display()));
            format!(
                "{}\n\n{}\n\n{}",
                l.date(&saved),
                l.tr(
                    "Bản sao sẽ thay thế dữ liệu hiện có ở các vị trí sau.",
                    "Current data in the following locations will be replaced."
                ),
                paths
            )
        };
        if !self.window.popup(&title, &prompt, true) {
            return;
        }
        if forget {
            self.run(Job::Forget, move |engine, _| {
                backup::forget(engine.roots, &saved)?;
                Ok(Report {
                    changed: 1,
                    ..Default::default()
                })
            })
        } else {
            self.run(Job::Restore, move |engine, progress| {
                engine.restore(&saved, progress)
            })
        }
    }
    fn close_processes(&mut self) {
        let Some(app) = self.target.clone() else {
            return;
        };
        if !self.live.ready {
            return;
        }
        let force = self.live.force();
        self.begin(Job::Close);
        let (roots, mail) = (self.roots.clone(), self.mail.clone());
        thread::spawn(move || {
            let current = catalog::installed();
            let result = catalog::require_current(&app, &current)
                .and_then(|_| process::running(&app, &current, &roots, &[]));
            mail.post(Answer::CheckClose(force, result))
        });
    }
    pub(super) fn confirm_close(&mut self, force: bool) {
        let Some(app) = self.target.clone() else {
            return;
        };
        let shown: Vec<_> = self
            .live
            .rows
            .iter()
            .filter(|p| {
                if force {
                    p.verified
                } else {
                    self.live.graceful(p)
                }
            })
            .cloned()
            .collect();
        if shown.is_empty() {
            return;
        }
        let l = self.lang();
        let title = format!(
            "{} {}?",
            if force {
                l.tr("Buộc dừng", "End task for")
            } else {
                l.tr("Đóng", "Close")
            },
            app.name
        );
        let lines = process_list(&shown);
        let action = if force {
            l.tr(
                "Buộc dừng các tiến trình dưới đây có thể làm mất thay đổi chưa lưu.",
                "Ending these tasks may lose unsaved changes.",
            )
        } else {
            l.tr(
                "Lưu công việc của bạn trước khi đóng các cửa sổ sau.",
                "Save your work before closing these windows.",
            )
        };
        if !self
            .window
            .popup(&title, &format!("{action}\n\n{lines}"), true)
        {
            return;
        }
        self.begin(Job::Close);
        let (roots, mail) = (self.roots.clone(), self.mail.clone());
        thread::spawn(move || {
            let current = catalog::installed();
            let result = catalog::require_current(&app, &current)
                .and_then(|_| process::close(&app, &current, &roots, &shown, force));
            let asked = if force {
                vec![]
            } else {
                shown.iter().map(|p| (p.pid, p.created)).collect()
            };
            mail.post(Answer::Closed(result, asked));
        });
    }
    fn quit(&mut self) {
        self.quitting = true;
        self.cancel_scan();
        self.window.close()
    }
    fn action(&mut self, id: u32) {
        match id {
            HOME | HISTORY => self.tab(id == HISTORY),
            LANGUAGE | THEME => {
                if id == LANGUAGE {
                    self.settings.language = self.lang().flip()
                } else {
                    self.settings.theme = self.settings.theme.next();
                    self.dark = self.settings.theme.dark()
                }
                if let Err(e) = self.settings.save(&self.roots) {
                    self.error(&e)
                }
            }
            SEARCH_BY_NAME => self.select(manual(&self.query)),
            SCAN_ISSUES if !self.history => self.show_issues = !self.show_issues,
            RESET | CACHE | DEEP if !self.history => {
                let mode = match id {
                    CACHE => Mode::Cache,
                    DEEP if self.mode == Mode::Deep && self.cancel.is_some() => Mode::Reset,
                    DEEP => Mode::Deep,
                    _ => Mode::Reset,
                };
                if self.mode != mode {
                    self.mode = mode;
                    self.select(self.target.clone())
                }
            }
            ALL if !self.history => {
                if let Some(app) = &self.target {
                    self.choice.toggle_all(self.mode, app.manual())
                }
            }
            BACKUP if !self.history => self.save = !self.save,
            CLOSE if !self.history => self.close_processes(),
            PRIMARY if self.history => self.change_backup(false),
            PRIMARY => self.clear(),
            FORGET if self.history => self.change_backup(true),
            BASEDIR => self.show_dir(&backup::root(&self.roots)),
            OPEN => {
                if self.history
                    && let Some(b) = self.saved()
                {
                    self.show_dir(&b.folder)
                } else if let Some(p) = self.outcome.as_ref().and_then(|o| o.report.backup.as_ref())
                {
                    self.show_dir(p)
                }
            }
            DETAILS => self.details(),
            _ => (),
        }
    }
    pub fn input(&mut self, event: Event) -> bool {
        match event {
            Event::Resize => return true,
            Event::ThemeChanged => {
                let dark = self.settings.theme.dark();
                if dark == self.dark {
                    return false;
                }
                self.dark = dark;
            }
            _ if self.work.is_some() => return false,
            Event::Quit => self.quit(),
            Event::CancelScan if self.show_issues && !self.history => self.show_issues = false,
            Event::CancelScan if self.mode == Mode::Deep && self.cancel.is_some() => {
                self.action(RESET)
            }
            Event::Action(id) => {
                if !frame().is_some_and(|f| f.v.button(id).is_some_and(|b| b.enabled)) {
                    return false;
                }
                self.action(id);
            }
            Event::Query(q) if !self.history && q != self.query => self.search(q),
            Event::Select(n) if self.history => {
                if n < self.backups.len() {
                    self.current = Some(n);
                    self.outcome = None
                }
            }
            Event::Select(n) => {
                if let Some(&i) = self.visible.get(n) {
                    self.select(Some(self.catalog[i].clone()))
                }
            }
            Event::Find => {
                self.tab(false);
                self.draw();
                self.window.focus_search();
                return false;
            }
            Event::Submit if !self.history => {
                let app = self.single().or_else(|| manual(&self.query));
                if app == self.target {
                    self.inspect(self.scanned)
                } else {
                    self.select(app)
                }
            }
            Event::Toggle(n) if !self.history && !self.show_issues => {
                if let Some((_, checked)) = self.choice.rows.get_mut(n) {
                    *checked = !*checked
                }
            }
            Event::Open(n) if !self.history && !self.show_issues => {
                if let Some((item, _)) = self.choice.rows.get(n)
                    && let Some(dir) = item.directory()
                {
                    self.show_dir(dir)
                }
            }
            Event::Drop(path) => {
                if let Some(app) = platform::dropped(&path, &self.catalog)
                    && (!app.manual() || manual(&app.name).is_some())
                {
                    self.history = false;
                    self.set_query(&app.name);
                    self.select(Some(app));
                }
            }
            Event::Tick | Event::Activated | Event::Refresh => {
                let force = matches!(event, Event::Refresh)
                    || matches!(event, Event::Activated)
                        && (self.history || self.mode != Mode::Deep);
                self.refresh(force);
                return force && self.mode == Mode::Deep && self.cancel.is_some();
            }
            _ => return false,
        }
        true
    }
}
