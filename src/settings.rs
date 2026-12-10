//! Налаштування й кеш (%APPDATA%\SvitloTray на Windows, ~/.config/SvitloTray на Linux).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub region: String,
    pub group_id: Option<String>,
    pub pinned: bool,
    pub left: Option<i32>,
    pub top: Option<i32>,
    /// Попереджати заздалегідь про відключення
    pub notify: bool,
    /// За скільки хвилин попереджати
    pub notify_minutes: u32,
    /// Сповіщення в момент початку відключення
    pub notify_at_start: bool,
    /// Сповіщення, коли за графіком має з'явитися світло
    pub notify_power_back: bool,
    pub show_on_taskbar: bool,
    /// Відкривати панель при наведенні на іконку (інакше — кліком)
    pub hover_open: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            region: crate::data::CHERNIVTSI_ID.into(),
            group_id: None,
            pinned: false,
            left: None,
            top: None,
            notify: true,
            notify_minutes: 15,
            notify_at_start: true,
            notify_power_back: true,
            show_on_taskbar: true,
            hover_open: true,
        }
    }
}

pub fn dir() -> PathBuf {
    // Windows: %APPDATA%; Linux: $XDG_CONFIG_HOME або ~/.config
    let base = std::env::var_os(if cfg!(windows) { "APPDATA" } else { "XDG_CONFIG_HOME" })
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("SvitloTray")
}

fn path() -> PathBuf {
    dir().join("settings-rs.json")
}

impl Settings {
    pub fn load() -> Self {
        let read = |p: PathBuf| std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str::<Settings>(s.trim_start_matches('\u{feff}')).ok());
        // спершу свої, інакше переносимо вибір області/групи з WPF-версії
        if let Some(s) = read(path()) {
            return s;
        }
        let mut s = Settings::default();
        if let Ok(old) = std::fs::read_to_string(dir().join("settings.json")) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(old.trim_start_matches('\u{feff}')) {
                if let Some(r) = v["Region"].as_str() {
                    s.region = r.into();
                }
                s.group_id = v["GroupId"].as_str().map(Into::into).or_else(|| v["Group"].as_i64().filter(|g| *g > 0).map(|g| g.to_string()));
                if let Some(m) = v["NotifyMinutes"].as_u64() {
                    s.notify_minutes = m as u32;
                }
            }
        }
        s
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(dir());
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path(), s);
        }
    }
}

pub fn read_cache(name: &str) -> Option<String> {
    std::fs::read_to_string(dir().join(name)).ok()
}

pub fn write_cache(name: &str, body: &str) {
    let _ = std::fs::create_dir_all(dir());
    let _ = std::fs::write(dir().join(name), body);
}
