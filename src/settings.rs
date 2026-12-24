//! What Rivet remembers between starts.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    pub git_path: String,
    pub clone_dir: String,
    /// 0 means only by hand.
    pub auto_fetch_secs: u64,
    pub theme: Look,
    pub relative_dates: bool,
    pub commit_count: usize,
    pub reflog_count: usize,
    pub diff_context: usize,
    pub ignore_whitespace: bool,
    pub large_diff: usize,
    pub syntax_limit: usize,
    pub stale_months: u32,
    pub show_stale: bool,
    pub show_merged: bool,
    pub auto_archive: bool,
    pub show_graph: bool,
    pub group_branches: bool,
    pub file_font: f32,
    pub diff_font: f32,
    pub clean_names: bool,
    pub warn_empty_commit: bool,
    pub confirm_chunk_discard: bool,
    pub offer_stash: bool,
    pub prune: bool,
    pub merge_commits: bool,
    pub reopen_last: bool,
    pub double_click_opens: bool,
    pub space_stages: bool,
    pub pull_refresh_secs: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub enum Look {
    System,
    Light,
    Dark,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            git_path: String::new(),
            clone_dir: home().to_string_lossy().to_string(),
            auto_fetch_secs: 1800,
            theme: Look::System,
            relative_dates: false,
            commit_count: 100,
            reflog_count: 30,
            diff_context: 7,
            ignore_whitespace: false,
            large_diff: 20000,
            syntax_limit: 20000,
            stale_months: 6,
            show_stale: true,
            show_merged: true,
            auto_archive: false,
            show_graph: true,
            group_branches: true,
            file_font: 12.0,
            diff_font: 11.0,
            clean_names: false,
            warn_empty_commit: true,
            confirm_chunk_discard: true,
            offer_stash: true,
            prune: true,
            merge_commits: true,
            reopen_last: true,
            double_click_opens: true,
            space_stages: true,
            pull_refresh_secs: 900,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Bookmark {
    pub name: String,
    pub path: String,
    pub pinned: Vec<String>,
    pub archived: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Store {
    pub settings: Settings,
    pub bookmarks: Vec<Bookmark>,
    pub last: Option<String>,
    pub window: Option<(f32, f32)>,
    /// False while taking a picture, so nothing the person saved is ever touched.
    #[serde(skip)]
    pub keep: bool,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default()
}

pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("RIVET_CONFIG_DIR") {
        return PathBuf::from(d);
    }
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support/Rivet")
    } else if let Some(d) = std::env::var_os("APPDATA").or_else(|| std::env::var_os("XDG_CONFIG_HOME")) {
        PathBuf::from(d).join("Rivet")
    } else {
        home().join(".config/rivet")
    }
}

impl Store {
    pub fn load(keep: bool) -> Self {
        let file = dir().join("rivet.json");
        let mut s: Store = match std::fs::read(&file) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|_| {
                // Keep an unreadable file aside instead of writing over it.
                if keep {
                    let _ = std::fs::rename(&file, dir().join("rivet-unreadable.json"));
                }
                Store::default()
            }),
            Err(_) => Store::default(),
        };
        s.keep = keep;
        s
    }

    pub fn save(&self) {
        if !self.keep {
            return;
        }
        let d = dir();
        let _ = std::fs::create_dir_all(&d);
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let t = d.join("rivet.json.new");
            if std::fs::write(&t, b).is_ok() {
                let _ = std::fs::rename(&t, d.join("rivet.json"));
            }
        }
    }

    pub fn bookmark(&mut self, path: &str) -> Option<&mut Bookmark> {
        self.bookmarks.iter_mut().find(|b| b.path == path)
    }
}
