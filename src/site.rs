//! What the two web views have in common: where a link may go, the user's own browser, the data folders, the script run in their
//! pages and what that script may tell.

use std::io::Write;
use std::path::PathBuf;

use serde::Deserialize;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use crate::popup::Tab;

/// Run in each document of both web views before its own scripts: keys, the file picker, fading, scrollbars.
pub const SCRIPT: &str = include_str!("../ui/page.js");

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

/// What a page can tell the program. The pages are somebody else's: they can do no more than this.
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
    OpenTab { tab: Tab },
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
        assert_eq!(of(r#"{"cmd":"open_tab","tab":"whatsapp"}"#), Some(Message::OpenTab { tab: Tab::WhatsApp }));
        assert_eq!(of(r#"{"cmd":"open_tab","tab":"calendar"}"#), Some(Message::OpenTab { tab: Tab::Calendar }));
        assert_eq!(of(r#"{"cmd":"open_tab","tab":"mail"}"#), None);
        assert_eq!(of(r#"{"cmd":"open_tab"}"#), None);
        for not in [r#"{"cmd":"sign_out"}"#, r#"{"cmd":"picking"}"#, "\"escape\"", "{}"] {
            assert_eq!(of(not), None, "{not}");
        }
    }

    #[test]
    fn each_view_has_a_folder_of_its_own() {
        if let (Some(real), Some(demo)) = (data_dir("calendar", false), data_dir("calendar", true)) {
            assert!(real.ends_with(r"rusty-dock-hub\webview2\calendar"));
            assert!(demo.ends_with(r"rusty-dock-hub\webview2\calendar-demo"));
        }
    }
}
