use crate::{
    paint::*,
    platform::{self, Changes, Lang, Settings, Theme},
    window::{Event, WAKE, Window},
};
use clear_app_data::{
    backup::{self, Backup, Engine, Report},
    catalog::{self, App},
    names::{Reason, compact, protected},
    process::{self, Running},
    scan::{self, Item, Mode, Place, Roots},
};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    thread,
    time::SystemTime,
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

mod actions;
#[cfg(test)]
mod tests;
mod view;

#[derive(Clone)]
struct Mail {
    tx: Sender<Answer>,
    hwnd: usize,
}
impl Mail {
    fn post(&self, a: Answer) {
        if self.tx.send(a).is_ok() {
            // SAFETY: no pointers are posted. If the window closed the send is harmless.
            unsafe {
                PostMessageW(self.hwnd as _, WAKE, 0, 0);
            }
        }
    }
}
pub enum Answer {
    Catalog(Vec<App>),
    DriveProgress(u64, scan::DriveProgress),
    Scan(u64, Vec<Item>, Vec<PathBuf>, bool),
    Running(u64, io::Result<Vec<Running>>),
    CheckClose(bool, io::Result<Vec<Running>>),
    History(io::Result<Vec<Backup>>),
    Progress(usize, usize, String),
    Finished(io::Result<Report>),
    Closed(io::Result<()>, Vec<(u32, u64)>),
}

#[derive(Default)]
struct Live {
    rows: Vec<Running>,
    asked: HashSet<(u32, u64)>,
    ready: bool,
    checking: bool,
    error: Option<String>,
    issue: Option<String>,
}
impl Live {
    fn graceful(&self, p: &Running) -> bool {
        p.verified && p.window && !self.asked.contains(&(p.pid, p.created))
    }
    fn force(&self) -> bool {
        !self.rows.iter().any(|p| self.graceful(p))
    }
    fn clear(&self) -> bool {
        self.ready && self.rows.is_empty()
    }
    fn update(&mut self, result: io::Result<Vec<Running>>) -> bool {
        self.checking = false;
        match result {
            Ok(rows) => {
                if self.ready && self.rows == rows {
                    return false;
                }
                if !rows.iter().any(|p| {
                    self.rows
                        .iter()
                        .any(|prev| prev.pid == p.pid && prev.created == p.created)
                }) {
                    self.issue = None;
                }
                self.asked
                    .retain(|token| rows.iter().any(|p| *token == (p.pid, p.created)));
                self.rows = rows;
                self.ready = true;
                self.error = None;
            }
            Err(e) => {
                self.ready = false;
                self.error = Some(e.to_string());
                self.rows.clear();
            }
        }
        true
    }
}
fn manual(term: &str) -> Option<App> {
    let key = compact(term);
    (key.encode_utf16().count() >= 3 && !protected(&key)).then(|| App::lookup(term))
}
fn size<'a>(items: impl Iterator<Item = &'a Item>) -> Option<u64> {
    let mut folders = items.filter(|i| i.directory().is_some()).peekable();
    folders.peek()?;
    folders.try_fold(0u64, |n, i| n.checked_add(i.size?))
}
fn tier(item: &Item, manual: bool) -> Tier {
    match item.reason {
        Reason::Workspace | Reason::SharedFolder => Tier::Workspace,
        Reason::Config if manual => Tier::Workspace,
        Reason::Config | Reason::Executable | Reason::ProfileLog | Reason::AppProfile => {
            Tier::Confirmed
        }
        Reason::Install if item.registry() => Tier::Confirmed,
        Reason::Install => Tier::Workspace,
        _ if manual || item.discovery() || item.strength() < 3 => Tier::NameOnly,
        _ => Tier::Confirmed,
    }
}
fn needs_review(item: &Item, manual: bool) -> bool {
    tier(item, manual) != Tier::Confirmed
}
fn in_select_all(item: &Item, mode: Mode, manual: bool) -> bool {
    mode != Mode::Deep || tier(item, manual) != Tier::NameOnly
}
#[derive(Default)]
struct Selection {
    rows: Vec<(Item, bool)>,
}
impl Selection {
    fn replace(&mut self, items: Vec<Item>, keep: bool) {
        let previous = keep.then(|| {
            self.rows
                .iter()
                .filter(|(_, on)| *on)
                .map(|(i, _)| i.target())
                .collect::<HashSet<_>>()
        });
        self.rows = items
            .into_iter()
            .map(|item| {
                let selected = previous
                    .as_ref()
                    .map_or(item.auto, |set| set.contains(&item.target()));
                (item, selected)
            })
            .collect();
    }
    fn count(&self) -> usize {
        self.rows.iter().filter(|(_, sel)| *sel).count()
    }
    fn bulk_counts(&self, mode: Mode, manual: bool) -> (usize, usize) {
        let (mut selected, mut total) = (0, 0);
        for (item, on) in &self.rows {
            if in_select_all(item, mode, manual) {
                total += 1;
                selected += usize::from(*on);
            }
        }
        (selected, total)
    }
    fn toggle_all(&mut self, mode: Mode, manual: bool) {
        let (selected, total) = self.bulk_counts(mode, manual);
        for (item, on) in &mut self.rows {
            if in_select_all(item, mode, manual) {
                *on = selected < total;
            }
        }
    }
}
#[derive(PartialEq, Eq, Copy, Clone)]
enum Job {
    Reset,
    Restore,
    Forget,
    Close,
}
struct Work {
    kind: Job,
    done: usize,
    total: usize,
    path: String,
}
struct Outcome {
    kind: Job,
    report: Report,
}

pub struct State {
    pub window: Window,
    pub quitting: bool,
    mail: Mail,
    roots: Roots,
    settings: Settings,
    dark: bool,
    catalog: Arc<Vec<App>>,
    loaded: bool,
    loading: bool,
    query: String,
    visible: Vec<usize>,
    target: Option<App>,
    mode: Mode,
    choice: Selection,
    save: bool,
    generation: u64,
    cancel: Option<Arc<AtomicBool>>,
    drive_progress: Option<scan::DriveProgress>,
    show_issues: bool,
    scanned: bool,
    changes: Changes,
    dirty: bool,
    live: Live,
    history: bool,
    requested_backup: Option<String>,
    backups: Vec<Backup>,
    current: Option<usize>,
    history_loading: bool,
    history_error: Option<String>,
    modified: Option<SystemTime>,
    work: Option<Work>,
    outcome: Option<Outcome>,
}
impl State {
    pub fn new(window: Window, roots: Roots, tx: Sender<Answer>) -> Self {
        let settings = Settings::load(&roots);
        let mail = Mail {
            tx,
            hwnd: window.hwnd as usize,
        };
        Self {
            window,
            quitting: false,
            mail,
            roots,
            dark: settings.theme.dark(),
            settings,
            catalog: Arc::default(),
            loaded: false,
            loading: false,
            query: String::new(),
            visible: vec![],
            target: None,
            mode: Mode::Reset,
            choice: Selection::default(),
            save: true,
            generation: 0,
            cancel: None,
            drive_progress: None,
            show_issues: false,
            scanned: false,
            changes: Changes::new(),
            dirty: false,
            live: Live::default(),
            history: false,
            requested_backup: None,
            backups: vec![],
            current: None,
            history_loading: false,
            history_error: None,
            modified: None,
            work: None,
            outcome: None,
        }
    }
    pub fn start(&mut self) {
        self.load_catalog();
        self.draw();
        self.window.start()
    }
    fn lang(&self) -> Lang {
        self.settings.language
    }
    fn load_catalog(&mut self) {
        if self.loading {
            return;
        }
        self.loading = true;
        let mail = self.mail.clone();
        thread::spawn(move || mail.post(Answer::Catalog(catalog::installed())));
    }
    fn apply_catalog(&mut self, apps: Vec<App>) -> bool {
        self.loading = false;
        let first = !self.loaded;
        if !first && *self.catalog == apps {
            return false;
        }
        self.loaded = true;
        self.catalog = Arc::new(apps);
        self.filter();
        let mut selected = self.target.as_ref().and_then(|a| {
            if a.manual() {
                Some(a.clone())
            } else {
                self.catalog.iter().find(|new| new.id == a.id).cloned()
            }
        });
        if first {
            let mut args = std::env::args_os().skip(1);
            let option = args.next();
            let value = args.next().and_then(|a| a.into_string().ok());
            if option.as_deref() == Some("--backup".as_ref()) {
                self.requested_backup = value;
                self.tab(true);
            } else if option.as_deref() == Some("--select".as_ref())
                && let Some(arg) = value
            {
                self.mode = match args.next().as_deref().and_then(|arg| arg.to_str()) {
                    Some("--cache") => Mode::Cache,
                    Some("--deep") => Mode::Deep,
                    _ => Mode::Reset,
                };
                if let Some(term) = arg.strip_prefix("lookup:") {
                    selected = if Path::new(term).is_absolute() {
                        platform::dropped(Path::new(term), &self.catalog)
                    } else {
                        manual(term)
                    };
                    if let Some(a) = &selected {
                        self.set_query(&a.name)
                    }
                } else {
                    selected = self.catalog.iter().find(|a| a.id == arg).cloned()
                }
            }
        }
        if let Some(a) = &selected
            && !a.manual()
            && !self.visible.iter().any(|&i| self.catalog[i].id == a.id)
        {
            selected = None
        }
        if selected.is_none() {
            selected = self.single()
        }
        if !first && selected == self.target {
            if self.mode == Mode::Deep {
                self.check_processes(false);
                return true;
            }
            self.live.ready = false;
            self.dirty = true;
            if !self.history {
                self.generation += 1;
                self.cancel_scan();
                self.live.checking = false;
                self.inspect(self.scanned);
            }
        } else {
            self.select(selected)
        }
        true
    }
    fn filter(&mut self) {
        let q = self.query.to_lowercase();
        self.visible = self
            .catalog
            .iter()
            .enumerate()
            .filter_map(|(i, a)| a.filter(&q).then_some(i))
            .collect();
    }
    fn set_query(&mut self, s: &str) {
        self.query = s.to_owned();
        self.window.query(s);
        self.filter()
    }
    fn single(&self) -> Option<App> {
        (self.visible.len() == 1 && !self.query.trim().is_empty())
            .then(|| self.catalog[self.visible[0]].clone())
    }
    fn search(&mut self, q: String) {
        self.query = q;
        self.filter();
        if self.target.as_ref().is_some_and(|a| {
            if a.manual() {
                a.name.to_lowercase() == self.query.trim().to_lowercase()
            } else {
                self.visible.iter().any(|&i| self.catalog[i].id == a.id)
            }
        }) {
            return;
        }
        self.select(self.single())
    }
    fn cancel_scan(&mut self) {
        if let Some(token) = self.cancel.take() {
            token.store(true, Ordering::Relaxed)
        }
    }
    fn invalidate(&mut self) {
        self.generation += 1;
        self.cancel_scan();
        self.drive_progress = None;
        self.show_issues = false;
        self.live = Live::default();
        self.scanned = false;
        self.choice.rows.clear();
        self.dirty = false;
        self.changes.clear();
    }
    fn select(&mut self, app: Option<App>) {
        self.invalidate();
        self.target = app;
        if !self.history {
            self.outcome = None;
            self.inspect(false);
        }
    }
    fn inspect(&mut self, keep: bool) {
        let Some(app) = &self.target else { return };
        if self.history {
            return;
        }
        if self.cancel.is_some() {
            self.dirty = self.mode != Mode::Deep;
            return;
        }
        self.dirty = false;
        self.drive_progress = None;
        self.show_issues = false;
        let token = Arc::new(AtomicBool::new(false));
        self.cancel = Some(token.clone());
        let (app, apps, roots, mode, id, mail) = (
            app.clone(),
            self.catalog.clone(),
            self.roots.clone(),
            self.mode,
            self.generation,
            self.mail.clone(),
        );
        thread::spawn(move || {
            let (items, paths) =
                scan::scan_with_progress(&app, &apps, &roots, mode, &token, &|p| {
                    mail.post(Answer::DriveProgress(id, p))
                });
            if !token.load(Ordering::Relaxed) {
                mail.post(Answer::Scan(id, items, paths, keep))
            }
        });
        self.check_processes(false);
    }
    fn check_processes(&mut self, reuse: bool) {
        if self.history || self.live.checking {
            return;
        }
        let Some(app) = self.target.clone() else {
            return;
        };
        self.live.checking = true;
        let (apps, roots, id, mail) = (
            self.catalog.clone(),
            self.roots.clone(),
            self.generation,
            self.mail.clone(),
        );
        let prev = if reuse {
            self.live.rows.clone()
        } else {
            vec![]
        };
        thread::spawn(move || {
            mail.post(Answer::Running(
                id,
                process::running(&app, &apps, &roots, &prev),
            ))
        });
    }
    fn timestamp(&self) -> Option<SystemTime> {
        fs::metadata(backup::root(&self.roots))
            .and_then(|m| m.modified())
            .ok()
    }
    fn load_history(&mut self) {
        if self.history_loading {
            return;
        }
        self.history_loading = true;
        self.modified = self.timestamp();
        let (roots, mail) = (self.roots.clone(), self.mail.clone());
        thread::spawn(move || mail.post(Answer::History(backup::list(&roots))));
    }
    fn saved(&self) -> Option<&Backup> {
        self.current.and_then(|n| self.backups.get(n))
    }
    fn tab(&mut self, history: bool) {
        if self.history == history {
            return;
        }
        self.history = history;
        self.outcome = None;
        if history {
            self.cancel_scan();
            self.generation += 1;
            self.live.checking = false;
            self.load_history();
        } else if self.mode == Mode::Deep && self.scanned {
            self.check_processes(false)
        } else {
            self.inspect(self.scanned)
        }
    }
    fn refresh(&mut self, active: bool) {
        if !self.loaded || !self.window.visible() {
            return;
        }
        let (catalog, folders) = self.changes.take();
        if catalog || active {
            self.load_catalog()
        }
        if self.history {
            if active || self.modified != self.timestamp() {
                self.load_history()
            }
        } else if self.target.is_some() {
            self.dirty |= folders;
            if active
                || (!self.scanned && self.cancel.is_none())
                || (self.dirty && self.live.rows.is_empty())
            {
                self.inspect(self.scanned)
            } else {
                self.check_processes(!catalog)
            }
        }
    }
    pub fn receive(&mut self, ans: Answer) -> bool {
        match ans {
            Answer::Catalog(apps) => {
                if self.work.is_some() {
                    self.loading = false;
                    return false;
                }
                return self.apply_catalog(apps);
            }
            Answer::Scan(id, items, paths, keep) => {
                if id != self.generation || self.history || self.work.is_some() {
                    return false;
                }
                self.cancel = None;
                if keep
                    && !items.is_empty()
                    && self.choice.rows.is_empty()
                    && self
                        .outcome
                        .as_ref()
                        .is_some_and(|o| o.kind == Job::Reset && o.report.failed.is_empty())
                {
                    self.outcome = None;
                }
                self.choice.replace(items, keep);
                self.scanned = true;
                if self.mode != Mode::Deep {
                    self.changes.watch(&self.roots, &paths);
                }
                if self.dirty && self.live.rows.is_empty() {
                    self.inspect(true)
                }
            }
            Answer::DriveProgress(id, progress) => {
                if id != self.generation || self.cancel.is_none() || self.history {
                    return false;
                }
                self.drive_progress = Some(progress);
            }
            Answer::Running(id, result) => {
                if id != self.generation || self.work.is_some() {
                    return false;
                }
                let was_running = !self.live.rows.is_empty();
                if !self.live.update(result) {
                    return false;
                }
                if was_running && self.live.clear() && !self.history && self.mode != Mode::Deep {
                    self.inspect(self.scanned)
                }
            }
            Answer::CheckClose(force, result) => {
                self.work = None;
                self.live.update(result);
                if self.live.clear() {
                    self.inspect(self.scanned)
                } else if self.live.ready && self.live.force() == force {
                    self.confirm_close(force)
                }
            }
            Answer::History(result) => {
                self.history_loading = false;
                if self.work.is_some() {
                    return false;
                }
                let prev = self.saved().map(|b| b.folder.clone());
                self.history_error = None;
                self.backups = result.unwrap_or_else(|e| {
                    self.history_error = Some(e.to_string());
                    vec![]
                });
                self.current = if let Some(name) = self.requested_backup.take() {
                    self.backups
                        .iter()
                        .position(|b| scan::leaf(&b.folder) == name)
                } else {
                    prev.and_then(|p| self.backups.iter().position(|b| b.folder == p))
                        .or_else(|| (!self.backups.is_empty()).then_some(0))
                };
            }
            Answer::Progress(n, t, s) => {
                if let Some(w) = &mut self.work {
                    w.done = n;
                    w.total = t;
                    w.path = s
                }
            }
            Answer::Finished(result) => {
                let Some(work) = self.work.take() else {
                    return false;
                };
                match result {
                    Ok(report) => {
                        self.outcome = Some(Outcome {
                            kind: work.kind,
                            report,
                        })
                    }
                    Err(e) => self.error(&e),
                }
                if self.history {
                    self.load_history()
                } else {
                    self.invalidate();
                    self.inspect(false)
                }
            }
            Answer::Closed(result, asked) => {
                self.work = None;
                self.live.issue = result.err().map(|e| e.to_string());
                if self.live.issue.is_none() {
                    self.live.asked.extend(asked)
                }
                self.check_processes(false)
            }
        }
        true
    }
}
