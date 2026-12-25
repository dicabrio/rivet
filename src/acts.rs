//! Branches, tags, servers and history: every command that asks something first, then runs Git.

use crate::app::App;
use crate::git::*;
use crate::state::*;
use std::path::Path;

fn refs_of(v: &[String]) -> Vec<&str> {
    v.iter().map(|s| s.as_str()).collect()
}

impl App {
    pub fn remote_names(&self) -> Vec<String> {
        self.repo.as_ref().map(|r| r.refs.remotes.iter().map(|x| x.0.clone()).collect()).unwrap_or_default()
    }

    /// Every branch, remote branch and tag by its short name; HEAD first.
    pub fn rev_names(&self) -> Vec<String> {
        let Some(r) = &self.repo else { return vec![] };
        let mut v = vec!["HEAD".to_string()];
        v.extend(r.refs.locals.iter().map(|b| b.name.clone()));
        for x in &r.refs.remotes {
            v.extend(x.2.iter().map(|b| format!("{}/{}", x.0, b.name)));
        }
        v.extend(r.refs.tags.iter().map(|b| b.name.clone()));
        v
    }

    /// The server and the name there that a branch belongs to.
    pub fn upstream_parts(&self, b: &Branch) -> Option<(String, String)> {
        let up = b.upstream.as_ref().filter(|_| !b.gone)?;
        let r = self.remote_names().into_iter().filter(|r| up.starts_with(&format!("{r}/"))).max_by_key(|r| r.len())?;
        Some((r.clone(), up[r.len() + 1..].to_string()))
    }

    // ------------------------------------------------------------ servers

    pub fn clone_form(&mut self, url: &str) {
        let parent = self.store.settings.clone_dir.clone();
        let f = vec![
            text("url", "Address", url, "https://github.com/someone/project.git"),
            Field::Folder { key: "dir", label: "Save in".into(), value: parent },
            text("name", "Folder name", "", "Same as the project"),
            check("sub", "Also get projects inside this project (submodules)", true),
        ];
        let folder = |v: &Values| {
            let n = v.text("name");
            Path::new(&v.text("dir")).join(if n.is_empty() { clone_name(&v.text("url")) } else { n })
        };
        let form = Form::new("Clone a project", "Copies a project from a server to this computer.", "Clone", f, move |a, v| {
            let (url, to) = (v.text("url"), folder(&v).to_string_lossy().to_string());
            let sub = v.on("sub");
            let to2 = to.clone();
            a.op(
                &format!("Clone {}", clone_name(&url)),
                false,
                move |g, c| {
                    let mut args = vec!["clone", "--progress"];
                    if sub {
                        args.push("--recurse-submodules");
                    }
                    args.extend(["--", url.as_str(), to.as_str()]);
                    c.run(g, &args)
                },
                Some(Box::new(move |a, r| {
                    if r.is_ok() {
                        a.open_repo(&to2);
                    }
                    false
                })),
            );
        });
        self.form = Some(form.check(move |v| {
            let (u, n) = (v.text("url"), v.text("name"));
            if u.is_empty() {
                return Some("Paste the address of the project.".into());
            }
            if u.starts_with('-') || u.contains("::") {
                return Some("That isn't an address Rivet can use.".into());
            }
            if n.contains('/') || n == ".." || n == "." || (n.is_empty() && clone_name(&u).is_empty()) {
                return Some("Give the folder a simple name.".into());
            }
            if !Path::new(&v.text("dir")).is_dir() {
                return Some("The folder to save in doesn't exist.".into());
            }
            let p = folder(v);
            let full = p.exists() && p.read_dir().map(|mut d| d.next().is_some()).unwrap_or(true);
            full.then(|| format!("\"{}\" already exists there.", p.file_name().unwrap_or_default().to_string_lossy()))
        }));
    }

    pub fn fetch(&mut self, quiet: bool) {
        let prune = self.store.settings.prune;
        let Some(r) = &mut self.repo else { return };
        r.fetched = std::time::Instant::now();
        if r.refs.remotes.is_empty() {
            if !quiet {
                self.message("No server yet", "This project isn't connected to a server. Add a remote first.", "");
            }
            return;
        }
        let mut a = vec!["fetch", "--all", "--progress"];
        if prune {
            a.push("--prune");
        }
        self.op("Fetch", quiet, move |g, c| c.run(g, &a), None);
    }

    pub fn quick_pull(&mut self) {
        if self.repo.as_ref().is_some_and(|r| r.status.branch.is_some() && r.status.upstream.is_some()) {
            self.cmd("Pull", &["pull", "--progress"]);
        } else {
            self.pull_form();
        }
    }

    pub fn pull_form(&mut self) {
        let Some(r) = &self.repo else { return };
        let Some(branch) = r.status.branch.clone() else {
            return self.message("No branch checked out", "Check out a branch first; then you can pull into it.", "");
        };
        let mut from: Vec<String> = r.refs.remotes.iter().flat_map(|x| x.2.iter().map(move |b| format!("{}/{}", x.0, b.name))).collect();
        from.sort();
        if from.is_empty() {
            return self.fetch(false);
        }
        let guess = r.status.upstream.clone().unwrap_or_else(|| format!("origin/{branch}"));
        let remotes = self.remote_names();
        let f = vec![
            choice("from", "Pull from", from, &guess),
            choice("how", "If both sides have new commits", vec!["Merge them".into(), "Put mine on top (rebase)".into()], ""),
            check("stash", "Set aside my uncommitted changes meanwhile", false),
        ];
        self.form = Some(Form::new("Pull", &format!("Brings new commits from the server into \"{branch}\"."), "Pull", f, move |a, v| {
            let from = v.text("from");
            let Some(remote) = remotes.iter().filter(|r| from.starts_with(&format!("{r}/"))).max_by_key(|r| r.len()) else { return };
            let mut args = vec!["pull", "--progress", if v.pick("how") == 1 { "--rebase" } else { "--no-rebase" }];
            if v.on("stash") {
                args.push("--autostash");
            }
            args.extend([remote.as_str(), &from[remote.len() + 1..]]);
            a.cmd("Pull", &args);
        }));
    }

    pub fn quick_push(&mut self) {
        let Some(r) = &self.repo else { return };
        let Some(b) = r.status.branch.clone() else {
            return self.message("No branch checked out", "Check out a branch first; then you can push it.", "");
        };
        match r.head_branch().and_then(|x| self.upstream_parts(x)) {
            Some((remote, name)) => self.cmd("Push", &["push", "--progress", &remote, &format!("refs/heads/{b}:refs/heads/{name}")]),
            None => self.push_form(&b),
        }
    }

    pub fn push_form(&mut self, branch: &str) {
        let Some(r) = &self.repo else { return };
        let remotes = self.remote_names();
        if remotes.is_empty() {
            return self.remote_form(None);
        }
        let up = r.local(branch).and_then(|b| self.upstream_parts(b));
        let (rem, name) = up.clone().unwrap_or(("origin".into(), branch.into()));
        let branch = branch.to_string();
        let f = vec![
            choice("remote", "To", remotes, &rem),
            text("name", "Name on the server", &name, ""),
            check("track", "Remember this as the branch's place on the server", up.is_none()),
            check("tags", "Also send tags", false),
        ];
        let title = if up.is_some() { "Push" } else { "Publish Branch" };
        let form = Form::new(title, &format!("Sends the commits of \"{branch}\" to the server."), title, f, move |a, v| {
            let mut args = vec!["push", "--progress"];
            if v.on("track") {
                args.push("--set-upstream");
            }
            if v.on("tags") {
                args.push("--tags");
            }
            let (remote, to) = (v.text("remote"), format!("refs/heads/{branch}:refs/heads/{}", v.text("name")));
            args.extend([remote.as_str(), to.as_str()]);
            a.cmd("Push", &args);
        });
        self.form = Some(form.check(|v| check_ref_name(&v.text("name")).err()));
    }

    pub fn force_push(&mut self) {
        let Some(r) = &self.repo else { return };
        let Some((b, (remote, name))) = r.head_branch().and_then(|b| self.upstream_parts(b).map(|u| (b.name.clone(), u))) else {
            return self.message("Nothing to replace", "This branch isn't on a server yet. A normal push is enough.", "");
        };
        // The lease names the exact commit we last saw, so a background fetch can't weaken it.
        let there = r.refs.remotes.iter().find(|x| x.0 == remote).and_then(|x| x.2.iter().find(|y| y.name == name));
        let seen = there.map(|y| y.hash.clone()).unwrap_or_default();
        let t = format!("This replaces \"{name}\" on {remote} with your version. Commits that exist only there will be lost for everyone. If someone changed it since you last fetched, Git refuses.");
        let form = Form::new("Force push with lease?", &t, "Force Push", vec![], move |a, _| {
            let (lease, spec) = (format!("--force-with-lease=refs/heads/{name}:{seen}"), format!("refs/heads/{b}:refs/heads/{name}"));
            a.cmd("Force push", &["push", "--progress", &lease, &remote, &spec]);
        });
        self.form = Some(form.danger());
    }

    pub fn sync(&mut self) {
        let Some(r) = &self.repo else { return };
        let Some((b, (remote, name))) = r.head_branch().and_then(|b| self.upstream_parts(b).map(|u| (b.name.clone(), u))) else {
            return self.quick_push();
        };
        self.op(
            "Sync",
            false,
            move |g, c| {
                c.run(g, &["pull", "--progress"])?;
                c.run(g, &["push", "--progress", &remote, &format!("refs/heads/{b}:refs/heads/{name}")])
            },
            None,
        );
    }

    pub fn remote_form(&mut self, edit: Option<(String, String)>) {
        let taken = self.remote_names();
        let first = if taken.is_empty() { "origin" } else { "" };
        let (n, u) = edit.clone().unwrap_or((first.into(), String::new()));
        let f = vec![text("name", "Name", &n, "origin"), text("url", "Address", &u, "https://github.com/you/project.git")];
        let old = edit.map(|e| e.0);
        let old2 = old.clone();
        let (title, ok) = if old.is_none() { ("Add a remote", "Add") } else { ("Change remote", "Save") };
        let form = Form::new(title, "A remote is a copy of the project on a server.", ok, f, move |a, v| {
            let (n, u) = (v.text("name"), v.text("url"));
            a.op(
                title,
                false,
                move |g, c| match old {
                    None => {
                        c.run(g, &["remote", "add", "--", &n, &u])?;
                        c.run(g, &["fetch", "--progress", &n])
                    }
                    Some(o) => {
                        if o != n {
                            c.run(g, &["remote", "rename", "--", &o, &n])?;
                        }
                        c.run(g, &["remote", "set-url", "--", &n, &u])
                    }
                },
                None,
            )
        });
        self.form = Some(form.check(move |v| {
            let (n, u) = (v.text("name"), v.text("url"));
            if let Err(e) = check_ref_name(&n) {
                return Some(e);
            }
            if taken.contains(&n) && old2.as_ref() != Some(&n) {
                return Some("There is already a remote with this name.".into());
            }
            (u.is_empty() || u.starts_with('-') || u.contains("::")).then(|| "Enter the address of the project on the server.".into())
        }));
    }

    pub fn remove_remote(&mut self, name: &str) {
        let n = name.to_string();
        let t = "This only forgets the connection. Nothing on the server is removed.";
        self.form = Some(Form::new(&format!("Remove \"{name}\"?"), t, "Remove", vec![], move |a, _| a.cmd("Remove remote", &["remote", "remove", "--", &n])).danger());
    }

    // ------------------------------------------------------------ branches

    /// Switches branches, and offers to set changes aside when they are in the way.
    pub fn switch(&mut self, label: &str, args: Vec<String>) {
        let offer = self.store.settings.offer_stash;
        let (a1, a2, l2) = (args.clone(), args, label.to_string());
        self.op(
            label,
            false,
            move |g, c| c.run(g, &refs_of(&a1)),
            Some(Box::new(move |a, r| {
                if !offer || !matches!(r, Err(e) if e.contains("would be overwritten")) {
                    return false;
                }
                let f = vec![check("back", "Put my changes back afterwards", true)];
                let t = "You have changes that aren't committed and that switching would overwrite. Rivet can keep them safe in a stash.";
                a.form = Some(Form::new("Set your changes aside first?", t, "Stash and Switch", f, move |a, v| {
                    let back = v.on("back");
                    a.op(
                        &l2,
                        false,
                        move |g, c| {
                            c.run(g, &["stash", "push", "--include-untracked", "-m", "Set aside before switching"])?;
                            if let Err(e) = c.run(g, &refs_of(&a2)) {
                                // Nothing was switched, so the changes go straight back.
                                let _ = c.run(g, &["stash", "pop", "--index"]);
                                return Err(e);
                            }
                            if back {
                                c.run(g, &["stash", "pop"])?;
                            }
                            Ok(String::new())
                        },
                        None,
                    );
                }));
                true
            })),
        );
    }

    pub fn checkout_branch(&mut self, name: &str) {
        if let Some(w) = self.repo.as_ref().and_then(|r| r.elsewhere(name)).cloned() {
            return self.open_worktree(&w);
        }
        self.switch(&format!("Check out {name}"), vec!["switch".into(), name.into()]);
    }

    pub fn checkout_remote(&mut self, remote: &str, name: &str) {
        if self.repo.as_ref().is_some_and(|r| r.local(name).is_some()) {
            return self.checkout_branch(name);
        }
        let v = ["switch", "-c", name, "--track"].map(String::from).into_iter().chain([format!("{remote}/{name}")]).collect();
        self.switch(&format!("Check out {name}"), v);
    }

    pub fn checkout_rev(&mut self, rev: &str) {
        let v = vec!["switch".into(), "--detach".into(), rev.into()];
        let l = format!("Check out {}", nice(rev));
        let t = "You'll see the project as it was at that point, without being on a branch. To keep new work from there, create a branch.";
        self.form = Some(Form::new(&format!("Go to {}?", nice(rev)), t, "Check Out", vec![], move |a, _| a.switch(&l, v)));
    }

    pub fn revision_form(&mut self) {
        let f = vec![text("rev", "Revision", "", "v1.0")];
        let form = Form::new("Check out a revision", "Enter a branch, a tag or the start of a commit's number.", "Check Out", f, |a, v| {
            let n = v.text("rev");
            if a.repo.as_ref().is_some_and(|r| r.local(&n).is_some()) {
                a.checkout_branch(&n);
            } else {
                a.switch(&format!("Check out {n}"), vec!["switch".into(), "--detach".into(), n]);
            }
        });
        self.form = Some(form.check(|v| (v.text("rev").is_empty() || v.text("rev").starts_with('-')).then(|| "Enter what to check out.".into())));
    }

    pub fn branch_form(&mut self, start: Option<&str>) {
        let Some(r) = &self.repo else { return };
        if r.status.oid.is_none() {
            return self.message("Nothing to branch from", "Make a first commit; after that you can create branches.", "");
        }
        let locals = r.refs.locals.clone();
        let mut revs = self.rev_names();
        let start = start.map(nice).unwrap_or_else(|| "HEAD".into());
        if !revs.contains(&start) {
            revs.insert(0, start.clone());
        }
        let f = vec![text("name", "Name", "", "feature/my-idea"), choice("from", "Starting at", revs, &start), check("go", "Switch to the new branch", true)];
        let form = Form::new("New branch", "A branch lets you work on something without touching the rest.", "Create Branch", f, move |a, v| {
            let (n, from) = (v.text("name"), v.text("from"));
            // Not linked to the server's copy it starts from: publishing decides where it goes.
            if v.on("go") {
                a.switch("New branch", vec!["switch".into(), "-c".into(), n, "--no-track".into(), from]);
            } else {
                a.cmd("New branch", &["branch", "--no-track", &n, &from]);
            }
        });
        let clean = self.store.settings.clean_names;
        self.form = Some(form.clean(clean).check(move |v| check_new_branch(&v.text("name"), &locals).err()));
    }

    // ------------------------------------------------------------ worktrees

    pub fn open_worktree(&mut self, w: &Worktree) {
        if w.missing {
            let t = format!("The folder of the worktree \"{}\" isn't there. It may have been moved or deleted. If you don't need it any more, right-click it in the sidebar and choose Remove.", w.name());
            return self.message("Worktree not found", &t, &w.path);
        }
        self.open_repo(&w.path);
    }

    pub fn worktree_form(&mut self, start: Option<&str>) {
        let Some(r) = &self.repo else { return };
        if r.status.oid.is_none() {
            return self.message("Nothing to check out", "Make a first commit; after that you can add worktrees.", "");
        }
        let (locals, trees) = (r.refs.locals.clone(), r.refs.worktrees.clone());
        let home = Path::new(trees.iter().find(|w| w.main).map(|w| &w.path).unwrap_or(&r.path)).to_path_buf();
        let project = home.file_name().unwrap_or_default().to_string_lossy().to_string();
        let mut revs = self.rev_names();
        let start = start.map(nice).unwrap_or_else(|| "HEAD".into());
        if !revs.contains(&start) {
            revs.insert(0, start.clone());
        }
        let f = vec![
            choice("from", "Branch or revision", revs, &start),
            text("name", "New branch from there", "", "Leave empty to use the branch itself"),
            check("detach", "Without a branch, only to look around", false),
            Field::Folder { key: "dir", label: "Save in".into(), value: home.parent().unwrap_or(&home).to_string_lossy().to_string() },
            text("folder", "Folder name", "", "Named after the project and the branch"),
        ];
        let target = move |v: &Values| {
            let (n, b) = (v.text("folder"), v.text("name"));
            let b = if b.is_empty() { v.text("from") } else { b };
            Path::new(&v.text("dir")).join(if n.is_empty() { format!("{project}-{}", b.replace('/', "-")) } else { n })
        };
        let target2 = target.clone();
        let t = "A worktree is a second folder of the same project, so you can work on two branches side by side.";
        let form = Form::new("New worktree", t, "Create Worktree", f, move |a, v| {
            let (from, name, to) = (v.text("from"), v.text("name"), target(&v).to_string_lossy().to_string());
            let to2 = to.clone();
            let mut args = vec!["worktree".to_string(), "add".into()];
            if v.on("detach") {
                args.push("--detach".into());
            } else if !name.is_empty() {
                args.extend(["-b".into(), name, "--no-track".into()]);
            }
            args.extend([to, from]);
            a.op(
                "New worktree",
                false,
                move |g, c| c.run(g, &refs_of(&args)),
                Some(Box::new(move |a, r| {
                    if r.is_ok() {
                        a.open_repo(&to2);
                    }
                    false
                })),
            );
        });
        let clean = self.store.settings.clean_names;
        self.form = Some(form.clean(clean).check(move |v| {
            let (from, name, folder, dir) = (v.text("from"), v.text("name"), v.text("folder"), v.text("dir"));
            if v.on("detach") {
                if !name.is_empty() {
                    return Some("Choose one: a new branch, or no branch.".into());
                }
            } else if !name.is_empty() {
                if let Err(e) = check_new_branch(&name, &locals) {
                    return Some(e);
                }
            } else if !locals.iter().any(|b| b.name == from) {
                return Some("Enter a name for the new branch, or choose to go without one.".into());
            } else if let Some(w) = trees.iter().find(|w| w.branch.as_ref() == Some(&from)) {
                return Some(format!("\"{from}\" is already open in \"{}\". Enter a name for a new branch.", w.name()));
            }
            if folder.contains('/') || folder == "." || folder == ".." {
                return Some("Give the folder a simple name.".into());
            }
            let Some(real) = Path::new(&dir).canonicalize().ok().filter(|p| p.is_dir() && Path::new(&dir).is_absolute()) else {
                return Some("The folder to save in doesn't exist.".into());
            };
            if trees.iter().any(|w| real.starts_with(&w.path)) {
                return Some("Choose a folder outside the project.".into());
            }
            let p = target2(v);
            p.symlink_metadata().is_ok().then(|| format!("\"{}\" already exists there.", p.file_name().unwrap_or_default().to_string_lossy()))
        }));
    }

    /// Looks first at what would be lost, then asks.
    pub fn remove_worktree(&mut self, w: &Worktree) {
        if let Some(why) = &w.locked {
            let t = format!("Someone locked \"{}\" so it isn't removed by accident. Unlock it in Terminal first.", w.name());
            let why = if why.is_empty() { String::new() } else { format!("Reason: {why}\n") };
            return self.message("This worktree is locked", &t, &format!("{why}git worktree unlock \"{}\"", w.path));
        }
        let w = w.clone();
        self.spawn_repo(
            {
                let w = w.clone();
                move |g| g.only_in(&w)
            },
            move |a, lost| match lost {
                Ok((files, commits)) => a.ask_remove_worktree(w, files, commits),
                Err(e) => a.message("This worktree can't be read", "Rivet can't tell whether there is work in it that would be lost, so it was kept.", &e),
            },
        );
    }

    fn ask_remove_worktree(&mut self, w: Worktree, files: usize, commits: usize) {
        let many = |n: usize, one: &str, more: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {more}") };
        let mut t = if w.missing {
            "Its folder is already gone. Git will forget about it.".to_string()
        } else {
            "Its folder is deleted from this computer, also the files in it that Git ignores.".to_string()
        };
        if let Some(b) = &w.branch {
            t += &format!(" The branch \"{b}\" stays.");
        }
        let mut lost = vec![];
        if files > 0 {
            lost.push(many(files, "file with changes that aren't committed", "files with changes that aren't committed"));
        }
        if commits > 0 {
            lost.push(many(commits, "commit that no branch holds", "commits that no branch holds"));
        }
        let lost = lost.join(" and ");
        let f = if lost.is_empty() { vec![] } else { vec![check("force", &format!("Also throw away {lost}"), false)] };
        let path = w.path.clone();
        let mut form = Form::new(&format!("Remove the worktree \"{}\"?", w.name()), &t, "Remove", f, move |a, v| {
            let mut args = vec!["worktree".to_string(), "remove".into()];
            // Without this Git refuses when work was added since we looked.
            if v.on("force") {
                args.push("--force".into());
            }
            args.push(path.clone());
            a.op(
                "Remove worktree",
                false,
                move |g, c| c.run(g, &refs_of(&args)),
                Some(Box::new(move |a, r| {
                    if r.is_ok() {
                        a.store.bookmarks.retain(|b| b.path != path);
                        a.store.save();
                    }
                    false
                })),
            );
        });
        form.detail = w.path;
        let form = form.danger();
        self.form = Some(if lost.is_empty() { form } else { form.check(|v| (!v.on("force")).then(|| "There is work in it that exists nowhere else.".into())) });
    }

    pub fn tag_form(&mut self, start: Option<&str>) {
        let Some(r) = &self.repo else { return };
        let taken: Vec<String> = r.refs.tags.iter().map(|t| t.name.clone()).collect();
        let at = start.unwrap_or("HEAD").to_string();
        let f = vec![text("name", "Name", "", "v1.0"), Field::Area { key: "msg", label: "Note (optional)".into(), value: String::new() }];
        let t = format!("Puts a lasting name on {}, for example for a release.", nice(&at));
        let form = Form::new("New tag", &t, "Create Tag", f, move |a, v| {
            let (n, m) = (v.text("name"), v.text("msg"));
            if m.is_empty() {
                a.cmd("New tag", &["tag", "--", &n, &at]);
            } else {
                a.cmd("New tag", &["tag", "-a", "-m", &m, "--", &n, &at]);
            }
        });
        let clean = self.store.settings.clean_names;
        self.form = Some(form.clean(clean).check(move |v| {
            let n = v.text("name");
            check_ref_name(&n).err().or_else(|| taken.contains(&n).then(|| format!("A tag named \"{n}\" already exists.")))
        }));
    }

    pub fn push_tag(&mut self, name: &str) {
        let remotes = self.remote_names();
        if remotes.is_empty() {
            return self.remote_form(None);
        }
        let n = name.to_string();
        let t = format!("Sends the tag \"{name}\" to a server.");
        self.form = Some(Form::new("Publish tag", &t, "Publish", vec![choice("to", "To", remotes, "origin")], move |a, v| {
            a.cmd("Publish tag", &["push", "--progress", &v.text("to"), &format!("refs/tags/{n}")])
        }));
    }

    pub fn delete_tag(&mut self, name: &str) {
        let n = name.to_string();
        let t = "The commit it points to stays. On a server, the tag stays too.";
        self.form = Some(Form::new(&format!("Delete the tag \"{name}\"?"), t, "Delete", vec![], move |a, _| a.cmd("Delete tag", &["tag", "-d", "--", &n])).danger());
    }

    pub fn rename_branch(&mut self, name: &str) {
        let Some(r) = &self.repo else { return };
        let others: Vec<Branch> = r.refs.locals.iter().filter(|b| b.name != name).cloned().collect();
        let (old, path) = (name.to_string(), r.path.clone());
        let f = vec![text("name", "New name", name, "")];
        let form = Form::new("Rename branch", "Only your own copy gets the new name; a published copy keeps its old one.", "Rename", f, move |a, v| {
            let n = v.text("name");
            if let Some(b) = a.store.bookmark(&path) {
                for l in [&mut b.pinned, &mut b.archived] {
                    l.iter_mut().filter(|x| **x == old).for_each(|x| *x = n.clone());
                }
                a.store.save();
            }
            a.cmd("Rename branch", &["branch", "-m", "--", &old, &n]);
        });
        let clean = self.store.settings.clean_names;
        self.form = Some(form.clean(clean).check(move |v| check_new_branch(&v.text("name"), &others).err()));
    }

    pub fn delete_branches(&mut self, names: Vec<String>) {
        let Some(r) = &self.repo else { return };
        let list: Vec<Branch> = r.refs.locals.iter().filter(|b| names.contains(&b.name) && !b.head).cloned().collect();
        if list.is_empty() {
            return self.message("This branch is in use", "You are on this branch right now. Switch to another one first, then delete it.", "");
        }
        if let Some((b, w)) = list.iter().find_map(|b| r.elsewhere(&b.name).map(|w| (b, w))) {
            let t = format!("\"{}\" is open in the worktree \"{}\". Remove that worktree first, then delete the branch.", b.name, w.name());
            let path = w.path.clone();
            return self.message("This branch is in use", &t, &path);
        }
        let title = if list.len() == 1 { format!("Delete \"{}\"?", list[0].name) } else { format!("Delete {} branches?", list.len()) };
        let t = if list.iter().all(|b| b.merged) {
            "Everything in it is already part of the main branch, so no work gets lost."
        } else {
            "Some of its commits aren't in the main branch yet. They will be hard to get back."
        };
        let ups: Vec<(String, String)> = list.iter().filter_map(|b| self.upstream_parts(b)).collect();
        let mut f = vec![];
        if !ups.is_empty() {
            f.push(check("remote", if ups.len() == 1 { "Also delete it on the server, for everyone" } else { "Also delete them on the server, for everyone" }, false));
        }
        let form = Form::new(&title, t, "Delete", f, move |a, v| {
            let remote = v.on("remote");
            a.op(
                "Delete branch",
                false,
                move |g, _| {
                    for b in &list {
                        g.delete_branch(&b.name, &b.hash)?;
                    }
                    for (r, n) in ups.iter().filter(|_| remote) {
                        g.write(&["push", r, "--delete", &format!("refs/heads/{n}")])?;
                    }
                    Ok(String::new())
                },
                None,
            );
        });
        self.form = Some(form.danger());
    }

    pub fn delete_remote_branch(&mut self, remote: &str, name: &str) {
        let (r, n) = (remote.to_string(), name.to_string());
        let t = "It disappears from the server for everyone who uses this project.";
        let form = Form::new(&format!("Delete \"{name}\" on {remote}?"), t, "Delete on Server", vec![], move |a, _| {
            a.cmd("Delete on server", &["push", "--progress", &r, "--delete", &format!("refs/heads/{n}")])
        });
        self.form = Some(form.danger());
    }

    /// Pins or archives branches; Git itself isn't involved.
    pub fn mark(&mut self, names: &[String], archive: bool, on: bool) {
        let Some(path) = self.repo.as_ref().map(|r| r.path.clone()) else { return };
        let Some(b) = self.store.bookmark(&path) else { return };
        let (add, other) = if archive { (&mut b.archived, &mut b.pinned) } else { (&mut b.pinned, &mut b.archived) };
        add.retain(|x| !names.contains(x));
        if on {
            other.retain(|x| !names.contains(x));
            add.extend(names.iter().cloned());
        }
        self.store.save();
    }

    /// The names to choose from, with one that was asked for in front if it is a bare commit.
    fn other_revs(&self, wanted: Option<&str>) -> Vec<String> {
        let here = self.repo.as_ref().map(|r| r.head_label()).unwrap_or_default();
        let mut v = self.rev_names();
        v.retain(|x| x != "HEAD" && *x != here);
        if let Some(f) = wanted.map(nice).filter(|f| !v.contains(f)) {
            v.insert(0, f);
        }
        v
    }

    pub fn merge_form(&mut self, from: Option<&str>) {
        let Some(here) = self.repo.as_ref().map(|r| r.head_label()) else { return };
        let revs = self.other_revs(from);
        if revs.is_empty() {
            return self.message("Nothing to merge", "There is only one branch.", "");
        }
        let f = vec![
            choice("from", "Merge", revs, &from.map(nice).unwrap_or_default()),
            check("commit", "Commit right away if nothing collides", true),
            check("noff", "Always make a merge commit", false),
            check("squash", "Squash everything into one set of changes", false),
        ];
        self.form = Some(Form::new("Merge", &format!("Brings another branch's work into \"{here}\"."), "Merge", f, move |a, v| {
            let from = v.text("from");
            let mut args = vec!["merge"];
            if v.on("squash") {
                args.push("--squash");
            } else {
                if v.on("noff") || !v.on("commit") {
                    args.push("--no-ff");
                }
                args.push(if v.on("commit") { "--no-edit" } else { "--no-commit" });
            }
            args.push(&from);
            a.cmd("Merge", &args);
        }));
    }

    pub fn rebase_form(&mut self, onto: Option<&str>) {
        let Some(r) = &self.repo else { return };
        let Some(here) = r.status.branch.clone() else {
            return self.message("No branch checked out", "Check out a branch first; then you can rebase it.", "");
        };
        let now = onto.map(nice).or(r.refs.primary.clone()).unwrap_or_default();
        let revs = self.other_revs(onto);
        if revs.is_empty() {
            return self.message("Nothing to rebase onto", "There is only one branch.", "");
        }
        let f = vec![choice("onto", "On top of", revs, &now), check("stash", "Set aside my uncommitted changes meanwhile", true)];
        let t = format!("Replays the commits of \"{here}\" on top of another branch. They get new identities, so avoid this for commits others already use.");
        self.form = Some(Form::new("Rebase", &t, "Rebase", f, move |a, v| {
            let onto = v.text("onto");
            let mut args = vec!["rebase"];
            if v.on("stash") {
                args.push("--autostash");
            }
            args.push(&onto);
            a.cmd("Rebase", &args);
        }));
    }

    pub fn reset_form(&mut self, rev: Option<&str>) {
        let Some(here) = self.repo.as_ref().map(|r| r.head_label()) else { return };
        let how = vec!["Keep my files; the difference stays staged".into(), "Keep my files; nothing is staged".into(), "Throw away all changes since then".into()];
        let f = vec![text("rev", "Go back to", rev.unwrap_or("HEAD~1"), "a commit, branch or tag"), choice("how", "My files", how, "")];
        let t = format!("Moves \"{here}\" to another commit. Commits after it are no longer part of the branch; you can still find them in the Reflog for a while.");
        let form = Form::new("Reset HEAD to a revision", &t, "Reset", f, move |a, v| {
            let m = ["--soft", "--mixed", "--hard"][v.pick("how").min(2)];
            a.cmd("Reset", &["reset", m, &v.text("rev"), "--"]);
        });
        self.form = Some(form.danger().check(|v| (v.text("rev").is_empty() || v.text("rev").starts_with('-')).then(|| "Say which commit to go back to.".into())));
    }

    pub fn compare_form(&mut self) {
        let revs = self.rev_names();
        let base = self.repo.as_ref().and_then(|r| r.refs.primary.clone()).unwrap_or_default();
        let f = vec![choice("a", "From", revs.clone(), &base), choice("b", "To", revs, "HEAD")];
        self.form = Some(Form::new("Compare revisions", "Shows what changed between two points of the project.", "Compare", f, |a, v| {
            a.go(View::Compare(v.text("a"), v.text("b")))
        }));
    }

    // ------------------------------------------------------------ commits

    pub fn undo_commit(&mut self) {
        let Some(oid) = self.repo.as_ref().and_then(|r| r.status.oid.clone()) else {
            return self.message("Nothing to undo", "There are no commits yet.", "");
        };
        self.spawn_repo(
            move |g| (g.commit_info(&oid), g.text(&["for-each-ref", "--contains", &oid, "--format=%(refname:short)", "refs/remotes"]).unwrap_or_default()),
            |a, (c, published)| {
                let Ok(c) = c else { return };
                let Some(p) = c.parents.first().cloned() else {
                    return a.message("This is the first commit", "There is nothing before it to go back to.", "");
                };
                let mut t = format!("\"{}\" is taken back. Its changes stay in your files, ready to commit again.", c.subject);
                if !published.is_empty() {
                    t += "\n\nThis commit is already on a server. Undoing it here doesn't undo it there.";
                }
                a.form = Some(Form::new("Undo the last commit?", &t, "Undo Commit", vec![], move |a, _| {
                    a.op(
                        "Undo commit",
                        false,
                        move |g, k| k.run(g, &["reset", "--soft", &p]),
                        Some(Box::new(move |a, r| {
                            if let (Ok(_), Some(x)) = (r, &mut a.repo) {
                                if x.subject.is_empty() && x.body.is_empty() {
                                    (x.subject, x.body) = (c.subject, c.body);
                                }
                                a.go(View::Working);
                            }
                            false
                        })),
                    );
                }));
            },
        );
    }

    pub fn rewrite_form(&mut self, c: &Commit, what: Rewrite) {
        let h = c.hash.clone();
        let warn = "The commits after it get new identities. Avoid this for commits others already use.";
        let run = |a: &mut App, h: String, w: Rewrite| a.op("Change commit", false, move |g, _| g.rewrite(&h, &w), None);
        self.form = Some(match what {
            Rewrite::Message(_) => {
                let f = vec![text("s", "Subject", &c.subject, ""), Field::Area { key: "b", label: "Description".into(), value: c.body.clone() }];
                let form = Form::new("Edit commit message", warn, "Save", f, move |a, v| {
                    let (s, b) = (v.text("s"), v.text("b"));
                    run(a, h, Rewrite::Message(if b.is_empty() { s } else { format!("{s}\n\n{b}") }))
                });
                form.check(|v| v.text("s").is_empty().then(|| "A commit needs a subject.".into()))
            }
            Rewrite::JoinWithParent => {
                let t = format!("\"{}\" becomes part of the previous commit, which keeps its own message. {warn}", c.subject);
                Form::new("Join with the commit before it?", &t, "Join", vec![], move |a, _| run(a, h, Rewrite::JoinWithParent)).danger()
            }
            Rewrite::Remove => {
                let t = format!("The changes of \"{}\" disappear from the branch. {warn}", c.subject);
                Form::new("Remove this commit?", &t, "Remove", vec![], move |a, _| run(a, h, Rewrite::Remove)).danger()
            }
        });
    }

    pub fn cherry_pick(&mut self, c: &Commit) {
        let mut v = vec!["cherry-pick"];
        if c.parents.len() > 1 {
            v.extend(["-m", "1"]);
        }
        v.push(&c.hash);
        self.cmd("Cherry-pick", &v);
    }

    pub fn revert(&mut self, c: &Commit) {
        let (h, merge) = (c.hash.clone(), c.parents.len() > 1);
        let t = format!("Rivet makes a new commit that undoes \"{}\". The original stays in the history.", c.subject);
        self.form = Some(Form::new("Revert this commit?", &t, "Revert", vec![], move |a, _| {
            let mut v = vec!["revert", "--no-edit"];
            if merge {
                v.extend(["-m", "1"]);
            }
            v.push(&h);
            a.cmd("Revert", &v);
        }));
    }

    pub fn save_patch(&mut self, c: &Commit) {
        let name: String = c.subject.chars().map(|x| if x.is_alphanumeric() { x } else { '-' }).take(50).collect();
        let Some(to) = rfd::FileDialog::new().set_file_name(format!("{name}.patch")).save_file() else { return };
        let h = c.hash.clone();
        self.op(
            "Save patch",
            false,
            move |g, _| {
                let b = g.read(&["format-patch", "-1", "--stdout", &h])?;
                std::fs::write(&to, b).map(|_| String::new()).map_err(|e| e.to_string())
            },
            None,
        );
    }

    pub fn apply_patch_file(&mut self) {
        let Some(p) = rfd::FileDialog::new().add_filter("Patch", &["patch", "diff"]).pick_file() else { return };
        self.op("Apply patch", false, move |g, c| c.run(g, &["apply", "--3way", "--", &p.to_string_lossy()]), None);
    }

    pub fn export(&mut self, rev: &str) {
        let Some(name) = self.repo.as_ref().map(|r| r.name.clone()) else { return };
        let file = format!("{name}-{}.zip", nice(rev).replace('/', "-"));
        let Some(to) = rfd::FileDialog::new().set_file_name(file).save_file() else { return };
        let rev = rev.to_string();
        self.op("Export", false, move |g, c| c.run(g, &["archive", "--format=zip", "-o", &to.to_string_lossy(), &rev]), None);
    }
}
