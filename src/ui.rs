//! Colours, icons and small building blocks of the window.

use egui::text::{LayoutJob, TextFormat};
use egui::*;
use std::sync::Arc;

pub struct Theme {
    pub side: Color32,
    pub bg: Color32,
    pub panel: Color32,
    pub line: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub quiet_sel: Color32,
    pub hover: Color32,
    pub field: Color32,
    pub add_bg: Color32,
    pub del_bg: Color32,
    pub add_hot: Color32,
    pub del_hot: Color32,
    pub add: Color32,
    pub del: Color32,
    pub orange: Color32,
    pub purple: Color32,
    pub purple_bg: Color32,
    pub kw: Color32,
    pub string: Color32,
    pub comment: Color32,
    pub number: Color32,
}

const fn c(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub static LIGHT: Theme = Theme {
    side: c(0xF1F1F4),
    bg: c(0xFFFFFF),
    panel: c(0xF8F8FA),
    line: c(0xE2E2E6),
    text: c(0x1D1D1F),
    dim: c(0x74747A),
    accent: c(0x007AFF),
    quiet_sel: c(0xDDDDE2),
    hover: c(0xE9E9ED),
    field: c(0xFFFFFF),
    add_bg: c(0xDFF7E2),
    del_bg: c(0xFFE2E0),
    add_hot: c(0xA9E5B3),
    del_hot: c(0xFFB9B4),
    add: c(0x1F8A3B),
    del: c(0xCF2F2F),
    orange: c(0xD9730D),
    purple: c(0x8944AB),
    purple_bg: c(0xF6F0FA),
    kw: c(0x9B2393),
    string: c(0xB5321B),
    comment: c(0x6C7986),
    number: c(0x1C00CF),
};

pub static DARK: Theme = Theme {
    side: c(0x26262A),
    bg: c(0x1C1C1F),
    panel: c(0x232327),
    line: c(0x38383D),
    text: c(0xE8E8EA),
    dim: c(0x98989E),
    accent: c(0x0A84FF),
    quiet_sel: c(0x3C3C42),
    hover: c(0x313136),
    field: c(0x2A2A2E),
    add_bg: c(0x1F3826),
    del_bg: c(0x3E2223),
    add_hot: c(0x2B5F3A),
    del_hot: c(0x70323A),
    add: c(0x4CC46A),
    del: c(0xFF6B66),
    orange: c(0xFF9F45),
    purple: c(0xC58AE8),
    purple_bg: c(0x322A3A),
    kw: c(0xFC5FA3),
    string: c(0xFC8E6F),
    comment: c(0x8A97A4),
    number: c(0xD0BF69),
};

/// Line colours of the history. For light and for dark windows.
const LANES: [[Color32; 10]; 2] = [
    [c(0x8E8E93), c(0x0088FF), c(0xFF2D55), c(0x34C759), c(0xFFCC00), c(0xFF8D28), c(0x6155F5), c(0xFF383C), c(0x00C3D0), c(0xCB30E0)],
    [c(0x98989D), c(0x0091FF), c(0xFF375F), c(0x30D158), c(0xFFD600), c(0xFF9230), c(0x6D7CFF), c(0xFF4245), c(0x00D2E0), c(0xDB34F2)],
];

/// The colour of line number `i`. The first line of a graph is blue, so counting starts at one.
pub fn lane(dark: bool, i: usize) -> Color32 {
    LANES[dark as usize][(i + 1) % 10]
}

pub fn th(ctx: &Context) -> &'static Theme {
    if ctx.style().visuals.dark_mode {
        &DARK
    } else {
        &LIGHT
    }
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}
pub fn sans(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// Uses the fonts that come with the Mac; anywhere else the built-in ones do the job.
pub fn install(ctx: &Context) {
    let mut f = FontDefinitions::default();
    let base = f.families[&FontFamily::Proportional].clone();
    f.families.insert(FontFamily::Name("bold".into()), base);
    let faces = [
        ("sans", "/System/Library/Fonts/HelveticaNeue.ttc", 0, FontFamily::Proportional),
        ("bold", "/System/Library/Fonts/HelveticaNeue.ttc", 1, FontFamily::Name("bold".into())),
        ("mono", "/System/Library/Fonts/Menlo.ttc", 0, FontFamily::Monospace),
    ];
    // For arrows, key symbols and the writing of other languages.
    let spare = [("symbols", "/System/Library/Fonts/Apple Symbols.ttf"), ("asian", "/System/Library/Fonts/Hiragino Sans GB.ttc")];
    for (name, path, index, family) in faces {
        if let Ok(b) = std::fs::read(path) {
            let mut d = FontData::from_owned(b);
            d.index = index;
            f.font_data.insert(name.into(), Arc::new(d));
            f.families.entry(family).or_default().insert(0, name.into());
        }
    }
    for (name, path) in spare {
        if let Ok(b) = std::fs::read(path) {
            f.font_data.insert(name.into(), Arc::new(FontData::from_owned(b)));
            for l in f.families.values_mut() {
                l.push(name.into());
            }
        }
    }
    ctx.set_fonts(f);
    for (theme, t) in [(egui::Theme::Light, &LIGHT), (egui::Theme::Dark, &DARK)] {
        ctx.style_mut_of(theme, |s| {
            let v = &mut s.visuals;
            v.panel_fill = t.bg;
            v.window_fill = if v.dark_mode { t.panel } else { t.bg };
            v.window_stroke = pen(1.0, t.line);
            v.extreme_bg_color = t.field;
            v.selection.bg_fill = t.accent.gamma_multiply(0.3);
            v.selection.stroke = pen(1.0, t.accent);
            v.hyperlink_color = t.accent;
            v.window_corner_radius = CornerRadius::same(12);
            v.menu_corner_radius = CornerRadius::same(8);
            for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
                w.corner_radius = CornerRadius::same(6);
                w.expansion = 0.0;
                w.fg_stroke.color = t.text;
            }
            v.widgets.inactive.bg_stroke = pen(1.0, t.line);
            v.widgets.inactive.weak_bg_fill = t.field;
            v.widgets.inactive.bg_fill = t.field;
            v.widgets.hovered.weak_bg_fill = t.hover;
            v.widgets.hovered.bg_fill = t.hover;
            v.widgets.hovered.bg_stroke = pen(1.0, t.dim.gamma_multiply(0.6));
            v.widgets.active.weak_bg_fill = t.quiet_sel;
            v.widgets.open.weak_bg_fill = t.hover;
            v.widgets.noninteractive.bg_stroke = pen(1.0, t.line);
            s.spacing.item_spacing = vec2(8.0, 6.0);
            s.spacing.button_padding = vec2(10.0, 4.0);
            s.spacing.interact_size.y = 24.0;
            s.spacing.scroll = style::ScrollStyle::thin();
            s.interaction.selectable_labels = false;
            s.text_styles = [
                (TextStyle::Heading, bold(17.0)),
                (TextStyle::Body, sans(13.0)),
                (TextStyle::Button, sans(13.0)),
                (TextStyle::Small, sans(11.0)),
                (TextStyle::Monospace, mono(11.5)),
            ]
            .into();
        });
    }
}

// ---------------------------------------------------------------- text

pub fn clip(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::single_section(text.replace(['\n', '\t'], " "), TextFormat::simple(font, color));
    job.wrap = text::TextWrapping { max_width: width.max(8.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.fonts(|f| f.layout_job(job))
}

/// Shortens a file path at its beginning, so the file name stays readable.
pub fn clip_head(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let full = |s: String| ui.fonts(|f| f.layout_no_wrap(s, font.clone(), color));
    let g = full(text.to_string());
    if g.size().x <= width {
        return g;
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if full(format!("…{}", chars[mid..].iter().collect::<String>())).size().x <= width {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    full(format!("…{}", chars[lo.min(chars.len())..].iter().collect::<String>()))
}

/// Draws one clipped line, vertically centred on `y`. Returns where it ended.
pub fn put(ui: &Ui, x: f32, y: f32, text: &str, font: FontId, color: Color32, width: f32) -> f32 {
    let g = clip(ui, text, font, color, width);
    let w = g.size().x;
    ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, color);
    x + w
}

/// Same, ending at `x`. Returns where it started.
pub fn put_right(ui: &Ui, x: f32, y: f32, text: &str, font: FontId, color: Color32) -> f32 {
    let g = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font, color));
    let left = x - g.size().x;
    ui.painter().galley(pos2(left, y - g.size().y / 2.0), g, color);
    left
}

/// A small rounded label. Draws from `x` to the right (or to the left with `right`), returns the far edge.
#[allow(clippy::too_many_arguments)]
pub fn pill(ui: &Ui, x: f32, y: f32, text: &str, fg: Color32, bg: Color32, right: bool, max: f32) -> f32 {
    let g = clip(ui, text, sans(10.5), fg, max);
    let w = g.size().x + 12.0;
    let left = if right { x - w } else { x };
    let r = Rect::from_min_size(pos2(left, y - 8.0), vec2(w, 16.0));
    ui.painter().rect_filled(r, 8.0, bg);
    ui.painter().galley(pos2(left + 6.0, y - g.size().y / 2.0), g, fg);
    if right {
        left
    } else {
        left + w
    }
}

pub fn initials(name: &str) -> String {
    let mut w = name.split_whitespace().filter_map(|p| p.chars().next());
    let a = w.next().unwrap_or('?');
    let b = w.last();
    a.to_uppercase().chain(b.into_iter().flat_map(|c| c.to_uppercase())).collect()
}

/// A round picture made of the person's initials; nothing is looked up online.
pub fn avatar(ui: &Ui, center: Pos2, size: f32, name: &str, email: &str) {
    let h = email.bytes().chain(name.bytes()).fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let col = lane(false, (h % 9) as usize).lerp_to_gamma(Color32::from_gray(90), 0.25);
    ui.painter().circle_filled(center, size / 2.0, col);
    ui.painter().text(center, Align2::CENTER_CENTER, initials(name), bold(size * 0.38), Color32::WHITE);
}

// ---------------------------------------------------------------- icons

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Icon {
    Cloud,
    Drive,
    Flow,
    Tray,
    Clock,
    Stash,
    Pull,
    Review,
    Reflog,
    Gear,
    Branch,
    Tag,
    Folder,
    Left,
    Right,
    Down,
    Fetch,
    PullDown,
    PushUp,
    Merge,
    Search,
    Plus,
    Minus,
    Close,
    Check,
    Refresh,
    File,
    Globe,
    Lines,
}

/// Every icon is drawn on a 16 by 16 grid.
pub fn icon(p: &Painter, center: Pos2, size: f32, i: Icon, col: Color32) {
    let k = size / 16.0;
    let at = |x: f32, y: f32| center + vec2((x - 8.0) * k, (y - 8.0) * k);
    let s = pen(1.35 * k.max(0.85), col);
    let l = |pts: &[(f32, f32)]| {
        p.add(Shape::line(pts.iter().map(|q| at(q.0, q.1)).collect(), s));
    };
    let o = |x: f32, y: f32, r: f32| {
        p.circle_stroke(at(x, y), r * k, s);
    };
    let dot = |x: f32, y: f32, r: f32| {
        p.circle_filled(at(x, y), r * k, col);
    };
    let b = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| {
        p.rect_stroke(Rect::from_min_max(at(x0, y0), at(x1, y1)), r * k, s, StrokeKind::Middle);
    };
    let arc = |x: f32, y: f32, r: f32, from: f32, to: f32| {
        let n = 18;
        let pts: Vec<(f32, f32)> = (0..=n)
            .map(|q| (from + (to - from) * q as f32 / n as f32).to_radians())
            .map(|a| (x + r * a.cos(), y + r * a.sin()))
            .collect();
        l(&pts);
    };
    match i {
        Icon::Cloud => {
            arc(5.0, 9.5, 3.0, 90.0, 270.0);
            arc(8.5, 7.0, 3.6, 205.0, 350.0);
            arc(11.8, 9.8, 2.7, -80.0, 90.0);
            l(&[(5.0, 12.5), (11.8, 12.5)]);
        }
        Icon::Drive => {
            b(2.0, 4.0, 14.0, 12.5, 2.0);
            l(&[(2.0, 9.0), (14.0, 9.0)]);
            dot(11.5, 10.8, 0.9);
        }
        Icon::Flow => {
            b(1.8, 3.0, 6.6, 7.0, 1.2);
            b(9.4, 9.0, 14.2, 13.0, 1.2);
            l(&[(4.2, 7.0), (4.2, 11.0), (9.4, 11.0)]);
        }
        Icon::Tray => {
            b(2.0, 3.0, 14.0, 13.0, 2.0);
            l(&[(2.0, 9.0), (5.5, 9.0), (6.5, 10.8), (9.5, 10.8), (10.5, 9.0), (14.0, 9.0)]);
        }
        Icon::Clock => {
            o(8.0, 8.0, 5.8);
            l(&[(8.0, 4.6), (8.0, 8.2), (10.6, 9.6)]);
        }
        Icon::Reflog => {
            arc(8.0, 8.0, 5.6, -150.0, 150.0);
            l(&[(2.2, 2.6), (3.0, 5.6), (6.0, 5.2)]);
            l(&[(8.0, 5.0), (8.0, 8.2), (10.4, 9.4)]);
        }
        Icon::Stash => {
            b(2.0, 8.6, 14.0, 13.2, 1.4);
            l(&[(3.4, 6.2), (12.6, 6.2)]);
            l(&[(4.8, 3.6), (11.2, 3.6)]);
        }
        Icon::Pull => {
            o(4.0, 3.8, 1.7);
            o(4.0, 12.2, 1.7);
            o(12.0, 12.2, 1.7);
            l(&[(4.0, 5.5), (4.0, 10.5)]);
            l(&[(12.0, 10.5), (12.0, 5.6), (10.6, 4.0), (7.4, 4.0)]);
            l(&[(9.2, 2.0), (7.2, 4.0), (9.2, 6.0)]);
        }
        Icon::Review => {
            o(4.0, 3.8, 1.7);
            o(4.0, 12.2, 1.7);
            l(&[(4.0, 5.5), (4.0, 10.5)]);
            l(&[(8.0, 9.6), (10.2, 11.8), (14.2, 6.6)]);
        }
        Icon::Gear => {
            o(8.0, 8.0, 2.0);
            o(8.0, 8.0, 4.4);
            for q in 0..8 {
                let a = (q as f32 * 45.0).to_radians();
                l(&[(8.0 + 4.4 * a.cos(), 8.0 + 4.4 * a.sin()), (8.0 + 6.4 * a.cos(), 8.0 + 6.4 * a.sin())]);
            }
        }
        Icon::Branch => {
            o(4.5, 3.8, 1.7);
            o(4.5, 12.2, 1.7);
            o(11.5, 5.2, 1.7);
            l(&[(4.5, 5.5), (4.5, 10.5)]);
            l(&[(11.5, 6.9), (11.0, 8.4), (9.4, 9.0), (6.4, 9.2), (4.7, 10.4)]);
        }
        Icon::Merge => {
            o(4.5, 3.8, 1.7);
            o(4.5, 12.2, 1.7);
            o(11.5, 9.6, 1.7);
            l(&[(4.5, 5.5), (4.5, 10.5)]);
            l(&[(4.6, 5.6), (6.0, 8.4), (9.8, 9.6)]);
        }
        Icon::Tag => {
            l(&[(2.4, 2.8), (7.6, 2.8), (13.6, 8.8), (8.8, 13.6), (2.4, 7.6), (2.4, 2.8)]);
            dot(5.2, 5.6, 1.1);
        }
        Icon::Folder => l(&[(2.0, 12.6), (2.0, 3.6), (6.2, 3.6), (7.6, 5.2), (14.0, 5.2), (14.0, 12.6), (2.0, 12.6)]),
        Icon::Left => l(&[(10.0, 3.6), (5.6, 8.0), (10.0, 12.4)]),
        Icon::Right => l(&[(6.0, 3.6), (10.4, 8.0), (6.0, 12.4)]),
        Icon::Down => l(&[(3.6, 6.0), (8.0, 10.4), (12.4, 6.0)]),
        Icon::Fetch => {
            arc(8.0, 8.0, 5.6, -60.0, 100.0);
            arc(8.0, 8.0, 5.6, 120.0, 280.0);
            l(&[(8.0, 4.8), (8.0, 10.6)]);
            l(&[(5.8, 8.6), (8.0, 10.8), (10.2, 8.6)]);
        }
        Icon::PullDown => {
            l(&[(8.0, 2.4), (8.0, 10.2)]);
            l(&[(4.8, 7.2), (8.0, 10.4), (11.2, 7.2)]);
            l(&[(2.8, 13.4), (13.2, 13.4)]);
        }
        Icon::PushUp => {
            l(&[(8.0, 10.6), (8.0, 2.8)]);
            l(&[(4.8, 5.8), (8.0, 2.6), (11.2, 5.8)]);
            l(&[(2.8, 13.4), (13.2, 13.4)]);
        }
        Icon::Search => {
            o(7.0, 7.0, 4.2);
            l(&[(10.2, 10.2), (13.6, 13.6)]);
        }
        Icon::Plus => {
            l(&[(8.0, 3.0), (8.0, 13.0)]);
            l(&[(3.0, 8.0), (13.0, 8.0)]);
        }
        Icon::Minus => l(&[(3.0, 8.0), (13.0, 8.0)]),
        Icon::Close => {
            l(&[(4.0, 4.0), (12.0, 12.0)]);
            l(&[(12.0, 4.0), (4.0, 12.0)]);
        }
        Icon::Check => l(&[(3.4, 8.4), (6.6, 11.6), (12.8, 4.6)]),
        Icon::Refresh => {
            arc(8.0, 8.0, 5.2, -40.0, 270.0);
            l(&[(12.8, 1.8), (12.4, 5.0), (9.2, 5.0)]);
        }
        Icon::File => {
            l(&[(3.6, 2.2), (9.4, 2.2), (12.6, 5.4), (12.6, 13.8), (3.6, 13.8), (3.6, 2.2)]);
            l(&[(9.2, 2.4), (9.2, 5.6), (12.4, 5.6)]);
        }
        Icon::Globe => {
            o(8.0, 8.0, 5.8);
            l(&[(2.2, 8.0), (13.8, 8.0)]);
            arc(3.2, 8.0, 7.4, -50.0, 50.0);
            arc(12.8, 8.0, 7.4, 130.0, 230.0);
        }
        Icon::Lines => {
            l(&[(2.6, 4.0), (13.4, 4.0)]);
            l(&[(2.6, 8.0), (13.4, 8.0)]);
            l(&[(2.6, 12.0), (9.4, 12.0)]);
        }
    }
}

// ---------------------------------------------------------------- controls

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Main,
    Plain,
    Danger,
}

pub fn button(ui: &mut Ui, label: &str, kind: Kind, enabled: bool) -> Response {
    let t = th(ui.ctx());
    let (bg, fg) = match kind {
        Kind::Main => (t.accent, Color32::WHITE),
        Kind::Danger => (t.del, Color32::WHITE),
        Kind::Plain => (t.field, t.text),
    };
    let mut b = Button::new(RichText::new(label).color(fg).size(13.0)).fill(bg).min_size(vec2(0.0, 26.0));
    if kind != Kind::Plain {
        b = b.stroke(Stroke::NONE);
    }
    ui.add_enabled(enabled, b)
}

pub fn icon_button(ui: &mut Ui, i: Icon, tip: &str, enabled: bool, on: bool) -> Response {
    let t = th(ui.ctx());
    let (r, res) = ui.allocate_exact_size(vec2(30.0, 28.0), if enabled { Sense::click() } else { Sense::hover() });
    if on {
        ui.painter().rect_filled(r, 7.0, t.quiet_sel);
    } else if enabled && res.hovered() {
        ui.painter().rect_filled(r, 7.0, t.hover);
    }
    let col = if !enabled {
        t.dim.gamma_multiply(0.45)
    } else if on {
        t.accent
    } else {
        t.text.gamma_multiply(0.8)
    };
    icon(ui.painter(), r.center(), 16.0, i, col);
    focus_ring(ui, &res, r);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, tip));
    res.on_hover_text(tip)
}

pub fn focus_ring(ui: &Ui, res: &Response, r: Rect) {
    if res.has_focus() {
        ui.painter().rect_stroke(r, 6.0, pen(2.0, th(ui.ctx()).accent.gamma_multiply(0.7)), StrokeKind::Inside);
    }
}

/// A checkbox that also knows "partly" (None).
pub fn draw_check(ui: &Ui, r: Rect, on: Option<bool>) {
    let t = th(ui.ctx());
    let r = Rect::from_center_size(r.center(), vec2(14.0, 14.0));
    if on == Some(false) {
        ui.painter().rect(r, 3.5, t.field, pen(1.0, t.dim.gamma_multiply(0.7)), StrokeKind::Inside);
    } else {
        ui.painter().rect(r, 3.5, t.accent, pen(1.0, Color32::from_white_alpha(120)), StrokeKind::Inside);
        icon(ui.painter(), r.center(), 11.0, if on.is_some() { Icon::Check } else { Icon::Minus }, Color32::WHITE);
    }
}

/// A checkbox with its label.
pub fn tick(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let t = th(ui.ctx());
    let g = ui.fonts(|f| f.layout_no_wrap(label.to_string(), sans(12.5), t.text));
    let w = if label.is_empty() { 20.0 } else { 22.0 + g.size().x };
    let (r, mut res) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
    if res.clicked() {
        *on = !*on;
        res.mark_changed();
    }
    draw_check(ui, Rect::from_min_size(r.min + vec2(1.0, 0.0), vec2(14.0, 22.0)), Some(*on));
    ui.painter().galley(pos2(r.min.x + 21.0, r.center().y - g.size().y / 2.0), g, t.text);
    focus_ring(ui, &res, r);
    let now = *on;
    res.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, now, label));
    res
}

/// A row of a list. Selected rows are blue, or gray when another part of the window is in use.
/// Gives back its place, its response, and the text colours to use on it.
pub fn row(ui: &mut Ui, h: f32, selected: bool, active: bool, label: &str) -> (Rect, Response, Color32, Color32) {
    let t = th(ui.ctx());
    let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    let inner = r.shrink2(vec2(6.0, 0.5));
    if selected {
        ui.painter().rect_filled(inner, 6.0, if active { t.accent } else { t.quiet_sel });
    } else if res.hovered() {
        ui.painter().rect_filled(inner, 6.0, t.hover.gamma_multiply(0.6));
    }
    focus_ring(ui, &res, inner);
    res.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, label));
    let on = selected && active;
    (r, res, if on { Color32::WHITE } else { t.text }, if on { Color32::from_white_alpha(205) } else { t.dim })
}

/// Both clicks of a double click landed on this very thing. egui only looks at the time between
/// two clicks, so quick clicks on two different rows would count as well.
pub fn double(res: &Response) -> bool {
    if !res.clicked() {
        return false;
    }
    let now = res.ctx.input(|i| i.time);
    let key = Id::new("last clicked row");
    let before = res.ctx.data_mut(|d| {
        let b = d.get_temp::<(Id, f64)>(key);
        d.insert_temp(key, (res.id, now));
        b
    });
    res.double_clicked() && before.is_some_and(|(id, at)| id == res.id && now - at < 0.6)
}

pub fn segments(ui: &mut Ui, names: &[&str], now: &mut usize) -> bool {
    let t = th(ui.ctx());
    let text = |ui: &Ui, i: usize, on: bool| ui.fonts(|f| f.layout_no_wrap(names[i].to_string(), sans(12.0), if on { t.text } else { t.dim }));
    let widths: Vec<f32> = (0..names.len()).map(|i| text(ui, i, false).size().x + 20.0).collect();
    let (all, _) = ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 4.0, 26.0), Sense::hover());
    ui.painter().rect_filled(all, 7.0, t.hover);
    let mut x = all.min.x + 2.0;
    let mut changed = false;
    for (i, w) in widths.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, all.min.y + 2.0), vec2(*w, 22.0));
        x += w;
        let on = *now == i;
        let res = ui.interact(r, all_id(ui, names, i), Sense::click());
        if on {
            ui.painter().rect(r, 5.0, t.field, pen(1.0, t.line), StrokeKind::Inside);
        }
        let g = text(ui, i, on);
        ui.painter().galley(r.center() - g.size() / 2.0, g, t.text);
        focus_ring(ui, &res, r);
        res.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, on, names[i]));
        if res.clicked() && !on {
            *now = i;
            changed = true;
        }
    }
    changed
}

fn all_id(ui: &Ui, names: &[&str], i: usize) -> Id {
    ui.id().with(("segments", names, i))
}

/// What an empty area says: an icon, one line, and a hint.
pub fn empty(ui: &mut Ui, i: Icon, title: &str, hint: &str) {
    let t = th(ui.ctx());
    let r = ui.available_rect_before_wrap();
    let c = r.center() - vec2(0.0, 30.0);
    icon(ui.painter(), c, 38.0, i, t.dim.gamma_multiply(0.6));
    ui.painter().text(c + vec2(0.0, 40.0), Align2::CENTER_CENTER, title, bold(15.0), t.text);
    let g = ui.fonts(|f| {
        let mut j = LayoutJob::simple(hint.to_string(), sans(12.5), t.dim, (r.width() - 40.0).clamp(60.0, 380.0));
        j.halign = Align::Center;
        f.layout_job(j)
    });
    ui.painter().galley(pos2(c.x, c.y + 56.0), g, t.dim);
}

// ---------------------------------------------------------------- code colours

fn words(ext: &str) -> (&'static [&'static str], &'static str) {
    const C: &[&str] = &[
        "abstract", "as", "async", "await", "bool", "boolean", "break", "case", "catch", "char", "class", "const", "continue", "default", "do", "double",
        "else", "enum", "export", "extends", "extern", "false", "final", "float", "fn", "for", "from", "func", "function", "guard", "if", "impl",
        "implements", "import", "in", "init", "int", "interface", "let", "long", "loop", "match", "mod", "mut", "namespace", "new", "nil", "null",
        "nullptr", "override", "package", "private", "protected", "protocol", "pub", "public", "return", "self", "short", "static", "string", "struct",
        "super", "switch", "template", "this", "throw", "throws", "trait", "true", "try", "type", "typeof", "typedef", "undefined", "unsigned", "use",
        "using", "val", "var", "virtual", "void", "where", "while", "yield",
    ];
    const P: &[&str] = &[
        "and", "as", "begin", "break", "case", "class", "continue", "def", "del", "do", "done", "elif", "else", "elsif", "end", "esac", "except", "false",
        "False", "fi", "finally", "for", "from", "function", "global", "if", "import", "in", "is", "lambda", "local", "module", "nil", "None", "not", "or",
        "pass", "raise", "require", "rescue", "return", "self", "then", "true", "True", "try", "unless", "until", "while", "with", "yield",
    ];
    const V: &[&str] = &["true", "false", "null"];
    match ext {
        "rs" | "c" | "h" | "cpp" | "cc" | "hpp" | "m" | "mm" | "swift" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "java" | "kt" | "go" | "cs" | "php" | "dart"
        | "scala" | "zig" => (C, "//"),
        "py" | "rb" | "sh" | "bash" | "zsh" | "pl" | "ex" | "exs" => (P, "#"),
        "toml" | "yml" | "yaml" | "ini" | "conf" => (V, "#"),
        "json" | "css" | "scss" | "less" => (V, "//"),
        "sql" | "lua" => (P, "--"),
        _ => (&[], ""),
    }
}

/// Colours one line of code: keywords, text in quotes, numbers, comments and page tags.
pub fn code_job(line: &str, ext: &str, size: f32, t: &Theme, hot: Option<(std::ops::Range<usize>, Color32)>) -> LayoutJob {
    let (kw, note) = words(ext);
    let tags = matches!(ext, "html" | "htm" | "xml" | "svg" | "vue" | "plist");
    let mut spans: Vec<(usize, usize, Color32)> = Vec::new();
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let s = i;
        let mut col = t.text;
        if !note.is_empty() && line[i..].starts_with(note) && !(note == "//" && i > 0 && b[i - 1] == b':') {
            i = b.len();
            col = t.comment;
        } else if (b[i] == b'"' || b[i] == b'\'' || b[i] == b'`') && (!note.is_empty() || tags) {
            let q = b[i];
            let mut j = i + 1;
            while j < b.len() && b[j] != q {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            if j < b.len() {
                i = j + 1;
                col = t.string;
            } else {
                i += 1;
            }
        } else if b[i] == b'#' && matches!(ext, "css" | "scss" | "less") {
            i += 1;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-') {
                i += 1;
            }
            col = t.number;
        } else if tags && b[i] == b'<' {
            i += 1;
            while i < b.len() && (b[i] == b'/' || b[i] == b'!' || b[i].is_ascii_alphanumeric() || b[i] == b'-') {
                i += 1;
            }
            col = t.kw;
        } else if b[i].is_ascii_alphabetic() || b[i] == b'_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            if kw.contains(&&line[s..i]) {
                col = t.kw;
            }
        } else if b[i].is_ascii_digit() && !note.is_empty() {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                i += 1;
            }
            col = t.number;
        } else {
            i += 1;
            while i < b.len() && !line.is_char_boundary(i) {
                i += 1;
            }
        }
        match spans.last_mut() {
            Some(l) if l.2 == col => l.1 = i,
            _ => spans.push((s, i, col)),
        }
    }
    let mut job = LayoutJob::default();
    let mut add = |a: usize, z: usize, col: Color32, bg: Color32| {
        if a < z {
            job.append(&line[a..z], 0.0, TextFormat { font_id: mono(size), color: col, background: bg, ..Default::default() });
        }
    };
    for (a, z, col) in spans {
        match &hot {
            Some((h, bg)) => {
                let (x, y) = (h.start.clamp(a, z), h.end.clamp(a, z));
                add(a, x, col, Color32::TRANSPARENT);
                add(x, y, col, *bg);
                add(y, z, col, Color32::TRANSPARENT);
            }
            None => add(a, z, col, Color32::TRANSPARENT),
        }
    }
    job.wrap.max_width = f32::INFINITY;
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colouring_never_loses_text() {
        for l in ["let é = \"x\\\"y\"; // done", "'open", "<a href=\"é\">b</a>", "日本 = 12.5", "\\", "\"\\", "\"\\é\" x"] {
            for e in ["rs", "html", "py", "txt"] {
                assert_eq!(code_job(l, e, 11.0, &LIGHT, None).text, l);
            }
        }
        assert_eq!(initials("Sam van Rivers"), "SR");
    }
}

pub fn pen(width: f32, color: Color32) -> Stroke {
    Stroke { width, color }
}
