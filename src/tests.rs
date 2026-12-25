//! Uses the real window the way a person does: finds things by their label, clicks, types,
//! and then asks Git whether the right thing happened. Only throwaway projects are touched.

use crate::app::App;
use crate::git::*;
use crate::shell;
use crate::state::*;
use egui::accesskit::Role;
use egui::*;
use std::path::Path;
use std::time::{Duration, Instant};

struct Hand {
    app: App,
    ctx: Context,
    start: Instant,
    seen: Vec<(String, Role, Rect)>,
}

fn fresh(name: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-projects").join(format!("{stamp}-ui-{name}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

impl Hand {
    /// Opens a new practice project in a window that only exists in memory.
    fn new(name: &str) -> Self {
        let root = make_practice(&find_git(""), &fresh(name)).unwrap();
        let g = Git::new(find_git(""), &root);
        for (k, v) in [("user.name", "Test"), ("user.email", "test@example.com"), ("commit.gpgsign", "false")] {
            g.write(&["config", k, v]).unwrap();
        }
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut app = App::new(ctx.clone(), true);
        // Not the settings of the person whose computer this runs on.
        app.store.settings = Default::default();
        app.store.bookmarks.clear();
        app.open_repo(&root.to_string_lossy());
        let mut h = Hand { app, ctx, start: Instant::now(), seen: vec![] };
        h.settle();
        h
    }

    fn git(&self) -> &Git {
        &self.app.repo.as_ref().unwrap().git
    }

    fn repo(&self) -> &Repo {
        self.app.repo.as_ref().unwrap()
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1180.0, 740.0))),
            time: Some(self.start.elapsed().as_secs_f64()),
            focused: true,
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        let out = self.ctx.run(input, |ctx| {
            app.tick();
            shell::draw(app, ctx);
        });
        if let Some(u) = out.platform_output.accesskit_update {
            let nodes: std::collections::HashMap<_, _> = u.nodes.iter().map(|(i, n)| (*i, n)).collect();
            let mut todo: Vec<_> = u.tree.map(|t| t.root).into_iter().collect();
            self.seen.clear();
            // In the order things are drawn, so what lies on top comes last.
            while let Some(i) = todo.pop() {
                let Some(n) = nodes.get(&i) else { continue };
                todo.extend(n.children().iter().rev());
                if let Some(b) = n.bounds() {
                    let r = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
                    self.seen.push((n.label().or(n.value()).unwrap_or_default().to_string(), n.role(), r));
                }
            }
        }
    }

    fn settle(&mut self) {
        let t = Instant::now();
        let mut calm = 0;
        while calm < 4 {
            self.frame(vec![]);
            calm = if self.app.idle() { calm + 1 } else { 0 };
            assert!(t.elapsed() < Duration::from_secs(20), "Rivet never became quiet");
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    fn sees(&self, label: &str) -> bool {
        self.seen.iter().any(|s| s.0 == label)
    }

    fn press(&mut self, p: Pos2) {
        let b = |pressed| egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![egui::Event::PointerMoved(p)]);
        self.frame(vec![b(true)]);
        self.frame(vec![b(false)]);
    }

    fn click_at(&mut self, p: Pos2) {
        self.press(p);
        self.settle();
    }

    /// Clicks what carries this label; the one drawn last lies on top.
    fn click(&mut self, label: &str) {
        let hit = self.seen.iter().rev().find(|s| s.0 == label && s.1 != Role::Label).or(self.seen.iter().rev().find(|s| s.0 == label)).cloned();
        let Some((_, _, r)) = hit else {
            let all: Vec<&str> = self.seen.iter().map(|s| s.0.as_str()).filter(|s| !s.is_empty()).collect();
            panic!("nothing is called {label:?}; there is {all:?}");
        };
        self.click_at(r.center());
    }

    fn field(&mut self, n: usize) {
        let mut f: Vec<Rect> = self.seen.iter().filter(|s| matches!(s.1, Role::TextInput | Role::MultilineTextInput)).map(|s| s.2).collect();
        f.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
        let p = f[n].left_center() + vec2(4.0, 0.0);
        self.click_at(p);
    }

    fn write(&mut self, s: &str) {
        self.frame(vec![egui::Event::Text(s.into())]);
        self.settle();
    }

    fn key(&mut self, key: Key) {
        let e = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        self.frame(vec![e(true), e(false)]);
        self.settle();
    }

    fn act(&mut self, a: Action) {
        self.app.act(a);
        self.settle();
    }

    /// The title of the dialog on screen, if there is one.
    fn asks(&self) -> &str {
        self.app.form.as_ref().map(|f| f.title.as_str()).unwrap_or("")
    }

    fn log(&self) -> String {
        self.git().text(&["log", "-1", "--format=%s|%b", "--name-only"]).unwrap().replace("\n\n", "\n").replace("\n\n", "\n")
    }
}

#[test]
fn ticks_a_file_and_commits_it() {
    let mut h = Hand::new("commit");
    h.click("Stage news.html");
    assert_eq!(h.git().text(&["diff", "--cached", "--name-only"]).unwrap(), "news.html");
    h.field(0);
    h.write("Add a news page");
    h.field(1);
    h.write("It is short.");
    h.click("Commit");
    assert_eq!(h.asks(), "");
    assert_eq!(h.log(), "Add a news page|It is short.\nnews.html");
    assert_eq!((h.repo().subject.as_str(), h.repo().status.files.len()), ("", 2));
    // Taking it back leaves the file staged and the message in place.
    h.act(Action::UndoCommit);
    assert_eq!(h.asks(), "Undo the last commit?");
    h.click("Undo Commit");
    assert_eq!((h.repo().subject.as_str(), h.repo().body.as_str()), ("Add a news page", "It is short."));
    assert_eq!(h.git().text(&["diff", "--cached", "--name-only"]).unwrap(), "news.html");
}

#[test]
fn commits_without_staging_after_asking() {
    let mut h = Hand::new("ask");
    h.field(0);
    h.write("Everything");
    h.click("Commit");
    assert_eq!(h.asks(), "Nothing is staged");
    h.click("Stage All and Commit");
    assert!(h.git().status().unwrap().files.is_empty());
    assert!(h.log().starts_with("Everything|"));
    // Amending brings the old message back and makes no second commit.
    let n = h.git().text(&["rev-list", "--count", "HEAD"]).unwrap();
    h.click("Amend");
    assert_eq!(h.repo().subject, "Everything");
    h.field(0);
    h.key(Key::End);
    h.write(" at once");
    h.click("Amend Commit");
    assert!(h.log().starts_with("Everything at once|"));
    assert_eq!(h.git().text(&["rev-list", "--count", "HEAD"]).unwrap(), n);
}

#[test]
fn stages_and_discards_parts_of_a_file() {
    let mut h = Hand::new("parts");
    h.click("M style.css");
    // The change to the font is the second line of the file: click it, then its replacement.
    let top = h.seen.iter().find(|s| s.0 == "Stage Chunk").unwrap().2.max.y + 4.0;
    h.click_at(pos2(800.0, top + 17.0 * 1.5));
    h.click_at(pos2(800.0, top + 17.0 * 2.5));
    h.click("Stage 2 Lines");
    let staged = h.git().text(&["diff", "--cached"]).unwrap();
    assert!(staged.contains("+  font-family: Georgia") && !staged.contains("8b4513"), "{staged}");
    assert_eq!(h.repo().status.files.iter().find(|f| f.path == "style.css").unwrap().staged(), Staged::Partly);
    h.click("Staged");
    h.click("Unstage Chunk");
    assert_eq!(h.git().text(&["diff", "--cached"]).unwrap(), "");
    h.click("Discard Chunk");
    assert_eq!(h.asks(), "Discard this chunk?");
    // Enter alone must not throw anything away.
    h.key(Key::Enter);
    assert!(h.git().text(&["diff", "--name-only"]).unwrap().contains("style.css"));
    h.click("Discard");
    assert_eq!(h.git().text(&["diff", "--name-only"]).unwrap(), "index.html");
}

#[test]
fn makes_a_branch_and_deletes_a_finished_one() {
    let mut h = Hand::new("branch");
    h.click("New branch");
    h.write("main");
    h.key(Key::Enter);
    assert_eq!(h.asks(), "New branch", "a name that is taken must not go through");
    h.write("-two");
    h.key(Key::Enter);
    assert_eq!(h.repo().status.branch.as_deref(), Some("main-two"));
    assert_eq!(h.repo().status.files.len(), 3, "changes come along");
    h.click("feature/opening-hours");
    assert!(h.sees("Safe to delete"));
    h.click("Delete Branch…");
    h.click("Delete");
    assert!(h.repo().local("feature/opening-hours").is_none());
    assert_eq!(h.repo().view, View::History(Some("HEAD".into())));
}

#[test]
fn only_a_real_double_click_switches_branches() {
    let mut h = Hand::new("double");
    h.git().write(&["stash", "push", "-q", "-u"]).unwrap();
    h.act(Action::Refresh);
    let at = |h: &Hand, l: &str| h.seen.iter().find(|s| s.0 == l).unwrap().2.center();
    let (a, b) = (at(&h, "feature/opening-hours"), at(&h, "feature/order-form"));
    // Two quick clicks on two branches only look at them.
    h.press(a);
    h.press(b);
    h.settle();
    assert_eq!(h.repo().status.branch.as_deref(), Some("main"));
    assert_eq!(h.repo().view, View::History(Some("refs/heads/feature/order-form".into())));
    std::thread::sleep(Duration::from_millis(700));
    h.press(b);
    h.press(b);
    h.settle();
    assert_eq!(h.repo().status.branch.as_deref(), Some("feature/order-form"));
}

#[test]
fn pushes_fetches_and_pulls() {
    let mut h = Hand::new("sync");
    assert_eq!(h.repo().status.ahead, 1);
    h.click("Push: send your commits to the server");
    assert_eq!(h.asks(), "");
    assert_eq!(h.repo().status.ahead, 0);
    // Someone else adds a commit on the server.
    let other = h.git().dir.parent().unwrap().join("other");
    let server = h.git().text(&["remote", "get-url", "origin"]).unwrap();
    h.git().write(&["clone", "-q", &server, &other.to_string_lossy()]).unwrap();
    let o = Git::new(find_git(""), &other);
    std::fs::write(other.join("theirs.txt"), "hi").unwrap();
    o.write(&["add", "-A"]).unwrap();
    o.write(&["-c", "user.name=O", "-c", "user.email=o@example.com", "-c", "commit.gpgsign=false", "commit", "-qm", "From elsewhere"]).unwrap();
    o.write(&["push", "-q"]).unwrap();
    h.click("Fetch: look for news on the server");
    assert_eq!(h.repo().status.behind, 1);
    h.click("Pull: bring in new commits from the server");
    assert_eq!(h.repo().status.behind, 0);
    assert!(h.log().starts_with("From elsewhere|"));
}

#[test]
fn sets_changes_aside_when_they_block_a_switch() {
    let mut h = Hand::new("aside");
    h.app.checkout_branch("feature/order-form");
    h.settle();
    assert_eq!(h.asks(), "Set your changes aside first?");
    h.click("Put my changes back afterwards");
    h.click("Stash and Switch");
    assert_eq!(h.repo().status.branch.as_deref(), Some("feature/order-form"));
    assert!(h.repo().status.files.is_empty());
    assert_eq!(h.repo().stashes.len(), 2);
}

#[test]
fn saves_and_applies_a_stash() {
    let mut h = Hand::new("stash");
    h.click("Save stash");
    h.write("half done");
    h.key(Key::Enter);
    assert!(h.repo().status.files.is_empty());
    h.click("Stashes");
    assert!(h.repo().stashes[0].message.ends_with("half done"));
    h.click("Apply…");
    h.click("Remove the stash afterwards");
    h.click("Apply");
    assert_eq!((h.repo().status.files.len(), h.repo().stashes.len()), (3, 1));
}

#[test]
fn walks_through_a_conflict() {
    let mut h = Hand::new("conflict");
    {
        let g = h.git();
        g.write(&["stash", "push", "-q", "-u"]).unwrap();
        g.write(&["switch", "-qc", "other"]).unwrap();
        std::fs::write(g.dir.join("README.md"), "theirs\n").unwrap();
        g.write(&["commit", "-qam", "theirs"]).unwrap();
        g.write(&["switch", "-q", "main"]).unwrap();
        std::fs::write(g.dir.join("README.md"), "ours\n").unwrap();
        g.write(&["commit", "-qam", "ours"]).unwrap();
    }
    h.act(Action::Refresh);
    h.app.merge_form(Some("refs/heads/other"));
    h.settle();
    h.click("Merge");
    assert_eq!(h.asks(), "Some files need your decision");
    h.click("OK");
    assert_eq!(h.repo().status.op, Some(OpState::Merge));
    h.click("! README.md");
    h.click("Take Theirs");
    h.click("Finish Merge");
    assert_eq!(h.repo().status.op, None);
    assert_eq!(std::fs::read_to_string(h.git().dir.join("README.md")).unwrap(), "theirs\n");
    assert!(h.log().starts_with("Merge branch 'other'|"));
}

#[test]
fn makes_opens_and_removes_worktrees() {
    let mut h = Hand::new("trees");
    let root = h.repo().path.clone();
    assert!(!h.sees("Worktrees"));
    h.act(Action::NewWorktree);
    h.write("side/one");
    h.click("Create Worktree");
    assert_eq!(h.asks(), "");
    // The new one opens, with the branch and without the changes of the first.
    let side = h.repo().path.clone();
    assert_eq!(side, format!("{root}-side-one"));
    assert_eq!((h.repo().status.branch.as_deref(), h.repo().status.files.len()), (Some("side/one"), 0));
    assert!(h.sees("Worktrees"));
    std::fs::write(Path::new(&side).join("only here.txt"), "x").unwrap();
    h.click(&format!("Worktree {}", Path::new(&root).file_name().unwrap().to_string_lossy()));
    assert_eq!(h.repo().path, root);
    // Checking out a branch that is open elsewhere goes there, and it can't be deleted.
    h.app.delete_branches(vec!["side/one".into()]);
    h.settle();
    assert_eq!(h.asks(), "This branch is in use");
    h.click("OK");
    h.app.checkout_branch("side/one");
    h.settle();
    assert_eq!(h.repo().path, side);
    h.app.checkout_branch("main");
    h.settle();
    assert_eq!(h.repo().path, root);
    // A branch that is in use can't be opened twice.
    h.app.worktree_form(Some("refs/heads/side/one"));
    h.settle();
    h.click("Create Worktree");
    assert_eq!(h.asks(), "New worktree");
    h.key(Key::Escape);
    // Work that exists nowhere else is only thrown away on purpose.
    let w = h.repo().elsewhere("side/one").unwrap().clone();
    h.app.remove_worktree(&w);
    h.settle();
    h.click("Remove");
    assert!(Path::new(&side).join("only here.txt").exists());
    h.click("Also throw away 1 file with changes that aren't committed");
    h.click("Remove");
    assert_eq!(h.asks(), "");
    assert!(!Path::new(&side).exists() && h.repo().local("side/one").is_some());
    assert!(!h.app.store.bookmarks.iter().any(|b| b.path == side));
    assert!(!h.sees("Worktrees"));
}

#[test]
fn worktrees_without_a_branch_locked_or_gone() {
    let mut h = Hand::new("trees-odd");
    h.app.worktree_form(None);
    h.settle();
    h.click("Without a branch, only to look around");
    h.click("Create Worktree");
    let side = h.repo().path.clone();
    assert_eq!(h.repo().status.branch, None);
    h.git().write(&["commit", "-q", "--allow-empty", "-m", "loose"]).unwrap();
    h.app.checkout_branch("main");
    h.settle();
    let tree = |h: &Hand| h.repo().refs.worktrees.iter().find(|w| w.path == side).cloned().unwrap();
    h.app.remove_worktree(&tree(&h));
    h.settle();
    assert!(h.sees("Also throw away 1 commit that no branch holds"));
    h.key(Key::Escape);
    h.git().write(&["worktree", "lock", &side]).unwrap();
    h.act(Action::Refresh);
    h.app.remove_worktree(&tree(&h));
    assert_eq!(h.asks(), "This worktree is locked");
    h.settle();
    h.click("OK");
    h.git().write(&["worktree", "unlock", &side]).unwrap();
    std::fs::rename(&side, format!("{side}-moved")).unwrap();
    h.act(Action::Refresh);
    assert!(tree(&h).missing);
    h.app.open_worktree(&tree(&h));
    assert_eq!(h.asks(), "Worktree not found");
    h.settle();
    h.click("OK");
    // The folder is gone, but its commit would still be lost.
    h.app.remove_worktree(&tree(&h));
    h.settle();
    h.click("Remove");
    assert_eq!(h.repo().refs.worktrees.len(), 2);
    h.click("Also throw away 1 commit that no branch holds");
    h.click("Remove");
    assert_eq!(h.asks(), "");
    assert_eq!(h.repo().refs.worktrees.len(), 1);
}

#[test]
fn finds_things_quickly() {
    let mut h = Hand::new("find");
    h.act(Action::QuickOpen);
    h.write("order");
    h.key(Key::Enter);
    assert_eq!(h.repo().view, View::History(Some("refs/heads/feature/order-form".into())));
    h.act(Action::QuickActions);
    h.write("reflog");
    h.key(Key::Enter);
    assert_eq!(h.repo().view, View::Reflog);
    h.act(Action::Back);
    assert_eq!(h.repo().view, View::History(Some("refs/heads/feature/order-form".into())));
}

#[test]
fn every_screen_draws() {
    let mut h = Hand::new("screens");
    let hash = h.repo().status.oid.clone().unwrap();
    for v in [
        View::History(None),
        View::FileHistory(None, "style.css".into()),
        View::Compare("feature/order-form".into(), "HEAD".into()),
        View::Blame(Some(hash), "index.html".into()),
        View::Blame(None, "not-there".into()),
        View::Stashes,
        View::Pulls,
        View::Review,
        View::Reflog,
        View::Settings,
    ] {
        h.app.go(v);
        h.settle();
    }
    h.app.go(View::History(Some("HEAD".into())));
    h.settle();
    h.click("Unfold All");
    h.act(Action::Preferences);
    for tab in ["Git", "Changes", "History & Branches", "General"] {
        h.click(tab);
    }
    h.click("Done");
    assert!(!h.sees("Rivet 9.9.9 is available"));
    h.app.update = Some("9.9.9".into());
    for m in [Mode::Services, Mode::Repos, Mode::Repo] {
        h.app.mode = m;
        h.settle();
        assert!(h.sees("Rivet 9.9.9 is available"), "{m:?}");
    }
    for a in [Action::NewTag, Action::NewWorktree, Action::Rebase, Action::Push, Action::Pull, Action::Reset, Action::Compare, Action::Checkout, Action::AddRemote, Action::Clone, Action::SaveStash, Action::DiscardAll] {
        h.act(a);
        assert_ne!(h.asks(), "", "{a:?}");
        h.key(Key::Escape);
        assert_eq!(h.asks(), "", "{a:?}");
    }
    h.act(Action::Services);
    h.act(Action::CloseRepo);
    assert!(h.app.repo.is_none());
    h.frame(vec![]);
}

#[test]
fn an_empty_project_gets_its_first_commit() {
    let mut h = Hand::new("empty");
    let d = fresh("new");
    h.app.init_repo(&d.to_string_lossy());
    h.settle();
    for v in [View::History(Some("HEAD".into())), View::History(None), View::Review, View::Reflog, View::Stashes, View::Working] {
        h.app.go(v);
        h.settle();
    }
    std::fs::write(d.join("a file.txt"), "one\n").unwrap();
    for (k, v) in [("user.name", "Test"), ("user.email", "test@example.com"), ("commit.gpgsign", "false")] {
        h.git().write(&["config", k, v]).unwrap();
    }
    h.act(Action::Refresh);
    h.click("Stage All");
    h.field(0);
    h.write("First");
    h.click("Commit");
    assert_eq!(h.log(), "First|\na file.txt");
}
