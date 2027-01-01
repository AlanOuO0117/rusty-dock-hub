//! Dynamic user configuration stored at `%APPDATA%\rusty-dock-hub\config.json`.
//! Atomic save via temporary file + rename, strict validation/clamping, and seamless default
//! migration that keeps `calendar` and `whatsapp` WebView2 profiles intact.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::presets;
use crate::site;

pub const MIN_WIDTH: i32 = 380;
pub const MAX_WIDTH: i32 = 1600;
pub const MIN_HEIGHT: i32 = 420;
pub const MAX_HEIGHT: i32 = 1100;
pub const DEFAULT_WIDTH: i32 = 900;
pub const DEFAULT_HEIGHT: i32 = 650;

pub const VALID_ICONS: [&str; 12] = [
    "calendar",
    "chat",
    "mail",
    "outlook",
    "discord",
    "notes",
    "spark",
    "music",
    "globe",
    "code",
    "terminal",
    "bookmark",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PillDensity {
    #[default]
    Auto,
    IconsAndNames,
    IconsOnly,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnreadBadgeMode {
    #[default]
    NewActivity,
    TitleCount,
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default = "default_icon")]
    pub icon: String,
    #[serde(default)]
    pub in_app_hosts: Vec<String>,
    #[serde(default)]
    pub width: Option<i32>,
    #[serde(default)]
    pub height: Option<i32>,
    #[serde(default = "default_true")]
    pub notifications: bool,
    #[serde(default = "default_true")]
    pub show_badge: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_width")]
    pub default_width: i32,
    #[serde(default = "default_height")]
    pub default_height: i32,
    #[serde(default)]
    pub pill_density: PillDensity,
    #[serde(default = "default_true")]
    pub auto_hide_outside_click: bool,
    #[serde(default = "default_true")]
    pub esc_closes_popup: bool,
    #[serde(default)]
    pub unread_badge_mode: UnreadBadgeMode,
    #[serde(default = "presets::default_apps")]
    pub apps: Vec<AppEntry>,
}

/// Partial global settings update sent by the Settings UI.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ConfigPatch {
    pub default_width: Option<i32>,
    pub default_height: Option<i32>,
    pub pill_density: Option<PillDensity>,
    pub auto_hide_outside_click: Option<bool>,
    pub esc_closes_popup: Option<bool>,
    pub unread_badge_mode: Option<UnreadBadgeMode>,
}

/// App fields submitted when adding or editing an app from the Settings UI.
#[derive(Clone, Debug, Deserialize)]
pub struct AppDraft {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub url: String,
    #[serde(default = "default_icon")]
    pub icon: String,
    #[serde(default)]
    pub in_app_hosts: Vec<String>,
    #[serde(default)]
    pub width: Option<i32>,
    #[serde(default)]
    pub height: Option<i32>,
    #[serde(default = "default_true")]
    pub notifications: bool,
    #[serde(default = "default_true")]
    pub show_badge: bool,
}

const fn default_width() -> i32 {
    DEFAULT_WIDTH
}

const fn default_height() -> i32 {
    DEFAULT_HEIGHT
}

const fn default_true() -> bool {
    true
}

fn default_icon() -> String {
    "globe".to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            default_width: DEFAULT_WIDTH,
            default_height: DEFAULT_HEIGHT,
            pill_density: PillDensity::Auto,
            auto_hide_outside_click: true,
            esc_closes_popup: true,
            unread_badge_mode: UnreadBadgeMode::NewActivity,
            apps: presets::default_apps(),
        }
    }
}

pub fn clamp_width(w: i32) -> i32 {
    w.clamp(MIN_WIDTH, MAX_WIDTH)
}

pub fn clamp_height(h: i32) -> i32 {
    h.clamp(MIN_HEIGHT, MAX_HEIGHT)
}

/// Whether `url` is a safe `http://` or `https://` web address with a valid host.
pub fn is_valid_url(url: &str) -> bool {
    site::host(url.trim()).is_some()
}

pub fn normalize_icon(icon: &str) -> String {
    let lower = icon.trim().to_ascii_lowercase();
    if VALID_ICONS.contains(&lower.as_str()) {
        lower
    } else {
        "globe".to_string()
    }
}

/// Sanitizes an app ID into a safe filesystem slug (used for `webview2\<id>`).
/// Reserves `"settings"` so it can never collide with the Settings WebView2 profile.
pub fn sanitize_id(raw: &str, fallback: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            slug.push(ch);
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 48 {
            break;
        }
    }
    let slug = slug.trim_matches(|c| c == '-' || c == '_').to_string();
    if slug.is_empty() || slug == "settings" || slug == "." || slug == ".." {
        let fb = fallback
            .trim()
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(48)
            .collect::<String>();
        let fb = fb.trim_matches(|c| c == '-' || c == '_').to_string();
        if fb.is_empty() || fb == "settings" { "app".to_string() } else { fb }
    } else {
        slug
    }
}

fn unique_id(base: &str, used: &mut HashSet<String>) -> String {
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    for n in 2..10_000 {
        let candidate = format!("{base}-{n}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    format!("{base}-x")
}

/// Normalizes extra allowed host patterns (supports exact hosts and `*.example.com`).
pub fn normalize_hosts(hosts: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in hosts {
        let mut s = raw.trim().to_ascii_lowercase();
        if s.is_empty() {
            continue;
        }
        if let Some(rest) = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")) {
            s = rest.to_string();
        }
        if let Some(before) = s.split(['/', '\\', '?', '#']).next() {
            s = before.to_string();
        }
        if let Some(before_port) = s.split(':').next() {
            s = before_port.to_string();
        }
        let s = s.trim_end_matches('.').to_string();
        let valid_body = s.strip_prefix("*.").or_else(|| s.strip_prefix('.')).unwrap_or(&s);
        let ok = !valid_body.is_empty()
            && !valid_body.starts_with('.')
            && !valid_body.contains("..")
            && valid_body.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
        if ok && seen.insert(s.clone()) {
            out.push(s);
        }
    }
    out
}

fn sanitize_entry(mut app: AppEntry, used: &mut HashSet<String>) -> Option<AppEntry> {
    let url = app.url.trim().to_string();
    if !is_valid_url(&url) {
        return None;
    }
    let name = app.name.trim().to_string();
    app.name = if name.is_empty() {
        site::host(&url).map_or_else(|| "App".to_string(), |(h, _)| h)
    } else {
        name.chars().take(48).collect()
    };
    let base = sanitize_id(&app.id, &sanitize_id(&app.name, "app"));
    app.id = unique_id(&base, used);
    app.url = url;
    app.icon = normalize_icon(&app.icon);
    app.in_app_hosts = normalize_hosts(app.in_app_hosts);
    app.width = app.width.map(clamp_width);
    app.height = app.height.map(clamp_height);
    Some(app)
}

impl AppConfig {
    pub fn sanitized(mut self) -> Self {
        self.default_width = clamp_width(self.default_width);
        self.default_height = clamp_height(self.default_height);
        let mut used = HashSet::new();
        self.apps = self.apps.into_iter().filter_map(|app| sanitize_entry(app, &mut used)).collect();
        if self.apps.is_empty() {
            self.apps = presets::default_apps();
        }
        self
    }

    /// Adds the hosts a built-in preset has gained since its app was saved, so an upgrade fixes the tabs people already
    /// have. Nothing of theirs is removed or changed.
    fn merge_preset_hosts(&mut self) {
        for app in &mut self.apps {
            let Some(preset) = presets::CATALOG.iter().find(|p| p.id == app.id) else { continue };
            for host in preset.in_app_hosts {
                if !app.in_app_hosts.iter().any(|have| have == host) {
                    app.in_app_hosts.push((*host).to_string());
                }
            }
        }
    }

    pub fn app(&self, id: &str) -> Option<&AppEntry> {
        self.apps.iter().find(|a| a.id == id)
    }

    pub fn app_index(&self, id: &str) -> Option<usize> {
        self.apps.iter().position(|a| a.id == id)
    }

    pub fn first_id(&self) -> String {
        self.apps.first().map_or_else(|| "calendar".to_string(), |a| a.id.clone())
    }

    /// Logical popup width and height for `app_id` (per-app override or global default).
    pub fn size_for(&self, app_id: Option<&str>) -> (i32, i32) {
        if let Some(app) = app_id.and_then(|id| self.app(id)) {
            (
                clamp_width(app.width.unwrap_or(self.default_width)),
                clamp_height(app.height.unwrap_or(self.default_height)),
            )
        } else {
            (clamp_width(self.default_width), clamp_height(self.default_height))
        }
    }

    /// Saves a live drag-resized logical width/height. Updates the app's per-app override when
    /// it already has one, or the global default size otherwise.
    pub fn apply_resized(&mut self, app_id: Option<&str>, width: i32, height: i32) {
        let w = clamp_width(width);
        let h = clamp_height(height);
        if let Some(app) = app_id.and_then(|id| self.apps.iter_mut().find(|a| a.id == id))
            && (app.width.is_some() || app.height.is_some())
        {
            app.width = Some(w);
            app.height = Some(h);
            return;
        }
        self.default_width = w;
        self.default_height = h;
    }

    pub fn apply_patch(&mut self, patch: ConfigPatch) {
        if let Some(w) = patch.default_width {
            self.default_width = clamp_width(w);
        }
        if let Some(h) = patch.default_height {
            self.default_height = clamp_height(h);
        }
        if let Some(d) = patch.pill_density {
            self.pill_density = d;
        }
        if let Some(v) = patch.auto_hide_outside_click {
            self.auto_hide_outside_click = v;
        }
        if let Some(v) = patch.esc_closes_popup {
            self.esc_closes_popup = v;
        }
        if let Some(m) = patch.unread_badge_mode {
            self.unread_badge_mode = m;
        }
    }

    pub fn add_app(&mut self, draft: AppDraft) -> Result<AppEntry, String> {
        let url = draft.url.trim().to_string();
        if !is_valid_url(&url) {
            return Err("Enter a valid http:// or https:// web address.".to_string());
        }
        let mut used: HashSet<String> = self.apps.iter().map(|a| a.id.clone()).collect();
        let raw_id = draft.id.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(&draft.name);
        let entry = AppEntry {
            id: raw_id.to_string(),
            name: draft.name,
            url,
            icon: draft.icon,
            in_app_hosts: draft.in_app_hosts,
            width: draft.width,
            height: draft.height,
            notifications: draft.notifications,
            show_badge: draft.show_badge,
        };
        let clean = sanitize_entry(entry, &mut used).ok_or_else(|| "Invalid app configuration.".to_string())?;
        self.apps.push(clean.clone());
        Ok(clean)
    }

    pub fn update_app(&mut self, id: &str, draft: AppDraft) -> Result<AppEntry, String> {
        let url = draft.url.trim().to_string();
        if !is_valid_url(&url) {
            return Err("Enter a valid http:// or https:// web address.".to_string());
        }
        let Some(app) = self.apps.iter_mut().find(|a| a.id == id) else {
            return Err("App not found.".to_string());
        };
        let name = draft.name.trim().to_string();
        app.name = if name.is_empty() {
            site::host(&url).map_or_else(|| app.name.clone(), |(h, _)| h)
        } else {
            name.chars().take(48).collect()
        };
        app.url = url;
        app.icon = normalize_icon(&draft.icon);
        app.in_app_hosts = normalize_hosts(draft.in_app_hosts);
        app.width = draft.width.map(clamp_width);
        app.height = draft.height.map(clamp_height);
        app.notifications = draft.notifications;
        app.show_badge = draft.show_badge;
        Ok(app.clone())
    }

    pub fn delete_app(&mut self, id: &str) -> Result<AppEntry, String> {
        if self.apps.len() <= 1 {
            return Err("At least one app must remain on the dock.".to_string());
        }
        let Some(idx) = self.app_index(id) else {
            return Err("App not found.".to_string());
        };
        Ok(self.apps.remove(idx))
    }

    pub fn reorder_apps(&mut self, ids: &[String]) {
        let mut ordered = Vec::with_capacity(self.apps.len());
        let mut remaining = std::mem::take(&mut self.apps);
        for id in ids {
            if let Some(pos) = remaining.iter().position(|a| &a.id == id) {
                ordered.push(remaining.remove(pos));
            }
        }
        ordered.extend(remaining);
        self.apps = ordered;
    }

    pub fn load() -> Self {
        match config_path() {
            Some(path) => Self::load_from(&path),
            None => Self::default(),
        }
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        match serde_json::from_str::<AppConfig>(&text) {
            Ok(cfg) => {
                let mut cfg = cfg.sanitized();
                cfg.merge_preset_hosts();
                cfg
            }
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(path) = config_path() else {
            return Ok(());
        };
        self.save_to(&path)
    }

    /// Atomic save: writes to a temporary sibling file and renames over `path`.
    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let data = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        std::fs::write(&tmp, data.as_bytes())?;
        if let Err(err) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        Ok(())
    }
}

pub fn config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(r"rusty-dock-hub\config.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rusty-dock-hub-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("config.json")
    }

    #[test]
    fn default_config_preserves_calendar_and_whatsapp_profile_ids() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.default_width, 900);
        assert_eq!(cfg.default_height, 650);
        assert_eq!(cfg.pill_density, PillDensity::Auto);
        assert!(cfg.auto_hide_outside_click);
        assert!(cfg.esc_closes_popup);
        assert_eq!(cfg.unread_badge_mode, UnreadBadgeMode::NewActivity);
        assert_eq!(cfg.apps.len(), 2);
        assert_eq!(cfg.apps[0].id, "calendar");
        assert_eq!(cfg.apps[1].id, "whatsapp");
    }

    #[test]
    fn atomic_save_and_reload_round_trip() {
        let path = temp_config_path("roundtrip");
        let mut cfg = AppConfig {
            default_width: 760,
            default_height: 700,
            pill_density: PillDensity::IconsOnly,
            unread_badge_mode: UnreadBadgeMode::TitleCount,
            auto_hide_outside_click: false,
            ..AppConfig::default()
        };
        cfg.add_app(AppDraft {
            id: Some("my-mail".into()),
            name: "Gmail".into(),
            url: "https://mail.google.com/".into(),
            icon: "mail".into(),
            in_app_hosts: vec!["mail.google.com".into(), "accounts.google.com".into()],
            width: Some(1020),
            height: None,
            notifications: true,
            show_badge: true,
        })
        .unwrap();

        cfg.save_to(&path).unwrap();
        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded, cfg);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn missing_or_corrupt_config_falls_back_gracefully_to_defaults() {
        let missing = temp_config_path("missing");
        assert_eq!(AppConfig::load_from(&missing), AppConfig::default());

        let corrupt = temp_config_path("corrupt");
        std::fs::create_dir_all(corrupt.parent().unwrap()).unwrap();
        std::fs::write(&corrupt, "{ not valid json !!!").unwrap();
        assert_eq!(AppConfig::load_from(&corrupt), AppConfig::default());
        let _ = std::fs::remove_dir_all(corrupt.parent().unwrap());
    }

    #[test]
    fn an_older_saved_preset_gains_new_hosts_and_keeps_the_users_own_settings() {
        let path = temp_config_path("heal");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = r#"{"apps":[
            {"id":"outlook","name":"Work mail","url":"https://outlook.office.com/mail/","width":1000,
             "in_app_hosts":["outlook.office.com","login.microsoftonline.com","extra.example.com"]},
            {"id":"mine","name":"Mine","url":"https://app.example.com/","in_app_hosts":[]}
        ]}"#;
        std::fs::write(&path, old).unwrap();
        let cfg = AppConfig::load_from(&path);
        let outlook = cfg.app("outlook").unwrap();
        for host in ["outlook.cloud.microsoft", "*.cloud.microsoft", "extra.example.com"] {
            assert!(outlook.in_app_hosts.iter().any(|h| h == host), "{host}");
        }
        assert_eq!(outlook.in_app_hosts.iter().filter(|h| *h == "outlook.office.com").count(), 1);
        assert_eq!((outlook.name.as_str(), outlook.width), ("Work mail", Some(1000)));
        assert_eq!(presets::route_app(outlook, "https://outlook.cloud.microsoft/mail/"), site::Route::Inside);
        assert!(cfg.app("mine").unwrap().in_app_hosts.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn validation_clamps_sizes_rejects_bad_schemes_and_deduplicates_ids() {
        let raw = r#"{
            "default_width": 9999,
            "default_height": 100,
            "apps": [
                {"id": "../Calendar!!", "name": "Cal", "url": "https://calendar.google.com/", "icon": "calendar", "width": 50, "height": 5000},
                {"id": "calendar", "name": "Cal 2", "url": "https://calendar.google.com/u/1", "icon": "bogus"},
                {"id": "evil1", "name": "XSS", "url": "javascript:alert(1)", "icon": "globe"},
                {"id": "evil2", "name": "File", "url": "file:///C:/Windows/win.ini", "icon": "globe"},
                {"id": "settings", "name": "Reserved", "url": "https://example.com/", "icon": "code"}
            ]
        }"#;
        let cfg = serde_json::from_str::<AppConfig>(raw).unwrap().sanitized();
        assert_eq!(cfg.default_width, MAX_WIDTH);
        assert_eq!(cfg.default_height, MIN_HEIGHT);
        assert_eq!(cfg.apps.len(), 3, "javascript: and file: entries are rejected");
        assert_eq!(cfg.apps[0].id, "calendar");
        assert_eq!(cfg.apps[0].width, Some(MIN_WIDTH));
        assert_eq!(cfg.apps[0].height, Some(MAX_HEIGHT));
        assert_eq!(cfg.apps[1].id, "calendar-2", "duplicate id is deduplicated");
        assert_eq!(cfg.apps[1].icon, "globe", "unknown icon falls back to globe");
        assert_eq!(cfg.apps[2].id, "reserved", "settings id is reserved and replaced");
    }

    #[test]
    fn size_resolution_and_drag_resize_respect_per_app_overrides() {
        let mut cfg = AppConfig::default();
        cfg.apps[1].width = Some(520);
        assert_eq!(cfg.size_for(Some("calendar")), (900, 650));
        assert_eq!(cfg.size_for(Some("whatsapp")), (520, 650));
        assert_eq!(cfg.size_for(None), (900, 650));

        // Resizing an app without per-app override updates global default.
        cfg.apply_resized(Some("calendar"), 1040, 720);
        assert_eq!((cfg.default_width, cfg.default_height), (1040, 720));
        assert_eq!(cfg.apps[0].width, None);

        // Resizing an app with a per-app override updates only that app's override.
        cfg.apply_resized(Some("whatsapp"), 200, 9999);
        assert_eq!(cfg.apps[1].width, Some(MIN_WIDTH));
        assert_eq!(cfg.apps[1].height, Some(MAX_HEIGHT));
        assert_eq!((cfg.default_width, cfg.default_height), (1040, 720));
    }

    #[test]
    fn reorder_and_delete_keep_at_least_one_app() {
        let mut cfg = AppConfig::default();
        cfg.reorder_apps(&["whatsapp".into(), "calendar".into()]);
        assert_eq!(cfg.apps[0].id, "whatsapp");
        assert_eq!(cfg.apps[1].id, "calendar");
        assert!(cfg.delete_app("calendar").is_ok());
        assert_eq!(cfg.apps.len(), 1);
        assert!(cfg.delete_app("whatsapp").is_err(), "cannot delete the last app");
    }

    #[test]
    fn add_and_update_reject_unsafe_urls() {
        let mut cfg = AppConfig::default();
        for bad in ["javascript:alert(1)", "file:///C:/x", "data:text/html,hi", "not-a-url", ""] {
            assert!(
                cfg.add_app(AppDraft {
                    id: None,
                    name: "Bad".into(),
                    url: bad.into(),
                    icon: "globe".into(),
                    in_app_hosts: vec![],
                    width: None,
                    height: None,
                    notifications: true,
                    show_badge: true,
                })
                .is_err(),
                "{bad}"
            );
        }
    }
}
