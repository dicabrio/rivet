//! Rivet, a friendly Git client. Starts the window, the menu bar, and the picture mode.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod acts;
mod app;
mod diff;
mod git;
mod hosting;
#[cfg(target_os = "macos")]
mod menu;
mod settings;
mod shell;
mod state;
#[cfg(test)]
mod tests;
mod ui;
mod views;
mod work;

use app::App;
use state::{Mode, View};
use std::path::PathBuf;

/// `--screenshot file.png` draws the window for a moment, saves its picture and stops.
struct Shot {
    file: PathBuf,
    frames: u32,
    /// How many pictures in a row were drawn with nothing left to load.
    calm: u32,
    calm_since: std::time::Instant,
    since: std::time::Instant,
    asked: bool,
}

#[derive(Default)]
struct Args {
    shot: Option<PathBuf>,
    repo: Option<String>,
    view: Option<String>,
    dark: Option<bool>,
    size: Option<(f32, f32)>,
}

fn args() -> Args {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--screenshot" => a.shot = it.next().map(PathBuf::from),
            "--repo" => a.repo = it.next(),
            "--view" => a.view = it.next(),
            "--dark" => a.dark = Some(true),
            "--light" => a.dark = Some(false),
            "--size" => a.size = it.next().and_then(|s| s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))),
            // A folder given on its own is a project to open.
            p if !p.starts_with('-') => a.repo = Some(p.to_string()),
            _ => {}
        }
    }
    a
}

struct Rivet {
    app: App,
    shot: Option<Shot>,
    view: Option<String>,
    #[cfg(target_os = "macos")]
    menu: menu::Bar,
}

impl eframe::App for Rivet {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.app.tick();
        if let Some(v) = self.view.take_if(|_| self.app.idle() && self.app.repo.as_ref().is_some_and(|r| r.loaded)) {
            self.show(&v);
        }
        #[cfg(target_os = "macos")]
        self.menu.update(&self.app);
        #[cfg(not(target_os = "macos"))]
        shortcuts(&mut self.app, ctx);
        shell::draw(&mut self.app, ctx);
        if self.shot.is_some() {
            self.picture(ctx);
        } else {
            let r = ctx.input(|i| (!i.viewport().maximized.unwrap_or(false) && !i.viewport().fullscreen.unwrap_or(false)).then(|| i.screen_rect().size()));
            if let Some(s) = r {
                self.app.store.window = Some((s.x, s.y));
            }
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.app.store.save();
    }
}

impl Rivet {
    /// Opens a screen by name, for pictures and tests.
    fn show(&mut self, v: &str) {
        let a = &mut self.app;
        let head = || Some("HEAD".to_string());
        match v {
            "history" => a.go(View::History(head())),
            "all" => a.go(View::History(None)),
            "stashes" => a.go(View::Stashes),
            "pulls" => a.go(View::Pulls),
            "review" => a.go(View::Review),
            "reflog" => a.go(View::Reflog),
            "settings" => a.go(View::Settings),
            "projects" => a.mode = Mode::Repos,
            "services" => a.mode = Mode::Services,
            "prefs" => a.prefs = Some(0),
            "open" => a.act(state::Action::QuickOpen),
            "actions" => a.act(state::Action::QuickActions),
            "branch" => a.branch_form(None),
            "update" => a.update = Some("9.9.9".into()),
            "worktree" => a.worktree_form(None),
            "merge" => a.merge_form(None),
            "discard" => a.act(state::Action::DiscardAll),
            x => {
                if let Some(p) = x.strip_prefix("blame:") {
                    a.go(View::Blame(None, p.into()));
                } else if let Some(p) = x.strip_prefix("branch:") {
                    a.go(View::History(Some(format!("refs/heads/{p}"))));
                } else if let Some(p) = x.strip_prefix("file:") {
                    if let Some(r) = &mut a.repo {
                        r.cur = Some(p.into());
                        r.sel = [p.to_string()].into();
                    }
                    a.go(View::Working);
                }
            }
        }
    }

    fn picture(&mut self, ctx: &egui::Context) {
        let quiet = self.app.idle();
        let Some(s) = &mut self.shot else { return };
        ctx.request_repaint();
        s.frames += 1;
        if quiet {
            s.calm += 1;
        } else {
            (s.calm, s.calm_since) = (0, std::time::Instant::now());
        }
        // Dialogs need a moment to fade in.
        let done = s.calm >= 20 && s.calm_since.elapsed().as_millis() >= 700;
        // Frames can pass faster than Git answers, so wait for that too, but not for ever.
        let late = s.since.elapsed().as_secs() >= 15;
        if s.frames >= 120 && (done || late) && !s.asked {
            s.asked = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        let img = ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
        if let Some(img) = img {
            let bytes: Vec<u8> = img.pixels.iter().flat_map(|p| p.to_array()).collect();
            if let Some(d) = s.file.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let ok = image::save_buffer(&s.file, &bytes, img.size[0] as u32, img.size[1] as u32, image::ColorType::Rgba8);
            if let Err(e) = ok {
                eprintln!("The picture could not be saved: {e}");
                std::process::exit(1);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if s.since.elapsed().as_secs() > 25 {
            eprintln!("The window gave no picture.");
            std::process::exit(1);
        }
    }
}

/// Where there is no menu bar of the system, the shortcuts are read here.
#[cfg(not(target_os = "macos"))]
fn shortcuts(app: &mut App, ctx: &egui::Context) {
    let mut hit = None;
    for (a, _, k) in state::menus().into_iter().flat_map(|m| m.1).flatten().filter(|m| !m.2.is_empty()) {
        let mut m = egui::Modifiers::NONE;
        let last = k.rsplit('+').next().unwrap_or("");
        for p in k.split('+') {
            match p {
                "cmd" => m = m | egui::Modifiers::COMMAND,
                "ctrl" | "alt" => m = m | egui::Modifiers::ALT,
                "shift" => m = m | egui::Modifiers::SHIFT,
                _ => {}
            }
        }
        let key = match last {
            "[" => Some(egui::Key::OpenBracket),
            "]" => Some(egui::Key::CloseBracket),
            x => egui::Key::from_name(x),
        };
        if key.is_some_and(|key| ctx.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(m, key)))) {
            hit = Some(a);
        }
    }
    if let Some(a) = hit {
        app.act(a);
    }
}

fn main() -> eframe::Result {
    let a = args();
    let still = a.shot.is_some();
    let saved = settings::Store::load(false);
    let size = a.size.or(saved.window).unwrap_or((1180.0, 740.0));
    #[allow(unused_mut)]
    let mut view = egui::ViewportBuilder::default()
        .with_title("Rivet")
        .with_app_id("rivet")
        // Without this, eframe puts its own logo in the Dock.
        .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/rivet.png")).expect("the icon is a valid PNG"))
        .with_inner_size([size.0.max(1000.0), size.1.max(540.0)])
        .with_min_inner_size([1000.0, 540.0])
        .with_active(!still);
    #[cfg(target_os = "macos")]
    {
        view = view.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false);
    }
    #[cfg(windows)]
    if still {
        view = view.with_window_level(egui::WindowLevel::AlwaysOnBottom);
    }
    let options = eframe::NativeOptions {
        viewport: view,
        event_loop_builder: Some(Box::new(move |_b| {
            #[cfg(target_os = "macos")]
            {
                use winit::platform::macos::EventLoopBuilderExtMacOS;
                _b.with_activate_ignoring_other_apps(!still);
                _b.with_default_menu(false);
            }
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Rivet",
        options,
        Box::new(move |cc| {
            let mut app = App::new(cc.egui_ctx.clone(), still);
            if let Some(d) = a.dark {
                app.store.settings.theme = if d { settings::Look::Dark } else { settings::Look::Light };
                app.apply_theme();
            }
            let last = app.store.last.clone().filter(|p| app.store.settings.reopen_last && std::path::Path::new(p).is_dir());
            if let Some(p) = a.repo.or(last) {
                let full = std::fs::canonicalize(&p).map(|x| x.to_string_lossy().to_string()).unwrap_or(p);
                app.open_repo(&full);
            }
            #[cfg(target_os = "macos")]
            let menu = menu::Bar::new(&app);
            Ok(Box::new(Rivet {
                app,
                shot: a.shot.map(|file| Shot { file, frames: 0, calm: 0, calm_since: std::time::Instant::now(), since: std::time::Instant::now(), asked: false }),
                view: a.view,
                #[cfg(target_os = "macos")]
                menu,
            }))
        }),
    )
}
