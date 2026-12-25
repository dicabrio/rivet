//! The heart of the window: opening projects, reading them, and running one job at a time.

use crate::diff::Diff;
use crate::git::*;
use crate::hosting::Project;
use crate::settings::*;
use crate::state::*;
use crate::ui;
use egui::Context;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type Done = Box<dyn FnOnce(&mut App) + Send>;

pub struct Ctl {
    pub cancel: Arc<AtomicBool>,
    pub line: Arc<Mutex<String>>,
    ctx: Context,
}

impl Ctl {
    /// Runs one Git command while showing its progress; it can be cancelled.
    pub fn run(&self, g: &Git, args: &[&str]) -> Res<String> {
        let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        g.stream(&a, &self.cancel, &mut |l| {
            *self.line.lock().unwrap() = l;
            self.ctx.request_repaint();
        })
    }
}

type Work = Box<dyn FnOnce(&Git, &Ctl) -> Res<String> + Send>;
/// Gets the result; answers true when it dealt with a failure itself.
pub type After = Box<dyn FnOnce(&mut App, &Res<String>) -> bool + Send>;

struct Op {
    label: String,
    git: Git,
    work: Work,
    after: Option<After>,
    quiet: bool,
}

pub struct Running {
    pub label: String,
    pub cancel: Arc<AtomicBool>,
    pub line: Arc<Mutex<String>>,
}

pub struct Activity {
    pub label: String,
    pub at: i64,
    pub ok: bool,
    pub text: String,
}

#[derive(Default)]
pub struct Services {
    pub token: Option<Option<String>>,
    pub loading: bool,
    pub list: Vec<Project>,
    pub error: Option<String>,
    pub asked: bool,
}

pub struct Palette {
    pub text: String,
    pub sel: usize,
    pub actions: bool,
    pub fresh: bool,
}

pub struct App {
    pub ctx: Context,
    pub store: Store,
    pub tx: Sender<Done>,
    rx: Receiver<Done>,
    pub mode: Mode,
    pub repo: Option<Repo>,
    pub form: Option<Form>,
    pub palette: Option<Palette>,
    pub prefs: Option<usize>,
    pub identity: Option<(String, String)>,
    pub show_activity: bool,
    pub activity: Vec<Activity>,
    pub running: Option<Running>,
    queue: VecDeque<Op>,
    pub toast: Option<(String, Instant)>,
    pub services: Services,
    pub heads: HashMap<String, String>,
    pub repo_filter: String,
    pub repo_sel: Option<String>,
    pub git_version: String,
    /// A newer Rivet that can be downloaded.
    pub update: Option<String>,
    update_asked: Option<Instant>,
    pub focus_find: bool,
    drafts: HashMap<String, (String, String)>,
    /// Taking a picture: no network, nothing saved.
    pub still: bool,
    next_id: u64,
    focused: bool,
    /// Background answers that are still on their way.
    waiting: std::cell::Cell<usize>,
}

impl App {
    pub fn new(ctx: Context, still: bool) -> Self {
        let (tx, rx) = channel();
        let store = Store::load(!still);
        ui::install(&ctx);
        let mut a = App {
            ctx,
            store,
            tx,
            rx,
            mode: Mode::Repos,
            repo: None,
            form: None,
            palette: None,
            prefs: None,
            identity: None,
            show_activity: false,
            activity: vec![],
            running: None,
            queue: VecDeque::new(),
            toast: None,
            services: Services::default(),
            heads: HashMap::new(),
            repo_filter: String::new(),
            repo_sel: None,
            git_version: String::new(),
            update: None,
            update_asked: None,
            focus_find: false,
            drafts: HashMap::new(),
            still,
            next_id: 1,
            focused: true,
            waiting: Default::default(),
        };
        a.apply_theme();
        a.git_version = a.plain_git().text(&["--version"]).unwrap_or_default();
        a.read_heads();
        a
    }

    pub fn apply_theme(&self) {
        self.ctx.set_theme(match self.store.settings.theme {
            Look::System => egui::ThemePreference::System,
            Look::Light => egui::ThemePreference::Light,
            Look::Dark => egui::ThemePreference::Dark,
        });
    }

    /// Git outside any project, for cloning and for the person's own name.
    pub fn plain_git(&self) -> Git {
        let h = home();
        Git::new(find_git(&self.store.settings.git_path), if h.is_dir() { h } else { PathBuf::from("/") })
    }

    /// Runs something off the window's thread; what it gives back is done in the window afterwards.
    pub fn spawn(&self, f: impl FnOnce() -> Done + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        self.waiting.set(self.waiting.get() + 1);
        std::thread::spawn(move || {
            let done = f();
            let _ = tx.send(Box::new(move |a| {
                a.waiting.set(a.waiting.get().saturating_sub(1));
                done(a)
            }));
            ctx.request_repaint();
        });
    }

    /// Same, for the open project. Answers for a project that was closed meanwhile are dropped.
    pub fn spawn_repo<T: Send + 'static>(&self, f: impl FnOnce(&Git) -> T + Send + 'static, then: impl FnOnce(&mut App, T) + Send + 'static) {
        let Some(r) = &self.repo else { return };
        let (g, id) = (r.git.clone(), r.id);
        self.spawn(move || {
            let v = f(&g);
            Box::new(move |a: &mut App| {
                if a.repo.as_ref().is_some_and(|r| r.id == id) {
                    then(a, v)
                }
            })
        });
    }

    pub fn tick(&mut self) {
        while let Ok(f) = self.rx.try_recv() {
            f(self);
        }
        if self.toast.as_ref().is_some_and(|t| t.1.elapsed() > Duration::from_secs(4)) {
            self.toast = None;
        }
        if self.still {
            return;
        }
        let focused = self.ctx.input(|i| i.focused);
        let came_back = focused && !self.focused;
        self.focused = focused;
        if came_back {
            self.refresh(true);
        }
        if self.update_asked.is_none_or(|t| t.elapsed() > Duration::from_secs(3600)) {
            self.update_asked = Some(Instant::now());
            self.look_for_update();
        }
        let every = self.store.settings.auto_fetch_secs;
        let Some(r) = &self.repo else { return };
        if r.loaded && !r.refs.remotes.is_empty() && every > 0 && r.fetched.elapsed().as_secs() >= every && self.running.is_none() {
            self.fetch(true);
        }
        let pull_every = self.store.settings.pull_refresh_secs.max(60);
        let Some(r) = &self.repo else { return };
        if self.mode == Mode::Repo && r.view == View::Pulls && !r.pulls.loading && r.pulls.at.is_some_and(|t| t.elapsed().as_secs() > pull_every) {
            self.load_pulls();
        }
        let Some(r) = &self.repo else { return };
        // A light look now and then, slower in big projects.
        let wait = Duration::from_secs(3).max(r.poll_cost * 12);
        if focused && !r.polling && self.running.is_none() && r.polled.elapsed() > wait {
            self.refresh(false);
        }
        self.ctx.request_repaint_after(if focused { wait } else { Duration::from_secs(30) });
    }

    /// Quiet when it fails: being offline is no reason to bother anyone, and it asks again in an hour.
    fn look_for_update(&self) {
        self.spawn(|| {
            let found = crate::hosting::new_version();
            Box::new(move |a| {
                if let Ok(v) = found {
                    a.update = v;
                }
            })
        });
    }

    pub fn say(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
        self.ctx.request_repaint_after(Duration::from_millis(4100));
    }

    pub fn message(&mut self, title: &str, text: &str, detail: &str) {
        let mut f = Form::new(title, text, "OK", vec![], |_, _| {});
        f.detail = detail.trim().to_string();
        f.cancel = false;
        self.form = Some(f);
    }

    // ------------------------------------------------------------ projects

    pub fn read_heads(&mut self) {
        let paths: Vec<String> = self.store.bookmarks.iter().map(|b| b.path.clone()).collect();
        self.spawn(move || {
            let mut m = HashMap::new();
            for p in paths {
                let mut gd = Path::new(&p).join(".git");
                if let Ok(s) = std::fs::read_to_string(&gd) {
                    if let Some(x) = s.trim().strip_prefix("gitdir: ") {
                        gd = Path::new(&p).join(x);
                    }
                }
                let text = match std::fs::read_to_string(gd.join("HEAD")) {
                    Ok(h) => h.trim().strip_prefix("ref: refs/heads/").map(|s| s.to_string()).unwrap_or_else(|| h.trim().chars().take(8).collect()),
                    Err(_) => "?".to_string(),
                };
                m.insert(p, text);
            }
            Box::new(move |a| a.heads = m)
        });
    }

    pub fn open_repo(&mut self, path: &str) {
        if self.repo.as_ref().is_some_and(|r| r.path == path) {
            self.mode = Mode::Repo;
            self.refresh(true);
            return;
        }
        let bin = find_git(&self.store.settings.git_path);
        if !Path::new(path).is_dir() {
            self.message("Project not found", "This folder isn't there any more. It may have been moved or renamed.", path);
            return;
        }
        let top = match Git::new(bin.clone(), path).text(&["rev-parse", "--show-toplevel"]) {
            Ok(t) if !t.is_empty() => t,
            Err(e) if e.contains("not a git repository") => {
                let p = path.to_string();
                let t = format!("\"{path}\" isn't a Git project yet. Rivet can start one in this folder; your files stay as they are.");
                self.form = Some(Form::new("Start a Git project here?", &t, "Start Project", vec![], move |a, _| a.init_repo(&p)));
                return;
            }
            Err(e) if !e.contains("must be run in a work tree") => {
                self.message("Can't open this folder", &explain(&e), &e);
                return;
            }
            _ => {
                self.message("Can't open this folder", "This is a Git project without files of its own (a \"bare\" one).", "");
                return;
            }
        };
        self.close_repo();
        if self.store.bookmark(&top).is_none() {
            let name = Path::new(&top).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| top.clone());
            self.store.bookmarks.push(Bookmark { name, path: top.clone(), ..Default::default() });
            self.store.bookmarks.sort_by_key(|b| b.name.to_lowercase());
        }
        let name = self.store.bookmark(&top).map(|b| b.name.clone()).unwrap_or_default();
        self.store.last = Some(top.clone());
        self.store.save();
        let draft = self.drafts.get(&top).cloned().unwrap_or_default();
        self.repo = Some(Repo::new(self.next_id, Git::new(bin, &top), name, top, draft, self.store.settings.commit_count));
        self.next_id += 1;
        self.mode = Mode::Repo;
        self.refresh(true);
        self.read_heads();
    }

    pub fn close_repo(&mut self) {
        if let Some(r) = self.repo.take() {
            // A message that was being written is still there when the project is opened again.
            self.drafts.insert(r.path, (r.subject, r.body));
        }
        self.store.last = None;
        self.store.save();
        self.mode = Mode::Repos;
    }

    pub fn init_repo(&mut self, path: &str) {
        let g = Git::new(find_git(&self.store.settings.git_path), path);
        let r = if g.text(&["config", "init.defaultBranch"]).is_ok() { g.write(&["init"]) } else { g.write(&["init", "-b", "main"]) };
        match r {
            Ok(_) => self.open_repo(path),
            Err(e) => self.message("The project could not be started", &explain(&e), &e),
        }
    }

    pub fn practice(&mut self) {
        let base = dir().join("Practice");
        let bin = find_git(&self.store.settings.git_path);
        self.say("Making a practice project…");
        self.spawn(move || {
            let r = make_practice(&bin, &base);
            Box::new(move |a| match r {
                Ok(p) => a.open_repo(&p.to_string_lossy()),
                Err(e) => a.message("The practice project could not be made", &explain(&e), &e),
            })
        });
    }

    // ------------------------------------------------------------ reading

    pub fn refresh(&mut self, full: bool) {
        let Some(r) = &mut self.repo else { return };
        r.polling = true;
        r.polled = Instant::now();
        self.spawn_repo(
            move |g| {
                let t = Instant::now();
                (g.status(), t.elapsed())
            },
            move |a, (st, cost)| a.got_status(st, cost, full),
        );
        if full {
            self.load_rest();
        }
    }

    fn got_status(&mut self, st: Res<Status>, cost: Duration, full: bool) {
        let Some(r) = &mut self.repo else { return };
        r.polling = false;
        r.polled = Instant::now();
        r.poll_cost = cost;
        let st = match st {
            Ok(s) => s,
            Err(e) => {
                self.close_repo();
                self.message("This project can't be read", &explain(&e), &e);
                return;
            }
        };
        let first = !r.loaded;
        r.loaded = true;
        let place = |s: &Status| (s.oid.clone(), s.branch.clone(), s.ahead, s.behind);
        let moved = place(&st) != place(&r.status);
        r.status = st;
        let files = &r.status.files;
        r.sel.retain(|p| files.iter().any(|f| f.path == *p));
        if r.status.op.is_none() {
            r.merge_msg_seen = false;
        } else if !r.merge_msg_seen {
            r.merge_msg_seen = true;
            if r.subject.is_empty() && r.body.is_empty() {
                (r.subject, r.body) = r.git.prepared_message().unwrap_or_default();
            }
        }
        let gone = r.cur.as_ref().is_none_or(|c| !files.iter().any(|f| f.path == *c));
        if gone && (first || r.cur.is_some()) {
            if let Some(f) = files.first() {
                r.cur = Some(f.path.clone());
                r.sel = [f.path.clone()].into();
            }
        }
        if moved && !full && !first {
            self.load_rest();
        }
        self.load_change();
    }

    fn load_rest(&mut self) {
        let count = self.store.settings.reflog_count;
        self.spawn_repo(
            move |g| {
                let who = |k: &str| g.text(&["config", k]).unwrap_or_default();
                (g.refs(), g.stashes(), g.reflog(count), (who("user.name"), who("user.email")))
            },
            move |a, (refs, stashes, reflog, user)| {
                let Some(r) = &mut a.repo else { return };
                if let Ok(x) = refs {
                    r.refs = x;
                }
                if let Ok(x) = stashes {
                    r.stashes = x;
                }
                if let Ok(x) = reflog {
                    r.reflog = x;
                }
                r.user = user;
                // Leave a branch or tag that no longer exists.
                if let View::History(Some(rev)) = &r.view {
                    let gone = rev.strip_prefix("refs/heads/").is_some_and(|n| r.local(n).is_none())
                        || rev.strip_prefix("refs/tags/").is_some_and(|n| !r.refs.tags.iter().any(|b| b.name == n));
                    if gone {
                        r.view = View::History(Some("HEAD".into()));
                    }
                }
                a.auto_archive();
                a.load_view();
            },
        );
    }

    fn auto_archive(&mut self) {
        let s = self.store.settings.clone();
        let Some(r) = self.repo.as_ref().filter(|_| s.auto_archive) else { return };
        let now = chrono::Local::now();
        let old: Vec<String> = r.refs.locals.iter().filter(|b| b.merged && !b.head && is_stale(b.time, now, s.stale_months)).map(|b| b.name.clone()).collect();
        let path = r.path.clone();
        let Some(b) = self.store.bookmark(&path) else { return };
        let fresh: Vec<String> = old.into_iter().filter(|o| !b.archived.contains(o) && !b.pinned.contains(o)).collect();
        if !fresh.is_empty() {
            b.archived.extend(fresh);
            self.store.save();
        }
    }

    pub fn go(&mut self, v: View) {
        let count = self.store.settings.commit_count;
        let Some(r) = &mut self.repo else { return };
        self.mode = Mode::Repo;
        if r.view != v {
            let old = std::mem::replace(&mut r.view, v);
            r.back.push(old);
            r.fwd.clear();
            r.log_count = count;
        }
        self.load_view();
    }

    pub fn step(&mut self, back: bool) {
        let Some(r) = &mut self.repo else { return };
        let (from, to) = if back { (&mut r.back, &mut r.fwd) } else { (&mut r.fwd, &mut r.back) };
        if let Some(v) = from.pop() {
            to.push(std::mem::replace(&mut r.view, v));
            self.mode = Mode::Repo;
            self.load_view();
        }
    }

    pub fn load_view(&mut self) {
        let still = self.still;
        let Some(r) = &mut self.repo else { return };
        match r.view.clone() {
            View::Working => self.load_change(),
            View::History(_) | View::FileHistory(..) => self.load_log(),
            View::Stashes => {
                if !r.stashes.iter().any(|s| Some(&s.hash) == r.stash.as_ref()) {
                    r.stash = r.stashes.first().map(|s| s.hash.clone());
                }
                if let Some(h) = r.stash.clone() {
                    self.load_detail(format!("s:{h}"), move |g, n, _| g.stash_files(&h, n));
                }
            }
            View::Compare(a, b) => self.load_detail(format!("r:{a}:{b}"), move |g, n, _| g.range_files(&a, &b, n)),
            View::Blame(rev, path) => {
                let key = format!("{rev:?}:{path}");
                if r.blame.as_ref().is_none_or(|b| b.0 != key) {
                    r.blame = None;
                }
                self.spawn_repo(
                    move |g| g.blame(rev.as_deref(), &path),
                    move |a, v| {
                        if let Some(r) = &mut a.repo {
                            r.blame = Some((key, v));
                        }
                    },
                );
            }
            View::Reflog => {
                if let Some(h) = r.commit.clone().or_else(|| r.reflog.first().map(|x| x.hash.clone())) {
                    self.pick_commit(&h);
                }
            }
            View::Pulls => {
                if !r.pulls.asked && !still {
                    self.load_pulls();
                }
            }
            View::Review | View::Settings => {}
        }
    }

    fn load_detail(&mut self, key: String, f: impl FnOnce(&Git, usize, bool) -> Res<Vec<FileDiff>> + Send + 'static) {
        let s = &self.store.settings;
        let (n, w) = (s.diff_context, s.ignore_whitespace);
        let Some(r) = &mut self.repo else { return };
        r.detail.wait(key.clone());
        self.spawn_repo(
            move |g| f(g, n, w),
            move |a, v| {
                if let Some(r) = a.repo.as_mut().filter(|r| r.detail.key == key) {
                    r.detail.set(key, v, false);
                }
            },
        );
    }

    pub fn load_change(&mut self) {
        let (n, w) = (self.store.settings.diff_context, self.store.settings.ignore_whitespace);
        let Some(r) = &mut self.repo else { return };
        let Some(f) = r.cur.as_ref().and_then(|c| r.status.files.iter().find(|f| f.path == *c)).cloned() else {
            r.cur = None;
            r.change = Diff::default();
            return;
        };
        match f.staged() {
            Staged::Yes => r.staged_side = true,
            Staged::No => r.staged_side = false,
            Staged::Partly => {}
        }
        let side = r.staged_side;
        let key = format!("w:{}:{side}", f.path);
        r.change.wait(key.clone());
        self.spawn_repo(
            move |g| g.file_diff(&f, side, n, w).map(|d| vec![d]),
            move |a, v| {
                if let Some(r) = a.repo.as_mut().filter(|r| r.change.key == key) {
                    r.change.set(key, v, true);
                }
            },
        );
    }

    pub fn load_log(&mut self) {
        let Some(r) = &mut self.repo else { return };
        let mut q = LogQuery { count: r.log_count, ..Default::default() };
        match &r.view {
            View::History(rev) => q.rev = rev.clone(),
            View::FileHistory(rev, f) => {
                q.rev = Some(rev.clone().unwrap_or_else(|| "HEAD".into()));
                q.file = f.clone();
            }
            _ => return,
        }
        let find = r.find.trim().to_string();
        match r.find_in {
            0 => q.message = find.clone(),
            1 => q.author = find.clone(),
            _ if !find.is_empty() && q.file.is_empty() => q.file = find.clone(),
            _ => {}
        }
        let place = format!("{:?}{:?}{}{find}", q.rev, q.file, r.find_in);
        if place != r.log_key {
            r.log.clear();
            r.graph.clear();
            r.log_key = place.clone();
            r.log_more = false;
            r.log_error = None;
            r.commit = None;
            r.picked = None;
        }
        if r.loaded && r.status.oid.is_none() && q.rev.as_deref() == Some("HEAD") {
            return;
        }
        r.log_loading = true;
        self.spawn_repo(
            move |g| {
                let v = g.log(&q);
                let graph = v.as_ref().ok().filter(|_| !q.filtered()).map(|v| layout_graph(&v.0)).unwrap_or_default();
                (v, graph)
            },
            move |a, (v, graph)| {
                let Some(r) = a.repo.as_mut().filter(|r| r.log_key == place) else { return };
                r.log_loading = false;
                match v {
                    Ok((v, more)) => {
                        (r.log, r.graph, r.log_more, r.log_error) = (v, graph, more, None);
                        let keep = r.commit.clone().filter(|h| r.log.iter().any(|c| c.hash == *h));
                        if let Some(h) = keep.or_else(|| r.log.first().map(|c| c.hash.clone())) {
                            a.pick_commit(&h);
                        }
                    }
                    Err(e) => {
                        r.log.clear();
                        r.graph.clear();
                        r.log_error = Some(e);
                    }
                }
            },
        );
    }

    pub fn pick_commit(&mut self, hash: &str) {
        let h = hash.to_string();
        let Some(r) = &mut self.repo else { return };
        r.commit = Some(h.clone());
        if let Some(c) = r.log.iter().find(|c| c.hash == h) {
            r.picked = Some(c.clone());
        } else if r.picked.as_ref().is_none_or(|p| p.hash != h) {
            r.picked = None;
            let h2 = h.clone();
            self.spawn_repo(
                move |g| g.commit_info(&h2),
                |a, c| {
                    if let (Some(r), Ok(c)) = (&mut a.repo, c) {
                        if r.commit.as_ref() == Some(&c.hash) {
                            r.picked = Some(c);
                        }
                    }
                },
            );
        }
        // A commit never changes, so what is already on screen is still right.
        let s = &self.store.settings;
        let key = format!("c:{h}:{}:{}", s.diff_context, s.ignore_whitespace);
        if self.repo.as_ref().is_some_and(|r| r.detail.key == key && !r.detail.loading && r.detail.error.is_none()) {
            return;
        }
        self.load_detail(key, move |g, n, w| g.commit_files(&h, n, w));
    }

    // ------------------------------------------------------------ jobs

    /// Lines up one job for Git; jobs run one after another.
    pub fn op(&mut self, label: &str, quiet: bool, work: impl FnOnce(&Git, &Ctl) -> Res<String> + Send + 'static, after: Option<After>) {
        let git = self.repo.as_ref().map(|r| r.git.clone()).unwrap_or_else(|| self.plain_git());
        self.queue.push_back(Op { label: label.into(), git, work: Box::new(work), after, quiet });
        self.next_op();
    }

    /// One Git command as a job.
    pub fn cmd(&mut self, label: &str, args: &[&str]) {
        let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        self.op(label, false, move |g, c| c.run(g, &a.iter().map(|s| s.as_str()).collect::<Vec<_>>()), None);
    }

    fn next_op(&mut self) {
        if self.running.is_some() {
            return;
        }
        let Some(o) = self.queue.pop_front() else { return };
        let ctl = Ctl { cancel: Arc::new(AtomicBool::new(false)), line: Arc::new(Mutex::new(String::new())), ctx: self.ctx.clone() };
        self.running = Some(Running { label: o.label.clone(), cancel: ctl.cancel.clone(), line: ctl.line.clone() });
        self.spawn(move || {
            let res = (o.work)(&o.git, &ctl);
            Box::new(move |a| {
                a.running = None;
                let text = match &res {
                    Ok(_) => "Done".to_string(),
                    Err(e) => e.clone(),
                };
                a.activity.insert(0, Activity { label: o.label.clone(), at: chrono::Utc::now().timestamp(), ok: res.is_ok(), text });
                a.activity.truncate(200);
                let handled = o.after.map(|f| f(a, &res)).unwrap_or(false);
                if let Err(e) = &res {
                    a.queue.clear();
                    if !handled && !o.quiet && e != "Cancelled." {
                        a.problem(&o.label, e);
                    }
                }
                a.refresh(true);
                a.next_op();
            })
        });
    }

    /// Nothing is being read or changed right now.
    pub fn idle(&self) -> bool {
        self.waiting.get() == 0 && self.queue.is_empty()
    }

    pub fn cancel(&mut self) {
        self.queue.clear();
        if let Some(r) = &self.running {
            r.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub fn problem(&mut self, label: &str, e: &str) {
        let plain = explain(e);
        if plain.starts_with("Both sides changed") {
            self.go(View::Working);
            self.message("Some files need your decision", &plain, "");
            return;
        }
        if plain.starts_with("Git wants to know who") {
            self.prefs = Some(1);
        }
        self.message(&format!("{label} didn't work"), &plain, e);
    }
}
