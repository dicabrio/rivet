//! What the window knows: the open project, dialogs, commands and plain-word explanations.

use crate::app::App;
use crate::diff::Diff;
use crate::git::*;
use crate::hosting::{Pull, Talk};
use std::collections::{BTreeSet, HashSet};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Services,
    Repos,
    Repo,
}

#[derive(Clone, PartialEq, Debug)]
pub enum View {
    Working,
    /// None shows every branch at once.
    History(Option<String>),
    FileHistory(Option<String>, String),
    Compare(String, String),
    Blame(Option<String>, String),
    Stashes,
    Pulls,
    Review,
    Reflog,
    Settings,
}

/// "refs/heads/feature/x" as people say it.
pub fn nice(rev: &str) -> String {
    for p in ["refs/heads/", "refs/remotes/", "refs/tags/"] {
        if let Some(s) = rev.strip_prefix(p) {
            return s.to_string();
        }
    }
    if rev.len() == 40 && rev.chars().all(|c| c.is_ascii_hexdigit()) {
        return rev[..8].to_string();
    }
    rev.to_string()
}

#[derive(Default)]
pub struct PullState {
    pub asked: bool,
    pub loading: bool,
    pub list: Vec<Pull>,
    pub error: Option<String>,
    pub which: usize,
    pub sel: Option<u64>,
    pub detail: Option<(Pull, Vec<Talk>)>,
    pub at: Option<Instant>,
}

pub struct Repo {
    pub id: u64,
    pub git: Git,
    pub name: String,
    pub path: String,
    pub loaded: bool,
    pub status: Status,
    pub refs: Refs,
    pub stashes: Vec<Stash>,
    pub reflog: Vec<RefLogItem>,
    pub reflog_at: Option<usize>,
    pub user: (String, String),
    pub view: View,
    pub back: Vec<View>,
    pub fwd: Vec<View>,
    // Working copy
    pub sel: BTreeSet<String>,
    pub anchor: Option<String>,
    pub cur: Option<String>,
    pub staged_side: bool,
    pub filter: String,
    pub change: Diff,
    pub subject: String,
    pub body: String,
    pub amend: bool,
    pub signoff: bool,
    pub skip_hooks: bool,
    pub merge_msg_seen: bool,
    // History
    pub log: Vec<Commit>,
    pub graph: Vec<GraphRow>,
    pub log_more: bool,
    pub log_count: usize,
    pub log_key: String,
    pub log_loading: bool,
    pub log_error: Option<String>,
    pub find: String,
    pub find_in: usize,
    pub commit: Option<String>,
    pub picked: Option<Commit>,
    pub stash: Option<String>,
    pub detail: Diff,
    pub blame: Option<(String, Res<Vec<BlameLine>>)>,
    pub folded: HashSet<String>,
    pub review: HashSet<String>,
    pub review_tab: usize,
    pub pulls: PullState,
    pub fetched: Instant,
    pub polled: Instant,
    pub polling: bool,
    pub poll_cost: Duration,
}

impl Repo {
    pub fn new(id: u64, git: Git, name: String, path: String, draft: (String, String), log_count: usize) -> Self {
        let now = Instant::now();
        Repo {
            id,
            git,
            name,
            path,
            loaded: false,
            status: Status::default(),
            refs: Refs::default(),
            stashes: vec![],
            reflog: vec![],
            reflog_at: None,
            user: Default::default(),
            view: View::Working,
            back: vec![],
            fwd: vec![],
            sel: BTreeSet::new(),
            anchor: None,
            cur: None,
            staged_side: false,
            filter: String::new(),
            change: Diff::default(),
            subject: draft.0,
            body: draft.1,
            amend: false,
            signoff: false,
            skip_hooks: false,
            merge_msg_seen: false,
            log: vec![],
            graph: vec![],
            log_more: false,
            log_count,
            log_key: String::new(),
            log_loading: false,
            log_error: None,
            find: String::new(),
            find_in: 0,
            commit: None,
            picked: None,
            stash: None,
            detail: Diff::with_headers(),
            blame: None,
            folded: HashSet::new(),
            review: HashSet::new(),
            review_tab: 0,
            pulls: PullState::default(),
            fetched: now,
            polled: now,
            polling: false,
            poll_cost: Duration::ZERO,
        }
    }
    pub fn slug(&self) -> Option<(String, String)> {
        let first = self.refs.remotes.iter().filter(|r| r.0 == "origin");
        first.chain(self.refs.remotes.iter()).find_map(|r| github_slug(&r.1))
    }
    pub fn head_label(&self) -> String {
        match (&self.status.branch, &self.status.oid) {
            (Some(b), _) => b.clone(),
            (None, Some(o)) => nice(o),
            _ => String::new(),
        }
    }
    pub fn local(&self, name: &str) -> Option<&Branch> {
        self.refs.locals.iter().find(|b| b.name == name)
    }
    /// The other worktree in which this branch is checked out. Git allows a branch in only one at a time.
    pub fn elsewhere(&self, branch: &str) -> Option<&Worktree> {
        self.refs.worktrees.iter().find(|w| !w.here && w.branch.as_deref() == Some(branch))
    }
    pub fn head_branch(&self) -> Option<&Branch> {
        self.status.branch.as_ref().and_then(|b| self.local(b))
    }
    pub fn selected_files(&self) -> Vec<FileEntry> {
        self.status.files.iter().filter(|f| self.sel.contains(&f.path)).cloned().collect()
    }
}

// ---------------------------------------------------------------- dialogs

pub enum Field {
    Text { key: &'static str, label: String, value: String, hint: String, secret: bool },
    Area { key: &'static str, label: String, value: String },
    Choice { key: &'static str, label: String, options: Vec<String>, sel: usize },
    Check { key: &'static str, label: String, on: bool },
    Folder { key: &'static str, label: String, value: String },
}

pub struct Values(pub Vec<Field>);

impl Values {
    pub fn text(&self, k: &str) -> String {
        for f in &self.0 {
            match f {
                Field::Text { key, value, .. } | Field::Area { key, value, .. } | Field::Folder { key, value, .. } if *key == k => return value.trim().to_string(),
                Field::Choice { key, options, sel, .. } if *key == k => return options.get(*sel).cloned().unwrap_or_default(),
                _ => {}
            }
        }
        String::new()
    }
    pub fn pick(&self, k: &str) -> usize {
        self.0.iter().find_map(|f| if let Field::Choice { key, sel, .. } = f { (*key == k).then_some(*sel) } else { None }).unwrap_or(0)
    }
    pub fn on(&self, k: &str) -> bool {
        self.0.iter().any(|f| matches!(f, Field::Check { key, on: true, .. } if *key == k))
    }
}

type Check = Box<dyn Fn(&Values) -> Option<String>>;
type Submit = Box<dyn FnOnce(&mut App, Values)>;

pub struct Form {
    pub title: String,
    pub text: String,
    pub detail: String,
    pub values: Values,
    pub ok: String,
    pub danger: bool,
    pub cancel: bool,
    pub check: Option<Check>,
    pub submit: Option<Submit>,
    pub fresh: bool,
    /// Turn what is typed as a name into one Git accepts.
    pub clean: bool,
}

pub fn text(key: &'static str, label: &str, value: &str, hint: &str) -> Field {
    Field::Text { key, label: label.into(), value: value.into(), hint: hint.into(), secret: false }
}
pub fn check(key: &'static str, label: &str, on: bool) -> Field {
    Field::Check { key, label: label.into(), on }
}
pub fn choice(key: &'static str, label: &str, options: Vec<String>, now: &str) -> Field {
    let sel = options.iter().position(|o| o == now).unwrap_or(0);
    Field::Choice { key, label: label.into(), options, sel }
}

impl Form {
    pub fn new(title: &str, text: &str, ok: &str, fields: Vec<Field>, submit: impl FnOnce(&mut App, Values) + 'static) -> Self {
        Form {
            title: title.into(),
            text: text.into(),
            detail: String::new(),
            values: Values(fields),
            ok: ok.into(),
            danger: false,
            cancel: true,
            check: None,
            submit: Some(Box::new(submit)),
            fresh: true,
            clean: false,
        }
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub fn check(mut self, f: impl Fn(&Values) -> Option<String> + 'static) -> Self {
        self.check = Some(Box::new(f));
        self
    }
    pub fn clean(mut self, on: bool) -> Self {
        self.clean = on;
        self
    }
}

// ---------------------------------------------------------------- commands

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Repos,
    Services,
    OpenRepo,
    CreateRepo,
    Clone,
    Practice,
    CloseRepo,
    Preferences,
    QuickOpen,
    QuickActions,
    Find,
    Working,
    History,
    Stashes,
    Pulls,
    Review,
    Reflog,
    HeadBranch,
    AllBranches,
    Back,
    Forward,
    Refresh,
    Activity,
    Fetch,
    Pull,
    QuickPull,
    Push,
    QuickPush,
    ForcePush,
    Sync,
    AddRemote,
    NewBranch,
    NewWorktree,
    NewTag,
    CreatePull,
    Checkout,
    Merge,
    Rebase,
    Compare,
    Reset,
    UndoCommit,
    ApplyPatch,
    Export,
    SaveStash,
    ApplyStash,
    Snapshot,
    Commit,
    StageAll,
    UnstageAll,
    Discard,
    DiscardAll,
    DiffTool,
    Terminal,
    Reveal,
}

pub type MenuRow = Option<(Action, &'static str, &'static str)>;

/// Every command with its shortcut, in the order the menus show them.
pub fn menus() -> Vec<(&'static str, Vec<MenuRow>)> {
    use Action::*;
    let file = vec![
        Some((OpenRepo, "Open…", "cmd+O")),
        Some((Clone, "Clone…", "ctrl+cmd+C")),
        Some((CreateRepo, "New Project…", "")),
        Some((Practice, "Create a Practice Project", "")),
        None,
        Some((QuickOpen, "Open Quickly…", "shift+cmd+O")),
        Some((QuickActions, "Quick Actions…", "shift+cmd+A")),
        None,
        Some((CloseRepo, "Close Project", "")),
    ];
    let view = vec![
        Some((Repos, "Projects", "ctrl+cmd+R")),
        Some((Services, "Services", "ctrl+cmd+S")),
        None,
        Some((Working, "Working Copy", "cmd+1")),
        Some((History, "History", "cmd+2")),
        Some((Stashes, "Stashes", "cmd+3")),
        Some((Pulls, "Pull Requests", "cmd+4")),
        Some((Review, "Branches Review", "cmd+5")),
        Some((Reflog, "Reflog", "cmd+6")),
        Some((HeadBranch, "HEAD Branch", "cmd+0")),
        Some((AllBranches, "All Branches", "")),
        None,
        Some((Back, "Back", "cmd+[")),
        Some((Forward, "Forward", "cmd+]")),
        Some((Refresh, "Refresh", "cmd+R")),
        Some((Find, "Search", "cmd+F")),
        Some((Activity, "Activity", "ctrl+cmd+0")),
    ];
    let repository = vec![
        Some((Fetch, "Fetch", "shift+cmd+F")),
        Some((Pull, "Pull…", "shift+cmd+P")),
        Some((QuickPull, "Quick Pull", "alt+shift+cmd+P")),
        Some((Sync, "Sync (Pull, then Push)", "shift+cmd+Y")),
        Some((Push, "Push HEAD…", "shift+cmd+U")),
        Some((QuickPush, "Quick Push", "alt+shift+cmd+U")),
        Some((ForcePush, "Force Push with Lease…", "ctrl+cmd+U")),
        None,
        Some((NewBranch, "New Branch…", "cmd+B")),
        Some((NewWorktree, "New Worktree…", "")),
        Some((NewTag, "New Tag…", "shift+cmd+T")),
        Some((AddRemote, "Add New Remote…", "")),
        Some((CreatePull, "Create Pull Request…", "ctrl+cmd+P")),
        None,
        Some((Checkout, "Checkout Revision…", "shift+cmd+B")),
        Some((Merge, "Merge…", "shift+cmd+M")),
        Some((Rebase, "Rebase…", "shift+cmd+R")),
        Some((Compare, "Compare Revisions…", "")),
        Some((Reset, "Reset HEAD to Revision…", "")),
        Some((UndoCommit, "Undo Last Commit…", "")),
        None,
        Some((ApplyPatch, "Apply Patch…", "")),
        Some((Export, "Export Revision…", "")),
        Some((Terminal, "Open in Terminal", "")),
        Some((Reveal, "Show in Finder", "")),
    ];
    let working = vec![
        Some((Commit, "Commit", "shift+cmd+C")),
        Some((StageAll, "Stage All", "shift+cmd+E")),
        Some((UnstageAll, "Unstage All", "alt+shift+cmd+E")),
        None,
        Some((SaveStash, "Save Stash…", "shift+cmd+S")),
        Some((ApplyStash, "Apply Newest Stash…", "alt+shift+cmd+S")),
        Some((Snapshot, "Save Snapshot", "")),
        None,
        Some((DiffTool, "Open in Diff Tool", "shift+cmd+D")),
        Some((Discard, "Discard Changes in Selected Files…", "shift+cmd+Backspace")),
        Some((DiscardAll, "Discard All Local Changes…", "")),
    ];
    vec![("File", file), ("View", view), ("Repository", repository), ("Working Copy", working)]
}

// ---------------------------------------------------------------- plain words

/// Explains the usual Git complaints in plain words.
pub fn explain(e: &str) -> String {
    let has = |l: &[&str]| l.iter().any(|s| e.contains(s));
    let s = if has(&["CONFLICT", "could not apply", "after resolving the conflicts"]) {
        "Both sides changed the same lines, so some files need your decision. They are marked with an orange \"!\" in the working copy."
    } else if has(&["Please tell me who you are", "empty ident name", "user.useConfigOnly"]) {
        "Git wants to know who makes the commits. Fill in your name and email in Settings, under Git."
    } else if has(&["would be overwritten", "cannot pull with rebase", "nstaged changes", "uncommitted changes"]) {
        "You have changes that aren't committed yet and that this would overwrite. Commit or stash them first."
    } else if has(&["stale info"]) {
        "Someone changed this branch on the server since you last looked. Fetch first and check what's new."
    } else if has(&["[rejected]", "non-fast-forward", "fetch first"]) {
        "The server has commits you don't have yet. Pull first, then push again."
    } else if has(&["could not read Username", "Authentication failed", "terminal prompts disabled", "Permission denied (publickey"]) {
        "The server didn't accept a sign-in. Check that this Mac can sign in to it (a saved password, access token or SSH key)."
    } else if has(&["Could not resolve host", "unable to access", "Connection refused", "timed out"]) {
        "The server can't be reached. Check the internet connection and the address."
    } else if has(&["dubious ownership"]) {
        "This folder belongs to another user of this computer, so Git refuses to work in it."
    } else if has(&["refusing to merge unrelated histories"]) {
        "These two branches have nothing in common, so Git won't merge them."
    } else if has(&["Not possible to fast-forward", "divergent branches"]) {
        "Both you and the server have new commits. Use Pull… and choose whether to merge or rebase."
    } else if has(&["nothing to commit"]) {
        "There is nothing to commit."
    } else if has(&["used by worktree", "already checked out at"]) {
        "This branch is open in another worktree, and Git allows a branch in only one at a time."
    } else if has(&["index.lock"]) {
        "Another Git program is working in this project right now. Try again in a moment."
    } else {
        "Git couldn't do this. Its own message is below."
    };
    s.into()
}

pub fn when(ts: i64, relative: bool, with_time: bool) -> String {
    use chrono::TimeZone;
    if relative {
        let s = (chrono::Utc::now().timestamp() - ts).max(0);
        let (n, unit) = match s {
            0..=59 => return "just now".into(),
            60..=3599 => (s / 60, "minute"),
            3600..=86399 => (s / 3600, "hour"),
            86400..=2591999 => (s / 86400, "day"),
            2592000..=31535999 => (s / 2592000, "month"),
            _ => (s / 31536000, "year"),
        };
        return format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    }
    match chrono::Local.timestamp_opt(ts, 0).single() {
        Some(d) => d.format(if with_time { "%d/%m/%Y, %H:%M" } else { "%d/%m/%Y" }).to_string(),
        None => String::new(),
    }
}

/// "4 years", for the stale mark.
pub fn age(ts: i64) -> String {
    when(ts, true, false).trim_end_matches(" ago").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words() {
        let now = chrono::Utc::now().timestamp();
        assert_eq!(when(now - 86400, true, false), "1 day ago");
        assert_eq!(age(now - 4 * 31536000), "4 years");
        assert_eq!(nice("refs/heads/a/b"), "a/b");
        assert!(explain("! [rejected] main (stale info)").contains("Fetch first"));
        assert!(explain("CONFLICT (content)").contains("decision"));
    }

    #[test]
    fn no_shortcut_twice() {
        let mut seen = HashSet::new();
        for (_, m) in menus() {
            for (_, l, k) in m.into_iter().flatten() {
                assert!(k.is_empty() || seen.insert(k), "{l} {k}");
            }
        }
    }
}
