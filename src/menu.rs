//! The menu bar at the top of the Mac's screen.

use crate::app::App;
use crate::state::{menus, Action};
use muda::{AboutMetadata, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

pub struct Bar {
    // The menu disappears when this is let go.
    _menu: Menu,
    items: Vec<(Action, MenuItem, bool)>,
}

impl Bar {
    pub fn new(app: &App) -> Self {
        let menu = Menu::new();
        let mut items = vec![];
        let line = PredefinedMenuItem::separator;
        let about = AboutMetadata { name: Some("Rivet".into()), version: Some(env!("CARGO_PKG_VERSION").into()), ..Default::default() };
        let prefs = MenuItem::with_id("Preferences", "Settings…", true, "cmd+,".parse().ok());
        let own = Submenu::new("Rivet", true);
        let _ = own.append_items(&[
            &PredefinedMenuItem::about(Some("About Rivet"), Some(about)),
            &line(),
            &prefs,
            &line(),
            &PredefinedMenuItem::hide(Some("Hide Rivet")),
            &PredefinedMenuItem::hide_others(None),
            &PredefinedMenuItem::show_all(None),
            &line(),
            &PredefinedMenuItem::quit(Some("Quit Rivet")),
        ]);
        let _ = menu.append(&own);
        items.push((Action::Preferences, prefs, true));
        for (title, rows) in menus() {
            let m = Submenu::new(title, true);
            for r in rows {
                match r {
                    None => {
                        let _ = m.append(&line());
                    }
                    Some((a, label, keys)) => {
                        let i = MenuItem::with_id(format!("{a:?}"), label, true, keys.parse().ok());
                        let _ = m.append(&i);
                        items.push((a, i, true));
                    }
                }
            }
            let _ = menu.append(&m);
        }
        let window = Submenu::new("Window", true);
        let _ = window.append_items(&[&PredefinedMenuItem::minimize(None), &PredefinedMenuItem::maximize(None), &PredefinedMenuItem::fullscreen(None), &line(), &PredefinedMenuItem::close_window(None)]);
        let _ = menu.append(&window);
        window.set_as_windows_menu_for_nsapp();
        menu.init_for_nsapp();
        let (tx, ctx) = (app.tx.clone(), app.ctx.clone());
        MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
            let _ = tx.send(Box::new(move |a: &mut App| {
                let all = menus().into_iter().flat_map(|m| m.1).flatten().map(|m| m.0);
                if let Some(x) = all.chain([Action::Preferences]).find(|x| format!("{x:?}") == e.id.0) {
                    a.act(x);
                }
            }));
            ctx.request_repaint();
        }));
        Bar { _menu: menu, items }
    }

    /// Greys out what makes no sense right now.
    pub fn update(&mut self, app: &App) {
        for (a, i, on) in &mut self.items {
            let now = app.enabled(*a);
            if now != *on {
                i.set_enabled(now);
                *on = now;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_shortcut_is_understood() {
        for (_, l, k) in crate::state::menus().into_iter().flat_map(|m| m.1).flatten() {
            assert!(k.is_empty() || k.parse::<muda::accelerator::Accelerator>().is_ok(), "{l}: {k}");
        }
    }
}
