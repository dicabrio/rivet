//! The screens: changes, history, stashes, pull requests, branches, reflog, projects.

use crate::app::App;
use crate::diff::{status_badge, Event, Mode as DiffMode};
use crate::git::*;
use crate::settings::Settings;
use crate::shell::*;
use crate::state::*;
use crate::ui::*;
use crate::work::{open_outside, open_web, show_in_finder};
use egui::*;

const LIST: f32 = 370.0;

fn list_panel(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    let t = th(ui.ctx());
    SidePanel::left(id.to_string()).default_width(LIST).width_range(280.0..=640.0).frame(Frame::new().fill(t.bg)).show_inside(ui, |ui| {
        ui.set_min_width(ui.available_width());
        add(ui)
    });
}

pub fn repo(app: &mut App, r: &mut Repo, ui: &mut Ui, later: &mut Later) {
    if !r.loaded {
        ui.centered_and_justified(|ui| ui.spinner());
        return;
    }
    banner(r, ui, later);
    let s = app.store.settings.clone();
    match r.view.clone() {
        View::Working => working(app, r, ui, &s, later),
        View::History(_) | View::FileHistory(..) => history(app, r, ui, &s, later),
        View::Stashes => stashes(r, ui, &s, later),
        View::Reflog => reflog(r, ui, &s, later),
        View::Compare(a, b) => compare(r, ui, &s, &a, &b, later),
        View::Blame(_, p) => blame(r, ui, &s, &p, later),
        View::Pulls => pulls(app, r, ui, &s, later),
        View::Review => review(app, r, ui, &s, later),
        View::Settings => project_settings(app, r, ui, later),
    }
}

/// Shown while a merge, rebase, cherry-pick or revert waits for the person.
fn banner(r: &Repo, ui: &mut Ui, later: &mut Later) {
    let Some(op) = r.status.op else { return };
    let t = th(ui.ctx());
    let left = r.status.files.iter().filter(|f| f.conflict()).count();
    TopBottomPanel::top("banner").frame(Frame::new().fill(t.orange.gamma_multiply(0.13)).inner_margin(Margin::symmetric(14, 8))).show_inside(ui, |ui| {
        ui.horizontal(|ui| {
            let name = match op {
                OpState::Merge => "A merge",
                OpState::Rebase => "A rebase",
                OpState::CherryPick => "A cherry-pick",
                OpState::Revert => "A revert",
            };
            let what = match left {
                0 => "Everything is decided; you can go on.".to_string(),
                1 => "1 file needs your decision.".to_string(),
                n => format!("{n} files need your decision."),
            };
            ui.label(RichText::new(format!("{name} is in progress.")).font(bold(13.0)));
            ui.label(what);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, if op == OpState::Merge { "Finish Merge" } else { "Continue" }, Kind::Main, left == 0).clicked() {
                    then(later, |a| a.finish_op("--continue"));
                }
                if op != OpState::Merge && button(ui, "Skip This Commit", Kind::Plain, true).clicked() {
                    then(later, |a| a.finish_op("--skip"));
                }
                if button(ui, "Stop…", Kind::Plain, true).clicked() {
                    then(later, |a| a.finish_op("--abort"));
                }
            });
        });
    });
}

fn diff_event(e: Event, dir: std::path::PathBuf, rev: Option<String>, later: &mut Later) {
    match e {
        Event::History(p) => then(later, move |a| a.go(View::FileHistory(rev, p))),
        Event::Blame(p) => then(later, move |a| a.go(View::Blame(rev, p))),
        Event::OpenFile(p) => open_outside(&dir.join(p).to_string_lossy()),
        Event::Apply { .. } => {}
    }
}

fn search_box(app: &mut App, ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    let r = ui.add(TextEdit::singleline(text).hint_text(hint).desired_width(width).margin(Margin::symmetric(8, 4)));
    if std::mem::take(&mut app.focus_find) {
        r.request_focus();
    }
    r
}

// ---------------------------------------------------------------- working copy

fn working(app: &mut App, r: &mut Repo, ui: &mut Ui, s: &Settings, later: &mut Later) {
    list_panel(ui, "changes", |ui| {
        commit_form(r, ui, later);
        file_list(app, r, ui, s, later);
    });
    let t = th(ui.ctx());
    let Some(f) = r.cur.as_ref().and_then(|c| r.status.files.iter().find(|f| f.path == *c)).cloned() else {
        if r.status.files.is_empty() {
            empty(ui, Icon::Check, "Everything is committed", "When you change files in this project, they show up here.");
        } else {
            empty(ui, Icon::File, "No file chosen", "Choose a file on the left to see what changed.");
        }
        return;
    };
    TopBottomPanel::top("file head").exact_height(42.0).frame(Frame::new().fill(t.bg).inner_margin(Margin::symmetric(12, 0))).show_inside(ui, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if f.conflict() {
                let (a, b) = (f.clone(), f.clone());
                if button(ui, "Take Theirs", Kind::Plain, true).on_hover_text("Use the incoming version of the whole file").clicked() {
                    then(later, move |x| x.resolve(a, false));
                }
                if button(ui, "Take Ours", Kind::Plain, true).on_hover_text("Use the version you already had for the whole file").clicked() {
                    then(later, move |x| x.resolve(b, true));
                }
            } else if f.staged() == Staged::Partly {
                let mut n = r.staged_side as usize;
                if segments(ui, &["Not Staged", "Staged"], &mut n) {
                    r.staged_side = n == 1;
                    then(later, |a| a.load_change());
                }
            }
            let a = ui.available_rect_before_wrap();
            status_badge(ui, pos2(a.min.x + 9.0, a.center().y), f.letter());
            let name = match &f.orig {
                Some(o) => format!("{o} → {}", f.path),
                None => f.path.clone(),
            };
            let g = clip_head(ui, &name, sans(13.0), t.text, a.width() - 34.0);
            ui.painter().galley(pos2(a.min.x + 25.0, a.center().y - g.size().y / 2.0), g, t.text);
        });
    });
    ui.spacing_mut().item_spacing.y = 0.0;
    if f.conflict() {
        ui.spacing_mut().item_spacing.y = 6.0;
        Frame::new().inner_margin(16).show(ui, |ui| conflict(r, ui, &f));
        return;
    }
    let mode = if s.ignore_whitespace {
        DiffMode::Read
    } else if r.staged_side {
        DiffMode::Unstage
    } else {
        DiffMode::Stage
    };
    match r.change.show(ui, "change", mode, s.diff_font, s.large_diff, s.syntax_limit) {
        Some(Event::Apply { file, hunk, lines, discard }) => {
            let (d, staged) = (r.change.files[file].clone(), r.staged_side);
            then(later, move |a| a.apply_part(d, hunk, lines, discard, staged));
        }
        Some(e) => diff_event(e, r.git.dir.clone(), None, later),
        None => {}
    }
}

fn conflict(r: &Repo, ui: &mut Ui, f: &FileEntry) {
    let t = th(ui.ctx());
    let what = match (f.x, f.y) {
        ('D', 'U') => "You deleted this file, but the other side changed it.",
        ('U', 'D') => "You changed this file, but the other side deleted it.",
        ('A', 'A') => "Both sides added a file with this name.",
        ('D', 'D') => "Both sides deleted this file.",
        _ => "Both sides changed the same lines of this file.",
    };
    ui.label(RichText::new(what).font(bold(14.0)));
    ui.add(Label::new(RichText::new("Take one side as a whole with the buttons above, or open the file, put the marked places in order yourself, and then tick its box to say it is settled.").color(t.dim)).wrap());
    let full = r.git.dir.join(&f.path);
    if button(ui, "Open File", Kind::Plain, full.exists()).clicked() {
        open_outside(&full.to_string_lossy());
    }
    ui.add_space(6.0);
    let size = std::fs::metadata(&full).map(|m| m.len()).unwrap_or(0);
    let Some(text) = (size < 1_000_000).then(|| std::fs::read(&full).ok()).flatten().map(|b| String::from_utf8_lossy(&b).to_string()) else { return };
    let lines: Vec<&str> = text.lines().collect();
    let ext = f.path.rsplit_once('.').map(|e| e.1).unwrap_or("");
    // Which side each line belongs to: 0 none, 1 ours, 2 theirs, 3 a mark.
    let mut now = 0;
    let kinds: Vec<u8> = lines
        .iter()
        .map(|l| {
            if l.starts_with("<<<<<<< ") {
                now = 1;
                3
            } else if l.starts_with("=======") && now == 1 {
                now = 2;
                3
            } else if l.starts_with(">>>>>>> ") {
                now = 0;
                3
            } else {
                now
            }
        })
        .collect();
    ScrollArea::both().auto_shrink([false, false]).show_rows(ui, 17.0, lines.len(), |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for i in range {
            let short: String = lines[i].chars().take(1000).collect();
            let job = code_job(&short.replace('\t', "    "), ext, 11.0, t, None);
            let g = ui.fonts(|p| p.layout_job(job));
            let (rect, _) = ui.allocate_exact_size(vec2((g.size().x + 60.0).max(ui.available_width()), 17.0), Sense::hover());
            let bg = [Color32::TRANSPARENT, t.add_bg, t.purple_bg, t.hover][kinds[i] as usize];
            ui.painter().rect_filled(rect, 0.0, bg);
            put_right(ui, rect.min.x + 34.0, rect.center().y, &(i + 1).to_string(), mono(10.0), t.dim);
            ui.painter().galley(pos2(rect.min.x + 44.0, rect.center().y - g.size().y / 2.0), g, t.text);
        }
    });
}

fn commit_form(r: &mut Repo, ui: &mut Ui, later: &mut Later) {
    let t = th(ui.ctx());
    Frame::new().inner_margin(Margin { left: 14, right: 14, top: 12, bottom: 10 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        let w = ui.available_width();
        let res = ui.add(TextEdit::singleline(&mut r.subject).hint_text("Commit Subject").desired_width(w).min_size(vec2(w, 29.0)).margin(Margin { left: 9, right: 36, top: 6, bottom: 5 }));
        let left = 50 - r.subject.trim().chars().count() as i64;
        put_right(ui, res.rect.max.x + 26.0, res.rect.center().y, &left.to_string(), sans(11.0), if left < 0 { t.orange } else { t.dim });
        // The description grows as soon as it is used.
        let id = ui.id().with("body");
        let big = !r.body.is_empty() || ui.memory(|m| m.has_focus(id));
        let h = if big { 117.0 } else { 29.0 };
        ScrollArea::vertical().id_salt("body scroll").max_height(h).min_scrolled_height(h).show(ui, |ui| {
            let rows = if big { 6 } else { 1 };
            ui.add(TextEdit::multiline(&mut r.body).id(id).hint_text("Detailed description").desired_rows(rows).desired_width(w).min_size(vec2(w, h - 1.0)).margin(Margin::symmetric(9, 6)));
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            if tick(ui, &mut r.amend, "Amend").on_hover_text("Change the last commit instead of making a new one").changed() {
                then(later, |a| a.amend_changed());
            }
            tick(ui, &mut r.signoff, "Sign-Off").on_hover_text("Add a line that says you stand behind this commit");
            tick(ui, &mut r.skip_hooks, "Skip Hooks").on_hover_text("Don't run the project's own checks");
        });
        ui.horizontal(|ui| {
            let (a, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
            avatar(ui, a.center(), 28.0, &r.user.0, &r.user.1);
            let area = ui.available_rect_before_wrap();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let any = r.status.files.iter().any(|f| f.staged() != Staged::No);
                let label = if r.amend {
                    "Amend Commit"
                } else if r.status.op == Some(OpState::Merge) {
                    "Commit Merge"
                } else {
                    "Commit"
                };
                let ready = !r.subject.trim().is_empty() && (any || r.amend || r.status.op.is_some() || r.status.files.is_empty());
                if button(ui, label, Kind::Main, ready || !r.subject.trim().is_empty()).clicked() {
                    then(later, |a| a.commit());
                }
                let all = !r.status.files.is_empty() && r.status.files.iter().all(|f| f.staged() == Staged::Yes);
                if button(ui, if all { "Unstage All" } else { "Stage All" }, Kind::Plain, !r.status.files.is_empty()).clicked() {
                    then(later, move |a| a.stage_all(!all));
                }
                let end = ui.cursor().max.x.min(ui.min_rect().min.x) - 6.0;
                let name = if r.user.0.is_empty() { "No name set yet" } else { &r.user.0 };
                put(ui, area.min.x, a.center().y - 7.0, name, sans(12.0), t.text, end - area.min.x);
                put(ui, area.min.x, a.center().y + 7.0, &r.user.1, sans(10.5), t.dim, end - area.min.x);
            });
        });
    });
    let x = ui.max_rect().x_range();
    ui.painter().hline(x, ui.cursor().min.y, pen(1.0, t.line));
}

fn file_list(app: &mut App, r: &mut Repo, ui: &mut Ui, s: &Settings, later: &mut Later) {
    let t = th(ui.ctx());
    ui.spacing_mut().item_spacing.y = 0.0;
    Frame::new().inner_margin(Margin { left: 14, right: 14, top: 8, bottom: 2 }).show(ui, |ui| {
        let w = ui.available_width();
        search_box(app, ui, &mut r.filter, "Filter files", w);
    });
    let (h, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    put(ui, h.min.x + 14.0, h.center().y, "Status", sans(11.0), t.dim, 60.0);
    put(ui, h.min.x + 66.0, h.center().y, "Filename", sans(11.0), t.dim, 100.0);
    ui.painter().hline(h.x_range(), h.max.y, pen(1.0, t.line));
    let want = r.filter.trim().to_lowercase();
    let files: Vec<FileEntry> = r.status.files.iter().filter(|f| want.is_empty() || f.path.to_lowercase().contains(&want)).cloned().collect();
    if files.is_empty() {
        if !want.is_empty() {
            empty(ui, Icon::Search, "No file fits", "Try fewer letters.");
        } else {
            empty(ui, Icon::Tray, "No local changes", "Your files are the same as in the last commit.");
        }
        return;
    }
    let row_h = (s.file_font * 2.1).round().max(24.0);
    let mut jump = None;
    if ui.memory(|m| m.focused().is_none()) && app.form.is_none() && app.palette.is_none() && app.prefs.is_none() {
        let at = r.cur.as_ref().and_then(|c| files.iter().position(|f| f.path == *c));
        let (up, down, space, shift) = ui.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown), i.key_pressed(Key::Space), i.modifiers.shift));
        if up || down {
            let n = match at {
                Some(n) if up => n.saturating_sub(1),
                Some(n) => (n + 1).min(files.len() - 1),
                None => 0,
            };
            if !shift {
                r.sel.clear();
                r.anchor = Some(files[n].path.clone());
            }
            r.sel.insert(files[n].path.clone());
            r.cur = Some(files[n].path.clone());
            jump = Some(n);
            then(later, |a| a.load_change());
        }
        if space && s.space_stages {
            let f = r.selected_files();
            let on = f.iter().any(|f| f.staged() != Staged::Yes);
            then(later, move |a| a.stage(f, on));
        }
    }
    let mut area = ScrollArea::vertical().id_salt("files").auto_shrink([false, false]);
    if let Some(n) = jump {
        // Keep the chosen row in view while moving with the arrow keys.
        let top = n as f32 * row_h;
        let id = Id::new("files view");
        let (off, height): (f32, f32) = ui.data(|d| d.get_temp(id)).unwrap_or((0.0, 200.0));
        if top < off || top + row_h > off + height {
            area = area.vertical_scroll_offset(if top < off { top } else { top + row_h - height });
        }
    }
    let out = area.show_rows(ui, row_h, files.len(), |ui, range| {
        for i in range {
            let f = &files[i];
            let sel = r.sel.contains(&f.path);
            let (rect, res, fg, _) = row(ui, row_h, sel, true, &format!("{} {}", f.letter(), f.path));
            let cy = rect.center().y;
            let c = Rect::from_center_size(pos2(rect.min.x + 23.0, cy), vec2(22.0, row_h));
            let box_ = ui.interact(c, ui.id().with(("tick", &f.path)), Sense::click());
            let state = match f.staged() {
                Staged::Yes => Some(true),
                Staged::No => Some(false),
                Staged::Partly => None,
            };
            draw_check(ui, c, state);
            box_.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, state == Some(true), format!("Stage {}", f.path)));
            focus_ring(ui, &box_, c);
            if box_.clicked() {
                // Ticking one of several chosen files counts for all of them.
                let many = if sel { r.selected_files() } else { vec![f.clone()] };
                let on = state != Some(true);
                then(later, move |a| a.stage(many, on));
            }
            status_badge(ui, pos2(rect.min.x + 47.0, cy), f.letter());
            let g = clip_head(ui, &f.path, sans(s.file_font), fg, rect.width() - 82.0);
            ui.painter().galley(pos2(rect.min.x + 66.0, cy - g.size().y / 2.0), g, fg);
            if res.clicked() || res.secondary_clicked() {
                let (cmd, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
                if res.secondary_clicked() && sel {
                    // Keep the choice: the menu is about all of them.
                } else if shift {
                    let a = r.anchor.as_ref().and_then(|a| files.iter().position(|f| f.path == *a)).unwrap_or(i);
                    r.sel = files[a.min(i)..=a.max(i)].iter().map(|f| f.path.clone()).collect();
                } else if cmd {
                    if sel {
                        r.sel.retain(|p| *p != f.path);
                    } else {
                        r.sel.insert(f.path.clone());
                    }
                    r.anchor = Some(f.path.clone());
                } else {
                    r.sel = [f.path.clone()].into();
                    r.anchor = Some(f.path.clone());
                }
                r.cur = Some(f.path.clone());
                ui.memory_mut(|m| m.stop_text_input());
                then(later, |a| a.load_change());
            }
            if double(&res) {
                if s.double_click_opens {
                    open_outside(&r.git.dir.join(&f.path).to_string_lossy());
                } else {
                    let (f, on) = (f.clone(), state != Some(true));
                    then(later, move |a| a.stage(vec![f], on));
                }
            }
            res.context_menu(|ui| file_menu(r, ui, f, later));
        }
    });
    ui.data_mut(|d| d.insert_temp(Id::new("files view"), (out.state.offset.y, out.inner_rect.height())));
}

fn file_menu(r: &Repo, ui: &mut Ui, f: &FileEntry, later: &mut Later) {
    let many = r.selected_files();
    let full = r.git.dir.join(&f.path);
    if many.iter().any(|f| f.staged() != Staged::Yes) && item(ui, "Stage") {
        let m = many.clone();
        then(later, move |a| a.stage(m, true));
    }
    if many.iter().any(|f| f.staged() != Staged::No) && item(ui, "Unstage") {
        let m = many.clone();
        then(later, move |a| a.stage(m, false));
    }
    if f.conflict() {
        let (a1, a2) = (f.clone(), f.clone());
        if item(ui, "Take our version") {
            then(later, move |a| a.resolve(a1, true));
        }
        if item(ui, "Take their version") {
            then(later, move |a| a.resolve(a2, false));
        }
    }
    if item(ui, "Discard changes…") {
        then(later, move |a| a.discard(many));
    }
    ui.separator();
    if item(ui, "Open") {
        open_outside(&full.to_string_lossy());
    }
    if item(ui, "Show in Finder") {
        show_in_finder(&full);
    }
    if item(ui, "Copy path") {
        ui.ctx().copy_text(f.path.clone());
    }
    ui.separator();
    if f.untracked() {
        let p = f.path.clone();
        if item(ui, "Ignore this file") {
            let p = p.clone();
            then(later, move |a| a.ignore(format!("/{p}")));
        }
        if let Some((_, e)) = p.rsplit('/').next().and_then(|n| n.rsplit_once('.')) {
            let e = e.to_string();
            if item(ui, &format!("Ignore all .{e} files")) {
                then(later, move |a| a.ignore(format!("*.{e}")));
            }
        }
        if let Some((d, _)) = p.rsplit_once('/') {
            let d = d.to_string();
            if item(ui, &format!("Ignore the folder {d}")) {
                then(later, move |a| a.ignore(format!("/{d}/")));
            }
        }
    } else {
        let (p1, p2) = (f.path.clone(), f.path.clone());
        if item(ui, "Show history") {
            then(later, move |a| a.go(View::FileHistory(None, p1)));
        }
        if item(ui, "Show who wrote each line") {
            then(later, move |a| a.go(View::Blame(None, p2)));
        }
    }
}

// ---------------------------------------------------------------- history

const LANE: f32 = 13.0;

fn graph_cell(ui: &Ui, g: &GraphRow, x0: f32, top: f32, mid: f32, bottom: f32) {
    let x = |l: usize| x0 + l.min(9) as f32 * LANE + LANE / 2.0;
    let p = ui.painter();
    let dark = ui.visuals().dark_mode;
    let me = pos2(x(g.lane), mid);
    let curve = |a: Pos2, b: Pos2, c: Color32| {
        if (a.x - b.x).abs() < 0.5 {
            p.line_segment([a, b], pen(2.0, c));
        } else {
            // Straight for a third, a bend for a third, straight again.
            let h = b.y - a.y;
            let pts = [a, pos2(a.x, a.y + h * 0.66), pos2(b.x, b.y - h * 0.66), b];
            p.add(epaint::CubicBezierShape::from_points_stroke(pts, false, Color32::TRANSPARENT, pen(2.0, c)));
        }
    };
    for (a, b, c) in &g.lines {
        let col = lane(dark, *c);
        match (a, b) {
            (Some(a), Some(b)) => curve(pos2(x(*a), top), pos2(x(*b), bottom), col),
            (Some(a), None) => curve(pos2(x(*a), top), me, col),
            (None, Some(b)) => curve(me, pos2(x(*b), bottom), col),
            _ => {}
        }
    }
    // A border of 3 with the dot filled over it leaves a ring of 1.5.
    p.circle_filled(me, 5.0, Color32::from_gray(if dark { 221 } else { 102 }));
    p.circle_filled(me, 3.5, if dark { Color32::from_gray(34) } else { Color32::WHITE });
}

enum Line {
    Month(String),
    Commit(usize),
    More,
}

fn history(app: &mut App, r: &mut Repo, ui: &mut Ui, s: &Settings, later: &mut Later) {
    let t = th(ui.ctx());
    let view = r.view.clone();
    list_panel(ui, "commits", |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        Frame::new().inner_margin(Margin { left: 14, right: 12, top: 8, bottom: 8 }).show(ui, |ui| {
            if let View::History(rev) = &view {
                ui.horizontal(|ui| {
                    let b = rev.as_ref().and_then(|v| if v == "HEAD" { r.head_branch() } else { v.strip_prefix("refs/heads/").and_then(|n| r.local(n)) });
                    let line = match (rev, b) {
                        (None, _) => "Every branch, tag and remote".to_string(),
                        (_, Some(b)) => format!("{} › {}", b.name, b.upstream.as_deref().unwrap_or("No Tracking")),
                        (Some(v), _) => nice(v),
                    };
                    let mut n = rev.is_none() as usize;
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if segments(ui, &["This Branch", "All"], &mut n) {
                            then(later, move |a| a.act(if n == 1 { Action::AllBranches } else { Action::History }));
                        }
                        let a = ui.available_rect_before_wrap();
                        put(ui, a.min.x, a.center().y, &line, sans(12.0), t.dim, a.width());
                    });
                });
            }
            ui.horizontal(|ui| {
                let mut kind = r.find_in;
                let names = ["Message", "Author", "File"];
                ComboBox::from_id_salt("find in").width(86.0).selected_text(names[kind.min(2)]).show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut kind, i, *n);
                    }
                });
                let w = ui.available_width();
                let e = search_box(app, ui, &mut r.find, "Search commits", w);
                let done = e.lost_focus() || (e.changed() && r.find.is_empty());
                if done || kind != r.find_in {
                    r.find_in = kind;
                    then(later, |a| a.load_log());
                }
            });
        });
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().min.y, pen(1.0, t.line));
        merged_hint(r, ui, &view, s, later);
        commit_list(r, ui, s, later);
    });
    commit_detail(r, ui, s, later);
}

/// Tells that a branch did its job and can go.
fn merged_hint(r: &Repo, ui: &mut Ui, view: &View, s: &Settings, later: &mut Later) {
    let View::History(Some(v)) = view else { return };
    let Some(b) = v.strip_prefix("refs/heads/").and_then(|n| r.local(n)).filter(|b| b.merged && !b.head && s.show_merged) else { return };
    let t = th(ui.ctx());
    Frame::new().fill(t.purple_bg).corner_radius(8).inner_margin(10).outer_margin(Margin { left: 10, right: 10, top: 8, bottom: 0 }).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new("Safe to delete").font(bold(12.5)).color(t.purple));
                let into = r.refs.primary.as_deref().unwrap_or("the main branch");
                ui.label(RichText::new(format!("Fully merged into {into}")).size(11.5).color(t.dim));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, "Delete Branch…", Kind::Plain, true).clicked() {
                    let n = b.name.clone();
                    then(later, move |a| a.delete_branches(vec![n]));
                }
            });
        });
    });
}

fn commit_list(r: &mut Repo, ui: &mut Ui, s: &Settings, later: &mut Later) {
    let t = th(ui.ctx());
    if r.log.is_empty() {
        if let Some(e) = &r.log_error {
            empty(ui, Icon::Clock, "The history can't be read", &explain(e));
        } else if r.log_loading {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| ui.spinner());
        } else if !r.find.trim().is_empty() {
            empty(ui, Icon::Search, "Nothing found", "No commit fits this search.");
        } else {
            empty(ui, Icon::Clock, "No commits yet", "The first one starts the history of this project.");
        }
        return;
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let graph = s.show_graph && r.graph.len() == r.log.len();
    let wide = if graph { r.graph.iter().map(|g| g.width).max().unwrap_or(1).min(10) as f32 * LANE + 4.0 } else { 0.0 };
    let mut lines = vec![];
    let mut month = String::new();
    // With several branches side by side, dates jump back and forth; month names would only repeat.
    let months = !matches!(r.view, View::History(None));
    for (i, c) in r.log.iter().enumerate() {
        if let (true, Some(d)) = (months, chrono::DateTime::from_timestamp(c.ctime, 0)) {
            let m = d.with_timezone(&chrono::Local).format("%B %Y").to_string().to_uppercase();
            if m != month {
                lines.push(Line::Month(m.clone()));
                month = m;
            }
        }
        lines.push(Line::Commit(i));
    }
    if r.log_more {
        lines.push(Line::More);
    }
    let height = |l: &Line| match l {
        Line::Month(_) => 28.0,
        Line::Commit(_) => 46.0,
        Line::More => 44.0,
    };
    let mut tops = Vec::with_capacity(lines.len() + 1);
    let mut y = 0.0;
    for l in &lines {
        tops.push(y);
        y += height(l);
    }
    tops.push(y);
    let mut move_to = None;
    if ui.memory(|m| m.focused().is_none()) {
        let at = r.commit.as_ref().and_then(|h| r.log.iter().position(|c| c.hash == *h));
        let (up, down) = ui.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown)));
        if let (Some(n), true) = (at, up || down) {
            move_to = Some(if up { n.saturating_sub(1) } else { (n + 1).min(r.log.len() - 1) });
        }
    }
    ScrollArea::vertical().id_salt(("log", &r.log_key)).auto_shrink([false, false]).show_viewport(ui, |ui, vp| {
        let w = ui.available_width();
        ui.set_min_size(vec2(w, y));
        let o = ui.min_rect().min;
        if let Some(n) = move_to {
            let h = r.log[n].hash.clone();
            then(later, move |a| a.pick_commit(&h));
            if let Some(i) = lines.iter().position(|l| matches!(l, Line::Commit(c) if *c == n)) {
                ui.scroll_to_rect(Rect::from_min_max(pos2(o.x, o.y + tops[i]), pos2(o.x + w, o.y + tops[i + 1])), None);
            }
        }
        let first = tops.partition_point(|x| *x <= vp.min.y).saturating_sub(1);
        for i in first..lines.len() {
            if tops[i] > vp.max.y {
                break;
            }
            let rect = Rect::from_min_max(pos2(o.x, o.y + tops[i]), pos2(o.x + w, o.y + tops[i + 1]));
            match &lines[i] {
                Line::Month(m) => {
                    if let (true, Some(Line::Commit(n))) = (graph, lines.get(i + 1)) {
                        for (a, _, c) in r.graph[*n].lines.iter() {
                            if let Some(a) = a {
                                let x = o.x + 8.0 + (*a).min(9) as f32 * LANE + LANE / 2.0;
                                ui.painter().vline(x, rect.y_range(), pen(2.0, lane(ui.visuals().dark_mode, *c)));
                            }
                        }
                    }
                    put(ui, rect.min.x + wide + 16.0, rect.center().y + 3.0, m, bold(10.5), t.dim, w);
                }
                Line::More => {
                    let mut c = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Center)));
                    c.add_space(8.0);
                    if button(&mut c, "Load More", Kind::Plain, !r.log_loading).clicked() {
                        r.log_count += s.commit_count;
                        then(later, |a| a.load_log());
                    }
                }
                Line::Commit(n) => {
                    let mut c = ui.new_child(UiBuilder::new().max_rect(rect));
                    let head = r.status.oid.as_deref() == Some(&r.log[*n].hash);
                    let sel = r.commit.as_deref() == Some(&r.log[*n].hash);
                    commit_row(&mut c, &r.log[*n], if graph { Some(&r.graph[*n]) } else { None }, wide, sel, head, s, later);
                }
            }
        }
    });
}

fn ref_badges(ui: &Ui, mut x: f32, y: f32, end: f32, labels: &[(LabelKind, String)], on: bool) -> f32 {
    let t = th(ui.ctx());
    for (k, l) in labels {
        if end - x < 46.0 {
            break;
        }
        let (fg, bg) = match k {
            _ if on => (Color32::WHITE, t.accent.lerp_to_gamma(Color32::WHITE, 0.25)),
            LabelKind::Head | LabelKind::Local => (t.accent, t.accent.gamma_multiply(0.14)),
            LabelKind::Remote => (t.dim, t.quiet_sel.gamma_multiply(0.7)),
            LabelKind::Tag => (t.orange, t.orange.gamma_multiply(0.14)),
        };
        x = pill(ui, x, y, l, fg, bg, false, (end - x - 14.0).min(150.0)) + 4.0;
    }
    x
}

#[allow(clippy::too_many_arguments)]
fn commit_row(ui: &mut Ui, c: &Commit, g: Option<&GraphRow>, wide: f32, sel: bool, head: bool, s: &Settings, later: &mut Later) {
    let t = th(ui.ctx());
    let (rect, res, fg, dim) = row(ui, 46.0, sel, true, &format!("{} {}", c.short(), c.subject));
    if let Some(g) = g {
        // The lines stay readable on a chosen row, too.
        if sel {
            let strip = Rect::from_min_max(rect.min, pos2(rect.min.x + wide + 16.0, rect.max.y));
            ui.painter().rect_filled(strip, 0.0, t.bg);
            let edge = Rect::from_min_max(pos2(rect.min.x + wide + 7.0, rect.min.y + 0.5), pos2(rect.min.x + wide + 40.0, rect.max.y - 0.5));
            ui.painter().rect_filled(edge, 6.0, t.accent);
        }
        graph_cell(ui, g, rect.min.x + 8.0, rect.min.y, rect.center().y, rect.max.y);
    }
    let x = rect.min.x + wide + 14.0;
    avatar(ui, pos2(x + 16.0, rect.center().y), 32.0, &c.author, &c.email);
    let x = x + 40.0;
    let right = rect.max.x - 14.0;
    let y1 = rect.center().y - 9.0;
    let y2 = rect.center().y + 9.0;
    let date = put_right(ui, right, y1, &when(c.time, s.relative_dates, false), sans(11.0), dim);
    let room = date - 8.0 - x;
    let a = put(ui, x, y1, &c.author, sans(12.0), dim, if c.labels.is_empty() { room } else { room * 0.5 });
    ref_badges(ui, a + 6.0, y1, date - 6.0, &c.labels, sel);
    let h = put(ui, x, y2, c.short(), mono(11.0), dim, 80.0);
    put(ui, h + 8.0, y2, &c.subject, sans(13.0), fg, right - h - 8.0);
    if !sel {
        ui.painter().hline(x..=right, rect.max.y, pen(0.5, t.line));
    }
    if res.clicked() {
        let h = c.hash.clone();
        ui.memory_mut(|m| m.stop_text_input());
        then(later, move |a| a.pick_commit(&h));
    }
    res.context_menu(|ui| commit_menu(ui, c, head, later));
}

fn commit_menu(ui: &mut Ui, c: &Commit, head: bool, later: &mut Later) {
    let h = c.hash.clone();
    if item(ui, "Check out…") {
        let h = h.clone();
        then(later, move |a| a.checkout_rev(&h));
    }
    if item(ui, "New branch here…") {
        let h = h.clone();
        then(later, move |a| a.branch_form(Some(&h)));
    }
    if item(ui, "New tag here…") {
        let h = h.clone();
        then(later, move |a| a.tag_form(Some(&h)));
    }
    ui.separator();
    if !head && item(ui, "Cherry-pick onto the current branch") {
        let c = c.clone();
        then(later, move |a| a.cherry_pick(&c));
    }
    if item(ui, "Revert…") {
        let c = c.clone();
        then(later, move |a| a.revert(&c));
    }
    if item(ui, "Reset HEAD to here…") {
        let h = h.clone();
        then(later, move |a| a.reset_form(Some(&h)));
    }
    if head && item(ui, "Undo this commit…") {
        then(later, |a| a.undo_commit());
    }
    ui.separator();
    if c.parents.len() < 2 {
        if item(ui, "Edit message…") {
            let c = c.clone();
            then(later, move |a| a.rewrite_form(&c, Rewrite::Message(String::new())));
        }
        if item(ui, "Join with the commit before…") {
            let c = c.clone();
            then(later, move |a| a.rewrite_form(&c, Rewrite::JoinWithParent));
        }
        if item(ui, "Remove…") {
            let c = c.clone();
            then(later, move |a| a.rewrite_form(&c, Rewrite::Remove));
        }
        ui.separator();
    }
    if item(ui, "Compare with HEAD") {
        let h = h.clone();
        then(later, move |a| a.go(View::Compare(h, "HEAD".into())));
    }
    if item(ui, "Save as patch…") {
        let c = c.clone();
        then(later, move |a| a.save_patch(&c));
    }
    if item(ui, "Export as ZIP…") {
        let h = h.clone();
        then(later, move |a| a.export(&h));
    }
    if item(ui, "Copy number") {
        ui.ctx().copy_text(h);
    }
}

fn commit_detail(r: &mut Repo, ui: &mut Ui, s: &Settings, later: &mut Later) {
    let t = th(ui.ctx());
    let Some(c) = r.picked.clone().filter(|c| r.commit.as_ref() == Some(&c.hash)) else {
        if r.commit.is_none() && !r.log_loading {
            empty(ui, Icon::Clock, "No commit chosen", "Choose a commit to see what it changed.");
        }
        return;
    };
    Frame::new().inner_margin(Margin { left: 18, right: 16, top: 14, bottom: 10 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.add(Label::new(RichText::new(&c.subject).font(bold(15.0))).selectable(true).wrap());
        if !c.labels.is_empty() {
            let (l, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
            ref_badges(ui, l.min.x, l.center().y, l.max.x, &c.labels, false);
        }
        let (a, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
        avatar(ui, pos2(a.min.x + 18.0, a.center().y), 36.0, &c.author, &c.email);
        let x = a.min.x + 46.0;
        let e = put(ui, x, a.center().y - 8.0, &c.author, bold(12.5), t.text, a.width() * 0.5);
        put(ui, e + 6.0, a.center().y - 8.0, &c.email, sans(11.5), t.dim, a.max.x - e - 6.0);
        let mut line = when(c.time, s.relative_dates, true);
        if c.committer != c.author {
            line += &format!(" · committed by {} on {}", c.committer, when(c.ctime, false, true));
        }
        put(ui, x, a.center().y + 9.0, &line, sans(11.5), t.dim, a.max.x - x);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new("Commit").color(t.dim).size(11.5));
            if ui.link(RichText::new(c.short()).font(mono(11.0))).on_hover_text(format!("{}\nClick to copy", c.hash)).clicked() {
                ui.ctx().copy_text(c.hash.clone());
                then(later, |a| a.say("Number copied."));
            }
            for (i, p) in c.parents.iter().enumerate() {
                if i == 0 {
                    ui.label(RichText::new(if c.parents.len() > 1 { "· merges" } else { "· after" }).color(t.dim).size(11.5));
                }
                if ui.link(RichText::new(&p[..8.min(p.len())]).font(mono(11.0))).clicked() {
                    let p = p.clone();
                    then(later, move |a| a.pick_commit(&p));
                }
            }
        });
        if !c.body.is_empty() {
            ScrollArea::vertical().id_salt("message").max_height(120.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.add(Label::new(RichText::new(&c.body).size(12.5)).selectable(true).wrap());
            });
        }
    });
    file_changes(r, ui, s, Some(c.hash), later);
}

/// "3 files changed", then the files, each of which folds out.
fn file_changes(r: &mut Repo, ui: &mut Ui, s: &Settings, rev: Option<String>, later: &mut Later) {
    let t = th(ui.ctx());
    let (h, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    ui.painter().rect_filled(h, 0.0, t.bg);
    ui.painter().hline(h.x_range(), h.min.y, pen(1.0, t.line));
    ui.painter().hline(h.x_range(), h.max.y, pen(1.0, t.line));
    let n = r.detail.files.len();
    let (a, d) = r.detail.files.iter().fold((0, 0), |s, f| (s.0 + f.adds, s.1 + f.dels));
    if r.detail.loading && n == 0 {
        put(ui, h.min.x + 18.0, h.center().y, "Reading…", sans(12.0), t.dim, 200.0);
        return;
    }
    let x = put(ui, h.min.x + 18.0, h.center().y, &format!("{n} file{} changed", if n == 1 { "" } else { "s" }), bold(12.0), t.text, 200.0);
    let x = put(ui, x + 10.0, h.center().y, &format!("+{a}"), sans(12.0), t.add, 80.0);
    put(ui, x + 6.0, h.center().y, &format!("−{d}"), sans(12.0), t.del, 80.0);
    if n > 0 {
        let open = r.detail.open.len() < n;
        let label = if open { "Unfold All" } else { "Fold All" };
        let b = Rect::from_min_max(pos2(h.max.x - 96.0, h.min.y + 3.0), pos2(h.max.x - 12.0, h.max.y - 3.0));
        let mut c = ui.new_child(UiBuilder::new().max_rect(b).layout(Layout::right_to_left(Align::Center)));
        if c.link(RichText::new(label).size(12.0)).clicked() {
            r.detail.open_all(open);
        }
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    if let Some(e) = r.detail.show(ui, "detail", DiffMode::Read, s.diff_font, s.large_diff, s.syntax_limit) {
        diff_event(e, r.git.dir.clone(), rev, later);
    }
}

fn compare(r: &mut Repo, ui: &mut Ui, s: &Settings, a: &str, b: &str, later: &mut Later) {
    let t = th(ui.ctx());
    Frame::new().inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(nice(a)).font(bold(14.0)));
            ui.label(RichText::new("→").color(t.dim));
            ui.label(RichText::new(nice(b)).font(bold(14.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, "Turn Around", Kind::Plain, true).clicked() {
                    let v = View::Compare(b.into(), a.into());
                    then(later, move |x| x.go(v));
                }
            });
        });
        ui.label(RichText::new("Everything that is different in the second one.").color(t.dim).size(12.0));
    });
    file_changes(r, ui, s, Some(b.to_string()), later);
}

fn blame(r: &mut Repo, ui: &mut Ui, s: &Settings, path: &str, later: &mut Later) {
    let t = th(ui.ctx());
    let lines = match &r.blame {
        None => {
            ui.centered_and_justified(|ui| ui.spinner());
            return;
        }
        Some((_, Err(e))) => return empty(ui, Icon::File, "This can't be shown", &explain(e)),
        Some((_, Ok(l))) => l,
    };
    if lines.is_empty() {
        return empty(ui, Icon::File, "This file is empty", "There are no lines to show.");
    }
    let ext = path.rsplit_once('.').map(|e| e.1).unwrap_or("");
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::both().auto_shrink([false, false]).show_rows(ui, 18.0, lines.len(), |ui, range| {
        for i in range {
            let l = &lines[i];
            let text: String = l.text.replace('\t', "    ").chars().take(1000).collect();
            let g = ui.fonts(|f| f.layout_job(code_job(&text, ext, s.diff_font, t, None)));
            let (rect, _) = ui.allocate_exact_size(vec2((g.size().x + 320.0).max(ui.available_width()), 18.0), Sense::hover());
            let y = rect.center().y;
            let new = i == 0 || lines[i - 1].hash != l.hash;
            if new {
                ui.painter().hline(rect.x_range(), rect.min.y, pen(0.5, t.line));
                let mine = !l.hash.starts_with("00000000");
                let who = Rect::from_min_max(rect.min, pos2(rect.min.x + 250.0, rect.max.y));
                let res = ui.interact(who, ui.id().with(("who", i)), Sense::click());
                put(ui, rect.min.x + 12.0, y, if mine { &l.hash[..8] } else { "new" }, mono(10.0), if mine { t.accent } else { t.dim }, 60.0);
                put(ui, rect.min.x + 74.0, y, &l.author, sans(11.0), t.dim, 96.0);
                put_right(ui, rect.min.x + 246.0, y, &when(l.time, s.relative_dates, false), sans(10.5), t.dim);
                if mine && res.on_hover_text(&l.subject).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    let h = l.hash.clone();
                    then(later, move |a| {
                        a.go(View::History(Some("HEAD".into())));
                        a.pick_commit(&h);
                    });
                }
            }
            put_right(ui, rect.min.x + 286.0, y, &(i + 1).to_string(), mono(10.0), t.dim);
            ui.painter().galley(pos2(rect.min.x + 298.0, y - g.size().y / 2.0), g, t.text);
        }
    });
}

// ---------------------------------------------------------------- stashes and reflog

fn stashes(r: &mut Repo, ui: &mut Ui, s: &Settings, later: &mut Later) {
    let t = th(ui.ctx());
    if r.stashes.is_empty() {
        return empty(ui, Icon::Stash, "No stashes", "A stash keeps unfinished changes safe while you work on something else. Use \"Save Stash…\" to make one.");
    }
    list_panel(ui, "stashes", |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(6.0);
        ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 46.0, r.stashes.len(), |ui, range| {
            for i in range {
                let x = &r.stashes[i];
                let (rect, res, fg, dim) = row(ui, 46.0, r.stash.as_ref() == Some(&x.hash), true, &x.message);
                let (on, title) = x.message.split_once(": ").unwrap_or(("", &x.message));
                put(ui, rect.min.x + 18.0, rect.center().y - 9.0, title, sans(13.0), fg, rect.width() - 34.0);
                let d = put_right(ui, rect.max.x - 16.0, rect.center().y + 9.0, &when(x.time, s.relative_dates, false), sans(11.0), dim);
                put(ui, rect.min.x + 18.0, rect.center().y + 9.0, on, sans(11.0), dim, d - rect.min.x - 26.0);
                if res.clicked() {
                    r.stash = Some(x.hash.clone());
                    then(later, |a| a.load_view());
                }
            }
        });
    });
    let Some(x) = r.stashes.iter().find(|x| Some(&x.hash) == r.stash.as_ref()).cloned() else { return };
    Frame::new().inner_margin(Margin::symmetric(18, 14)).show(ui, |ui| {
        ui.add(Label::new(RichText::new(&x.message).font(bold(15.0))).wrap());
        ui.label(RichText::new(format!("Saved {}", when(x.time, s.relative_dates, true))).color(t.dim).size(12.0));
        ui.horizontal(|ui| {
            let (h1, h2) = (x.hash.clone(), x.hash.clone());
            if button(ui, "Apply…", Kind::Main, true).clicked() {
                then(later, move |a| a.stash_apply(&h1));
            }
            if button(ui, "Delete…", Kind::Plain, true).clicked() {
                then(later, move |a| a.stash_drop(&h2));
            }
        });
    });
    file_changes(r, ui, s, None, later);
}

fn reflog(r: &mut Repo, ui: &mut Ui, s: &Settings, later: &mut Later) {
    if r.reflog.is_empty() {
        return empty(ui, Icon::Reflog, "Nothing here yet", "The Reflog remembers every place HEAD has been, so you can find lost commits.");
    }
    list_panel(ui, "reflog", |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(6.0);
        // Several entries can lead to the same commit; only the one that was clicked is marked.
        let here = |i: &usize| r.reflog.get(*i).is_some_and(|x| r.commit.as_ref() == Some(&x.hash));
        let now = r.reflog_at.filter(here).or_else(|| (0..r.reflog.len()).find(here));
        ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 46.0, r.reflog.len(), |ui, range| {
            for i in range {
                let x = &r.reflog[i];
                let (rect, res, fg, dim) = row(ui, 46.0, now == Some(i), true, &format!("{} {}", x.action, x.note));
                let (y1, y2) = (rect.center().y - 9.0, rect.center().y + 9.0);
                let d = put_right(ui, rect.max.x - 16.0, y1, &when(x.time, s.relative_dates, false), sans(11.0), dim);
                put(ui, rect.min.x + 18.0, y1, &x.action, bold(12.0), fg, d - rect.min.x - 26.0);
                let e = put(ui, rect.min.x + 18.0, y2, &x.hash[..8.min(x.hash.len())], mono(11.0), dim, 80.0);
                put(ui, e + 8.0, y2, &x.note, sans(12.5), fg, rect.max.x - e - 24.0);
                let h = x.hash.clone();
                if res.clicked() {
                    let h = h.clone();
                    then(later, move |a| {
                        if let Some(r) = &mut a.repo {
                            r.reflog_at = Some(i);
                        }
                        a.pick_commit(&h)
                    });
                }
                res.context_menu(|ui| {
                    if item(ui, "New branch here…") {
                        let h = h.clone();
                        then(later, move |a| a.branch_form(Some(&h)));
                    }
                    if item(ui, "Check out…") {
                        let h = h.clone();
                        then(later, move |a| a.checkout_rev(&h));
                    }
                    if item(ui, "Reset HEAD to here…") {
                        let h = h.clone();
                        then(later, move |a| a.reset_form(Some(&h)));
                    }
                });
            }
        });
    });
    commit_detail(r, ui, s, later);
}

// ---------------------------------------------------------------- pull requests

fn state_pill(ui: &Ui, x: f32, y: f32, p: &crate::hosting::Pull, right: bool) -> f32 {
    let t = th(ui.ctx());
    let (l, c) = match (p.state.as_str(), p.draft) {
        ("open", true) => ("Draft", t.dim),
        ("open", _) => ("Open", t.add),
        ("merged", _) => ("Merged", t.purple),
        _ => ("Closed", t.del),
    };
    let ink = if ui.visuals().dark_mode { Color32::from_gray(20) } else { Color32::WHITE };
    pill(ui, x, y, l, ink, c, right, 80.0)
}

fn pulls(app: &App, r: &mut Repo, ui: &mut Ui, s: &Settings, later: &mut Later) {
    let t = th(ui.ctx());
    if r.slug().is_none() {
        return empty(ui, Icon::Pull, "Not connected to GitHub", "Pull requests appear here for projects that have a remote on GitHub.");
    }
    list_panel(ui, "pulls", |ui| {
        Frame::new().inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.horizontal(|ui| {
                if segments(ui, &["Open", "Closed", "All"], &mut r.pulls.which) {
                    r.pulls.list.clear();
                    r.pulls.detail = None;
                    then(later, |a| a.load_pulls());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, Icon::Plus, "Create a pull request", true, false).clicked() {
                        then(later, |a| a.create_pull());
                    }
                    if r.pulls.loading {
                        ui.add(Spinner::new().size(14.0));
                    } else if icon_button(ui, Icon::Refresh, "Look again", true, false).clicked() {
                        then(later, |a| a.load_pulls());
                    }
                });
            });
        });
        ui.spacing_mut().item_spacing.y = 0.0;
        if let Some(e) = &r.pulls.error {
            return empty(ui, Icon::Cloud, "No answer from GitHub", e);
        }
        if r.pulls.list.is_empty() {
            if !r.pulls.loading {
                empty(ui, Icon::Pull, "No pull requests", if app.still { "" } else { "Nobody is proposing changes right now." });
            }
            return;
        }
        ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 50.0, r.pulls.list.len(), |ui, range| {
            for i in range {
                let p = &r.pulls.list[i];
                let (rect, res, fg, dim) = row(ui, 50.0, r.pulls.sel == Some(p.number), true, &p.title);
                let x = state_pill(ui, rect.max.x - 16.0, rect.center().y - 9.0, p, true);
                put(ui, rect.min.x + 18.0, rect.center().y - 9.0, &p.title, sans(13.0), fg, x - rect.min.x - 26.0);
                let d = put_right(ui, rect.max.x - 16.0, rect.center().y + 10.0, &when(p.created, s.relative_dates, false), sans(11.0), dim);
                put(ui, rect.min.x + 18.0, rect.center().y + 10.0, &format!("#{} by {}", p.number, p.user), sans(11.5), dim, d - rect.min.x - 26.0);
                if res.clicked() {
                    let n = p.number;
                    then(later, move |a| a.pick_pull(n));
                }
            }
        });
    });
    let Some((p, talk)) = r.pulls.detail.as_ref().filter(|d| Some(d.0.number) == r.pulls.sel) else {
        if r.pulls.sel.is_some() && r.pulls.error.is_none() {
            ui.centered_and_justified(|ui| ui.spinner());
        }
        return;
    };
    ScrollArea::vertical().id_salt(("pull", p.number)).auto_shrink([false, false]).show(ui, |ui| {
        Frame::new().inner_margin(Margin::symmetric(20, 16)).show(ui, |ui| {
            ui.add(Label::new(RichText::new(format!("{} #{}", p.title, p.number)).font(bold(17.0))).selectable(true).wrap());
            let (l, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
            let x = state_pill(ui, l.min.x, l.center().y, p, false);
            let commits = if p.commits == 1 { "1 commit".to_string() } else { format!("{} commits", p.commits) };
            put(ui, x + 8.0, l.center().y, &format!("{} wants to merge {commits} into {} from {}", p.user, p.base, p.head), sans(12.5), t.dim, l.max.x - x - 8.0);
            ui.horizontal(|ui| {
                let (n, url, p2) = (p.number, p.url.clone(), p.clone());
                if p.state == "open" && button(ui, "Merge…", Kind::Main, !p.draft).clicked() {
                    then(later, move |a| a.merge_pull(&p2));
                }
                if button(ui, "Check Out", Kind::Plain, true).clicked() {
                    then(later, move |a| a.checkout_pull(n));
                }
                if button(ui, "Open on GitHub", Kind::Plain, true).clicked() {
                    open_web(&url);
                }
            });
            ui.add_space(8.0);
            let mut card = |who: &str, time: i64, body: &str| {
                Frame::new().stroke(pen(1.0, t.line)).corner_radius(8).inner_margin(12).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let (l, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
                    avatar(ui, pos2(l.min.x + 12.0, l.center().y), 24.0, who, "");
                    let x = put(ui, l.min.x + 32.0, l.center().y, who, bold(12.5), t.text, 200.0);
                    put(ui, x + 8.0, l.center().y, &when(time, s.relative_dates, true), sans(11.5), t.dim, 200.0);
                    let b = if body.trim().is_empty() { "No description." } else { body.trim() };
                    ui.add(Label::new(b).selectable(true).wrap());
                });
                ui.add_space(4.0);
            };
            card(&p.user, p.created, &p.body);
            for x in talk {
                card(&x.user, x.time, &x.body);
            }
        });
    });
}

// ---------------------------------------------------------------- branches review

fn review(app: &App, r: &mut Repo, ui: &mut Ui, s: &Settings, later: &mut Later) {
    let t = th(ui.ctx());
    let now = chrono::Local::now();
    let mark = app.store.bookmarks.iter().find(|b| b.path == r.path).cloned().unwrap_or_default();
    let stale = |b: &Branch| !b.head && is_stale(b.time, now, s.stale_months);
    let archived = |b: &Branch| mark.archived.contains(&b.name);
    let main = r.refs.primary.clone().unwrap_or_default();
    let mut list: Vec<Branch> = r
        .refs
        .locals
        .iter()
        .filter(|b| b.name != main && !b.head)
        .filter(|b| match r.review_tab {
            1 => b.merged && !archived(b),
            2 => stale(b) && !archived(b),
            3 => archived(b),
            _ => !archived(b),
        })
        .cloned()
        .collect();
    list.sort_by_key(|b| b.time);
    Frame::new().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            if segments(ui, &["All", "Fully Merged", "Stale", "Archived"], &mut r.review_tab) {
                r.review.clear();
            }
            r.review.retain(|n| list.iter().any(|b| b.name == *n));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let names: Vec<String> = r.review.iter().cloned().collect();
                let (n2, any) = (names.clone(), !names.is_empty());
                if button(ui, "Delete…", Kind::Plain, any).clicked() {
                    then(later, move |a| a.delete_branches(names));
                }
                let back = r.review_tab == 3;
                if button(ui, if back { "Unarchive" } else { "Archive" }, Kind::Plain, any).clicked() {
                    r.review.clear();
                    then(later, move |a| a.mark(&n2, true, !back));
                }
                if ui.link(if r.review.len() == list.len() && any { "Choose none" } else { "Choose all" }).clicked() {
                    r.review = if r.review.len() == list.len() { Default::default() } else { list.iter().map(|b| b.name.clone()).collect() };
                }
            });
        });
    });
    if list.is_empty() {
        let hint = if r.review_tab == 0 { "The branch you are on and the main branch are left out here." } else { "No branch belongs in this list." };
        return empty(ui, Icon::Review, "Nothing to tidy up", hint);
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let w = ui.available_width();
    let (author, date) = (w * 0.58, w * 0.8);
    let (h, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
    for (x, l) in [(46.0, "Branch"), (author, "Last commit by"), (date, "Last commit")] {
        put(ui, h.min.x + x, h.center().y, l, sans(11.0), t.dim, 160.0);
    }
    ui.painter().hline(h.x_range(), h.max.y, pen(1.0, t.line));
    ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 44.0, list.len(), |ui, range| {
        for i in range {
            let b = &list[i];
            let on = r.review.contains(&b.name);
            let (rect, res, _, _) = row(ui, 44.0, on, false, &b.name);
            let (y1, y2) = (rect.center().y - 8.0, rect.center().y + 9.0);
            draw_check(ui, Rect::from_center_size(pos2(rect.min.x + 26.0, rect.center().y), vec2(16.0, 16.0)), Some(on));
            let mut x = put(ui, rect.min.x + 46.0, y1, &b.name, bold(12.5), t.text, author - 190.0) + 8.0;
            if b.merged {
                x = pill(ui, x, y1, "Fully Merged", t.purple, t.purple.gamma_multiply(0.14), false, 90.0) + 4.0;
            }
            if stale(b) {
                pill(ui, x, y1, "Stale", t.orange, t.orange.gamma_multiply(0.14), false, 60.0);
            }
            put(ui, rect.min.x + 46.0, y2, &b.subject, sans(11.5), t.dim, author - 60.0);
            put(ui, rect.min.x + author, rect.center().y, &b.author, sans(12.0), t.text, date - author - 10.0);
            put(ui, rect.min.x + date, rect.center().y, &when(b.time, true, false), sans(12.0), t.dim, w - date - 10.0);
            if res.clicked() {
                if on {
                    r.review.retain(|n| *n != b.name);
                } else {
                    r.review.insert(b.name.clone());
                }
            }
            let head = r.head_label();
            res.context_menu(|ui| {
                if item(ui, "Show history") {
                    let v = View::History(Some(format!("refs/heads/{}", b.name)));
                    then(later, move |a| a.go(v));
                }
                branch_menu(ui, b, &head, mark.pinned.contains(&b.name), archived(b), r.elsewhere(&b.name), later);
            });
        }
    });
}

// ---------------------------------------------------------------- settings of one project

fn project_settings(app: &mut App, r: &mut Repo, ui: &mut Ui, later: &mut Later) {
    let t = th(ui.ctx());
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        Frame::new().inner_margin(24).show(ui, |ui| {
            ui.set_max_width(640.0);
            ui.label(RichText::new("This project").font(bold(15.0)));
            ui.add_space(6.0);
            let path = r.path.clone();
            setting(ui, "Name in Rivet", "Only changes how it is listed here.", |ui| {
                if ui.add(TextEdit::singleline(&mut r.name).desired_width(220.0)).lost_focus() {
                    let n = r.name.trim().to_string();
                    if let Some(b) = app.store.bookmark(&path).filter(|_| !n.is_empty()) {
                        b.name = n;
                        app.store.save();
                    }
                }
            });
            setting(ui, "Folder", &r.path, |ui| {
                if button(ui, "Show in Finder", Kind::Plain, true).clicked() {
                    open_outside(&r.path);
                }
            });
            setting(ui, "Name for commits", "Leave as it is to use the same name everywhere.", |ui| {
                ui.add(TextEdit::singleline(&mut r.user.0).desired_width(220.0));
            });
            setting(ui, "Email for commits", "", |ui| {
                ui.add(TextEdit::singleline(&mut r.user.1).desired_width(220.0));
            });
            setting(ui, "", "", |ui| {
                if button(ui, "Use in This Project", Kind::Plain, !r.user.0.trim().is_empty() && r.user.1.contains('@')).clicked() {
                    let (n, e) = (r.user.0.trim().to_string(), r.user.1.trim().to_string());
                    then(later, move |a| {
                        a.op("Save name", false, move |g, _| g.write(&["config", "user.name", &n]).and_then(|_| g.write(&["config", "user.email", &e])), None);
                    });
                }
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Remotes").font(bold(15.0)));
                if icon_button(ui, Icon::Plus, "Add a remote", true, false).clicked() {
                    then(later, |a| a.remote_form(None));
                }
            });
            if r.refs.remotes.is_empty() {
                ui.label(RichText::new("This project isn't connected to a server yet.").color(t.dim));
            }
            for (n, u, b) in &r.refs.remotes {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(400.0);
                        ui.label(RichText::new(n).font(bold(13.0)));
                        ui.add(Label::new(RichText::new(format!("{u} · {} branches", b.len())).color(t.dim).size(11.5)).truncate());
                    });
                    let (n1, n2, u) = (n.clone(), n.clone(), u.clone());
                    if button(ui, "Change…", Kind::Plain, true).clicked() {
                        then(later, move |a| a.remote_form(Some((n1, u))));
                    }
                    if button(ui, "Remove…", Kind::Plain, true).clicked() {
                        then(later, move |a| a.remove_remote(&n2));
                    }
                });
            }
        });
    });
}

// ---------------------------------------------------------------- outside a project

pub fn projects(app: &mut App, ui: &mut Ui, later: &mut Later) {
    let t = th(ui.ctx());
    if app.store.bookmarks.is_empty() {
        let full = ui.max_rect();
        let box_ = Rect::from_center_size(full.center() - vec2(0.0, 20.0), vec2(440.0_f32.min(full.width() - 40.0), 330.0));
        ui.allocate_new_ui(UiBuilder::new().max_rect(box_), |ui| {
            ui.vertical_centered(|ui| {
                let (m, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
                mark(ui, m);
                ui.add_space(8.0);
                ui.label(RichText::new("Welcome to Rivet").font(bold(22.0)));
                ui.label(RichText::new("See what changed, save it step by step, and share it.").color(t.dim));
            });
            ui.add_space(14.0);
            for (i, l, h, a) in [
                (Icon::Folder, "Open a folder", "A project that is already on this computer", Action::OpenRepo),
                (Icon::Globe, "Clone from a server", "Get a copy of a project from the web", Action::Clone),
                (Icon::Review, "Try it with a practice project", "A small made-up project where nothing can go wrong", Action::Practice),
            ] {
                let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
                ui.painter().rect(r, 9.0, if res.hovered() { t.hover } else { t.panel }, pen(1.0, t.line), StrokeKind::Inside);
                icon(ui.painter(), pos2(r.min.x + 28.0, r.center().y), 20.0, i, t.accent);
                put(ui, r.min.x + 54.0, r.center().y - 9.0, l, bold(13.0), t.text, r.width() - 80.0);
                put(ui, r.min.x + 54.0, r.center().y + 9.0, h, sans(11.5), t.dim, r.width() - 80.0);
                focus_ring(ui, &res, r);
                res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, l));
                if res.clicked() {
                    then(later, move |x| x.act(a));
                }
            }
        });
        return;
    }
    Frame::new().inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
        let mut text = std::mem::take(&mut app.repo_filter);
        let w = ui.available_width();
        search_box(app, ui, &mut text, "Search projects", w);
        app.repo_filter = text;
    });
    ui.spacing_mut().item_spacing.y = 0.0;
    let want = app.repo_filter.trim().to_lowercase();
    let list: Vec<_> = app.store.bookmarks.iter().filter(|b| want.is_empty() || b.name.to_lowercase().contains(&want) || b.path.to_lowercase().contains(&want)).cloned().collect();
    if list.is_empty() {
        return empty(ui, Icon::Search, "No project fits", "Try fewer letters.");
    }
    ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 50.0, list.len(), |ui, range| {
        for i in range {
            let b = &list[i];
            let (rect, res, fg, dim) = row(ui, 50.0, app.repo_sel.as_ref() == Some(&b.path), true, &b.name);
            let y = rect.center().y;
            icon(ui.painter(), pos2(rect.min.x + 32.0, y), 20.0, Icon::Drive, if fg == Color32::WHITE && !ui.visuals().dark_mode { fg } else { t.accent });
            let head = app.heads.get(&b.path).map(|s| s.as_str()).unwrap_or("");
            let missing = head == "?";
            let label = if missing { "not found" } else { head };
            let mut end = rect.max.x - 18.0;
            if !label.is_empty() {
                end = pill(ui, end, y, label, if missing { t.del } else { dim }, t.quiet_sel.gamma_multiply(0.6), true, 200.0) - 10.0;
            }
            put(ui, rect.min.x + 56.0, y - 9.0, &b.name, bold(13.0), fg, end - rect.min.x - 60.0);
            let g = clip_head(ui, &b.path, sans(11.5), dim, end - rect.min.x - 60.0);
            ui.painter().galley(pos2(rect.min.x + 56.0, y + 9.0 - g.size().y / 2.0), g, dim);
            let p = b.path.clone();
            if res.clicked() {
                app.repo_sel = Some(p.clone());
                let p = p.clone();
                then(later, move |a| a.open_repo(&p));
            }
            res.context_menu(|ui| {
                if item(ui, "Open") {
                    let p = p.clone();
                    then(later, move |a| a.open_repo(&p));
                }
                if item(ui, "Show in Finder") {
                    open_outside(&p);
                }
                ui.separator();
                if item(ui, "Take off this list…") {
                    let (p, n) = (p.clone(), b.name.clone());
                    then(later, move |a| {
                        let f = Form::new(&format!("Take \"{n}\" off the list?"), "The project and its files stay where they are.", "Take Off", vec![], move |a, _| {
                            if a.repo.as_ref().is_some_and(|r| r.path == p) {
                                a.close_repo();
                            }
                            a.store.bookmarks.retain(|b| b.path != p);
                            a.store.save();
                        });
                        a.form = Some(f);
                    });
                }
            });
        }
    });
}

/// Rivet's own mark, as in assets/rivet.svg: two plates held together by one rivet, on a 200 by 200 grid.
pub fn mark(ui: &Ui, r: Rect) {
    let t = th(ui.ctx());
    let p = ui.painter();
    let k = r.width() / 200.0;
    let round = (28.0 * k).round() as u8;
    let plate = vec2(112.0, 112.0) * k;
    p.rect_filled(Rect::from_min_size(r.min, plate), CornerRadius { nw: round, ..CornerRadius::ZERO }, t.text);
    p.rect_filled(Rect::from_min_size(r.max - plate, plate), CornerRadius { se: round, ..CornerRadius::ZERO }, t.text);
    p.circle_filled(r.center(), 52.0 * k, t.bg);
    p.circle_filled(r.center(), 38.0 * k, Color32::from_rgb(0xE8, 0x79, 0x43));
}

pub fn services(app: &mut App, ui: &mut Ui) {
    let t = th(ui.ctx());
    if !app.services.asked && !app.still {
        app.load_projects();
    }
    let connected = matches!(app.services.token, Some(Some(_)));
    Frame::new().inner_margin(Margin::symmetric(20, 16)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("GitHub").font(bold(16.0)));
                ui.label(RichText::new(if connected { "Connected. Your projects are listed below." } else { "Public projects work without an account. Connect yours for private ones and for creating pull requests." }).color(t.dim).size(12.0));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !connected {
                    if button(ui, "Connect…", Kind::Main, true).clicked() {
                        app.token_form();
                    }
                } else if button(ui, "Disconnect", Kind::Plain, true).clicked() {
                    crate::hosting::forget_token();
                    app.services = Default::default();
                    app.services.token = Some(None);
                    app.services.asked = true;
                }
            });
        });
    });
    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().min.y, pen(1.0, t.line));
    if app.services.loading {
        ui.centered_and_justified(|ui| ui.spinner());
        return;
    }
    if let Some(e) = &app.services.error {
        return empty(ui, Icon::Cloud, "No answer from GitHub", e);
    }
    if app.services.list.is_empty() {
        return empty(ui, Icon::Cloud, if connected { "No projects" } else { "Not connected" }, "Projects from your account appear here, ready to clone.");
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut get = None;
    ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 48.0, app.services.list.len(), |ui, range| {
        for i in range {
            let p = &app.services.list[i];
            let (rect, res, fg, dim) = row(ui, 48.0, false, false, &p.name);
            let y = rect.center().y;
            let mut end = put_right(ui, rect.max.x - 18.0, y, "Clone…", sans(12.5), t.accent) - 12.0;
            if p.private {
                end = pill(ui, end, y, "Private", dim, t.quiet_sel.gamma_multiply(0.6), true, 80.0) - 8.0;
            }
            put(ui, rect.min.x + 20.0, y - 9.0, &p.name, bold(13.0), fg, end - rect.min.x - 24.0);
            put(ui, rect.min.x + 20.0, y + 9.0, &p.about, sans(11.5), dim, end - rect.min.x - 24.0);
            if res.clicked() {
                get = Some(p.url.clone());
            }
        }
    });
    if let Some(u) = get {
        app.clone_form(&u);
    }
}
