//! The working copy, stashes and GitHub, and the one place that carries out menu commands.

use crate::app::App;
use crate::git::*;
use crate::hosting::{self, Pull};
use crate::state::*;
use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;

fn to_trash(p: &Path) -> Res<()> {
    #[allow(unused_mut)]
    let mut c = trash::TrashContext::default();
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        // Straight to the Trash, without asking for permission to control the Finder.
        c.set_delete_method(DeleteMethod::NsFileManager);
    }
    c.delete(p).map_err(|e| format!("{} could not be moved to the Trash: {e}", p.display()))
}

pub fn open_outside(target: &str) {
    let cmd = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(cmd).arg(target).spawn();
}

/// Web pages only: a link from a project must never start a program.
pub fn open_web(url: &str) {
    if url.starts_with("https://") {
        open_outside(url);
    }
}

pub fn show_in_finder(p: &Path) {
    if cfg!(target_os = "macos") {
        let _ = std::process::Command::new("open").arg("-R").arg(p).spawn();
    } else if let Some(d) = p.parent() {
        open_outside(&d.to_string_lossy());
    }
}

impl App {
    pub fn stage(&mut self, files: Vec<FileEntry>, on: bool) {
        let Some(r) = self.repo.as_ref().filter(|_| !files.is_empty()) else { return };
        let marked: Vec<String> = files
            .iter()
            .filter(|f| on && f.conflict())
            .filter(|f| std::fs::read(r.git.dir.join(&f.path)).is_ok_and(|b| b.starts_with(b"<<<<<<< ") || b.windows(9).any(|w| w == b"\n<<<<<<< ")))
            .map(|f| f.path.clone())
            .collect();
        if !marked.is_empty() {
            let t = format!("{} still has places marked with <<<<<<< where both versions are written down. Staging says you are finished with it.", marked.join(", "));
            self.form = Some(Form::new("Is this file finished?", &t, "Stage Anyway", vec![], move |a, _| a.stage_now(files, true)));
            return;
        }
        self.stage_now(files, on);
    }

    fn stage_now(&mut self, files: Vec<FileEntry>, on: bool) {
        self.op(if on { "Stage" } else { "Unstage" }, false, move |g, _| g.stage(&files, on), None);
    }

    pub fn stage_all(&mut self, on: bool) {
        let Some(r) = &self.repo else { return };
        let left = |f: &&FileEntry| f.staged() != if on { Staged::Yes } else { Staged::No };
        let f: Vec<FileEntry> = r.status.files.iter().filter(left).cloned().collect();
        self.stage(f, on);
    }

    pub fn discard(&mut self, files: Vec<FileEntry>) {
        if files.is_empty() {
            return;
        }
        let new = files.iter().filter(|f| f.untracked() || f.x == 'A').count();
        let old = files.len() - new;
        let mut t = Vec::new();
        match old {
            0 => {}
            1 => t.push("The file goes back to the last commit. Its changes are gone for good.".to_string()),
            n => t.push(format!("{n} files go back to the last commit. Their changes are gone for good.")),
        }
        match new {
            0 => {}
            1 => t.push("The new file moves to the Trash.".into()),
            n => t.push(format!("{n} new files move to the Trash.")),
        }
        let title = if files.len() == 1 {
            format!("Discard changes in \"{}\"?", files[0].path.rsplit('/').next().unwrap_or(""))
        } else {
            format!("Discard changes in {} files?", files.len())
        };
        let form = Form::new(&title, &t.join("\n\n"), "Discard", vec![], move |a, _| a.op("Discard changes", false, move |g, _| g.discard(&files, &to_trash), None));
        self.form = Some(form.danger());
    }

    pub fn resolve(&mut self, f: FileEntry, ours: bool) {
        self.op("Resolve conflict", false, move |g, _| g.resolve(&f, ours), None);
    }

    pub fn apply_part(&mut self, d: FileDiff, hunk: usize, lines: Option<HashSet<usize>>, discard: bool, staged: bool) {
        let reverse = discard || staged;
        let Some(p) = build_patch(&d, hunk, lines.as_ref(), reverse) else { return };
        let label = match (discard, staged) {
            (true, _) => "Discard part of a file",
            (_, true) => "Unstage part of a file",
            _ => "Stage part of a file",
        };
        let run = move |a: &mut App| a.op(label, false, move |g, _| g.apply(&p, !discard, reverse), None);
        if !discard || !self.store.settings.confirm_chunk_discard {
            return run(self);
        }
        let what = match lines.map(|l| l.len()) {
            Some(1) => "this line".to_string(),
            Some(n) => format!("these {n} lines"),
            None => "this chunk".to_string(),
        };
        let t = "The change disappears from the file and can't be brought back.";
        self.form = Some(Form::new(&format!("Discard {what}?"), t, "Discard", vec![], move |a, _| run(a)).danger());
    }

    pub fn ignore(&mut self, line: String) {
        self.op(
            "Ignore",
            false,
            move |g, _| {
                let p = g.dir.join(".gitignore");
                let mut s = std::fs::read_to_string(&p).unwrap_or_default();
                if !s.is_empty() && !s.ends_with('\n') {
                    s.push('\n');
                }
                s.push_str(&line);
                s.push('\n');
                std::fs::write(&p, s).map(|_| String::new()).map_err(|e| e.to_string())
            },
            None,
        );
    }

    // ------------------------------------------------------------ committing

    pub fn commit(&mut self) {
        let warn = self.store.settings.warn_empty_commit;
        let Some(r) = &self.repo else { return };
        if r.subject.trim().is_empty() {
            return self.say("Write a subject first.");
        }
        if r.status.files.iter().any(|f| f.conflict()) {
            return self.message("Not everything is decided yet", "Some files still have conflicts. Settle them and stage them, then commit.", "");
        }
        let staged = r.status.files.iter().any(|f| f.staged() != Staged::No);
        if staged || r.amend || r.status.op.is_some() {
            return self.commit_now(false);
        }
        if !r.status.files.is_empty() {
            let files = r.status.files.clone();
            let t = "Only staged files go into a commit. Stage everything and commit?";
            self.form = Some(Form::new("Nothing is staged", t, "Stage All and Commit", vec![], move |a, _| {
                a.stage_now(files, true);
                a.commit_now(false);
            }));
        } else if warn {
            let t = "There are no changes, so this commit only holds your message.";
            self.form = Some(Form::new("Make an empty commit?", t, "Commit", vec![], |a, _| a.commit_now(true)));
        } else {
            self.commit_now(true);
        }
    }

    fn commit_now(&mut self, empty: bool) {
        let Some(r) = &self.repo else { return };
        let (s, b) = (r.subject.trim().to_string(), r.body.trim_end().to_string());
        let msg = if b.trim().is_empty() { s.clone() } else { format!("{s}\n\n{b}") };
        let mut a: Vec<String> = ["commit", "--cleanup=whitespace", "-F", "-"].map(String::from).to_vec();
        for (on, f) in [(r.amend, "--amend"), (r.signoff, "--signoff"), (r.skip_hooks, "--no-verify"), (empty, "--allow-empty")] {
            if on {
                a.push(f.into());
            }
        }
        self.op(
            "Commit",
            false,
            move |g, _| g.raw(&a, Some(msg.as_bytes()), &[]).map(|o| String::from_utf8_lossy(&o).to_string()),
            Some(Box::new(move |a, r| {
                if let (Ok(_), Some(x)) = (r, &mut a.repo) {
                    // Keep anything typed while the commit was being made.
                    if x.subject.trim() == s {
                        x.subject.clear();
                        x.body.clear();
                    }
                    x.amend = false;
                    a.say("Committed.");
                }
                false
            })),
        );
    }

    /// Turning on "Amend" brings back the last message, if nothing was typed yet.
    pub fn amend_changed(&mut self) {
        let wanted = |r: &Repo| r.amend && r.subject.is_empty() && r.body.is_empty();
        if !self.repo.as_ref().is_some_and(wanted) {
            return;
        }
        self.spawn_repo(
            |g| g.commit_info("HEAD"),
            move |a, c| {
                if let (Some(r), Ok(c)) = (a.repo.as_mut().filter(|r| wanted(r)), c) {
                    (r.subject, r.body) = (c.subject, c.body);
                }
            },
        );
    }

    /// Continues, skips or stops a merge, rebase, cherry-pick or revert that is waiting.
    pub fn finish_op(&mut self, what: &'static str) {
        let Some(r) = &self.repo else { return };
        let Some(op) = r.status.op else { return };
        let v = op.verb();
        if what == "--abort" {
            let t = "Everything goes back to how it was before you started it. Decisions you made meanwhile are lost.";
            self.form = Some(Form::new(&format!("Stop the {v}?"), t, "Stop", vec![], move |a, _| {
                if let Some(r) = &mut a.repo {
                    r.subject.clear();
                    r.body.clear();
                }
                a.cmd("Stop", &[v, what])
            }).danger());
            return;
        }
        if op == OpState::Merge && !r.subject.trim().is_empty() {
            return self.commit();
        }
        self.op(
            "Continue",
            false,
            move |g, c| c.run(g, &[v, what]),
            Some(Box::new(|a, r| {
                if let (Ok(_), Some(x)) = (r, &mut a.repo) {
                    x.subject.clear();
                    x.body.clear();
                }
                false
            })),
        );
    }

    // ------------------------------------------------------------ stashes

    pub fn stash_form(&mut self) {
        if self.repo.as_ref().is_some_and(|r| r.status.files.is_empty()) {
            return self.message("Nothing to stash", "There are no changes to set aside.", "");
        }
        let f = vec![text("m", "Name (optional)", "", "What is this about?"), check("u", "Include new files", true), check("k", "Leave staged changes in place", false)];
        let t = "Sets your changes aside, so your files are as in the last commit. You can bring them back any time.";
        self.form = Some(Form::new("Save stash", t, "Save Stash", f, |a, v| {
            let m = v.text("m");
            let mut args = vec!["stash", "push"];
            if v.on("u") {
                args.push("--include-untracked");
            }
            if v.on("k") {
                args.push("--keep-index");
            }
            if !m.is_empty() {
                args.extend(["-m", &m]);
            }
            a.cmd("Save stash", &args);
        }));
    }

    /// Like a stash, but the files stay as they are.
    pub fn snapshot(&mut self) {
        self.op(
            "Save snapshot",
            false,
            |g, _| {
                let m = format!("Snapshot of {}", chrono::Local::now().format("%d/%m/%Y, %H:%M"));
                let h = g.write(&["stash", "create", &m])?.trim().to_string();
                if h.is_empty() {
                    return Err("There are no changes to files Git already knows, so there is nothing to keep.".into());
                }
                g.write(&["stash", "store", "-m", &m, &h])
            },
            Some(Box::new(|a, r| {
                match r {
                    Ok(_) => a.say("Snapshot saved under Stashes. New files are not part of it."),
                    Err(e) => a.message("No snapshot made", e, ""),
                }
                true
            })),
        );
    }

    pub fn stash_apply(&mut self, hash: &str) {
        let Some(s) = self.repo.as_ref().and_then(|r| r.stashes.iter().find(|s| s.hash == hash)).cloned() else {
            return self.message("No stashes", "There is nothing set aside in this project.", "");
        };
        let f = vec![check("drop", "Remove the stash afterwards", false), check("index", "Also restore what was staged", false)];
        self.form = Some(Form::new("Apply stash", &format!("Brings \"{}\" back into your files.", s.message), "Apply", f, move |a, v| {
            let (drop, index) = (v.on("drop"), v.on("index"));
            a.op(
                "Apply stash",
                false,
                move |g, c| {
                    let mut args = vec!["stash", "apply"];
                    if index {
                        args.push("--index");
                    }
                    args.push(&s.hash);
                    c.run(g, &args)?;
                    if drop {
                        g.drop_stash(&s.hash)?;
                    }
                    Ok(String::new())
                },
                None,
            );
        }));
    }

    pub fn stash_drop(&mut self, hash: &str) {
        let h = hash.to_string();
        let form = Form::new("Delete this stash?", "The changes in it are gone for good.", "Delete", vec![], move |a, _| a.op("Delete stash", false, move |g, _| g.drop_stash(&h), None));
        self.form = Some(form.danger());
    }

    // ------------------------------------------------------------ GitHub

    /// Asks the keychain once; the answer stays in memory only.
    pub fn token(&mut self) -> Option<String> {
        if self.still {
            return None;
        }
        self.services.token.get_or_insert_with(hosting::load_token).clone()
    }

    pub fn load_pulls(&mut self) {
        let token = self.token();
        let Some(r) = &mut self.repo else { return };
        let slug = r.slug();
        let p = &mut r.pulls;
        p.asked = true;
        let Some(slug) = slug else { return };
        p.loading = true;
        let which = p.which.min(2);
        self.spawn_repo(
            move |_| hosting::pulls(&slug, ["open", "closed", "all"][which], token.as_deref()),
            move |a, v| {
                let Some(p) = a.repo.as_mut().map(|r| &mut r.pulls).filter(|p| p.which == which) else { return };
                p.loading = false;
                p.at = Some(Instant::now());
                match v {
                    Ok(l) => {
                        p.error = None;
                        p.list = l;
                        let n = p.sel.filter(|n| p.list.iter().any(|x| x.number == *n)).or(p.list.first().map(|x| x.number));
                        if let Some(n) = n {
                            a.pick_pull(n);
                        }
                    }
                    Err(e) => p.error = Some(e),
                }
            },
        );
    }

    pub fn pick_pull(&mut self, n: u64) {
        let token = self.token();
        let Some(r) = &mut self.repo else { return };
        let Some(slug) = r.slug() else { return };
        r.pulls.sel = Some(n);
        if r.pulls.detail.as_ref().is_some_and(|d| d.0.number != n) {
            r.pulls.detail = None;
        }
        self.spawn_repo(
            move |_| hosting::pull(&slug, n, token.as_deref()),
            move |a, v| {
                let Some(p) = a.repo.as_mut().map(|r| &mut r.pulls).filter(|p| p.sel == Some(n)) else { return };
                match v {
                    Ok(d) => p.detail = Some(d),
                    Err(e) => p.error = Some(e),
                }
            },
        );
    }

    /// Fetches a pull request into a branch of its own and switches to it.
    pub fn checkout_pull(&mut self, n: u64) {
        let Some(r) = &self.repo else { return };
        let Some(remote) = r.refs.remotes.iter().find(|x| github_slug(&x.1).is_some() && github_slug(&x.1) == r.slug()).map(|x| x.0.clone()) else { return };
        let taken = r.local(&format!("pull/{n}")).is_some();
        self.op(
            &format!("Get pull request #{n}"),
            false,
            move |g, c| {
                c.run(g, &["fetch", "--progress", &remote, &format!("refs/pull/{n}/head")])?;
                let h = g.text(&["rev-parse", "FETCH_HEAD"])?;
                // An earlier copy may hold work of its own, so it is never written over.
                let name = if taken { format!("pull/{n}-{}", &h[..7]) } else { format!("pull/{n}") };
                c.run(g, &["switch", "-c", &name, "--no-track", &h])
            },
            None,
        );
    }

    pub fn merge_pull(&mut self, p: &Pull) {
        let Some(slug) = self.repo.as_ref().and_then(|r| r.slug()) else { return };
        let Some(token) = self.token() else {
            return self.message("Connect your account first", "Merging a pull request changes it on GitHub, so Rivet needs your account. You can add it under Services.", "");
        };
        let n = p.number;
        let f = vec![choice("how", "How", vec!["Make a merge commit".into(), "Squash into one commit".into(), "Rebase".into()], "")];
        let t = format!("\"{}\" goes into \"{}\" on GitHub, for everyone.", p.title, p.base);
        self.form = Some(Form::new(&format!("Merge pull request #{n}?"), &t, "Merge on GitHub", f, move |a, v| {
            let how = ["merge", "squash", "rebase"][v.pick("how").min(2)];
            a.op(
                "Merge pull request",
                false,
                move |_, _| hosting::merge(&slug, n, how, &token).map(|_| String::new()),
                Some(Box::new(|a, r| {
                    match r {
                        Ok(_) => {
                            a.load_pulls();
                            a.fetch(true);
                        }
                        Err(e) => a.message("GitHub didn't merge it", e, ""),
                    }
                    true
                })),
            );
        }));
    }

    pub fn create_pull(&mut self) {
        let Some(r) = &self.repo else { return };
        let Some(slug) = r.slug() else {
            return self.message("Not on GitHub", "Pull requests work for projects that have a remote on GitHub.", "");
        };
        let Some(b) = r.head_branch().cloned() else {
            return self.message("No branch checked out", "Check out the branch you want to propose.", "");
        };
        let Some((_, head)) = self.upstream_parts(&b) else {
            self.push_form(&b.name);
            return self.say("Publish the branch first, then create the pull request.");
        };
        let theirs = r.refs.remotes.iter().filter(|x| github_slug(&x.1).as_ref() == Some(&slug));
        let bases: Vec<String> = theirs.flat_map(|x| x.2.iter().map(|b| b.name.clone())).filter(|n| *n != head).collect();
        if bases.is_empty() {
            return self.message("Nothing to compare with", "The server has only this one branch.", "");
        }
        let primary = r.refs.primary.clone().unwrap_or_default();
        let Some(token) = self.token() else {
            // Without an account, GitHub's own page takes over.
            return open_web(&format!("https://github.com/{}/{}/compare/{primary}...{head}?expand=1", slug.0, slug.1));
        };
        let f = vec![
            choice("base", "Into", bases, &primary),
            text("title", "Title", &b.subject, ""),
            Field::Area { key: "body", label: "Description".into(), value: String::new() },
            check("draft", "This is a draft", false),
        ];
        let form = Form::new("Create pull request", &format!("Proposes the commits of \"{head}\" on GitHub."), "Create", f, move |a, v| {
            let (title, body, base, draft) = (v.text("title"), v.text("body"), v.text("base"), v.on("draft"));
            a.op(
                "Create pull request",
                false,
                move |_, _| hosting::create(&slug, &title, &body, &head, &base, draft, &token).map(|p| p.url),
                Some(Box::new(|a, r| {
                    match r {
                        Ok(_) => {
                            a.go(View::Pulls);
                            a.load_pulls();
                        }
                        Err(e) => a.message("GitHub didn't create it", e, ""),
                    }
                    true
                })),
            );
        });
        self.form = Some(form.check(|v| v.text("title").is_empty().then(|| "Give it a title.".into())));
    }

    pub fn load_projects(&mut self) {
        self.services.asked = true;
        let Some(t) = self.token() else { return };
        self.services.loading = true;
        self.spawn(move || {
            let r = hosting::projects(&t);
            Box::new(move |a| {
                a.services.loading = false;
                match r {
                    Ok(l) => (a.services.list, a.services.error) = (l, None),
                    Err(e) => a.services.error = Some(e),
                }
            })
        });
    }

    pub fn token_form(&mut self) {
        let f = vec![Field::Text { key: "t", label: "Access token".into(), value: String::new(), hint: "github_pat_…".into(), secret: true }];
        let t = "Create an access token on GitHub (Settings → Developer settings) that may read and write your projects and pull requests, and paste it here. It is kept in this Mac's keychain.";
        let form = Form::new("Connect GitHub", t, "Connect", f, |a, v| match hosting::save_token(&v.text("t")) {
            Ok(()) => {
                a.services.token = Some(Some(v.text("t")));
                a.load_projects();
            }
            Err(e) => a.message("The account wasn't saved", &e, ""),
        });
        self.form = Some(form.check(|v| v.text("t").is_empty().then(|| "Paste the token.".into())));
    }

    // ------------------------------------------------------------ commands

    pub fn enabled(&self, a: Action) -> bool {
        use Action::*;
        match a {
            Repos | Services | OpenRepo | CreateRepo | Clone | Practice | Preferences | QuickOpen | QuickActions | Activity => true,
            Back => self.repo.as_ref().is_some_and(|r| !r.back.is_empty()),
            Forward => self.repo.as_ref().is_some_and(|r| !r.fwd.is_empty()),
            Discard => self.mode == Mode::Repo && self.repo.as_ref().is_some_and(|r| r.view == View::Working && !r.sel.is_empty()),
            _ => self.repo.is_some(),
        }
    }

    pub fn act(&mut self, a: Action) {
        use Action::*;
        // A question on screen has to be answered first.
        if !self.enabled(a) || self.form.is_some() {
            return;
        }
        let palette = |actions| Some(crate::app::Palette { text: String::new(), sel: 0, actions, fresh: true });
        match a {
            Repos => {
                self.mode = Mode::Repos;
                self.read_heads();
            }
            Services => self.mode = Mode::Services,
            OpenRepo => {
                if let Some(p) = rfd::FileDialog::new().set_title("Choose a project folder").pick_folder() {
                    self.open_repo(&p.to_string_lossy());
                }
            }
            CreateRepo => {
                if let Some(p) = rfd::FileDialog::new().set_title("Choose or create a folder for the new project").pick_folder() {
                    if p.join(".git").exists() {
                        self.open_repo(&p.to_string_lossy());
                    } else {
                        self.init_repo(&p.to_string_lossy());
                    }
                }
            }
            Clone => self.clone_form(""),
            Practice => self.practice(),
            CloseRepo => self.close_repo(),
            Preferences => self.prefs = Some(0),
            QuickOpen => self.palette = palette(false),
            QuickActions => self.palette = palette(true),
            Find => self.focus_find = true,
            Working => self.go(View::Working),
            History => self.go(View::History(Some("HEAD".into()))),
            Stashes => self.go(View::Stashes),
            Pulls => self.go(View::Pulls),
            Review => self.go(View::Review),
            Reflog => self.go(View::Reflog),
            HeadBranch => {
                let b = self.repo.as_ref().and_then(|r| r.status.branch.as_ref()).map(|b| format!("refs/heads/{b}"));
                self.go(View::History(Some(b.unwrap_or_else(|| "HEAD".into()))));
            }
            AllBranches => self.go(View::History(None)),
            Back => self.step(true),
            Forward => self.step(false),
            Refresh => {
                self.refresh(true);
                if self.repo.as_ref().is_some_and(|r| r.view == View::Pulls) {
                    self.load_pulls();
                }
            }
            Activity => self.show_activity = !self.show_activity,
            Fetch => self.fetch(false),
            Pull => self.pull_form(),
            QuickPull => self.quick_pull(),
            Push => match self.repo.as_ref().and_then(|r| r.status.branch.clone()) {
                Some(b) => self.push_form(&b),
                None => self.quick_push(),
            },
            QuickPush => self.quick_push(),
            ForcePush => self.force_push(),
            Sync => self.sync(),
            AddRemote => self.remote_form(None),
            NewBranch => self.branch_form(None),
            NewWorktree => self.worktree_form(None),
            NewTag => self.tag_form(None),
            CreatePull => self.create_pull(),
            Checkout => self.revision_form(),
            Merge => self.merge_form(None),
            Rebase => self.rebase_form(None),
            Compare => self.compare_form(),
            Reset => self.reset_form(None),
            UndoCommit => self.undo_commit(),
            ApplyPatch => self.apply_patch_file(),
            Export => self.export("HEAD"),
            SaveStash => self.stash_form(),
            ApplyStash => {
                let h = self.repo.as_ref().and_then(|r| r.stashes.first()).map(|s| s.hash.clone()).unwrap_or_default();
                self.stash_apply(&h);
            }
            Snapshot => self.snapshot(),
            Commit => {
                if self.mode == Mode::Repo && self.repo.as_ref().is_some_and(|r| r.view == View::Working) {
                    self.commit();
                } else {
                    self.go(View::Working);
                }
            }
            StageAll => self.stage_all(true),
            UnstageAll => self.stage_all(false),
            Discard => {
                let f = self.repo.as_ref().map(|r| r.selected_files()).unwrap_or_default();
                self.discard(f);
            }
            DiscardAll => {
                let f = self.repo.as_ref().map(|r| r.status.files.clone()).unwrap_or_default();
                self.discard(f);
            }
            DiffTool => {
                let Some(r) = &self.repo else { return };
                let Some(p) = r.cur.clone() else { return self.message("No file chosen", "Choose a changed file first.", "") };
                let side = if r.staged_side { "--cached" } else { "HEAD" };
                self.cmd("Diff tool", &["difftool", "--no-prompt", side, "--", &p]);
            }
            Terminal => {
                if let Some(r) = &self.repo {
                    let _ = std::process::Command::new("open").args(["-a", "Terminal"]).arg(&r.path).spawn();
                }
            }
            Reveal => {
                if let Some(r) = &self.repo {
                    open_outside(&r.path);
                }
            }
        }
    }
}
