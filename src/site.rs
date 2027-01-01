//! Shared web view utilities: host parsing, routing, default browser launch, profile folders,
//! logging, the injected page script, and Settings IPC messages.

use std::io::Write;
use std::path::PathBuf;

use serde::Deserialize;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use crate::config::{AppDraft, ConfigPatch};

/// Run in each document of every web app before its own scripts: keys, the file picker, fading, scrollbars.
pub const SCRIPT: &str = include_str!("../ui/page.js");
/// Offline HyperGlass Settings UI embedded directly into the binary.
pub const SETTINGS_HTML: &str = include_str!("../ui/settings.html");

/// Where an address belongs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The tab's own site: it stays in the panel.
    Inside,
    /// Any other web address: the user's own browser.
    Browser,
    /// Nowhere: scripts, files, and anything else that is not a web address.
    Block,
}

/// A top-level navigation inside an app's web view, after its first document.
#[derive(Clone, Copy, Debug)]
pub struct Navigation<'a> {
    pub url: &'a str,
    /// The address of the document that is being left.
    pub from: &'a str,
    /// A server sent the view here (an HTTP redirect).
    pub redirected: bool,
    /// A click or key press started it. Sign-in pages that move on by themselves are not.
    pub user_initiated: bool,
    /// A page has already loaded successfully in this view.
    pub loaded: bool,
}

/// The host of a web address, lower case, and whether it is `https`. `None` for anything that is not a web address.
pub fn host(url: &str) -> Option<(String, bool)> {
    let (scheme, rest) = url.split_once(':')?;
    let secure = scheme.eq_ignore_ascii_case("https");
    if !secure && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    // (a browser ends the authority at a backslash too, and the host follows the last @)
    let authority = rest.strip_prefix("//")?.split(['/', '\\', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?.split(':').next()?.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some((host, secure))
}

/// The route of an address for a site: `own` says which hosts are its own, and only over `https`.
#[allow(dead_code)]
pub fn route(url: &str, own: impl Fn(&str) -> bool) -> Route {
    match host(url) {
        Some((host, true)) if own(&host) => Route::Inside,
        Some(_) => Route::Browser,
        None => Route::Block,
    }
}

/// Opens a web address in the user's default browser; anything else is left alone.
pub fn open_in_browser(url: &str) {
    if host(url).is_some() {
        unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL) };
    }
}

/// A web view's own data, which holds its sign-in. `--demo` has folders of its own.
pub fn data_dir(name: &str, demo: bool) -> Option<PathBuf> {
    let name = if demo { format!("{name}-demo") } else { name.to_string() };
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"rusty-dock-hub\webview2").join(name))
}

/// An address without its query and fragment, which can carry sign-in tokens.
pub fn bare(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or("")
}

/// Adds a line to the file named by `RUSTY_DOCK_HUB_LOG`, to find out why a page does not show. Without it nothing is written.
pub fn log(line: impl FnOnce() -> String) {
    if let Some(path) = std::env::var_os("RUSTY_DOCK_HUB_LOG")
        && let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path)
    {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_millis() % 100_000);
        let _ = writeln!(file, "{at:>5} {}", line());
    }
}

/// What a third-party web app page can tell the program.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Message {
    /// A document has loaded.
    Ready,
    Escape,
    NextTab,
    Composing { on: bool },
    /// The file picker is open: the panel stays while it is.
    Picking { on: bool },
    /// A notification of the page's own has been clicked: it wants to be seen.
    OpenTab {
        #[serde(default)]
        tab: Option<String>,
    },
}

/// IPC commands sent from our own offline Settings WebView2 (`ui/settings.html`).
#[derive(Debug, Deserialize)]
#[serde(tag = "cmd")]
pub enum SettingsCommand {
    #[serde(rename = "ready")]
    Ready,
    #[serde(rename = "escape")]
    Escape,
    #[serde(rename = "config:save")]
    ConfigSave { patch: ConfigPatch },
    #[serde(rename = "app:add")]
    AppAdd { app: AppDraft },
    #[serde(rename = "app:update")]
    AppUpdate { id: String, app: AppDraft },
    #[serde(rename = "app:delete")]
    AppDelete {
        id: String,
        #[serde(default)]
        clear_session: bool,
    },
    #[serde(rename = "app:reorder")]
    AppReorder { ids: Vec<String> },
    #[serde(rename = "tabs:unload_inactive")]
    TabsUnloadInactive,
    #[serde(rename = "tab:unload")]
    TabUnload { id: String },
    #[serde(rename = "tab:open")]
    TabOpen { id: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_is_read_as_a_browser_reads_it() {
        assert_eq!(host("HTTPS://Calendar.Google.com./x"), Some(("calendar.google.com".into(), true)));
        assert_eq!(host("https://a.example@b.example:443/"), Some(("b.example".into(), true)));
        assert_eq!(host("https://a.example\\@b.example/"), Some(("a.example".into(), true)));
        assert_eq!(host("http://a.example?b"), Some(("a.example".into(), false)));
        for not in ["javascript:alert(1)", "file:///C:/x", "data:text/html,hi", "about:blank", "mailto:a@example.com", "https:", "https://", "a.example", ""] {
            assert_eq!(host(not), None, "{not}");
        }
    }

    #[test]
    fn the_pages_can_send_only_their_few_messages() {
        let of = |s: &str| serde_json::from_str::<Message>(s).ok();
        assert_eq!(of(r#"{"cmd":"escape"}"#), Some(Message::Escape));
        assert_eq!(of(r#"{"cmd":"picking","on":true}"#), Some(Message::Picking { on: true }));
        assert_eq!(of(r#"{"cmd":"composing","on":false}"#), Some(Message::Composing { on: false }));
        assert_eq!(of(r#"{"cmd":"open_tab"}"#), Some(Message::OpenTab { tab: None }));
        assert_eq!(of(r#"{"cmd":"open_tab","tab":"whatsapp"}"#), Some(Message::OpenTab { tab: Some("whatsapp".into()) }));
        for not in [r#"{"cmd":"sign_out"}"#, r#"{"cmd":"picking"}"#, "\"escape\"", "{}"] {
            assert_eq!(of(not), None, "{not}");
        }
    }

    #[test]
    fn settings_commands_deserialize_cleanly() {
        assert!(matches!(serde_json::from_str::<SettingsCommand>(r#"{"cmd":"ready"}"#), Ok(SettingsCommand::Ready)));
        assert!(matches!(serde_json::from_str::<SettingsCommand>(r#"{"cmd":"tabs:unload_inactive"}"#), Ok(SettingsCommand::TabsUnloadInactive)));
        assert!(matches!(
            serde_json::from_str::<SettingsCommand>(r#"{"cmd":"app:delete","id":"gmail","clear_session":true}"#),
            Ok(SettingsCommand::AppDelete { id, clear_session: true }) if id == "gmail"
        ));
        assert!(matches!(
            serde_json::from_str::<SettingsCommand>(r#"{"cmd":"config:save","patch":{"pill_density":"icons_only","unread_badge_mode":"new_activity"}}"#),
            Ok(SettingsCommand::ConfigSave { .. })
        ));
    }

    #[test]
    fn each_view_has_a_folder_of_its_own() {
        if let (Some(real), Some(demo)) = (data_dir("calendar", false), data_dir("calendar", true)) {
            assert!(real.ends_with(r"rusty-dock-hub\webview2\calendar"));
            assert!(demo.ends_with(r"rusty-dock-hub\webview2\calendar-demo"));
        }
    }
}
