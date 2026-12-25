//! Everything that talks to the installed `git` program.
//! Nothing here touches the UI, so it can run on background threads and be tested on its own.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub type Res<T> = Result<T, String>;

#[derive(Clone, Debug)]
pub struct Git {
    pub bin: PathBuf,
    pub dir: PathBuf,
}

/// Looks for a usable git: the chosen one first, then the usual places.
pub fn find_git(chosen: &str) -> PathBuf {
    if !chosen.trim().is_empty() && Path::new(chosen.trim()).exists() {
        return PathBuf::from(chosen.trim());
    }
    for p in ["/opt/homebrew/bin/git", "/usr/local/bin/git", "/usr/bin/git"] {
        if Path::new(p).exists() {
            return PathBuf::from(p);
        }
    }
    PathBuf::from("git")
}

impl Git {
    pub fn new(bin: PathBuf, dir: impl Into<PathBuf>) -> Self {
        Git { bin, dir: dir.into() }
    }

    fn command(&self, args: &[String]) -> Command {
        let mut c = Command::new(&self.bin);
        // File names are taken literally ("*.txt" is a name, not a pattern). Stashing must not get this
        // flag: Git hands it on to its own clean-up step, which then leaves new files behind.
        if args.iter().any(|a| a == "--" || a.starts_with("--pathspec-from-file")) &&!args.iter().any(|a| a == "stash") {
            c.arg("--literal-pathspecs");
        }
        c.current_dir(&self.dir)
            .args(["-c", "core.quotepath=off", "-c", "color.ui=false"])
            .args(args)
            // Programs started from the Dock get a short search path; hooks often need these folders.
            .env("PATH", format!("{}:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin", std::env::var("PATH").unwrap_or_default()))
            // Never wait for typed input: there is no terminal behind the window.
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .env("GIT_SEQUENCE_EDITOR", "true")
            .env("LC_ALL", "C.UTF-8");
        c
    }

    pub fn raw(&self, args: &[String], stdin: Option<&[u8]>, env: &[(&str, String)]) -> Res<Vec<u8>> {
        let mut c = self.command(args);
        for (k, v) in env {
            c.env(k, v);
        }
        c.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = c.spawn().map_err(|e| format!("Git could not be started: {e}"))?;
        let feeder = stdin.map(|data| {
            let mut pipe = child.stdin.take().unwrap();
            let data = data.to_vec();
            std::thread::spawn(move || {
                let _ = pipe.write_all(&data);
            })
        });
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if let Some(f) = feeder {
            let _ = f.join();
        }
        if out.status.success() {
            Ok(out.stdout)
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let std = String::from_utf8_lossy(&out.stdout).trim().to_string();
            Err(match (err.is_empty(), std.is_empty()) {
                (false, true) => err,
                (true, false) => std,
                (false, false) => format!("{err}\n{std}"),
                _ => format!("Git stopped with {}", out.status),
            })
        }
    }

    /// A reading command. It never takes the index lock.
    pub fn read(&self, args: &[&str]) -> Res<Vec<u8>> {
        let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        self.raw(&a, None, &[("GIT_OPTIONAL_LOCKS", "0".into())])
    }

    pub fn text(&self, args: &[&str]) -> Res<String> {
        Ok(String::from_utf8_lossy(&self.read(args)?).trim_end().to_string())
    }

    pub fn write(&self, args: &[&str]) -> Res<String> {
        let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        Ok(String::from_utf8_lossy(&self.raw(&a, None, &[])?).to_string())
    }

    /// A long command whose progress lines are passed on, and that can be cancelled.
    pub fn stream(&self, args: &[String], cancel: &Arc<AtomicBool>, on: &mut dyn FnMut(String)) -> Res<String> {
        let mut child = self
            .command(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Git could not be started: {e}"))?;
        let mut out_pipe = child.stdout.take().unwrap();
        let out = std::thread::spawn(move || {
            let mut s = Vec::new();
            let _ = out_pipe.read_to_end(&mut s);
            String::from_utf8_lossy(&s).to_string()
        });
        let mut err_pipe = child.stderr.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            let mut line = Vec::new();
            while let Ok(n) = err_pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                for &b in &buf[..n] {
                    if b == b'\r' || b == b'\n' {
                        if !line.is_empty() {
                            let _ = tx.send(String::from_utf8_lossy(&line).to_string());
                            line.clear();
                        }
                    } else {
                        line.push(b);
                    }
                }
            }
            if !line.is_empty() {
                let _ = tx.send(String::from_utf8_lossy(&line).to_string());
            }
        });
        let mut tail: Vec<String> = Vec::new();
        loop {
            match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(l) => {
                    on(l.clone());
                    if !l.contains('%') {
                        tail.push(l);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => break,
            }
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Cancelled.".into());
            }
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        let stdout = out.join().unwrap_or_default();
        if status.success() {
            Ok(stdout)
        } else {
            let t = tail.join("\n");
            Err(if t.trim().is_empty() { stdout } else { t })
        }
    }
}

// ---------------------------------------------------------------- working copy

#[derive(Clone, Debug, PartialEq, Default)]
pub struct FileEntry {
    pub path: String,
    pub orig: Option<String>,
    pub x: char,
    pub y: char,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Staged {
    No,
    Partly,
    Yes,
}

impl FileEntry {
    pub fn untracked(&self) -> bool {
        self.x == '?'
    }
    pub fn conflict(&self) -> bool {
        matches!((self.x, self.y), ('D', 'D') | ('A', 'U') | ('U', _) | (_, 'U') | ('A', 'A'))
    }
    pub fn staged(&self) -> Staged {
        if self.untracked() || self.conflict() || self.x == ' ' {
            Staged::No
        } else if self.y == ' ' {
            Staged::Yes
        } else {
            Staged::Partly
        }
    }
    /// The one letter shown in the status column.
    pub fn letter(&self) -> char {
        if self.conflict() {
            '!'
        } else if self.untracked() {
            '?'
        } else if self.y != ' ' && self.x == ' ' {
            self.y
        } else {
            self.x
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Status {
    pub branch: Option<String>,
    pub oid: Option<String>,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub files: Vec<FileEntry>,
    pub op: Option<OpState>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OpState {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl OpState {
    pub fn verb(self) -> &'static str {
        match self {
            OpState::Merge => "merge",
            OpState::Rebase => "rebase",
            OpState::CherryPick => "cherry-pick",
            OpState::Revert => "revert",
        }
    }
}

pub fn parse_status(data: &[u8]) -> Status {
    let mut st = Status::default();
    let mut it = data.split(|b| *b == 0).map(|s| String::from_utf8_lossy(s).to_string());
    while let Some(rec) = it.next() {
        let dot = |c: char| if c == '.' { ' ' } else { c };
        if let Some(h) = rec.strip_prefix("# ") {
            if let Some(v) = h.strip_prefix("branch.oid ") {
                st.oid = (v != "(initial)").then(|| v.to_string());
            } else if let Some(v) = h.strip_prefix("branch.head ") {
                st.branch = (v != "(detached)").then(|| v.to_string());
            } else if let Some(v) = h.strip_prefix("branch.upstream ") {
                st.upstream = Some(v.to_string());
            } else if let Some(v) = h.strip_prefix("branch.ab ") {
                let mut p = v.split(' ');
                st.ahead = p.next().and_then(|s| s.trim_start_matches('+').parse().ok()).unwrap_or(0);
                st.behind = p.next().and_then(|s| s.trim_start_matches('-').parse().ok()).unwrap_or(0);
            }
            continue;
        }
        let kind = rec.chars().next().unwrap_or(' ');
        let fields = match kind {
            '1' => 9,
            '2' => 10,
            'u' => 11,
            '?' => {
                st.files.push(FileEntry { path: rec[2..].to_string(), orig: None, x: '?', y: '?' });
                continue;
            }
            _ => continue,
        };
        let p: Vec<&str> = rec.splitn(fields, ' ').collect();
        if p.len() < fields {
            continue;
        }
        let mut xy = p[1].chars();
        let (x, y) = (dot(xy.next().unwrap_or('.')), dot(xy.next().unwrap_or('.')));
        let orig = if kind == '2' { it.next() } else { None };
        st.files.push(FileEntry { path: p[fields - 1].to_string(), orig, x, y });
    }
    st.files.sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));
    st
}

impl Git {
    pub fn status(&self) -> Res<Status> {
        let mut st = parse_status(&self.read(&["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"])?);
        let gd = PathBuf::from(self.text(&["rev-parse", "--absolute-git-dir"])?);
        st.op = if gd.join("rebase-merge").exists() || gd.join("rebase-apply").exists() {
            Some(OpState::Rebase)
        } else if gd.join("MERGE_HEAD").exists() {
            Some(OpState::Merge)
        } else if gd.join("CHERRY_PICK_HEAD").exists() {
            Some(OpState::CherryPick)
        } else if gd.join("REVERT_HEAD").exists() {
            Some(OpState::Revert)
        } else {
            None
        };
        Ok(st)
    }
}

// ---------------------------------------------------------------- refs

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Branch {
    pub name: String,
    pub hash: String,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub gone: bool,
    pub head: bool,
    pub time: i64,
    pub author: String,
    pub subject: String,
    pub merged: bool,
}

/// A folder in which the project is checked out: the main one, or one added with `git worktree`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Worktree {
    pub path: String,
    pub hash: String,
    /// None when no branch is checked out there.
    pub branch: Option<String>,
    /// The first one, which holds the project itself and can't be removed.
    pub main: bool,
    /// The one that is open in the window.
    pub here: bool,
    pub locked: Option<String>,
    pub missing: bool,
}

impl Worktree {
    pub fn name(&self) -> String {
        Path::new(&self.path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| self.path.clone())
    }
}

/// Reads `git worktree list --porcelain`. A bare project has no files to open, so it is left out.
fn parse_worktrees(s: &str) -> Vec<Worktree> {
    let mut v = vec![];
    for (i, block) in s.split("\n\n").enumerate() {
        let mut w = Worktree { main: i == 0, ..Default::default() };
        let mut bare = false;
        for l in block.lines() {
            let (k, x) = l.split_once(' ').unwrap_or((l, ""));
            match k {
                "worktree" => w.path = x.into(),
                "HEAD" => w.hash = x.into(),
                "branch" => w.branch = Some(x.strip_prefix("refs/heads/").unwrap_or(x).into()),
                "locked" => w.locked = Some(x.into()),
                "bare" => bare = true,
                _ => {}
            }
        }
        if !w.path.is_empty() && !bare {
            v.push(w);
        }
    }
    v
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Refs {
    pub worktrees: Vec<Worktree>,
    pub locals: Vec<Branch>,
    /// remote name -> its branches (names without the remote)
    pub remotes: Vec<(String, String, Vec<Branch>)>,
    pub tags: Vec<Branch>,
    /// The branch others are measured against ("main").
    pub primary: Option<String>,
}

/// Stale: older than N calendar months, or no date at all.
pub fn is_stale(last_commit: i64, now: chrono::DateTime<chrono::Local>, months: u32) -> bool {
    if last_commit == 0 {
        return true;
    }
    match now.checked_sub_months(chrono::Months::new(months)) {
        Some(limit) => last_commit < limit.timestamp(),
        None => false,
    }
}

fn parse_track(s: &str) -> (usize, usize, bool) {
    let mut r = (0, 0, false);
    for part in s.split(", ") {
        if let Some(n) = part.strip_prefix("ahead ") {
            r.0 = n.parse().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix("behind ") {
            r.1 = n.parse().unwrap_or(0);
        } else if part == "gone" {
            r.2 = true;
        }
    }
    r
}

impl Git {
    pub fn worktrees(&self) -> Res<Vec<Worktree>> {
        let mut v = parse_worktrees(&self.text(&["worktree", "list", "--porcelain"])?);
        let here = self.dir.canonicalize().ok();
        for w in &mut v {
            match Path::new(&w.path).canonicalize() {
                Ok(p) => {
                    w.here = here.as_ref() == Some(&p);
                    w.path = p.to_string_lossy().to_string();
                }
                Err(_) => w.missing = true,
            }
        }
        Ok(v)
    }

    /// What would be lost with a worktree: files that aren't committed, and commits no branch or tag holds.
    pub fn only_in(&self, w: &Worktree) -> Res<(usize, usize)> {
        let files = if w.missing { 0 } else { Git::new(self.bin.clone(), &w.path).status()?.files.len() };
        // The commits are in the project itself, so they can be counted when the folder is gone too.
        let commits = if w.branch.is_some() {
            0
        } else {
            let n = self.text(&["rev-list", "--count", &w.hash, "--not", "--branches", "--remotes", "--tags"])?;
            n.parse().map_err(|_| n)?
        };
        Ok((files, commits))
    }

    pub fn refs(&self) -> Res<Refs> {
        let fmt = "--format=%(refname)%1f%(objectname)%1f%(*objectname)%1f%(upstream:short)%1f%(upstream:track,nobracket)%1f%(creatordate:unix)%1f%(HEAD)%1f%(authorname)%1f%(contents:subject)%1f%(symref)";
        let out = self.text(&["for-each-ref", fmt, "refs/heads", "refs/remotes", "refs/tags"])?;
        let mut names: Vec<(String, String)> = Vec::new();
        for r in self.text(&["remote"])?.lines() {
            names.push((r.to_string(), self.text(&["remote", "get-url", r]).unwrap_or_default()));
        }
        let mut refs = Refs { remotes: names.iter().map(|(n, u)| (n.clone(), u.clone(), vec![])).collect(), worktrees: self.worktrees().unwrap_or_default(), ..Default::default() };
        let mut remote_head = None;
        for line in out.lines() {
            let f: Vec<&str> = line.split('\u{1f}').collect();
            if f.len() < 10 {
                continue;
            }
            let (ahead, behind, gone) = parse_track(f[4]);
            let mut b = Branch {
                name: String::new(),
                hash: if f[2].is_empty() { f[1] } else { f[2] }.to_string(),
                upstream: (!f[3].is_empty()).then(|| f[3].to_string()),
                ahead,
                behind,
                gone,
                head: f[6] == "*",
                time: f[5].parse().unwrap_or(0),
                author: f[7].to_string(),
                subject: f[8].to_string(),
                merged: false,
            };
            if let Some(n) = f[0].strip_prefix("refs/heads/") {
                b.name = n.to_string();
                refs.locals.push(b);
            } else if let Some(n) = f[0].strip_prefix("refs/tags/") {
                b.name = n.to_string();
                refs.tags.push(b);
            } else if let Some(n) = f[0].strip_prefix("refs/remotes/") {
                // Remote names may themselves contain slashes: use the longest that fits.
                let hit = refs.remotes.iter_mut().filter(|r| n.starts_with(&format!("{}/", r.0))).max_by_key(|r| r.0.len());
                if let Some(r) = hit {
                    let short = &n[r.0.len() + 1..];
                    if short == "HEAD" {
                        if remote_head.is_none() || r.0 == "origin" {
                            remote_head = f[9].strip_prefix(&format!("refs/remotes/{}/", r.0)).map(|s| s.to_string());
                        }
                    } else {
                        b.name = short.to_string();
                        r.2.push(b);
                    }
                }
            }
        }
        refs.tags.sort_by(|a, b| b.time.cmp(&a.time).then(a.name.cmp(&b.name)));
        let has = |n: &str| refs.locals.iter().any(|b| b.name == n) || refs.remotes.iter().any(|r| r.2.iter().any(|b| b.name == n));
        refs.primary = remote_head
            .filter(|h| has(h))
            .or_else(|| ["main", "master", "develop"].iter().find(|n| has(n)).map(|n| n.to_string()));
        if let Some(p) = refs.primary.clone() {
            let mut targets = Vec::new();
            if refs.locals.iter().any(|b| b.name == p) {
                targets.push(format!("refs/heads/{p}"));
            }
            for r in &refs.remotes {
                if r.2.iter().any(|b| b.name == p) {
                    targets.push(format!("refs/remotes/{}/{p}", r.0));
                }
            }
            let mut merged = HashSet::new();
            for t in targets {
                if let Ok(s) = self.text(&["for-each-ref", &format!("--merged={t}"), "--format=%(refname:lstrip=2)", "refs/heads"]) {
                    merged.extend(s.lines().map(|l| l.to_string()));
                }
            }
            for b in &mut refs.locals {
                b.merged = b.name != p && merged.contains(&b.name);
            }
        }
        Ok(refs)
    }
}

/// Git's own rules for a branch or tag name, as a sentence the person can act on.
pub fn check_ref_name(name: &str) -> Res<()> {
    if name.is_empty() {
        return Err("Enter a name.".into());
    }
    let bad = |m: &str| Err(m.to_string());
    if name.starts_with('-') {
        return bad("A name can't start with a dash.");
    }
    if name == "HEAD" || name == "@" {
        return bad("Git keeps this name for itself.");
    }
    if name.chars().any(|c| c.is_whitespace()) {
        return bad("A name can't contain spaces.");
    }
    if name.chars().any(|c| (c as u32) < 32 || c as u32 == 127 || "~^:?*[\\".contains(c)) {
        return bad("A name can't contain ~ ^ : ? * [ or \\.");
    }
    if name.contains("..") || name.contains("@{") || name.contains("//") {
        return bad("A name can't contain \"..\", \"@{\" or \"//\".");
    }
    if name.starts_with('/') || name.ends_with('/') || name.ends_with('.') {
        return bad("A name can't start or end with a slash, or end with a dot.");
    }
    if name.split('/').any(|p| p.starts_with('.') || p.ends_with(".lock")) {
        return bad("No part of a name can start with a dot or end with \".lock\".");
    }
    Ok(())
}

/// Extra checks for a new branch: not taken, and not in the way of a folder of branches.
pub fn check_new_branch(name: &str, existing: &[Branch]) -> Res<()> {
    check_ref_name(name)?;
    for b in existing {
        if b.name == name {
            return Err(format!("A branch named \"{name}\" already exists."));
        }
        if b.name.starts_with(&format!("{name}/")) {
            return Err(format!("\"{name}\" is already a folder that holds other branches."));
        }
        if name.starts_with(&format!("{}/", b.name)) {
            return Err(format!("\"{}\" is a branch, so it can't also be a folder.", b.name));
        }
    }
    Ok(())
}

/// Turns what was typed into something Git accepts.
pub fn clean_ref_name(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let c = if c.is_whitespace() || "~^:?*[\\".contains(c) || (c as u32) < 32 { '-' } else { c };
        if (c == '.' && out.ends_with('.')) || (c == '/' && (out.is_empty() || out.ends_with('/'))) || (c == '-' && out.is_empty()) {
            continue;
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------- history

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LabelKind {
    Head,
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub time: i64,
    pub committer: String,
    pub cemail: String,
    pub ctime: i64,
    pub labels: Vec<(LabelKind, String)>,
    pub subject: String,
    pub body: String,
}

impl Commit {
    pub fn short(&self) -> &str {
        &self.hash[..self.hash.len().min(8)]
    }
}

const LOG_FORMAT: &str = "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%cn%x1f%ce%x1f%ct%x1f%D%x1f%s%x1f%b";

pub fn parse_labels(s: &str) -> Vec<(LabelKind, String)> {
    let mut v = Vec::new();
    for part in s.split(", ").filter(|p| !p.is_empty()) {
        let mut p = part;
        if let Some(rest) = p.strip_prefix("HEAD -> ") {
            v.push((LabelKind::Head, "HEAD".to_string()));
            p = rest;
        }
        if p == "HEAD" {
            v.push((LabelKind::Head, "HEAD".to_string()));
        } else if let Some(t) = p.strip_prefix("tag: ") {
            v.push((LabelKind::Tag, t.trim_start_matches("refs/tags/").to_string()));
        } else if let Some(t) = p.strip_prefix("refs/heads/") {
            v.push((LabelKind::Local, t.to_string()));
        } else if let Some(t) = p.strip_prefix("refs/remotes/") {
            if !t.ends_with("/HEAD") {
                v.push((LabelKind::Remote, t.to_string()));
            }
        }
    }
    // What you have here comes before what a server has.
    v.sort_by_key(|l| match l.0 {
        LabelKind::Head => 0,
        LabelKind::Local => 1,
        LabelKind::Tag => 2,
        LabelKind::Remote => 3,
    });
    v
}

fn parse_commits(data: &[u8]) -> Vec<Commit> {
    data.split(|b| *b == 0)
        .filter_map(|rec| {
            let s = String::from_utf8_lossy(rec);
            let f: Vec<&str> = s.trim_start_matches('\n').splitn(11, '\u{1f}').collect();
            if f.len() < 11 {
                return None;
            }
            Some(Commit {
                hash: f[0].to_string(),
                parents: f[1].split_whitespace().map(|s| s.to_string()).collect(),
                author: f[2].to_string(),
                email: f[3].to_string(),
                time: f[4].parse().unwrap_or(0),
                committer: f[5].to_string(),
                cemail: f[6].to_string(),
                ctime: f[7].parse().unwrap_or(0),
                labels: parse_labels(f[8]),
                subject: f[9].to_string(),
                body: f[10].trim_end().to_string(),
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct LogQuery {
    /// None shows every branch, remote and tag.
    pub rev: Option<String>,
    pub count: usize,
    pub first_parent: bool,
    pub message: String,
    pub author: String,
    pub file: String,
}

impl LogQuery {
    pub fn filtered(&self) -> bool {
        !(self.message.is_empty() && self.author.is_empty() && self.file.is_empty())
    }
}

impl Git {
    pub fn log(&self, q: &LogQuery) -> Res<(Vec<Commit>, bool)> {
        let mut a: Vec<String> = vec!["log".into(), "-z".into(), "--decorate=full".into(), "--topo-order".into(), LOG_FORMAT.into()];
        a.push(format!("--max-count={}", q.count + 1));
        if q.first_parent {
            a.push("--first-parent".into());
        }
        if q.filtered() {
            a.push("--regexp-ignore-case".into());
            a.push("--fixed-strings".into());
            if !q.message.is_empty() {
                a.push(format!("--grep={}", q.message));
            }
            if !q.author.is_empty() {
                a.push(format!("--author={}", q.author));
            }
        }
        // Following renames only works for one line of history at a time.
        if !q.file.is_empty() {
            a.push("--follow".into());
        }
        match &q.rev {
            Some(r) => {
                a.push("--end-of-options".into());
                a.push(r.clone())
            }
            None => {
                a.extend(["--branches", "--remotes", "--tags"].map(String::from));
                if self.text(&["rev-parse", "--verify", "-q", "HEAD"]).is_ok() {
                    a.push("HEAD".into());
                }
            }
        }
        a.push("--".into());
        if !q.file.is_empty() {
            a.push(q.file.clone());
        }
        let mut v = parse_commits(&self.raw(&a, None, &[("GIT_OPTIONAL_LOCKS", "0".into())])?);
        let more = v.len() > q.count;
        v.truncate(q.count);
        Ok((v, more))
    }

    pub fn commit_info(&self, rev: &str) -> Res<Commit> {
        parse_commits(&self.read(&["log", "-z", "-1", "--decorate=full", LOG_FORMAT, "--end-of-options", rev, "--"])?)
            .into_iter()
            .next()
            .ok_or_else(|| "This commit could not be read.".into())
    }

    /// The files a commit changed, with their contents. Merges are shown against their first parent.
    pub fn commit_files(&self, hash: &str, context: usize, ignore_ws: bool) -> Res<Vec<FileDiff>> {
        let u = format!("-U{context}");
        let mut base = vec!["show", "--format=", "-m", "--first-parent", "-M", "--no-ext-diff", "--no-textconv"];
        if ignore_ws {
            base.push("-w");
        }
        let mut names = base.clone();
        names.extend(["--name-status", "-z", "--end-of-options", hash, "--"]);
        let mut patch = base;
        patch.extend(["-p", u.as_str(), "--end-of-options", hash, "--"]);
        Ok(join_names(parse_name_status(&self.read(&names)?), parse_diff(&self.read(&patch)?)))
    }

    pub fn range_files(&self, from: &str, to: &str, context: usize) -> Res<Vec<FileDiff>> {
        let u = format!("-U{context}");
        let names = self.read(&["diff", "-M", "--no-ext-diff", "--name-status", "-z", "--end-of-options", from, to, "--"])?;
        let patch = self.read(&["diff", "-M", "--no-ext-diff", "--no-textconv", &u, "--end-of-options", from, to, "--"])?;
        Ok(join_names(parse_name_status(&names), parse_diff(&patch)))
    }

    pub fn stash_files(&self, hash: &str, context: usize) -> Res<Vec<FileDiff>> {
        let mut v = self.range_files(&format!("{hash}^1"), hash, context)?;
        // New files live in a third parent when "include untracked" was used.
        if self.text(&["rev-parse", "--verify", "-q", &format!("{hash}^3")]).is_ok() {
            v.extend(self.commit_files(&format!("{hash}^3"), context, false)?);
        }
        Ok(v)
    }

    pub fn file_diff(&self, f: &FileEntry, staged: bool, context: usize, ignore_ws: bool) -> Res<FileDiff> {
        let u = format!("-U{context}");
        if f.untracked() {
            let full = self.dir.join(&f.path);
            let meta = std::fs::symlink_metadata(&full).map_err(|e| e.to_string())?;
            let bytes = if meta.is_symlink() {
                std::fs::read_link(&full).map(|p| p.to_string_lossy().as_bytes().to_vec()).unwrap_or_default()
            } else if meta.is_dir() {
                Vec::new()
            } else {
                std::fs::read(&full).map_err(|e| e.to_string())?
            };
            return Ok(new_file_diff(&f.path, &bytes));
        }
        let mut a = vec!["diff", "--no-ext-diff", "--no-textconv", "-M", &u];
        if ignore_ws {
            a.push("-w");
        }
        if f.conflict() {
            a.push("--ours");
        } else if staged {
            a.push("--cached");
        }
        a.push("--");
        if let (true, Some(o)) = (staged, &f.orig) {
            a.push(o);
        }
        a.push(&f.path);
        let mut d = parse_diff(&self.read(&a)?);
        let mut one = if d.is_empty() { FileDiff::default() } else { d.remove(0) };
        one.path = f.path.clone();
        one.old_path = if staged { f.orig.clone() } else { None };
        one.status = if f.conflict() { '!' } else if staged { f.x } else { f.y };
        Ok(one)
    }

    pub fn stashes(&self) -> Res<Vec<Stash>> {
        if self.text(&["rev-parse", "--verify", "-q", "refs/stash"]).is_err() {
            return Ok(vec![]);
        }
        let out = self.read(&["stash", "list", "-z", "--format=%H%x1f%ct%x1f%gs"])?;
        Ok(out
            .split(|b| *b == 0)
            .filter_map(|r| {
                let s = String::from_utf8_lossy(r).to_string();
                let f: Vec<&str> = s.splitn(3, '\u{1f}').collect();
                (f.len() == 3).then(|| (f[0].to_string(), f[1].parse().unwrap_or(0), f[2].to_string()))
            })
            .enumerate()
            .map(|(index, (hash, time, message))| Stash { index, hash, time, message })
            .collect())
    }

    pub fn reflog(&self, count: usize) -> Res<Vec<RefLogItem>> {
        let out = match self.read(&["log", "-g", "-z", &format!("--max-count={count}"), "--format=%H%x1f%gd%x1f%gs%x1f%an%x1f%ct", "HEAD", "--"]) {
            Ok(o) => o,
            Err(_) => return Ok(vec![]),
        };
        Ok(out
            .split(|b| *b == 0)
            .filter_map(|r| {
                let s = String::from_utf8_lossy(r).to_string();
                let f: Vec<&str> = s.splitn(5, '\u{1f}').collect();
                (f.len() == 5).then(|| {
                    let (action, note) = f[2].split_once(": ").unwrap_or((f[2], ""));
                    RefLogItem { hash: f[0].into(), selector: f[1].into(), action: action.into(), note: note.into(), time: f[4].trim().parse().unwrap_or(0) }
                })
            })
            .collect())
    }

    pub fn blame(&self, rev: Option<&str>, path: &str) -> Res<Vec<BlameLine>> {
        let mut a = vec!["blame", "--line-porcelain"];
        if let Some(r) = rev {
            a.push(r);
        }
        a.extend(["--", path]);
        let out = self.read(&a)?;
        let mut v = Vec::new();
        let mut cur = BlameLine::default();
        for l in out.split(|b| *b == b'\n') {
            if l.first() == Some(&b'\t') {
                cur.text = String::from_utf8_lossy(&l[1..]).to_string();
                v.push(cur.clone());
                continue;
            }
            let s = String::from_utf8_lossy(l);
            if let Some(a) = s.strip_prefix("author ") {
                cur.author = a.to_string();
            } else if let Some(t) = s.strip_prefix("author-time ") {
                cur.time = t.parse().unwrap_or(0);
            } else if let Some(t) = s.strip_prefix("summary ") {
                cur.subject = t.to_string();
            } else {
                let first = s.split(' ').next().unwrap_or("");
                if first.len() >= 40 && first.chars().all(|c| c.is_ascii_hexdigit()) {
                    cur.hash = first.to_string();
                }
            }
        }
        Ok(v)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlameLine {
    pub hash: String,
    pub author: String,
    pub time: i64,
    pub subject: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stash {
    pub index: usize,
    pub hash: String,
    pub time: i64,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RefLogItem {
    pub hash: String,
    pub selector: String,
    pub action: String,
    pub note: String,
    pub time: i64,
}

// ---------------------------------------------------------------- diffs

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineKind {
    Context,
    Add,
    Del,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiffLine {
    pub kind: LineKind,
    /// Exactly the bytes of the file, so a staged chunk is never altered by text conversion.
    pub raw: Vec<u8>,
    pub old_no: u32,
    pub new_no: u32,
    pub no_newline: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Hunk {
    pub old_start: u32,
    pub new_start: u32,
    pub section: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub status: char,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
    pub adds: usize,
    pub dels: usize,
    /// The "---" and "+++" lines as Git wrote them, needed to build a patch.
    pub names: Vec<u8>,
    pub note: String,
}

impl FileDiff {
    /// Chunks and lines can be staged separately only when a file was changed in place.
    pub fn can_split(&self) -> bool {
        self.status == 'M' && !self.binary && self.old_path.is_none() && !self.names.is_empty()
    }
    pub fn bytes(&self) -> usize {
        self.hunks.iter().flat_map(|h| &h.lines).map(|l| l.raw.len() + 1).sum()
    }
}

fn unquote(p: &[u8]) -> String {
    let s = String::from_utf8_lossy(p).to_string();
    let s = s.trim_end_matches('\t');
    if s.len() > 1 && s.starts_with('"') && s.ends_with('"') {
        s[1..s.len() - 1].replace("\\t", "\t").replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        s.to_string()
    }
}

fn range(s: &str) -> (u32, u32) {
    let (a, b) = s.split_once(',').unwrap_or((s, "1"));
    (a.parse().unwrap_or(0), b.parse().unwrap_or(0))
}

pub fn parse_diff(data: &[u8]) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut lines = data.split_inclusive(|b| *b == b'\n').peekable();
    let strip = |l: &[u8]| -> Vec<u8> { l.strip_suffix(b"\n").unwrap_or(l).to_vec() };
    let side = |l: &[u8]| -> String {
        let p = unquote(l);
        p.strip_prefix("a/").or(p.strip_prefix("b/")).unwrap_or(&p).to_string()
    };
    while let Some(line) = lines.next() {
        let l = strip(line);
        if l.starts_with(b"diff --git ") {
            files.push(FileDiff { status: 'M', ..Default::default() });
            // Good enough for files without contents; "+++" and "rename to" are more exact.
            let s = String::from_utf8_lossy(&l[11..]).to_string();
            if let Some(i) = s.rfind(" b/") {
                files.last_mut().unwrap().path = s[i + 3..].trim_end_matches('"').to_string();
            }
            continue;
        }
        if l.starts_with(b"diff --cc ") || l.starts_with(b"diff --combined ") {
            files.push(FileDiff { status: '!', note: "This file has conflicts.".into(), ..Default::default() });
            continue;
        }
        let Some(f) = files.last_mut() else { continue };
        if l.starts_with(b"new file mode") {
            f.status = 'A';
        } else if l.starts_with(b"deleted file mode") {
            f.status = 'D';
        } else if let Some(p) = l.strip_prefix(b"rename from ") {
            f.status = 'R';
            f.old_path = Some(unquote(p));
        } else if let Some(p) = l.strip_prefix(b"rename to ") {
            f.path = unquote(p);
        } else if l.starts_with(b"new mode ") {
            f.note = "The file's permissions changed.".into();
        } else if l.starts_with(b"Binary files ") || l.starts_with(b"GIT binary patch") {
            f.binary = true;
        } else if l.starts_with(b"--- ") {
            f.names.extend_from_slice(line);
            if &l[4..] != b"/dev/null" {
                f.path = side(&l[4..]);
            }
        } else if l.starts_with(b"+++ ") {
            f.names.extend_from_slice(line);
            if &l[4..] != b"/dev/null" {
                f.path = side(&l[4..]);
            }
        } else if l.starts_with(b"@@ -") {
            let head = String::from_utf8_lossy(&l[4..]).to_string();
            let Some((ranges, section)) = head.split_once(" @@") else { continue };
            let Some((o, n)) = ranges.split_once(" +") else { continue };
            let ((os, mut oc), (ns, mut nc)) = (range(o), range(n));
            let mut h = Hunk { old_start: os, new_start: ns, section: section.trim().to_string(), lines: vec![] };
            let (mut on, mut nn) = (os, ns);
            // Counted, so a removed line that starts with "-- " is never mistaken for a header.
            while oc > 0 || nc > 0 {
                let Some(b) = lines.next() else { break };
                let b = strip(b);
                let (kind, raw) = match b.first() {
                    Some(b'+') => (LineKind::Add, b[1..].to_vec()),
                    Some(b'-') => (LineKind::Del, b[1..].to_vec()),
                    Some(b'\\') => {
                        if let Some(p) = h.lines.last_mut() {
                            p.no_newline = true;
                        }
                        continue;
                    }
                    Some(_) => (LineKind::Context, b[1..].to_vec()),
                    None => (LineKind::Context, vec![]),
                };
                let mut dl = DiffLine { kind, raw, old_no: 0, new_no: 0, no_newline: false };
                if kind != LineKind::Add {
                    dl.old_no = on;
                    on += 1;
                    oc = oc.saturating_sub(1);
                }
                if kind != LineKind::Del {
                    dl.new_no = nn;
                    nn += 1;
                    nc = nc.saturating_sub(1);
                }
                match kind {
                    LineKind::Add => f.adds += 1,
                    LineKind::Del => f.dels += 1,
                    _ => {}
                }
                h.lines.push(dl);
            }
            if lines.peek().is_some_and(|l| l.starts_with(b"\\")) {
                lines.next();
                if let Some(p) = h.lines.last_mut() {
                    p.no_newline = true;
                }
            }
            f.hunks.push(h);
        }
    }
    files
}

fn parse_name_status(data: &[u8]) -> Vec<(char, String, Option<String>)> {
    let mut it = data.split(|b| *b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).trim_start_matches('\n').to_string());
    let mut v = Vec::new();
    while let Some(st) = it.next() {
        let c = st.chars().next().unwrap_or('M');
        let Some(a) = it.next() else { break };
        if c == 'R' || c == 'C' {
            let Some(b) = it.next() else { break };
            v.push((c, b, Some(a)));
        } else {
            v.push((c, a, None));
        }
    }
    v
}

fn join_names(names: Vec<(char, String, Option<String>)>, diffs: Vec<FileDiff>) -> Vec<FileDiff> {
    let same = names.len() == diffs.len();
    let mut by_path: HashMap<String, FileDiff> = HashMap::new();
    let mut in_order = Vec::new();
    for d in diffs {
        if same {
            in_order.push(d);
        } else {
            by_path.insert(d.path.clone(), d);
        }
    }
    let mut in_order = in_order.into_iter();
    names
        .into_iter()
        .map(|(status, path, old_path)| {
            let mut d = if same { in_order.next() } else { by_path.remove(&path) }.unwrap_or_default();
            d.status = status;
            d.path = path;
            d.old_path = old_path;
            d
        })
        .collect()
}

pub fn new_file_diff(path: &str, bytes: &[u8]) -> FileDiff {
    let mut d = FileDiff { path: path.to_string(), status: '?', ..Default::default() };
    if bytes.iter().take(8000).any(|b| *b == 0) {
        d.binary = true;
        return d;
    }
    let mut lines = Vec::new();
    for (i, l) in bytes.split_inclusive(|b| *b == b'\n').enumerate() {
        let full = l.ends_with(b"\n");
        let raw = l.strip_suffix(b"\n").unwrap_or(l).to_vec();
        lines.push(DiffLine { kind: LineKind::Add, raw, old_no: 0, new_no: i as u32 + 1, no_newline: !full });
    }
    d.adds = lines.len();
    if !lines.is_empty() {
        d.hunks.push(Hunk { old_start: 0, new_start: 1, section: String::new(), lines });
    }
    d
}

/// Builds the patch for one chunk, or for only some of its lines.
/// `reverse` is for patches that will be taken back out (unstaging, discarding).
pub fn build_patch(d: &FileDiff, hunk: usize, selected: Option<&HashSet<usize>>, reverse: bool) -> Option<Vec<u8>> {
    let h = d.hunks.get(hunk)?;
    if d.names.is_empty() {
        return None;
    }
    let (mut oc, mut nc, mut changes) = (0, 0, 0);
    let mut body = Vec::new();
    // When only some lines are taken, each removed line is put next to the line that replaced it,
    // so the lines left out keep their place.
    let mut order: Vec<usize> = Vec::with_capacity(h.lines.len());
    let mut i = 0;
    while i < h.lines.len() {
        let run = |from: usize, k: LineKind| h.lines[from..].iter().take_while(|l| l.kind == k).count();
        let dels = run(i, LineKind::Del);
        let adds = run(i + dels, LineKind::Add);
        if selected.is_none() || dels == 0 || adds == 0 {
            order.push(i);
            i += 1;
            continue;
        }
        for n in 0..dels.max(adds) {
            if n < dels {
                order.push(i + n);
            }
            if n < adds {
                order.push(i + dels + n);
            }
        }
        i += dels + adds;
    }
    for i in order {
        let l = &h.lines[i];
        let picked = selected.is_none_or(|s| s.contains(&i));
        let sign = match (l.kind, picked) {
            (LineKind::Context, _) => b' ',
            (LineKind::Add, true) => b'+',
            (LineKind::Del, true) => b'-',
            // A line left out is either already there on the other side, or not there at all.
            (LineKind::Add, false) if reverse => b' ',
            (LineKind::Del, false) if !reverse => b' ',
            _ => continue,
        };
        match sign {
            b'+' => {
                nc += 1;
                changes += 1
            }
            b'-' => {
                oc += 1;
                changes += 1
            }
            _ => {
                oc += 1;
                nc += 1
            }
        }
        body.push(sign);
        body.extend_from_slice(&l.raw);
        body.push(b'\n');
        if l.no_newline {
            body.extend_from_slice(b"\\ No newline at end of file\n");
        }
    }
    if changes == 0 {
        return None;
    }
    let mut p = d.names.clone();
    p.extend_from_slice(format!("@@ -{},{} +{},{} @@\n", h.old_start, oc, h.new_start, nc).as_bytes());
    p.extend(body);
    Some(p)
}

// ---------------------------------------------------------------- graph

#[derive(Clone, Debug, PartialEq, Default)]
pub struct GraphRow {
    pub lane: usize,
    pub color: usize,
    /// (lane above, lane below, colour) for lines crossing or meeting in this row.
    /// A line that starts or ends at the commit has None on that side.
    pub lines: Vec<(Option<usize>, Option<usize>, usize)>,
    pub width: usize,
}

/// Gives every commit a lane, and says which lines pass through its row.
pub fn layout_graph(commits: &[Commit]) -> Vec<GraphRow> {
    let mut lanes: Vec<Option<(String, usize)>> = Vec::new();
    let mut next_color = 0;
    let mut rows = Vec::with_capacity(commits.len());
    for c in commits {
        let above = lanes.clone();
        let mine: Vec<usize> = (0..lanes.len()).filter(|i| lanes[*i].as_ref().is_some_and(|l| l.0 == c.hash)).collect();
        let free = |lanes: &mut Vec<Option<(String, usize)>>| match lanes.iter().position(|l| l.is_none()) {
            Some(i) => i,
            None => {
                lanes.push(None);
                lanes.len() - 1
            }
        };
        let (lane, color) = match mine.first() {
            Some(&i) => (i, lanes[i].as_ref().unwrap().1),
            None => {
                let i = free(&mut lanes);
                next_color += 1;
                (i, next_color - 1)
            }
        };
        for &i in &mine {
            lanes[i] = None;
        }
        let mut lines = Vec::new();
        for (i, l) in above.iter().enumerate() {
            if let Some((h, col)) = l {
                lines.push((Some(i), if *h == c.hash { None } else { Some(i) }, *col));
            }
        }
        for (n, p) in c.parents.iter().enumerate() {
            let known = lanes.iter().position(|l| l.as_ref().is_some_and(|l| l.0 == *p));
            // The first parent keeps a commit's own lane straight; the other line joins further down.
            if let Some(i) = known.filter(|i| n > 0 || *i < lane) {
                let col = if n == 0 { color } else { lanes[i].as_ref().unwrap().1 };
                lines.push((None, Some(i), col));
                continue;
            }
            let (i, col) = if n == 0 {
                (lane, color)
            } else {
                next_color += 1;
                (free(&mut lanes), next_color - 1)
            };
            lanes[i] = Some((p.clone(), col));
            lines.push((None, Some(i), col));
        }
        while lanes.last().is_some_and(|l| l.is_none()) {
            lanes.pop();
        }
        let width = above.len().max(lanes.len()).max(lane + 1);
        rows.push(GraphRow { lane, color, lines, width });
    }
    rows
}

// ---------------------------------------------------------------- changing the working copy

impl Git {
    /// Runs a command on many files, whose names go through the input so there can be any number.
    fn on_paths(&self, args: &[&str], paths: &[&str]) -> Res<String> {
        if paths.is_empty() {
            return Ok(String::new());
        }
        let mut a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        a.extend(["--pathspec-from-file=-".into(), "--pathspec-file-nul".into()]);
        let mut input = Vec::new();
        for p in paths {
            input.extend_from_slice(p.as_bytes());
            input.push(0);
        }
        self.raw(&a, Some(&input), &[]).map(|o| String::from_utf8_lossy(&o).to_string())
    }

    pub fn stage(&self, files: &[FileEntry], on: bool) -> Res<String> {
        let mut p: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        if on {
            return self.on_paths(&["add", "-A"], &p);
        }
        // A renamed file is staged under both of its names.
        p.extend(files.iter().filter(|f| f.x == 'R').filter_map(|f| f.orig.as_deref()));
        self.on_paths(&["reset", "-q"], &p)
    }

    pub fn apply(&self, patch: &[u8], index: bool, reverse: bool) -> Res<String> {
        let mut a: Vec<String> = vec!["apply".into(), "--whitespace=nowarn".into()];
        if index {
            a.push("--cached".into());
        }
        if reverse {
            a.push("--reverse".into());
        }
        a.push("-".into());
        self.raw(&a, Some(patch), &[]).map(|_| String::new())
    }

    /// Puts files back to the last commit. Files Git has no copy of go to the Trash.
    pub fn discard(&self, files: &[FileEntry], trash: &dyn Fn(&Path) -> Res<()>) -> Res<String> {
        let (mut back, mut forget, mut bin): (Vec<&str>, Vec<&str>, Vec<&str>) = Default::default();
        for f in files {
            let known = !f.untracked() && self.read(&["cat-file", "-e", &format!("HEAD:{}", f.path)]).is_ok();
            if f.untracked() {
                bin.push(&f.path);
            } else if known {
                back.push(&f.path);
            } else {
                forget.push(&f.path);
                bin.push(&f.path);
            }
            if let (Some(o), 'R') = (&f.orig, f.x) {
                back.push(o);
            }
        }
        // The Trash comes first: if that fails, nothing has been lost yet.
        for p in bin {
            let full = self.dir.join(p);
            if std::fs::symlink_metadata(&full).is_ok() {
                trash(&full)?;
            }
        }
        self.on_paths(&["rm", "-q", "--cached", "-f", "-r", "--ignore-unmatch"], &forget)?;
        self.on_paths(&["restore", "--source=HEAD", "--staged", "--worktree"], &back)
    }

    /// Settles a conflict by taking one side as a whole.
    pub fn resolve(&self, f: &FileEntry, ours: bool) -> Res<String> {
        let gone = matches!((f.x, f.y, ours), ('D', 'D', _) | ('D', 'U', true) | ('U', 'D', false) | ('U', 'A', true) | ('A', 'U', false));
        if gone {
            return self.write(&["rm", "-q", "-f", "--", &f.path]);
        }
        self.write(&["checkout", if ours { "--ours" } else { "--theirs" }, "--", &f.path])?;
        self.write(&["add", "--", &f.path])
    }

    /// Stashes are numbered and the numbers move, so the right one is looked up again first.
    pub fn drop_stash(&self, hash: &str) -> Res<String> {
        match self.stashes()?.iter().find(|s| s.hash == hash) {
            Some(s) => self.write(&["stash", "drop", "-q", &format!("stash@{{{}}}", s.index)]),
            None => Err("This stash is already gone.".into()),
        }
    }

    /// Deletes a branch, but only if it still ends at the commit that was on screen.
    pub fn delete_branch(&self, name: &str, hash: &str) -> Res<String> {
        let now = self.text(&["rev-parse", "--verify", "-q", &format!("refs/heads/{name}")])?;
        if now != hash {
            return Err(format!("\"{name}\" got new commits in the meantime, so it was kept."));
        }
        self.write(&["branch", "-D", "--", name])
    }

    /// The message Git prepared for a merge, revert or cherry-pick.
    pub fn prepared_message(&self) -> Option<(String, String)> {
        let gd = PathBuf::from(self.text(&["rev-parse", "--absolute-git-dir"]).ok()?);
        let s = std::fs::read_to_string(gd.join("MERGE_MSG")).ok()?;
        let s = s.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("\n");
        let (a, b) = s.trim().split_once('\n').unwrap_or((s.trim(), ""));
        Some((a.to_string(), b.trim().to_string()))
    }
}

// ---------------------------------------------------------------- changing older commits

#[derive(Clone, Debug, PartialEq)]
pub enum Rewrite {
    Message(String),
    JoinWithParent,
    Remove,
}

impl Git {
    /// Rewrites one commit of the current branch and replays the ones after it.
    pub fn rewrite(&self, hash: &str, what: &Rewrite) -> Res<String> {
        let list = self.text(&["rev-list", "--reverse", "--parents", "HEAD", "--"])?;
        let all: Vec<Vec<&str>> = list.lines().map(|l| l.split(' ').collect()).collect();
        let at = all.iter().position(|l| l[0] == hash).ok_or("This commit isn't part of the current branch.")?;
        let parent = all[at].get(1).map(|s| s.to_string());
        let mut base = parent.clone();
        if *what == Rewrite::JoinWithParent {
            let p = parent.clone().ok_or("The first commit has nothing before it to join.")?;
            let pp = all.iter().find(|l| l[0] == p).ok_or("The commit before this one could not be found.")?;
            if pp.len() > 2 {
                return Err("The commit before this one is a merge, so they can't be joined.".into());
            }
            base = pp.get(1).map(|s| s.to_string());
        }
        // Everything on top of the base, oldest first, exactly as a rebase would replay it.
        let range = base.as_ref().map(|b| format!("{b}..HEAD")).unwrap_or_else(|| "HEAD".into());
        let list = self.text(&["rev-list", "--reverse", "--topo-order", "--parents", &range, "--"])?;
        let steps: Vec<Vec<&str>> = list.lines().map(|l| l.split(' ').collect()).collect();
        if steps.iter().any(|l| l.len() > 2) {
            return Err("There is a merge after this commit, so it can't be changed safely.".into());
        }
        let gd = PathBuf::from(self.text(&["rev-parse", "--absolute-git-dir"])?);
        let (todo, msg) = (gd.join("rivet-steps"), gd.join("rivet-message"));
        let quote = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"));
        let mut s = String::new();
        for l in &steps {
            let mine = l[0] == hash;
            match what {
                Rewrite::Remove if mine => s.push_str(&format!("drop {}\n", l[0])),
                Rewrite::JoinWithParent if mine => s.push_str(&format!("fixup {}\n", l[0])),
                Rewrite::Message(m) if mine => {
                    std::fs::write(&msg, m).map_err(|e| e.to_string())?;
                    s.push_str(&format!("pick {}\nexec git commit --amend --no-verify -q -F {}\n", l[0], quote(&msg)));
                }
                _ => s.push_str(&format!("pick {}\n", l[0])),
            }
        }
        std::fs::write(&todo, s).map_err(|e| e.to_string())?;
        let mut a: Vec<String> = ["rebase", "-i", "--autostash", "--empty=keep", "--no-autosquash"].map(String::from).to_vec();
        a.push(base.unwrap_or_else(|| "--root".into()));
        let out = self.raw(&a, None, &[("GIT_SEQUENCE_EDITOR", format!("cp {}", quote(&todo)))]);
        // After a conflict Git still needs the message file for the steps that follow.
        if out.is_ok() {
            let _ = std::fs::remove_file(&todo);
            let _ = std::fs::remove_file(&msg);
        }
        out.map(|o| String::from_utf8_lossy(&o).to_string())
    }
}

// ---------------------------------------------------------------- hosting

/// "owner" and "repo" when the address points at github.com.
pub fn github_slug(url: &str) -> Option<(String, String)> {
    let rest = ["https://github.com/", "http://github.com/", "git@github.com:", "ssh://git@github.com/", "git://github.com/"]
        .iter()
        .find_map(|p| url.strip_prefix(p))
        .or_else(|| url.strip_prefix("https://").and_then(|r| r.split_once('@')).and_then(|(_, r)| r.strip_prefix("github.com/")))?;
    let mut it = rest.trim_end_matches('/').split('/');
    let (o, r) = (it.next()?, it.next()?.trim_end_matches(".git"));
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (ok(o) && ok(r) && it.next().is_none()).then(|| (o.to_string(), r.to_string()))
}

/// The folder name Git would pick for a cloned address.
pub fn clone_name(url: &str) -> String {
    let u = url.trim().trim_end_matches('/').trim_end_matches(".git");
    u.rsplit(['/', ':']).next().unwrap_or("").to_string()
}

// ---------------------------------------------------------------- practice project

/// Makes a small project with a history, branches and a pretend server, to try things without risk.
pub fn make_practice(bin: &Path, parent: &Path) -> Res<PathBuf> {
    let root = parent.join("Practice Project");
    if root.exists() {
        return Ok(root);
    }
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let g = Git::new(bin.to_path_buf(), &root);
    let now = chrono::Utc::now().timestamp();
    let who = [("Sam Rivers", "sam@example.com"), ("Noor Haddad", "noor@example.com"), ("Kim Vale", "kim@example.com")];
    let run = |days: i64, w: usize, args: &[&str]| -> Res<()> {
        let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let d = format!("{} +0000", now - days * 86400);
        let (n, e) = who[w];
        let env = [
            ("GIT_AUTHOR_DATE", d.clone()),
            ("GIT_COMMITTER_DATE", d),
            ("GIT_AUTHOR_NAME", n.to_string()),
            ("GIT_AUTHOR_EMAIL", e.to_string()),
            ("GIT_COMMITTER_NAME", n.to_string()),
            ("GIT_COMMITTER_EMAIL", e.to_string()),
        ];
        g.raw(&a, None, &env).map(|_| ())
    };
    let put = |name: &str, text: &str| -> Res<()> {
        let p = root.join(name);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(p, text).map_err(|e| e.to_string())
    };
    let commit = |days: i64, w: usize, msg: &str| -> Res<()> {
        run(days, w, &["add", "-A"])?;
        run(days, w, &["-c", "commit.gpgsign=false", "commit", "-q", "--no-verify", "-m", msg])
    };
    let page = |title: &str, extra: &str| {
        format!("<!doctype html>\n<html>\n<head>\n  <title>{title}</title>\n  <link rel=\"stylesheet\" href=\"style.css\">\n</head>\n<body>\n  <h1>{title}</h1>\n  <p>Fresh bread every morning.</p>\n{extra}</body>\n</html>\n")
    };
    run(260, 0, &["init", "-q", "-b", "main"])?;
    put("README.md", "# Corner Bakery\n\nThe website of a small bakery.\n")?;
    put("index.html", &page("Corner Bakery", ""))?;
    commit(260, 0, "Start the bakery website")?;
    put("style.css", "body {\n  font-family: sans-serif;\n  margin: 40px;\n}\n")?;
    commit(255, 1, "Add a first style sheet")?;
    run(250, 1, &["switch", "-q", "-c", "old/print-menu"])?;
    put("print.css", "@media print {\n  nav { display: none; }\n}\n")?;
    commit(250, 1, "Try a printable menu")?;
    run(90, 0, &["switch", "-q", "main"])?;
    put("menu.html", &page("Menu", "  <ul>\n    <li>Sourdough</li>\n    <li>Rye</li>\n  </ul>\n"))?;
    commit(90, 0, "Add the menu page")?;
    run(60, 2, &["switch", "-q", "-c", "feature/opening-hours"])?;
    put("hours.html", &page("Opening Hours", "  <p>Tuesday to Sunday, 7:00 to 17:00</p>\n"))?;
    commit(60, 2, "Add opening hours")?;
    put("hours.html", &page("Opening Hours", "  <p>Tuesday to Sunday, 7:00 to 17:00</p>\n  <p>Closed on Monday</p>\n"))?;
    commit(58, 2, "Mention the day off")?;
    run(56, 0, &["switch", "-q", "main"])?;
    put("README.md", "# Corner Bakery\n\nThe website of a small bakery.\n\nOpen index.html in a browser to see it.\n")?;
    commit(57, 0, "Explain how to look at the site")?;
    run(55, 0, &["-c", "commit.gpgsign=false", "merge", "-q", "--no-ff", "--no-verify", "-m", "Merge branch 'feature/opening-hours'", "feature/opening-hours"])?;
    run(55, 0, &["-c", "tag.gpgsign=false", "tag", "-a", "v1.0", "-m", "First version online"])?;
    run(20, 1, &["switch", "-q", "-c", "feature/order-form"])?;
    put("order.html", &page("Order", "  <form>\n    <input name=\"bread\">\n    <button>Order</button>\n  </form>\n"))?;
    commit(20, 1, "Add an order form")?;
    put("order.html", &page("Order", "  <form>\n    <input name=\"bread\" required>\n    <input name=\"when\" type=\"date\" required>\n    <button>Order</button>\n  </form>\n"))?;
    commit(12, 1, "Ask for a pick-up date")?;
    run(9, 0, &["switch", "-q", "main"])?;
    put("style.css", "body {\n  font-family: sans-serif;\n  margin: 40px;\n  color: #333;\n}\n\nh1 {\n  color: #a0522d;\n}\n")?;
    commit(9, 0, "Use warmer colours")?;
    // A second copy in a hidden folder stands in for the server.
    let server = parent.join(".practice-server.git");
    if !server.exists() {
        let s = server.to_string_lossy().to_string();
        g.write(&["clone", "-q", "--bare", ".", &s])?;
        g.write(&["remote", "add", "origin", &s])?;
        g.write(&["fetch", "-q", "origin"])?;
        g.write(&["branch", "-q", "--set-upstream-to=origin/main", "main"])?;
        g.write(&["branch", "-q", "--set-upstream-to=origin/feature/order-form", "feature/order-form"])?;
        let _ = g.write(&["remote", "set-head", "origin", "main"]);
    }
    put("contact.html", &page("Contact", "  <p>Call us, or just walk in.</p>\n"))?;
    commit(2, 0, "Add a contact page")?;
    put("notes.txt", "Ask Noor about the new logo.\n")?;
    run(1, 0, &["stash", "push", "-q", "-u", "-m", "Notes for later"])?;
    put("index.html", &page("Corner Bakery", "  <p><a href=\"menu.html\">See our menu</a></p>\n"))?;
    put("style.css", "body {\n  font-family: Georgia, serif;\n  margin: 40px;\n  color: #333;\n}\n\nh1 {\n  color: #a0522d;\n}\n\na {\n  color: #8b4513;\n}\n")?;
    put("news.html", &page("News", "  <p>We now bake on Sundays too.</p>\n"))?;
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list_of_worktrees() {
        let v = parse_worktrees("worktree /a/my app\nHEAD 11\nbranch refs/heads/main\n\nworktree /a/two\nHEAD 22\nbranch refs/heads/x/y\nlocked on a stick\n\nworktree /a/three\nHEAD 33\ndetached\nprunable gone\n");
        let short: Vec<_> = v.iter().map(|w| (w.name(), w.branch.as_deref(), w.main, w.locked.as_deref())).collect();
        assert_eq!(short, [("my app".into(), Some("main"), true, None), ("two".into(), Some("x/y"), false, Some("on a stick")), ("three".into(), None, false, None)]);
        assert!(parse_worktrees("worktree /a/b.git\nbare\n\nworktree /a/c\nHEAD 1\nlocked\n").iter().all(|w| !w.main && w.locked.as_deref() == Some("")));
    }

    fn temp(name: &str) -> PathBuf {
        // A fresh folder inside the build folder each time; nothing is ever removed elsewhere.
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-projects").join(format!("{stamp}-{name}"));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn repo(name: &str) -> Git {
        let g = Git::new(find_git(""), temp(name));
        g.write(&["init", "-q", "-b", "main"]).unwrap();
        g.write(&["config", "user.name", "Test"]).unwrap();
        g.write(&["config", "user.email", "test@example.com"]).unwrap();
        g.write(&["config", "commit.gpgsign", "false"]).unwrap();
        g
    }

    fn entry(g: &Git, path: &str) -> FileEntry {
        g.status().unwrap().files.into_iter().find(|f| f.path == path).unwrap()
    }

    #[test]
    fn status_letters_and_names() {
        let g = repo("status");
        assert!(g.status().unwrap().oid.is_none());
        std::fs::write(g.dir.join("a b.txt"), "1\n").unwrap();
        std::fs::write(g.dir.join("old.txt"), "same\nsame\nsame\n").unwrap();
        g.write(&["add", "-A"]).unwrap();
        g.write(&["commit", "-qm", "one"]).unwrap();
        std::fs::write(g.dir.join("a b.txt"), "2\n").unwrap();
        g.write(&["mv", "old.txt", "né w.txt"]).unwrap();
        std::fs::write(g.dir.join("new"), "x").unwrap();
        let s = g.status().unwrap();
        assert_eq!(s.branch.as_deref(), Some("main"));
        let get = |p: &str| s.files.iter().find(|f| f.path == p).unwrap();
        assert_eq!((get("a b.txt").x, get("a b.txt").y), (' ', 'M'));
        assert_eq!(get("né w.txt").orig.as_deref(), Some("old.txt"));
        assert_eq!(get("né w.txt").staged(), Staged::Yes);
        assert!(get("new").untracked());
    }

    #[test]
    fn stages_single_chunks_and_lines() {
        let g = repo("chunks");
        let base: Vec<String> = (1..=60).map(|i| format!("line {i}")).collect();
        std::fs::write(g.dir.join("f.txt"), base.join("\n") + "\n").unwrap();
        g.write(&["add", "-A"]).unwrap();
        g.write(&["commit", "-qm", "one"]).unwrap();
        let mut v = base.clone();
        v[2] = "THREE".into();
        v[3] = "FOUR".into();
        v[50] = "FIFTY-ONE".into();
        std::fs::write(g.dir.join("f.txt"), v.join("\n") + "\n").unwrap();
        let apply = |p: &[u8], a: &[&str]| {
            let mut x = vec!["apply".to_string(), "--whitespace=nowarn".into()];
            x.extend(a.iter().map(|s| s.to_string()));
            x.push("-".into());
            g.raw(&x, Some(p), &[]).unwrap();
        };
        let d = g.file_diff(&entry(&g, "f.txt"), false, 7, false).unwrap();
        assert_eq!(d.hunks.len(), 2);
        apply(&build_patch(&d, 1, None, false).unwrap(), &["--cached"]);
        let index = g.text(&["show", ":f.txt"]).unwrap();
        assert!(index.contains("FIFTY-ONE") && !index.contains("THREE"));
        // Only the change to line 3, leaving line 4 as it was.
        let d = g.file_diff(&entry(&g, "f.txt"), false, 7, false).unwrap();
        let pick: HashSet<usize> = d.hunks[0].lines.iter().enumerate().filter(|(_, l)| l.kind != LineKind::Context && (l.raw == b"line 3" || l.raw == b"THREE")).map(|(i, _)| i).collect();
        apply(&build_patch(&d, 0, Some(&pick), false).unwrap(), &["--cached"]);
        let index = g.text(&["show", ":f.txt"]).unwrap();
        assert!(index.contains("THREE\nline 4\n"), "{index}");
        // Take one chunk back out of the staged changes.
        let d = g.file_diff(&entry(&g, "f.txt"), true, 7, false).unwrap();
        apply(&build_patch(&d, 1, None, true).unwrap(), &["--cached", "--reverse"]);
        let index = g.text(&["show", ":f.txt"]).unwrap();
        assert!(!index.contains("FIFTY-ONE") && index.contains("THREE"));
        // Discard one line in the file itself.
        let d = g.file_diff(&entry(&g, "f.txt"), false, 7, false).unwrap();
        let k = d.hunks.iter().position(|h| h.lines.iter().any(|l| l.raw == b"FOUR")).unwrap();
        let pick: HashSet<usize> = d.hunks[k].lines.iter().enumerate().filter(|(_, l)| l.kind == LineKind::Add && l.raw == b"FOUR").map(|(i, _)| i).collect();
        apply(&build_patch(&d, k, Some(&pick), true).unwrap(), &["--reverse"]);
        let now = std::fs::read_to_string(g.dir.join("f.txt")).unwrap();
        assert!(!now.contains("FOUR") && now.contains("FIFTY-ONE"));
    }

    #[test]
    fn keeps_odd_bytes_and_missing_newlines() {
        let g = repo("bytes");
        std::fs::write(g.dir.join("f"), b"a\r\nb\xff\r\nlast").unwrap();
        g.write(&["add", "-A"]).unwrap();
        g.write(&["commit", "-qm", "one"]).unwrap();
        std::fs::write(g.dir.join("f"), b"a\r\nc\xfe\r\nlast!").unwrap();
        let d = g.file_diff(&entry(&g, "f"), false, 7, false).unwrap();
        let p = build_patch(&d, 0, None, false).unwrap();
        g.raw(&["apply".into(), "--cached".into(), "--whitespace=nowarn".into(), "-".into()], Some(&p), &[]).unwrap();
        assert_eq!(g.read(&["show", ":f"]).unwrap(), b"a\r\nc\xfe\r\nlast!");
    }

    #[test]
    fn stages_unstages_and_discards_files() {
        let g = repo("files");
        let put = |n: &str, s: &str| std::fs::write(g.dir.join(n), s).unwrap();
        let read = |n: &str| std::fs::read_to_string(g.dir.join(n)).ok();
        put("before-any-commit", "x");
        g.stage(&g.status().unwrap().files, true).unwrap();
        g.stage(&g.status().unwrap().files, false).unwrap();
        assert!(g.status().unwrap().files[0].untracked());
        for n in ["a*", "ab", "gone", "name"] {
            put(n, "one\ntwo\nthree\n");
        }
        g.write(&["add", "-A"]).unwrap();
        g.write(&["commit", "-qm", "1"]).unwrap();
        put("a*", "x\n");
        put("ab", "x\n");
        // A name with a star is only that file, not every file that fits.
        g.stage(&[entry(&g, "a*")], true).unwrap();
        assert_eq!((entry(&g, "a*").staged(), entry(&g, "ab").staged()), (Staged::Yes, Staged::No));
        g.write(&["mv", "name", "renamed"]).unwrap();
        g.stage(&[entry(&g, "renamed")], false).unwrap();
        assert_eq!(g.text(&["diff", "--cached", "--name-only"]).unwrap(), "a*");
        g.write(&["add", "-A"]).unwrap();
        g.write(&["rm", "-q", "--cached", "gone"]).unwrap();
        put("added", "new");
        g.write(&["add", "added"]).unwrap();
        put("loose", "new");
        let bin = temp("bin");
        let trash = |p: &Path| std::fs::rename(p, bin.join(p.file_name().unwrap())).map_err(|e| e.to_string());
        let mut all = g.status().unwrap().files;
        all.dedup_by(|a, b| a.path == b.path);
        g.discard(&all, &trash).unwrap();
        assert!(g.status().unwrap().files.is_empty(), "{:?}", g.status().unwrap().files);
        assert_eq!(read("name").unwrap(), "one\ntwo\nthree\n");
        assert!(read("added").is_none() && bin.join("added").exists() && bin.join("loose").exists());
    }

    #[test]
    fn settles_conflicts() {
        let g = repo("conflict");
        let put = |n: &str, s: &str| std::fs::write(g.dir.join(n), s).unwrap();
        let save = |m: &str| {
            g.write(&["add", "-A"]).unwrap();
            g.write(&["commit", "-qm", m]).unwrap();
        };
        put("a", "base\n");
        put("b", "base\n");
        put("c", "base\n");
        save("base");
        g.write(&["switch", "-qc", "other"]).unwrap();
        put("a", "theirs\n");
        put("b", "theirs\n");
        g.write(&["rm", "-q", "c"]).unwrap();
        save("theirs");
        g.write(&["switch", "-q", "main"]).unwrap();
        for n in ["a", "b", "c"] {
            put(n, "ours\n");
        }
        save("ours");
        assert!(g.write(&["merge", "other"]).unwrap_err().contains("CONFLICT"));
        let s = g.status().unwrap();
        assert_eq!(s.op, Some(OpState::Merge));
        assert_eq!(s.files.iter().filter(|f| f.conflict()).count(), 3);
        assert!(g.prepared_message().unwrap().0.starts_with("Merge branch 'other'"));
        assert!(!g.file_diff(&entry(&g, "a"), false, 7, false).unwrap().can_split());
        g.resolve(&entry(&g, "a"), true).unwrap();
        g.resolve(&entry(&g, "b"), false).unwrap();
        g.resolve(&entry(&g, "c"), false).unwrap();
        let read = |n: &str| std::fs::read_to_string(g.dir.join(n)).ok();
        assert_eq!((read("a").unwrap().as_str(), read("b").unwrap().as_str(), read("c")), ("ours\n", "theirs\n", None));
        assert!(!g.status().unwrap().files.iter().any(|f| f.conflict()));
        g.write(&["merge", "--continue"]).unwrap();
        assert_eq!(g.status().unwrap().op, None);
        // Discarding also works in the middle of a conflict.
        g.write(&["reset", "-q", "--hard", "HEAD~1"]).unwrap();
        let _ = g.write(&["merge", "other"]);
        g.discard(&g.status().unwrap().files, &|_| Ok(())).unwrap();
        assert_eq!(read("a").unwrap(), "ours\n");
    }

    #[test]
    fn drops_the_right_stash() {
        let g = repo("stash");
        std::fs::write(g.dir.join("f"), "0").unwrap();
        g.write(&["add", "-A"]).unwrap();
        g.write(&["commit", "-qm", "0"]).unwrap();
        for n in ["1", "2"] {
            std::fs::write(g.dir.join("f"), n).unwrap();
            g.write(&["stash", "push", "-q", "-m", n]).unwrap();
        }
        let old = g.stashes().unwrap()[1].clone();
        assert!(old.message.ends_with('1'));
        g.drop_stash(&old.hash).unwrap();
        assert!(g.stashes().unwrap()[0].message.ends_with('2'));
        assert!(g.drop_stash(&old.hash).is_err());
    }

    #[test]
    fn changes_older_commits() {
        let g = repo("rewrite it's");
        for n in ["one", "two", "three", "four"] {
            std::fs::write(g.dir.join(n), n).unwrap();
            g.write(&["add", "-A"]).unwrap();
            g.write(&["commit", "-qm", n]).unwrap();
        }
        std::fs::write(g.dir.join("one"), "being edited").unwrap();
        let subjects = || g.text(&["log", "--reverse", "--format=%s"]).unwrap().replace('\n', " ");
        let hash = |s: &str| g.log(&LogQuery { count: 9, rev: Some("HEAD".into()), ..Default::default() }).unwrap().0.into_iter().find(|c| c.subject == s).unwrap().hash;
        g.rewrite(&hash("two"), &Rewrite::Message("second # try".into())).unwrap();
        assert_eq!(subjects(), "one second # try three four");
        g.rewrite(&hash("three"), &Rewrite::JoinWithParent).unwrap();
        assert_eq!(subjects(), "one second # try four");
        assert!(g.dir.join("three").exists());
        g.rewrite(&hash("second # try"), &Rewrite::Remove).unwrap();
        assert_eq!(subjects(), "one four");
        g.rewrite(&hash("one"), &Rewrite::Message("start".into())).unwrap();
        assert_eq!(subjects(), "start four");
        assert_eq!(std::fs::read_to_string(g.dir.join("one")).unwrap(), "being edited");
    }

    #[test]
    fn diff_lines_that_look_like_headers() {
        let d = parse_diff(b"diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@ fn\n--- old\n+++ new\n same\n");
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].adds, d[0].dels, d[0].path.as_str()), (1, 1, "x"));
    }

    #[test]
    fn graph_forks_and_merges() {
        let c = |h: &str, p: &[&str]| Commit { hash: h.into(), parents: p.iter().map(|s| s.to_string()).collect(), ..Default::default() };
        let rows = layout_graph(&[c("m", &["a", "b"]), c("b", &["r"]), c("a", &["r"]), c("r", &[])]);
        assert_eq!(rows.iter().map(|r| r.lane).collect::<Vec<_>>(), vec![0, 1, 0, 0]);
        assert_eq!(rows[0].lines.len(), 2);
        assert!(rows[3].lines.iter().all(|l| l.1.is_none()));
    }

    #[test]
    fn ref_names() {
        for bad in ["", "-x", "a b", "a..b", "a/", "/a", "a.lock", "x/.y", "a~1", "HEAD", "a@{1"] {
            assert!(check_ref_name(bad).is_err(), "{bad}");
        }
        for ok in ["main", "feature/login", "v1.0", "é"] {
            assert!(check_ref_name(ok).is_ok(), "{ok}");
        }
        assert_eq!(clean_ref_name("my new branch"), "my-new-branch");
        let have = vec![Branch { name: "feature/a".into(), ..Default::default() }];
        assert!(check_new_branch("feature", &have).is_err());
        assert!(check_new_branch("feature/a/b", &have).is_err());
        assert!(check_new_branch("feature/b", &have).is_ok());
    }

    #[test]
    fn stale_after_six_months() {
        let now = chrono::Local::now();
        let day = 86400;
        assert!(!is_stale(now.timestamp() - 170 * day, now, 6));
        assert!(is_stale(now.timestamp() - 190 * day, now, 6));
        assert!(is_stale(0, now, 6));
    }

    #[test]
    fn addresses() {
        assert_eq!(github_slug("git@github.com:o/r.git"), Some(("o".into(), "r".into())));
        assert_eq!(github_slug("https://github.com/o/r"), Some(("o".into(), "r".into())));
        assert_eq!(github_slug("https://gitlab.com/o/r"), None);
        assert_eq!(github_slug("https://github.com.evil.io/o/r"), None);
        assert_eq!(clone_name("https://example.com/team/site.git"), "site");
        assert_eq!(clone_name("git@host:site.git"), "site");
    }

    #[test]
    fn practice_project_reads_back() {
        let t = temp("practice");
        let root = make_practice(&find_git(""), &t).unwrap();
        let g = Git::new(find_git(""), &root);
        let r = g.refs().unwrap();
        assert_eq!(r.primary.as_deref(), Some("main"));
        let b = |n: &str| r.locals.iter().find(|b| b.name == n).unwrap().clone();
        assert!(b("feature/opening-hours").merged && !b("feature/order-form").merged && !b("main").merged);
        assert_eq!(b("main").ahead, 1);
        assert!(is_stale(b("old/print-menu").time, chrono::Local::now(), 6));
        let st = g.status().unwrap();
        assert_eq!(st.files.len(), 3);
        let (log, more) = g.log(&LogQuery { count: 5, ..Default::default() }).unwrap();
        assert!(more && log.len() == 5);
        let (log, _) = g.log(&LogQuery { count: 100, ..Default::default() }).unwrap();
        let m = log.iter().find(|c| c.parents.len() == 2).unwrap();
        assert_eq!(g.commit_files(&m.hash, 7, false).unwrap()[0].path, "hours.html");
        assert_eq!(g.commit_files(&log.last().unwrap().hash, 7, false).unwrap().len(), 2);
        let (hit, _) = g.log(&LogQuery { count: 100, message: "MENU".into(), ..Default::default() }).unwrap();
        assert_eq!(hit.len(), 2);
        let s = g.stashes().unwrap();
        assert_eq!(g.stash_files(&s[0].hash, 7).unwrap()[0].path, "notes.txt");
        assert!(g.reflog(30).unwrap().len() > 5);
        assert!(g.blame(None, "README.md").unwrap().len() == 5);
    }
}
