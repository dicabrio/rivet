//! The change viewer: files, chunks and lines, drawn only where they are visible.

use crate::git::*;
use crate::ui::*;
use egui::*;
use std::collections::{BTreeSet, HashSet};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Read,
    Stage,
    Unstage,
}

#[derive(Clone, Debug)]
enum Row {
    File(usize),
    Hunk(usize, usize),
    Line(usize, usize, usize),
    Note(usize, String),
}

#[derive(Default)]
pub struct Diff {
    /// What this shows; a late answer for something else is thrown away.
    pub key: String,
    pub files: Vec<FileDiff>,
    pub open: HashSet<usize>,
    pub show_anyway: HashSet<usize>,
    pub sel: Option<(usize, usize, BTreeSet<usize>)>,
    pub anchor: usize,
    pub loading: bool,
    pub error: Option<String>,
    pub headers: bool,
    pub to_top: bool,
    rows: Vec<Row>,
    tops: Vec<f32>,
    height: f32,
    chars: usize,
    built: Option<(f32, usize)>,
}

pub enum Event {
    Apply { file: usize, hunk: usize, lines: Option<HashSet<usize>>, discard: bool },
    History(String),
    Blame(String),
    OpenFile(String),
}

const LARGE: &str = "This change is very large";

impl Diff {
    /// For several files at once, each under its own heading.
    pub fn with_headers() -> Self {
        Diff { headers: true, ..Default::default() }
    }

    pub fn set(&mut self, key: String, r: Res<Vec<FileDiff>>, open_all: bool) {
        self.loading = false;
        let same = self.key == key && !self.files.is_empty();
        if let (true, Ok(f)) = (same, &r) {
            if *f == self.files {
                return;
            }
        }
        // Looking at the same thing again keeps what was unfolded.
        let open_names: HashSet<String> = self.open.iter().filter_map(|i| self.files.get(*i)).map(|f| f.path.clone()).collect();
        self.key = key;
        self.sel = None;
        self.to_top = !same;
        self.built = None;
        match r {
            Ok(f) => {
                self.error = None;
                self.open = (0..f.len()).filter(|i| open_all || (same && open_names.contains(&f[*i].path))).collect();
                if !same {
                    self.show_anyway.clear();
                }
                self.files = f;
            }
            Err(e) => {
                self.files.clear();
                self.error = Some(e);
            }
        }
    }

    pub fn wait(&mut self, key: String) {
        if self.key != key {
            *self = Diff { key, headers: self.headers, ..Default::default() };
        }
        self.loading = true;
    }

    pub fn open_all(&mut self, on: bool) {
        self.open = if on { (0..self.files.len()).collect() } else { HashSet::new() };
        self.built = None;
    }

    fn build(&mut self, line_h: f32, limit: usize) {
        self.rows.clear();
        self.tops.clear();
        self.chars = 40;
        for (i, f) in self.files.iter().enumerate() {
            if self.headers {
                self.rows.push(Row::File(i));
            }
            if self.headers && !self.open.contains(&i) {
                continue;
            }
            if f.binary {
                self.rows.push(Row::Note(i, "This file isn't text, so its changes can't be shown line by line.".into()));
            } else if f.hunks.is_empty() {
                let n = match (f.note.is_empty(), f.status) {
                    (false, _) => &f.note,
                    (_, 'R') => "Only the name changed.",
                    _ => "This file is empty, or nothing in its text changed.",
                };
                self.rows.push(Row::Note(i, n.into()));
            } else if f.bytes() > limit && !self.show_anyway.contains(&i) {
                self.rows.push(Row::Note(i, format!("{LARGE} ({} KB). Click to show it anyway.", f.bytes().div_ceil(1000))));
            } else {
                for (h, hunk) in f.hunks.iter().enumerate() {
                    self.rows.push(Row::Hunk(i, h));
                    for (l, line) in hunk.lines.iter().enumerate() {
                        self.chars = self.chars.max(line.raw.len().min(2000));
                        self.rows.push(Row::Line(i, h, l));
                    }
                }
            }
        }
        let mut y = 0.0;
        for r in &self.rows {
            self.tops.push(y);
            y += match r {
                Row::File(_) => 32.0,
                Row::Hunk(..) => 30.0,
                Row::Line(..) => line_h,
                Row::Note(..) => 48.0,
            };
        }
        self.height = y + 8.0;
        self.built = Some((line_h, limit));
    }

    pub fn show(&mut self, ui: &mut Ui, id: &str, mode: Mode, font: f32, limit: usize, syntax: usize) -> Option<Event> {
        let t = th(ui.ctx());
        if let Some(e) = &self.error {
            empty(ui, Icon::File, "This can't be shown", e);
            return None;
        }
        if self.files.is_empty() {
            if !self.loading {
                empty(ui, Icon::File, "No changes here", "There is nothing to compare.");
            }
            return None;
        }
        let line_h = (font * 1.55).round();
        if self.built != Some((line_h, limit)) {
            self.build(line_h, limit);
        }
        let char_w = ui.fonts(|f| f.glyph_width(&mono(font), '0'));
        let gutter = char_w * 10.0 + 26.0;
        let mut event = None;
        let mut rebuild = false;
        let view_w = ui.available_width();
        let mut area = ScrollArea::both().id_salt(id).auto_shrink([false, false]);
        if std::mem::take(&mut self.to_top) {
            area = area.scroll_offset(Vec2::ZERO);
        }
        area.show_viewport(ui, |ui, vp| {
            let w = (gutter + self.chars as f32 * char_w + 30.0).max(view_w);
            ui.set_min_size(vec2(w, self.height));
            let origin = ui.min_rect().min;
            let first = self.tops.partition_point(|y| *y <= vp.min.y).saturating_sub(1);
            let left = origin.x + vp.min.x;
            for i in first..self.rows.len() {
                if self.tops[i] > vp.max.y {
                    break;
                }
                let y = origin.y + self.tops[i];
                let bottom = self.tops.get(i + 1).copied().unwrap_or(self.height - 8.0);
                let r = Rect::from_min_max(pos2(origin.x, y), pos2(origin.x + w, origin.y + bottom));
                // Headers stay in place while long lines are scrolled sideways.
                let fixed = Rect::from_min_max(pos2(left, r.min.y), pos2(left + view_w, r.max.y));
                match self.rows[i].clone() {
                    Row::File(f) => {
                        let d = &self.files[f];
                        let open = self.open.contains(&f);
                        let res = ui.interact(fixed, ui.id().with(("file", f)), Sense::click());
                        ui.painter().rect_filled(fixed, 0.0, if res.hovered() { t.hover } else { t.panel });
                        ui.painter().hline(fixed.x_range(), fixed.max.y, pen(1.0, t.line));
                        let cy = fixed.center().y;
                        icon(ui.painter(), pos2(fixed.min.x + 16.0, cy), 10.0, if open { Icon::Down } else { Icon::Right }, t.dim);
                        status_badge(ui, pos2(fixed.min.x + 36.0, cy), d.status);
                        let mut x = put_right(ui, fixed.max.x - 14.0, cy, &format!("−{}", d.dels), sans(11.0), t.del);
                        x = put_right(ui, x - 6.0, cy, &format!("+{}", d.adds), sans(11.0), t.add);
                        let name = match &d.old_path {
                            Some(o) => format!("{o} → {}", d.path),
                            None => d.path.clone(),
                        };
                        let g = clip_head(ui, &name, sans(12.5), t.text, x - fixed.min.x - 62.0);
                        ui.painter().galley(pos2(fixed.min.x + 50.0, cy - g.size().y / 2.0), g, t.text);
                        res.widget_info(|| WidgetInfo::selected(WidgetType::CollapsingHeader, true, open, &d.path));
                        focus_ring(ui, &res, fixed);
                        let path = d.path.clone();
                        if res.clicked() {
                            if open {
                                self.open.retain(|x| *x != f);
                            } else {
                                self.open.insert(f);
                            }
                            rebuild = true;
                        }
                        res.context_menu(|ui| {
                            for (label, k) in [("Show the history of this file", 0), ("Show who wrote each line", 1), ("Open file", 2), ("Copy path", 3)] {
                                if ui.button(label).clicked() {
                                    match k {
                                        0 => event = Some(Event::History(path.clone())),
                                        1 => event = Some(Event::Blame(path.clone())),
                                        2 => event = Some(Event::OpenFile(path.clone())),
                                        _ => ui.ctx().copy_text(path.clone()),
                                    }
                                    ui.close_menu();
                                }
                            }
                        });
                    }
                    Row::Note(f, s) => {
                        let res = ui.interact(fixed, ui.id().with(("note", f)), Sense::click());
                        put(ui, fixed.min.x + 20.0, fixed.center().y, &s, sans(12.5), t.dim, view_w - 40.0);
                        if s.starts_with(LARGE) && res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            self.show_anyway.insert(f);
                            rebuild = true;
                        }
                    }
                    Row::Hunk(f, h) => {
                        let file = &self.files[f];
                        let hk = &file.hunks[h];
                        let bar = Rect::from_min_max(fixed.min + vec2(0.0, 4.0), fixed.max);
                        ui.painter().rect_filled(bar, 0.0, t.panel);
                        ui.painter().hline(bar.x_range(), bar.min.y, pen(1.0, t.line));
                        ui.painter().hline(bar.x_range(), bar.max.y, pen(1.0, t.line));
                        let title = if file.status == '?' {
                            "New file".to_string()
                        } else {
                            let s = if hk.section.is_empty() { String::new() } else { format!(" · {}", hk.section) };
                            format!("Chunk {} of {} · line {}{s}", h + 1, file.hunks.len(), hk.new_start)
                        };
                        let mut right = bar.max.x - 10.0;
                        if mode != Mode::Read && file.can_split() {
                            let picked: HashSet<usize> = self.sel.as_ref().filter(|s| s.0 == f && s.1 == h).map(|s| s.2.iter().copied().collect()).unwrap_or_default();
                            let what = match picked.len() {
                                0 => "Chunk".to_string(),
                                1 => "1 Line".to_string(),
                                n => format!("{n} Lines"),
                            };
                            let mut names = vec![(if mode == Mode::Stage { "Stage" } else { "Unstage" }, false)];
                            if mode == Mode::Stage {
                                names.push(("Discard", true));
                            }
                            for (verb, discard) in names {
                                let label = format!("{verb} {what}");
                                let g = ui.fonts(|p| p.layout_no_wrap(label.clone(), sans(11.0), if discard { t.del } else { t.accent }));
                                let br = Rect::from_min_max(pos2(right - g.size().x - 16.0, bar.min.y + 4.0), pos2(right, bar.max.y - 4.0));
                                let res = ui.interact(br, ui.id().with(("hunk", f, h, discard)), Sense::click());
                                ui.painter().rect(br, 5.0, if res.hovered() { t.hover } else { t.field }, pen(1.0, t.line), StrokeKind::Inside);
                                ui.painter().galley(br.center() - g.size() / 2.0, g, t.text);
                                focus_ring(ui, &res, br);
                                res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &label));
                                if res.clicked() {
                                    event = Some(Event::Apply { file: f, hunk: h, lines: (!picked.is_empty()).then(|| picked.clone()), discard });
                                }
                                right = br.min.x - 6.0;
                            }
                        }
                        put(ui, bar.min.x + 14.0, bar.center().y, &title, sans(11.0), t.dim, right - bar.min.x - 24.0);
                    }
                    Row::Line(f, h, l) => {
                        let file = &self.files[f];
                        let hk = &file.hunks[h];
                        let line = &hk.lines[l];
                        let picked = self.sel.as_ref().is_some_and(|s| s.0 == f && s.1 == h && s.2.contains(&l));
                        let (bg, sign, col, hot) = match line.kind {
                            LineKind::Add => (Some(t.add_bg), "+", t.add, t.add_hot),
                            LineKind::Del => (Some(t.del_bg), "−", t.del, t.del_hot),
                            LineKind::Context => (None, "", t.dim, t.bg),
                        };
                        if let Some(bg) = bg {
                            ui.painter().rect_filled(r, 0.0, bg);
                        }
                        if picked {
                            ui.painter().rect_filled(r, 0.0, t.accent.gamma_multiply(0.22));
                        }
                        let cy = r.center().y;
                        if line.old_no > 0 {
                            put_right(ui, r.min.x + 8.0 + char_w * 4.5, cy, &line.old_no.to_string(), mono(font * 0.92), t.dim);
                        }
                        if line.new_no > 0 {
                            put_right(ui, r.min.x + 12.0 + char_w * 9.0, cy, &line.new_no.to_string(), mono(font * 0.92), t.dim);
                        }
                        put(ui, r.min.x + gutter - 10.0, cy, sign, mono(font), col, 20.0);
                        let s = readable(&line.raw);
                        let ext = if file.adds + file.dels > syntax { "" } else { file.path.rsplit_once('.').map(|e| e.1).unwrap_or("") };
                        let mark = twin(hk, l).and_then(|o| changed_part(&s, &readable(&hk.lines[o].raw)));
                        let g = ui.fonts(|p| p.layout_job(code_job(&s, ext, font, t, mark.map(|m| (m, hot)))));
                        let end = r.min.x + gutter + 4.0 + g.size().x;
                        ui.painter().galley(pos2(r.min.x + gutter + 4.0, cy - g.size().y / 2.0), g, t.text);
                        if line.no_newline {
                            put(ui, end + 10.0, cy, "no line break at the end", sans(10.0), t.dim, 200.0);
                        }
                        if mode != Mode::Read && file.can_split() && line.kind != LineKind::Context {
                            let res = ui.interact(r, ui.id().with(("line", f, h, l)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                            if res.clicked() {
                                let shift = ui.input(|i| i.modifiers.shift);
                                let mut set = match self.sel.take() {
                                    Some((a, b, set)) if a == f && b == h => set,
                                    _ => BTreeSet::new(),
                                };
                                if shift && !set.is_empty() {
                                    let (x, y) = (self.anchor.min(l), self.anchor.max(l));
                                    set.extend((x..=y).filter(|k| hk.lines[*k].kind != LineKind::Context));
                                } else if picked {
                                    set.retain(|x| *x != l);
                                } else {
                                    set.insert(l);
                                }
                                self.sel = (!set.is_empty()).then_some((f, h, set));
                                self.anchor = l;
                            }
                        }
                    }
                }
            }
        });
        if rebuild {
            self.built = None;
            ui.ctx().request_repaint();
        }
        event
    }
}

/// Text as it is shown: tabs widened, very long lines cut off.
fn readable(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(&raw[..raw.len().min(8000)]).trim_end_matches('\r').replace('\t', "    ");
    if s.chars().count() > 2000 {
        return s.chars().take(2000).collect::<String>() + "…";
    }
    s
}

pub fn status_badge(ui: &Ui, center: Pos2, letter: char) {
    let t = th(ui.ctx());
    let dark = ui.visuals().dark_mode;
    let soft = |dark: bool, l: (u8, u8, u8, u8), d: (u8, u8, u8, u8)| {
        let c = if dark { d } else { l };
        Color32::from_rgba_unmultiplied(c.0, c.1, c.2, c.3)
    };
    let col = match letter {
        'A' => soft(dark, (40, 205, 65, 217), (50, 215, 75, 217)),
        '?' => soft(dark, (142, 142, 147, 200), (152, 152, 157, 230)),
        'D' => soft(dark, (255, 59, 48, 217), (255, 69, 58, 217)),
        '!' => t.orange,
        'R' | 'C' => t.purple,
        _ => soft(dark, (0, 122, 255, 230), (10, 132, 255, 179)),
    };
    let r = Rect::from_center_size(center, vec2(16.0, 16.0));
    ui.painter().rect_filled(r, 4.0, col);
    ui.painter().text(center, Align2::CENTER_CENTER, letter, bold(10.5), Color32::WHITE);
}

/// The line that replaced this one (or was replaced by it), when a block has as many old as new lines.
fn twin(h: &Hunk, l: usize) -> Option<usize> {
    let k = h.lines[l].kind;
    let (mut a, mut z) = (l, l);
    while a > 0 && h.lines[a - 1].kind == k && l - a < 200 {
        a -= 1;
    }
    while z + 1 < h.lines.len() && h.lines[z + 1].kind == k && z - l < 200 {
        z += 1;
    }
    let n = z - a + 1;
    let (other, from) = match k {
        LineKind::Del => (LineKind::Add, z + 1),
        LineKind::Add => (LineKind::Del, a.checked_sub(n)?),
        LineKind::Context => return None,
    };
    let to = from + n;
    let same = to <= h.lines.len() && h.lines[from..to].iter().all(|x| x.kind == other);
    let longer = match k {
        LineKind::Del => h.lines.get(to).is_some_and(|x| x.kind == other),
        _ => from > 0 && h.lines[from - 1].kind == other,
    };
    (same && !longer).then(|| from + (l - a))
}

/// The part of `a` that differs from `b`, when enough of the line stayed the same.
fn changed_part(a: &str, b: &str) -> Option<std::ops::Range<usize>> {
    let pre: usize = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).map(|(x, _)| x.len_utf8()).sum();
    let (ra, rb) = (&a[pre..], &b[pre..]);
    let post: usize = ra.chars().rev().zip(rb.chars().rev()).take_while(|(x, y)| x == y).map(|(x, _)| x.len_utf8()).sum();
    let end = a.len() - post;
    (end > pre && (pre + post) * 3 >= a.len()).then_some(pre..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_only_what_changed() {
        assert_eq!(changed_part("color: blue;", "color: teal;"), Some(7..11));
        assert_eq!(changed_part("héllo wörld", "héllo wärld"), Some(8..10));
        assert_eq!(changed_part("abc", "xyz"), None);
        let f = parse_diff(b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@\n-a1\n-b1\n+a2\n+b2\n c\n").remove(0);
        let h = &f.hunks[0];
        assert_eq!((twin(h, 0), twin(h, 1), twin(h, 2), twin(h, 3), twin(h, 4)), (Some(2), Some(3), Some(0), Some(1), None));
    }
}
