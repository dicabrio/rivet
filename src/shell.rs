//! The frame of the window: sidebar, toolbar, dialogs, quick search, settings.

use crate::app::App;
use crate::git::*;
use crate::settings::*;
use crate::state::*;
use crate::ui::*;
use crate::views;
use egui::*;
use std::collections::HashSet;

/// Things to do after drawing, when the project is back in its place.
pub type Later = Vec<Box<dyn FnOnce(&mut App)>>;

pub fn then(q: &mut Later, f: impl FnOnce(&mut App) + 'static) {
    q.push(Box::new(f));
}

/// "shift+cmd+F" the way menus show it: ⇧⌘F.
pub fn keys(s: &str) -> String {
    let mut out = String::new();
    for (name, sign) in [("ctrl+", "⌃"), ("alt+", "⌥"), ("shift+", "⇧"), ("cmd+", "⌘")] {
        if s.contains(name) {
            out += if cfg!(target_os = "macos") {
                sign
            } else {
                match name {
                    "ctrl+" => "Alt+",
                    "alt+" => "Win+",
                    "shift+" => "Shift+",
                    _ => "Ctrl+",
                }
            };
        }
    }
    let last = s.rsplit('+').next().unwrap_or("");
    out + if last == "Backspace" { "⌫" } else { last }
}

pub fn draw(app: &mut App, ctx: &Context) {
    let t = th(ctx);
    let mut later: Later = vec![];
    let side = Frame::new().fill(t.side);
    SidePanel::left("side").default_width(236.0).width_range(200.0..=380.0).frame(side).show_separator_line(true).show(ctx, |ui| sidebar(app, ui, &mut later));
    CentralPanel::default().frame(Frame::new().fill(t.bg)).show(ctx, |ui| {
        TopBottomPanel::top("bar").exact_height(52.0).frame(Frame::new().fill(t.bg)).show_inside(ui, |ui| toolbar(app, ui, &mut later));
        CentralPanel::default().frame(Frame::new().fill(t.bg)).show_inside(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            match app.mode {
                Mode::Services => views::services(app, ui),
                Mode::Repos => views::projects(app, ui, &mut later),
                Mode::Repo => {
                    if let Some(mut r) = app.repo.take() {
                        views::repo(app, &mut r, ui, &mut later);
                        app.repo = Some(r);
                    }
                }
            }
        });
    });
    for f in later {
        f(app);
    }
    if app.show_activity {
        activity(app, ctx);
    }
    if app.prefs.is_some() {
        settings(app, ctx);
    }
    if app.palette.is_some() {
        palette(app, ctx);
    }
    if app.form.is_some() {
        form(app, ctx);
    }
    if let Some((s, _)) = &app.toast {
        Area::new(Id::new("toast")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0)).order(Order::Tooltip).interactable(false).show(ctx, |ui| {
            Frame::new().fill(Color32::from_rgba_unmultiplied(30, 30, 33, 235)).corner_radius(9).inner_margin(Margin::symmetric(16, 9)).show(ui, |ui| {
                ui.label(RichText::new(s).color(Color32::WHITE));
            });
        });
    }
    drop_folder(app, ctx);
}

/// A folder dropped on the window is opened as a project.
fn drop_folder(app: &mut App, ctx: &Context) {
    let dropped = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()));
    if let Some(p) = dropped.filter(|p| p.is_dir()) {
        app.open_repo(&p.to_string_lossy());
    }
    if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
        let t = th(ctx);
        let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("drop")));
        let r = ctx.screen_rect().shrink(8.0);
        p.rect(r, 12.0, t.accent.gamma_multiply(0.12), pen(2.0, t.accent), StrokeKind::Inside);
        p.text(r.center(), Align2::CENTER_CENTER, "Drop a project folder to open it", bold(18.0), t.accent);
    }
}

/// Lets the window be moved by its empty parts, since it has no title bar of its own.
fn drag_area(ui: &mut Ui, r: Rect, id: &str) {
    let res = ui.interact(r, Id::new(id), Sense::click_and_drag());
    if res.drag_started_by(PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if res.double_clicked() {
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
    }
}

// ---------------------------------------------------------------- sidebar

enum Row {
    Section(&'static str, &'static str),
    Item(Icon, &'static str, View, usize),
    Folder(String, String, usize),
    Local(usize, String, usize),
    Remote(usize),
    Far(usize, usize, String, usize),
    Tag(usize),
    Tree(usize),
    Gap,
}

/// Turns "a/b" and "a/c" into a folder "a" with "b" and "c" in it.
fn tree(names: &[(usize, &str)], section: &str, base: usize, group: bool, folded: &HashSet<String>, add: &mut dyn FnMut(Result<(usize, String), (String, String)>, usize)) {
    let mut sorted: Vec<(usize, &str)> = names.to_vec();
    sorted.sort_by_key(|n| n.1.to_lowercase());
    if !group {
        for (i, n) in sorted {
            add(Ok((i, n.to_string())), base);
        }
        return;
    }
    let mut seen: HashSet<String> = HashSet::new();
    for (i, n) in sorted {
        let parts: Vec<&str> = n.split('/').collect();
        let mut path = String::new();
        let mut hidden = false;
        for (d, p) in parts[..parts.len() - 1].iter().enumerate() {
            path = format!("{path}{p}/");
            let key = format!("{section}:{path}");
            if !hidden && seen.insert(key.clone()) {
                add(Err((p.to_string(), key.clone())), base + d);
            }
            hidden |= folded.contains(&key);
        }
        if !hidden {
            add(Ok((i, parts[parts.len() - 1].to_string())), base + parts.len() - 1);
        }
    }
}

/// Tags, archived branches and the like start folded; everything else starts open.
fn is_open(folded: &HashSet<String>, key: &str) -> bool {
    let starts_closed = matches!(key, "sec:Tags" | "sec:Archived");
    folded.contains(key) == starts_closed
}

fn sidebar(app: &mut App, ui: &mut Ui, later: &mut Later) {
    let t = th(ui.ctx());
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let full = ui.max_rect();
    let head = Rect::from_min_size(full.min, vec2(full.width(), 52.0));
    drag_area(ui, head, "drag side");
    ui.allocate_new_ui(UiBuilder::new().max_rect(head.shrink2(vec2(10.0, 0.0))).layout(Layout::right_to_left(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (i, tip, m) in [(Icon::Flow, "The open project", Mode::Repo), (Icon::Drive, "All projects", Mode::Repos), (Icon::Cloud, "Services", Mode::Services)] {
            if icon_button(ui, i, tip, m != Mode::Repo || app.repo.is_some(), app.mode == m).clicked() {
                app.mode = m;
            }
        }
    });
    ui.advance_cursor_after_rect(head);
    TopBottomPanel::bottom("jobs").frame(Frame::new().inner_margin(Margin::symmetric(10, 6))).show_separator_line(false).show_inside(ui, |ui| jobs(app, ui));
    if let Some(v) = &app.update {
        TopBottomPanel::bottom("update").frame(Frame::new()).show_inside(ui, |ui| {
            let res = side_row(ui, Icon::PullDown, &format!("Rivet {v} is available"), false, 0, "");
            if res.on_hover_text("Open the download page").clicked() {
                crate::work::open_web(crate::hosting::DOWNLOAD);
            }
        });
    }
    match app.mode {
        Mode::Repo => {
            if let Some(mut r) = app.repo.take() {
                refs_list(app, &mut r, ui, later);
                app.repo = Some(r);
            }
        }
        Mode::Repos => {
            section(ui, "Rivet");
            side_row(ui, Icon::Drive, "Projects", true, 0, &app.store.bookmarks.len().to_string());
            ui.add_space(12.0);
            section(ui, "Add a project");
            for (i, l, a) in [
                (Icon::Folder, "Open a Folder…", Action::OpenRepo),
                (Icon::Globe, "Clone from a Server…", Action::Clone),
                (Icon::Plus, "Start a New Project…", Action::CreateRepo),
                (Icon::Review, "Practice Project", Action::Practice),
            ] {
                if side_row(ui, i, l, false, 0, "").clicked() {
                    then(later, move |a2| a2.act(a));
                }
            }
        }
        Mode::Services => {
            section(ui, "Services");
            side_row(ui, Icon::Cloud, "GitHub", true, 0, "");
        }
    }
    let _ = t;
}

fn jobs(app: &mut App, ui: &mut Ui) {
    let t = th(ui.ctx());
    ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let mut child = ui.new_child(UiBuilder::new().max_rect(r).layout(Layout::right_to_left(Align::Center)));
    if icon_button(&mut child, Icon::Gear, "Settings", true, app.prefs.is_some()).clicked() {
        app.prefs = Some(0);
    }
    if icon_button(&mut child, Icon::Lines, "What Rivet did", true, app.show_activity).clicked() {
        app.show_activity = !app.show_activity;
    }
    let Some(run) = &app.running else { return };
    let line = run.line.lock().unwrap().clone();
    let label = run.label.clone();
    let stop = icon_button(&mut child, Icon::Close, "Stop this", true, false).clicked();
    let w = child.available_width();
    let a = child.available_rect_before_wrap();
    child.put(Rect::from_center_size(pos2(a.min.x + 8.0, r.center().y), vec2(14.0, 14.0)), Spinner::new().size(14.0));
    let two = !line.is_empty();
    put(&child, a.min.x + 22.0, r.center().y - if two { 7.0 } else { 0.0 }, &label, sans(12.0), t.text, w - 24.0);
    if two {
        put(&child, a.min.x + 22.0, r.center().y + 8.0, &line, sans(10.0), t.dim, w - 24.0);
    }
    if stop {
        app.cancel();
    }
}

fn section(ui: &mut Ui, s: &str) {
    let t = th(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    put(ui, r.min.x + 16.0, r.center().y, s, bold(11.5), t.dim, r.width());
}

fn side_row(ui: &mut Ui, i: Icon, label: &str, sel: bool, depth: usize, badge: &str) -> Response {
    let (r, res, fg, dim) = row(ui, 28.0, sel, true, label);
    let x = r.min.x + 16.0 + depth as f32 * 14.0;
    icon(ui.painter(), pos2(x + 8.0, r.center().y), 15.0, i, if sel { fg } else { th(ui.ctx()).accent });
    let mut end = r.max.x - 14.0;
    if !badge.is_empty() && badge != "0" {
        end = put_right(ui, end, r.center().y, badge, sans(11.5), dim) - 6.0;
    }
    put(ui, x + 23.0, r.center().y, label, sans(13.0), fg, end - x - 23.0);
    res
}

fn refs_list(app: &mut App, r: &mut Repo, ui: &mut Ui, later: &mut Later) {
    let s = &app.store.settings;
    let t = th(ui.ctx());
    let mark = app.store.bookmarks.iter().find(|b| b.path == r.path).cloned().unwrap_or_default();
    let mut rows = vec![
        Row::Section("Workspace", ""),
        Row::Item(Icon::Tray, "Working Copy", View::Working, r.status.files.len()),
        Row::Item(Icon::Clock, "History", View::History(Some("HEAD".into())), 0),
        Row::Item(Icon::Stash, "Stashes", View::Stashes, r.stashes.len()),
        Row::Item(Icon::Pull, "Pull Requests", View::Pulls, if r.pulls.which == 0 { r.pulls.list.len() } else { 0 }),
        Row::Item(Icon::Review, "Branches Review", View::Review, 0),
        Row::Item(Icon::Reflog, "Reflog", View::Reflog, 0),
        Row::Item(Icon::Gear, "Settings", View::Settings, 0),
        Row::Gap,
    ];
    {
        let f = &r.folded;
        let locals = |rows: &mut Vec<Row>, title: &'static str, want: &dyn Fn(&str) -> bool, always: bool| {
            let v: Vec<(usize, &str)> = r.refs.locals.iter().enumerate().filter(|(_, b)| want(&b.name)).map(|(i, b)| (i, b.name.as_str())).collect();
            if v.is_empty() && !always {
                return;
            }
            rows.push(Row::Section(title, if title == "Branches" { "branch" } else { "" }));
            if is_open(f, &format!("sec:{title}")) {
                tree(&v, title, 0, s.group_branches && title != "Pinned", f, &mut |x, d| {
                    rows.push(match x {
                        Ok((i, l)) => Row::Local(i, l, d),
                        Err((l, k)) => Row::Folder(l, k, d),
                    })
                });
            }
            rows.push(Row::Gap);
        };
        if r.refs.worktrees.iter().any(|w| !w.main) {
            rows.push(Row::Section("Worktrees", "worktree"));
            if is_open(f, "sec:Worktrees") {
                rows.extend((0..r.refs.worktrees.len()).map(Row::Tree));
            }
            rows.push(Row::Gap);
        }
        let pinned = |n: &str| mark.pinned.iter().any(|x| x == n);
        let archived = |n: &str| mark.archived.iter().any(|x| x == n);
        locals(&mut rows, "Pinned", &pinned, false);
        locals(&mut rows, "Branches", &|n| !pinned(n) && !archived(n), true);
        locals(&mut rows, "Archived", &archived, false);
        rows.push(Row::Section("Remotes", "remote"));
        if is_open(f, "sec:Remotes") {
            for (ri, rem) in r.refs.remotes.iter().enumerate() {
                rows.push(Row::Remote(ri));
                if f.contains(&format!("rem:{}", rem.0)) {
                    continue;
                }
                let v: Vec<(usize, &str)> = rem.2.iter().enumerate().map(|(i, b)| (i, b.name.as_str())).collect();
                tree(&v, &format!("rem:{}", rem.0), 1, s.group_branches, f, &mut |x, d| {
                    rows.push(match x {
                        Ok((i, l)) => Row::Far(ri, i, l, d),
                        Err((l, k)) => Row::Folder(l, k, d),
                    })
                });
            }
        }
        rows.push(Row::Gap);
        if !r.refs.tags.is_empty() {
            rows.push(Row::Section("Tags", "tag"));
            if is_open(f, "sec:Tags") {
                rows.extend((0..r.refs.tags.len()).map(Row::Tag));
            }
        }
    }
    let now = chrono::Local::now();
    let stale = |b: &Branch| s.show_stale && is_stale(b.time, now, s.stale_months);
    let flip = |f: &mut HashSet<String>, k: String| {
        if !f.insert(k.clone()) {
            f.retain(|x| *x != k);
        }
    };
    ScrollArea::vertical().id_salt(("side", r.id)).auto_shrink([false, false]).show_rows(ui, 28.0, rows.len(), |ui, range| {
        for i in range {
            match &rows[i] {
                Row::Gap => {
                    ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
                }
                Row::Section(title, kind) => {
                    let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
                    let key = format!("sec:{title}");
                    let end = put(ui, rect.min.x + 16.0, rect.center().y, title, bold(11.5), t.dim, 160.0);
                    if *title == "Workspace" {
                        continue;
                    }
                    icon(ui.painter(), pos2(end + 11.0, rect.center().y), 8.0, if is_open(&r.folded, &key) { Icon::Down } else { Icon::Right }, t.dim);
                    res.widget_info(|| WidgetInfo::selected(WidgetType::CollapsingHeader, true, is_open(&r.folded, &key), title));
                    if res.clicked() {
                        flip(&mut r.folded, key);
                    }
                    if !kind.is_empty() {
                        let b = Rect::from_center_size(pos2(rect.max.x - 22.0, rect.center().y), vec2(30.0, 28.0));
                        let mut c = ui.new_child(UiBuilder::new().max_rect(b));
                        let a = match *kind {
                            "branch" => ("New branch", Action::NewBranch),
                            "worktree" => ("New worktree", Action::NewWorktree),
                            "tag" => ("New tag", Action::NewTag),
                            _ => ("Add a remote", Action::AddRemote),
                        };
                        if icon_button(&mut c, Icon::Plus, a.0, true, false).clicked() {
                            then(later, move |x| x.act(a.1));
                        }
                    }
                }
                Row::Item(ic, label, view, n) => {
                    let sel = r.view == *view;
                    if side_row(ui, *ic, label, sel, 0, &n.to_string()).clicked() {
                        let v = view.clone();
                        then(later, move |a| a.go(v));
                    }
                }
                Row::Folder(label, key, d) => {
                    let (rect, res, fg, dim) = row(ui, 28.0, false, false, label);
                    let x = rect.min.x + 16.0 + *d as f32 * 14.0;
                    let open = !r.folded.contains(key);
                    icon(ui.painter(), pos2(x - 3.0, rect.center().y), 8.0, if open { Icon::Down } else { Icon::Right }, dim);
                    icon(ui.painter(), pos2(x + 10.0, rect.center().y), 14.0, Icon::Folder, t.accent);
                    put(ui, x + 24.0, rect.center().y, label, sans(13.0), fg, rect.max.x - x - 34.0);
                    if res.clicked() {
                        flip(&mut r.folded, key.clone());
                    }
                }
                Row::Local(bi, label, d) => {
                    let b = &r.refs.locals[*bi];
                    let view = View::History(Some(format!("refs/heads/{}", b.name)));
                    let sel = r.view == view;
                    let (rect, res, fg, dim) = row(ui, 28.0, sel, true, &b.name);
                    let x = rect.min.x + 16.0 + *d as f32 * 14.0;
                    let y = rect.center().y;
                    icon(ui.painter(), pos2(x + 8.0, y), 14.0, Icon::Branch, if sel { fg } else { t.accent });
                    let mut end = rect.max.x - 12.0;
                    let chip = if sel { t.accent.lerp_to_gamma(Color32::WHITE, 0.25) } else { t.quiet_sel };
                    if b.head {
                        end = pill(ui, end, y, "HEAD", fg, chip, true, 60.0) - 4.0;
                    }
                    let mut ab = String::new();
                    if b.ahead > 0 {
                        ab += &format!("↑{}", b.ahead);
                    }
                    if b.behind > 0 {
                        ab += &format!("{}↓{}", if ab.is_empty() { "" } else { " " }, b.behind);
                    }
                    if !ab.is_empty() {
                        end = pill(ui, end, y, &ab, fg, chip, true, 80.0) - 4.0;
                    }
                    let room = |end: f32| end - x > 150.0;
                    if stale(b) && room(end) {
                        end = pill(ui, end, y, &age(b.time), if sel { fg } else { t.orange }, if sel { chip } else { t.orange.gamma_multiply(0.14) }, true, 80.0) - 4.0;
                    }
                    if b.merged && s.show_merged && room(end) {
                        end = pill(ui, end, y, "Merged", if sel { fg } else { t.purple }, if sel { chip } else { t.purple.gamma_multiply(0.14) }, true, 80.0) - 4.0;
                    }
                    let tree = r.elsewhere(&b.name);
                    if tree.is_some() {
                        end = pill(ui, end, y, "+", fg, chip, true, 20.0) - 4.0;
                    }
                    let font = if b.head { bold(13.0) } else { sans(13.0) };
                    put(ui, x + 23.0, y, label, font, fg, end - x - 25.0);
                    let _ = dim;
                    if double(&res) {
                        let n = b.name.clone();
                        then(later, move |a| a.checkout_branch(&n));
                    } else if res.clicked() {
                        then(later, move |a| a.go(view));
                    }
                    let mut tip = vec![b.name.clone()];
                    if let Some(u) = &b.upstream {
                        tip.push(format!("follows {u}{}", if b.gone { ", which is gone from the server" } else { "" }));
                    }
                    if let Some(w) = tree {
                        tip.push(format!("+ is open in the worktree \"{}\"; double-click to go there", w.name()));
                    }
                    if b.merged {
                        tip.push("- is fully merged".into());
                    }
                    if stale(b) {
                        tip.push(format!("- is stale ({})", age(b.time)));
                    }
                    res.clone().on_hover_text(tip.join("\n"));
                    let (b, pin, arc) = (b.clone(), mark.pinned.contains(&b.name), mark.archived.contains(&b.name));
                    let head = r.head_label();
                    res.context_menu(|ui| branch_menu(ui, &b, &head, pin, arc, tree, later));
                }
                Row::Remote(ri) => {
                    let (name, url) = (r.refs.remotes[*ri].0.clone(), r.refs.remotes[*ri].1.clone());
                    let (rect, res, fg, dim) = row(ui, 28.0, false, false, &name);
                    let key = format!("rem:{name}");
                    let y = rect.center().y;
                    icon(ui.painter(), pos2(rect.min.x + 13.0, y), 8.0, if r.folded.contains(&key) { Icon::Right } else { Icon::Down }, dim);
                    icon(ui.painter(), pos2(rect.min.x + 26.0, y), 14.0, Icon::Globe, t.accent);
                    put(ui, rect.min.x + 40.0, y, &name, sans(13.0), fg, rect.width() - 50.0);
                    if res.clicked() {
                        flip(&mut r.folded, key);
                    }
                    res.clone().on_hover_text(&url);
                    res.context_menu(|ui| {
                        if item(ui, "Fetch") {
                            then(later, |a| a.fetch(false));
                        }
                        if item(ui, "Change…") {
                            let e = (name.clone(), url.clone());
                            then(later, move |a| a.remote_form(Some(e)));
                        }
                        if item(ui, "Copy address") {
                            ui.ctx().copy_text(url.clone());
                        }
                        ui.separator();
                        if item(ui, "Remove…") {
                            let n = name.clone();
                            then(later, move |a| a.remove_remote(&n));
                        }
                    });
                }
                Row::Far(ri, bi, label, d) => {
                    let (rem, b) = (r.refs.remotes[*ri].0.clone(), &r.refs.remotes[*ri].2[*bi]);
                    let rev = format!("refs/remotes/{rem}/{}", b.name);
                    let view = View::History(Some(rev.clone()));
                    let res = side_row(ui, Icon::Branch, label, r.view == view, *d, "");
                    let n = b.name.clone();
                    if double(&res) {
                        then(later, move |a| a.checkout_remote(&rem, &n));
                    } else {
                        if res.clicked() {
                            then(later, move |a| a.go(view));
                        }
                        res.context_menu(|ui| {
                            let (rem, n, rev) = (rem.clone(), n.clone(), rev.clone());
                            if item(ui, "Check out") {
                                then(later, move |a| a.checkout_remote(&rem, &n));
                            } else if item(ui, "New branch from here…") {
                                then(later, move |a| a.branch_form(Some(&rev)));
                            } else if item(ui, "Merge into the current branch…") {
                                then(later, move |a| a.merge_form(Some(&rev)));
                            } else if item(ui, "Compare with HEAD") {
                                then(later, move |a| a.go(View::Compare("HEAD".into(), nice(&rev))));
                            } else if item(ui, "Copy name") {
                                ui.ctx().copy_text(n);
                            } else {
                                ui.separator();
                                if item(ui, "Delete on the server…") {
                                    then(later, move |a| a.delete_remote_branch(&rem, &n));
                                }
                            }
                        });
                    }
                }
                Row::Tree(wi) => {
                    let w = &r.refs.worktrees[*wi];
                    let name = w.name();
                    let (rect, res, fg, _) = row(ui, 28.0, false, true, &format!("Worktree {name}"));
                    let (x, y) = (rect.min.x + 16.0, rect.center().y);
                    icon(ui.painter(), pos2(x + 8.0, y), 14.0, Icon::Folder, t.accent);
                    let what = w.branch.clone().unwrap_or_else(|| nice(&w.hash));
                    let (label, col) = if w.missing { ("Missing", t.orange) } else { (what.as_str(), fg) };
                    let end = pill(ui, rect.max.x - 12.0, y, label, col, t.quiet_sel, true, 90.0) - 4.0;
                    put(ui, x + 23.0, y, &name, if w.here { bold(13.0) } else { sans(13.0) }, fg, end - x - 25.0);
                    if res.clicked() && !w.here {
                        let w = w.clone();
                        then(later, move |a| a.open_worktree(&w));
                    }
                    let mut tip = vec![w.path.clone(), if w.branch.is_some() { format!("on {what}") } else { format!("on no branch, at {what}") }];
                    if w.here {
                        tip.push("- is the one you see now".into());
                    }
                    if w.locked.is_some() {
                        tip.push("- is locked".into());
                    }
                    res.clone().on_hover_text(tip.join("\n"));
                    res.context_menu(|ui| {
                        if !w.here && item(ui, "Open") {
                            let w = w.clone();
                            then(later, move |a| a.open_worktree(&w));
                        }
                        if !w.missing && item(ui, "Show in Finder") {
                            crate::work::open_outside(&w.path);
                        }
                        if item(ui, "Copy path") {
                            ui.ctx().copy_text(w.path.clone());
                        }
                        if !w.here && !w.main {
                            ui.separator();
                            if item(ui, "Remove…") {
                                let w = w.clone();
                                then(later, move |a| a.remove_worktree(&w));
                            }
                        }
                    });
                }
                Row::Tag(ti) => {
                    let n = r.refs.tags[*ti].name.clone();
                    let rev = format!("refs/tags/{n}");
                    let view = View::History(Some(rev.clone()));
                    let res = side_row(ui, Icon::Tag, &n, r.view == view, 0, "");
                    if res.clicked() {
                        then(later, move |a| a.go(view));
                    }
                    res.context_menu(|ui| {
                        let (n, rev) = (n.clone(), rev.clone());
                        if item(ui, "Check out…") {
                            then(later, move |a| a.checkout_rev(&rev));
                        } else if item(ui, "New branch from here…") {
                            then(later, move |a| a.branch_form(Some(&rev)));
                        } else if item(ui, "Publish…") {
                            then(later, move |a| a.push_tag(&n));
                        } else if item(ui, "Export as ZIP…") {
                            then(later, move |a| a.export(&rev));
                        } else if item(ui, "Copy name") {
                            ui.ctx().copy_text(n);
                        } else {
                            ui.separator();
                            if item(ui, "Delete…") {
                                then(later, move |a| a.delete_tag(&n));
                            }
                        }
                    });
                }
            }
        }
    });
}

/// One line of a right-click menu.
pub fn item(ui: &mut Ui, label: &str) -> bool {
    let hit = ui.add(Button::new(label).frame(false).min_size(vec2(190.0, 22.0))).clicked();
    if hit {
        ui.close_menu();
    }
    hit
}

pub fn branch_menu(ui: &mut Ui, b: &Branch, head: &str, pinned: bool, archived: bool, tree: Option<&Worktree>, later: &mut Later) {
    let n = b.name.clone();
    let rev = format!("refs/heads/{n}");
    if !b.head {
        if item(ui, if tree.is_some() { "Open its worktree" } else { "Check out" }) {
            let n = n.clone();
            then(later, move |a| a.checkout_branch(&n));
        }
        if let Some(w) = tree.filter(|w| !w.main) {
            if item(ui, "Remove its worktree…") {
                let w = w.clone();
                then(later, move |a| a.remove_worktree(&w));
            }
        }
        if tree.is_none() && item(ui, "Check out in a new worktree…") {
            let v = rev.clone();
            then(later, move |a| a.worktree_form(Some(&v)));
        }
        if item(ui, &format!("Merge into {head}…")) {
            let v = rev.clone();
            then(later, move |a| a.merge_form(Some(&v)));
        }
        if item(ui, &format!("Rebase {head} onto this…")) {
            let v = rev.clone();
            then(later, move |a| a.rebase_form(Some(&v)));
        }
        if item(ui, &format!("Compare with {head}")) {
            let n = n.clone();
            then(later, move |a| a.go(View::Compare("HEAD".into(), n)));
        }
        ui.separator();
    }
    if item(ui, if b.upstream.is_some() && !b.gone { "Push…" } else { "Publish…" }) {
        let n = n.clone();
        then(later, move |a| a.push_form(&n));
    }
    if b.head && item(ui, "Create pull request…") {
        then(later, |a| a.create_pull());
    }
    if item(ui, "New branch from here…") {
        let v = rev.clone();
        then(later, move |a| a.branch_form(Some(&v)));
    }
    if item(ui, "New tag here…") {
        let h = b.hash.clone();
        then(later, move |a| a.tag_form(Some(&h)));
    }
    ui.separator();
    if item(ui, if pinned { "Unpin" } else { "Pin" }) {
        let n = n.clone();
        then(later, move |a| a.mark(&[n], false, !pinned));
    }
    if !b.head && item(ui, if archived { "Take out of the archive" } else { "Archive" }) {
        let n = n.clone();
        then(later, move |a| a.mark(&[n], true, !archived));
    }
    if item(ui, "Rename…") {
        let n = n.clone();
        then(later, move |a| a.rename_branch(&n));
    }
    if item(ui, "Copy name") {
        ui.ctx().copy_text(n.clone());
    }
    if !b.head && item(ui, "Delete…") {
        then(later, move |a| a.delete_branches(vec![n]));
    }
}

// ---------------------------------------------------------------- toolbar

fn titles(app: &App) -> (String, String) {
    let Some(r) = app.repo.as_ref().filter(|_| app.mode == Mode::Repo) else {
        return match app.mode {
            Mode::Services => ("Services".into(), "Accounts on the web".into()),
            _ => ("Projects".into(), format!("{} on this computer", app.store.bookmarks.len())),
        };
    };
    let commits = |n: usize| format!("{n}{} Commit{}", if r.log_more { "+" } else { "" }, if n == 1 { "" } else { "s" });
    let sub = match &r.view {
        View::Working => {
            let n = r.status.files.len();
            format!("Working Copy ({} – {n} Change{})", r.head_label(), if n == 1 { "" } else { "s" })
        }
        View::History(None) => format!("All Branches ({})", commits(r.log.len())),
        View::History(Some(v)) => format!("{} ({})", if v == "HEAD" { r.head_label() } else { nice(v) }, commits(r.log.len())),
        View::FileHistory(_, f) => format!("History of {f}"),
        View::Compare(a, b) => format!("{} compared with {}", nice(a), nice(b)),
        View::Blame(_, f) => format!("Who wrote {f}"),
        View::Stashes => "Stashes".into(),
        View::Pulls => "Pull Requests".into(),
        View::Review => "Branches Review".into(),
        View::Reflog => "Reflog".into(),
        View::Settings => "Settings".into(),
    };
    (r.name.clone(), sub)
}

fn toolbar(app: &mut App, ui: &mut Ui, later: &mut Later) {
    let t = th(ui.ctx());
    let full = ui.max_rect();
    drag_area(ui, full, "drag bar");
    ui.painter().hline(full.x_range(), full.max.y, pen(1.0, t.line));
    let mut act = |a: Action| then(later, move |x| x.act(a));
    ui.allocate_new_ui(UiBuilder::new().max_rect(full.shrink2(vec2(10.0, 0.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if icon_button(ui, Icon::Drive, "All projects", app.mode != Mode::Repos, false).clicked() {
            act(Action::Repos);
        }
        if app.mode == Mode::Repo {
            if icon_button(ui, Icon::Left, "Back", app.enabled(Action::Back), false).clicked() {
                act(Action::Back);
            }
            if icon_button(ui, Icon::Right, "Forward", app.enabled(Action::Forward), false).clicked() {
                act(Action::Forward);
            }
        }
        let left = ui.cursor().min.x + 8.0;
        let mut right = full.max.x - 10.0;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.menu_button("•••", |ui| {
                for (title, rows) in menus() {
                    ui.menu_button(title, |ui| {
                        for m in rows {
                            match m {
                                None => {
                                    ui.separator();
                                }
                                Some((a, l, k)) => {
                                    let b = Button::new(l).shortcut_text(RichText::new(if k.is_empty() { String::new() } else { keys(k) }).color(t.dim)).frame(false);
                                    if ui.add_enabled(app.enabled(a), b.min_size(vec2(230.0, 22.0))).clicked() {
                                        act(a);
                                        ui.close_menu();
                                    }
                                }
                            }
                        }
                    });
                }
            });
            if icon_button(ui, Icon::Search, &format!("Open quickly ({})", keys("shift+cmd+O")), true, false).clicked() {
                act(Action::QuickOpen);
            }
            if let Some(r) = app.repo.as_ref().filter(|_| app.mode == Mode::Repo) {
                ui.add_space(10.0);
                let has = r.status.oid.is_some();
                let some = !r.status.files.is_empty();
                let (up, down) = (r.status.ahead, r.status.behind);
                let count = |ui: &Ui, res: &Response, n: usize| {
                    if n > 0 {
                        pill(ui, res.rect.max.x + 1.0, res.rect.min.y + 6.0, &n.to_string(), Color32::WHITE, t.accent, true, 40.0);
                    }
                };
                for (i, tip, a, on) in [
                    (Icon::Stash, "Save stash", Action::SaveStash, some && has),
                    (Icon::Merge, "Merge", Action::Merge, has),
                    (Icon::Branch, "New branch", Action::NewBranch, has),
                ] {
                    if icon_button(ui, i, tip, on, false).clicked() {
                        act(a);
                    }
                }
                ui.add_space(10.0);
                let b = icon_button(ui, Icon::PushUp, "Push: send your commits to the server", has, false);
                count(ui, &b, up);
                if b.clicked() {
                    act(Action::QuickPush);
                }
                let b = icon_button(ui, Icon::PullDown, "Pull: bring in new commits from the server", has, false);
                count(ui, &b, down);
                if b.clicked() {
                    act(Action::QuickPull);
                }
                if icon_button(ui, Icon::Fetch, "Fetch: look for news on the server", true, false).clicked() {
                    act(Action::Fetch);
                }
            }
            right = ui.cursor().max.x.min(ui.min_rect().min.x) - 10.0;
        });
        let (a, b) = titles(app);
        put(ui, left, full.center().y - 8.0, &a, bold(14.0), t.text, right - left);
        put(ui, left, full.center().y + 9.0, &b, sans(11.5), t.dim, right - left);
    });
}

// ---------------------------------------------------------------- dialogs

fn form(app: &mut App, ctx: &Context) {
    let Some(mut f) = app.form.take() else { return };
    let t = th(ctx);
    let problem = f.check.as_ref().and_then(|c| c(&f.values));
    let (mut ok, mut cancel) = (false, false);
    let mut in_area = false;
    let res = Modal::new(Id::new("form")).frame(Frame::window(&ctx.style()).inner_margin(22)).show(ctx, |ui| {
        ui.set_width(430.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        ui.label(RichText::new(&f.title).font(bold(17.0)));
        if !f.text.is_empty() {
            ui.add(Label::new(RichText::new(&f.text).color(t.dim)).wrap());
        }
        if !f.detail.is_empty() {
            Frame::new().fill(t.hover).corner_radius(6).inner_margin(8).show(ui, |ui| {
                ScrollArea::vertical().max_height(140.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.add(Label::new(RichText::new(&f.detail).font(mono(11.0))).selectable(true).wrap());
                });
            });
        }
        ui.add_space(4.0);
        let clean = f.clean;
        let mut first = f.fresh;
        for (n, field) in f.values.0.iter_mut().enumerate() {
            match field {
                Field::Text { label, value, hint, secret, key } => {
                    let l = ui.label(RichText::new(&*label).size(12.0));
                    let e = TextEdit::singleline(value).hint_text(&*hint).password(*secret).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 5));
                    let r = ui.add(e).labelled_by(l.id);
                    if std::mem::take(&mut first) {
                        r.request_focus();
                    }
                    // Something is still wrong with it: stay here, so it can be typed right.
                    if r.lost_focus() && problem.is_some() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        r.request_focus();
                    }
                    if clean && *key == "name" && r.changed() {
                        *value = clean_ref_name(value);
                    }
                }
                Field::Area { label, value, .. } => {
                    let l = ui.label(RichText::new(&*label).size(12.0));
                    let r = ui.add(TextEdit::multiline(value).desired_rows(4).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 5))).labelled_by(l.id);
                    in_area |= r.has_focus();
                }
                Field::Folder { label, value, .. } => {
                    let l = ui.label(RichText::new(&*label).size(12.0));
                    ui.horizontal(|ui| {
                        ui.add(TextEdit::singleline(value).desired_width(330.0).margin(Margin::symmetric(8, 5))).labelled_by(l.id);
                        if button(ui, "Choose…", Kind::Plain, true).clicked() {
                            if let Some(p) = rfd::FileDialog::new().set_directory(&*value).pick_folder() {
                                *value = p.to_string_lossy().to_string();
                            }
                        }
                    });
                }
                Field::Choice { label, options, sel, .. } => {
                    ui.label(RichText::new(&*label).size(12.0));
                    let now = options.get(*sel).cloned().unwrap_or_default();
                    ComboBox::from_id_salt(("choice", n)).width(420.0).height(300.0).selected_text(now).show_ui(ui, |ui| {
                        for (i, o) in options.iter().enumerate() {
                            ui.selectable_value(sel, i, o);
                        }
                    });
                }
                Field::Check { label, on, .. } => {
                    tick(ui, on, label);
                }
            }
        }
        // Nothing is wrong yet while the first field is still empty.
        let untouched = matches!(f.values.0.first(), Some(Field::Text { value, .. }) if value.is_empty());
        let show = problem.as_deref().filter(|_| !untouched).unwrap_or(" ");
        if f.check.is_some() {
            ui.label(RichText::new(show).color(t.orange).size(12.0));
        }
        ui.add_space(4.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let b = button(ui, &f.ok, if f.danger { Kind::Danger } else { Kind::Main }, problem.is_none());
            // A dangerous button is never ready to go: Enter alone must not throw anything away.
            if f.fresh && first && !f.danger {
                b.request_focus();
            }
            ok = b.clicked();
            if f.cancel {
                cancel = button(ui, "Cancel", Kind::Plain, true).clicked();
            }
        });
    });
    f.fresh = false;
    let enter = ctx.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.any());
    ok |= enter && !in_area && !f.danger && problem.is_none() && !f.values.0.is_empty();
    cancel |= res.should_close();
    if ok {
        let submit = f.submit.take();
        if let Some(s) = submit {
            s(app, f.values);
        }
    } else if !cancel {
        app.form = Some(f);
    }
}

fn activity(app: &mut App, ctx: &Context) {
    let t = th(ctx);
    let mut open = true;
    Window::new("Activity").open(&mut open).default_size([460.0, 300.0]).anchor(Align2::LEFT_BOTTOM, vec2(12.0, -50.0)).collapsible(false).show(ctx, |ui| {
        if app.activity.is_empty() {
            ui.set_min_size(vec2(420.0, 160.0));
            empty(ui, Icon::Lines, "Nothing yet", "Everything Rivet asks Git to do is listed here.");
            return;
        }
        ScrollArea::vertical().auto_shrink([false, false]).max_height(320.0).show(ui, |ui| {
            for a in &app.activity {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                    icon(ui.painter(), r.center(), 12.0, if a.ok { Icon::Check } else { Icon::Close }, if a.ok { t.add } else { t.del });
                    ui.label(&a.label);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(when(a.at, true, false)).color(t.dim).size(11.0)));
                });
                if !a.ok {
                    ui.add(Label::new(RichText::new(&a.text).font(mono(10.5)).color(t.dim)).selectable(true).wrap());
                }
            }
        });
    });
    app.show_activity = open;
}

/// Letters in the right order are enough; the closest match comes first.
pub fn fuzzy(needle: &str, hay: &str) -> Option<i32> {
    let h: Vec<char> = hay.to_lowercase().chars().collect();
    let (mut at, mut score) = (0, 0);
    for c in needle.to_lowercase().chars().filter(|c| !c.is_whitespace()) {
        let p = h[at..].iter().position(|x| *x == c)? + at;
        score += (p - at) as i32;
        if p == 0 || !h[p - 1].is_alphanumeric() {
            score -= 4;
        }
        at = p + 1;
    }
    Some(score * 10 + h.len() as i32 / 4)
}

fn palette(app: &mut App, ctx: &Context) {
    let t = th(ctx);
    let mut p = app.palette.take().unwrap();
    type Go = Box<dyn FnOnce(&mut App)>;
    let mut all: Vec<(Icon, String, String, Go)> = vec![];
    if p.actions {
        for (title, rows) in menus() {
            for (a, l, k) in rows.into_iter().flatten().filter(|m| app.enabled(m.0) && m.0 != Action::QuickActions) {
                let hint = if k.is_empty() { title.to_string() } else { keys(k) };
                all.push((Icon::Right, l.trim_end_matches('…').into(), hint, Box::new(move |x| x.act(a))));
            }
        }
    } else {
        if let Some(r) = &app.repo {
            for b in &r.refs.locals {
                let v = View::History(Some(format!("refs/heads/{}", b.name)));
                all.push((Icon::Branch, b.name.clone(), "Branch".into(), Box::new(move |x| x.go(v))));
            }
            for f in &r.status.files {
                let n = f.path.clone();
                let go = move |x: &mut App| {
                    if let Some(r) = &mut x.repo {
                        r.cur = Some(n.clone());
                        r.sel = [n].into();
                    }
                    x.go(View::Working);
                };
                all.push((Icon::File, f.path.clone(), "Changed file".into(), Box::new(go)));
            }
            for g in &r.refs.tags {
                let v = View::History(Some(format!("refs/tags/{}", g.name)));
                all.push((Icon::Tag, g.name.clone(), "Tag".into(), Box::new(move |x| x.go(v))));
            }
        }
        for b in &app.store.bookmarks {
            let n = b.path.clone();
            all.push((Icon::Drive, b.name.clone(), "Project".into(), Box::new(move |x| x.open_repo(&n))));
        }
    }
    let mut hits: Vec<(i32, (Icon, String, String, Go))> = all.into_iter().filter_map(|x| fuzzy(&p.text, &x.1).map(|s| (if p.text.trim().is_empty() { 0 } else { s }, x))).collect();
    hits.sort_by_key(|h| h.0);
    hits.truncate(60);
    let (down, up, enter) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::ArrowUp), i.key_pressed(Key::Enter)));
    if down {
        p.sel += 1;
    }
    if up {
        p.sel = p.sel.saturating_sub(1);
    }
    p.sel = p.sel.min(hits.len().saturating_sub(1));
    let mut chosen = (enter && !hits.is_empty()).then_some(p.sel);
    let res = Modal::new(Id::new("palette"))
        .area(Area::new(Id::new("palette area")).anchor(Align2::CENTER_TOP, vec2(0.0, 90.0)).order(Order::Foreground))
        .frame(Frame::window(&ctx.style()).inner_margin(10))
        .show(ctx, |ui| {
            ui.set_width(520.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            let hint = if p.actions { "What do you want to do?" } else { "Branch, tag, changed file or project" };
            let e = ui.add(TextEdit::singleline(&mut p.text).hint_text(hint).font(sans(16.0)).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 8)).frame(false));
            if std::mem::take(&mut p.fresh) {
                e.request_focus();
            }
            if e.changed() {
                p.sel = 0;
            }
            ui.separator();
            if hits.is_empty() {
                ui.add_space(10.0);
                ui.vertical_centered(|ui| ui.label(RichText::new("Nothing found").color(t.dim)));
                ui.add_space(10.0);
            }
            ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (i, (_, (ic, l, h, _))) in hits.iter().enumerate() {
                    let (r, res, fg, dim) = row(ui, 30.0, i == p.sel, true, l);
                    icon(ui.painter(), pos2(r.min.x + 24.0, r.center().y), 13.0, *ic, if i == p.sel { fg } else { t.accent });
                    let x = put_right(ui, r.max.x - 16.0, r.center().y, h, sans(11.5), dim);
                    put(ui, r.min.x + 42.0, r.center().y, l, sans(13.0), fg, x - r.min.x - 52.0);
                    if res.clicked() {
                        chosen = Some(i);
                    }
                    if i == p.sel && (down || up) {
                        res.scroll_to_me(None);
                    }
                }
            });
        });
    if let Some(i) = chosen {
        let go = hits.swap_remove(i).1 .3;
        go(app);
    } else if !res.should_close() {
        app.palette = Some(p);
    }
}

// ---------------------------------------------------------------- settings

/// A settings line: what it is on the left, the control on the right.
pub fn setting(ui: &mut Ui, label: &str, hint: &str, add: impl FnOnce(&mut Ui)) {
    let t = th(ui.ctx());
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(300.0);
            ui.add_space(4.0);
            ui.add(Label::new(label).wrap());
            if !hint.is_empty() {
                ui.add(Label::new(RichText::new(hint).size(11.0).color(t.dim)).wrap());
            }
        });
        add(ui);
    });
    ui.add_space(6.0);
}

fn number<T: Copy + PartialEq + 'static>(ui: &mut Ui, id: &str, v: &mut T, all: &[(T, &str)]) {
    let now = all.iter().find(|a| a.0 == *v).map(|a| a.1).unwrap_or("Custom");
    ComboBox::from_id_salt(id).width(190.0).selected_text(now).show_ui(ui, |ui| {
        for (x, l) in all {
            ui.selectable_value(v, *x, *l);
        }
    });
}

fn settings(app: &mut App, ctx: &Context) {
    let t = th(ctx);
    let mut tab = app.prefs.unwrap_or(0);
    let before = app.store.settings.clone();
    let mut close = false;
    let mut save_user = false;
    if app.identity.is_none() {
        let g = app.plain_git();
        let read = |k: &str| g.text(&["config", "--global", k]).unwrap_or_default();
        app.identity = Some((read("user.name"), read("user.email")));
    }
    let version = app.git_version.clone();
    let res = Modal::new(Id::new("settings")).frame(Frame::window(&ctx.style()).inner_margin(22)).show(ctx, |ui| {
        ui.set_width(560.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Settings").font(bold(17.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| close = button(ui, "Done", Kind::Main, true).clicked());
        });
        ui.add_space(6.0);
        segments(ui, &["General", "Git", "Changes", "History & Branches"], &mut tab);
        ui.add_space(10.0);
        let s = &mut app.store.settings;
        ScrollArea::vertical().max_height(380.0).min_scrolled_height(380.0).auto_shrink([false, false]).show(ui, |ui| match tab {
            0 => {
                setting(ui, "Appearance", "", |ui| number(ui, "look", &mut s.theme, &[(Look::System, "Like the system"), (Look::Light, "Light"), (Look::Dark, "Dark")]));
                setting(ui, "Dates", "", |ui| number(ui, "dates", &mut s.relative_dates, &[(false, &chrono::Local::now().format("%d/%m/%Y").to_string()), (true, "3 days ago")]));
                setting(ui, "Folder for cloned projects", "", |ui| {
                    ui.add(TextEdit::singleline(&mut s.clone_dir).desired_width(180.0));
                });
                setting(ui, "Open the last project when Rivet starts", "", |ui| {
                    tick(ui, &mut s.reopen_last, "");
                });
                setting(ui, "Offer to stash when changes are in the way", "", |ui| {
                    tick(ui, &mut s.offer_stash, "");
                });
                setting(ui, "Turn names into valid ones while typing", "Spaces in branch and tag names become dashes.", |ui| {
                    tick(ui, &mut s.clean_names, "");
                });
            }
            1 => {
                let who = app.identity.as_mut().unwrap();
                setting(ui, "Your name", "Goes into every commit you make, in every program that uses Git.", |ui| {
                    ui.add(TextEdit::singleline(&mut who.0).desired_width(200.0));
                });
                setting(ui, "Your email", "", |ui| {
                    ui.add(TextEdit::singleline(&mut who.1).desired_width(200.0));
                });
                setting(ui, "", "", |ui| save_user = button(ui, "Save Name and Email", Kind::Plain, !who.0.trim().is_empty() && who.1.contains('@')).clicked());
                let every = [(0, "Only by hand"), (300, "Every 5 minutes"), (600, "Every 10 minutes"), (1800, "Every 30 minutes"), (3600, "Every hour")];
                setting(ui, "Look for news on the server", "", |ui| number(ui, "fetch", &mut s.auto_fetch_secs, &every));
                setting(ui, "Forget server branches that were deleted there", "", |ui| {
                    tick(ui, &mut s.prune, "");
                });
                setting(ui, "Git program", &version, |ui| {
                    ui.add(TextEdit::singleline(&mut s.git_path).hint_text("Found automatically").desired_width(200.0));
                });
            }
            2 => {
                setting(ui, "Unchanged lines around a change", "", |ui| {
                    ui.add(DragValue::new(&mut s.diff_context).range(0..=50));
                });
                setting(ui, "Ignore changes that are only spaces", "Parts of a file can't be staged while this is on.", |ui| {
                    tick(ui, &mut s.ignore_whitespace, "");
                });
                setting(ui, "Ask before showing changes larger than", "", |ui| {
                    ui.add(DragValue::new(&mut s.large_diff).range(1000..=100_000_000).speed(500.0).suffix(" characters"));
                });
                setting(ui, "Text size of changes", "", |ui| {
                    ui.add(DragValue::new(&mut s.diff_font).range(9.0..=20.0).speed(0.1).fixed_decimals(0));
                });
                setting(ui, "Text size of file names", "", |ui| {
                    ui.add(DragValue::new(&mut s.file_font).range(10.0..=18.0).speed(0.1).fixed_decimals(0));
                });
                setting(ui, "Ask before discarding a chunk or lines", "", |ui| {
                    tick(ui, &mut s.confirm_chunk_discard, "");
                });
                setting(ui, "Ask before making an empty commit", "", |ui| {
                    tick(ui, &mut s.warn_empty_commit, "");
                });
                setting(ui, "Double-click opens the file", "Otherwise it stages the file.", |ui| {
                    tick(ui, &mut s.double_click_opens, "");
                });
                setting(ui, "Space bar stages the file", "", |ui| {
                    tick(ui, &mut s.space_stages, "");
                });
            }
            _ => {
                setting(ui, "Commits to load at a time", "", |ui| {
                    ui.add(DragValue::new(&mut s.commit_count).range(20..=5000));
                });
                setting(ui, "Entries in the Reflog", "", |ui| {
                    ui.add(DragValue::new(&mut s.reflog_count).range(10..=1000));
                });
                setting(ui, "Draw the branch lines", "", |ui| {
                    tick(ui, &mut s.show_graph, "");
                });
                setting(ui, "Show branches in folders", "\"feature/login\" goes into a folder named \"feature\".", |ui| {
                    tick(ui, &mut s.group_branches, "");
                });
                setting(ui, "Mark fully merged branches", "", |ui| {
                    tick(ui, &mut s.show_merged, "");
                });
                setting(ui, "Mark stale branches", "", |ui| {
                    tick(ui, &mut s.show_stale, "");
                });
                setting(ui, "A branch is stale after", "", |ui| {
                    ui.add(DragValue::new(&mut s.stale_months).range(1..=60).suffix(" months"));
                });
                setting(ui, "Archive stale and fully merged branches by itself", "They move to \"Archived\" in the sidebar. Nothing is deleted.", |ui| {
                    tick(ui, &mut s.auto_archive, "");
                });
            }
        });
        let _ = t;
    });
    if save_user {
        let (n, e) = app.identity.clone().unwrap();
        let g = app.plain_git();
        let r = g.write(&["config", "--global", "user.name", n.trim()]).and_then(|_| g.write(&["config", "--global", "user.email", e.trim()]));
        match r {
            Ok(_) => app.say("Saved."),
            Err(e) => app.message("Not saved", &explain(&e), &e),
        }
        app.refresh(true);
    }
    app.prefs = (!close && !(res.should_close() && app.form.is_none())).then_some(tab);
    if app.prefs.is_none() {
        app.identity = None;
    }
    if app.store.settings != before {
        app.store.save();
        app.apply_theme();
        if app.store.settings.git_path != before.git_path {
            app.git_version = app.plain_git().text(&["--version"]).unwrap_or_else(|_| "This program doesn't work".into());
        }
        if let Some(r) = &mut app.repo {
            r.log_count = r.log_count.max(app.store.settings.commit_count);
        }
        app.refresh(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_of_branches() {
        let names = ["main", "feature/a", "feature/x/y", "fix"];
        let v: Vec<(usize, &str)> = names.iter().copied().enumerate().collect();
        let run = |folded: &HashSet<String>| {
            let mut out = vec![];
            tree(&v, "B", 0, true, folded, &mut |x, d| {
                out.push(match x {
                    Ok((_, l)) => format!("{d}{l}"),
                    Err((l, _)) => format!("{d}[{l}]"),
                })
            });
            out.join(" ")
        };
        assert_eq!(run(&HashSet::new()), "0[feature] 1a 1[x] 2y 0fix 0main");
        assert_eq!(run(&["B:feature/".to_string()].into()), "0[feature] 0fix 0main");
    }

    #[test]
    fn finds_by_letters() {
        assert!(fuzzy("nb", "New Branch").unwrap() < fuzzy("nb", "Open in b").unwrap());
        assert!(fuzzy("xyz", "New Branch").is_none());
        assert_eq!(keys("alt+shift+cmd+Backspace").ends_with('⌫'), true);
    }
}
