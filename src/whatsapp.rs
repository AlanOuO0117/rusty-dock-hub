//! WhatsApp Web in the panel: its address, where its links may go, what it may ask for, and the unread count in its title.

use webview2_com::Microsoft::Web::WebView2::Win32::*;

use crate::site::{self, Route};

pub const URL: &str = "https://web.whatsapp.com/";
/// The made-up WhatsApp of `--demo`: nothing is loaded from the network.
pub const DEMO: &str = include_str!("../ui/whatsapp-demo.html");

/// Whether to make the web view now: when the tab has been asked for, or ahead of time when WhatsApp has been opened on this PC
/// before (and probably is signed in), so that its first opening is instant too. Never ahead of time in `--demo`.
pub fn wanted(asked: bool, used_before: bool, demo: bool) -> bool {
    asked || (used_before && !demo)
}

/// The number in a title such as `(3) WhatsApp`; 0 without one.
pub fn unread(title: &str) -> u32 {
    title
        .match_indices('(')
        .find_map(|(i, _)| {
            let rest = &title[i + 1..];
            let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let after = rest[digits..].strip_prefix(')')?.trim_start();
            (digits > 0 && after.starts_with("WhatsApp")).then(|| rest[..digits].parse().unwrap_or(u32::MAX))
        })
        .unwrap_or(0)
}

pub fn route(url: &str) -> Route {
    site::route(url, |host| host == "web.whatsapp.com" || host == "whatsapp.com")
}

/// Whether an address is WhatsApp Web itself: a window asked for on it is WhatsApp wanting to be seen.
pub fn is_app(url: &str) -> bool {
    route(url) == Route::Inside && url.starts_with(URL)
}

/// Where a link that asks for a window of its own belongs. Only WhatsApp Web itself takes over the panel: whatsapp.com's other
/// pages would leave no way back.
pub fn new_window(url: &str) -> Route {
    match route(url) {
        Route::Inside if !url.starts_with(URL) => Route::Browser,
        route => route,
    }
}

/// What WhatsApp Web gets when it asks for a permission: what its calls, voice notes, pasting and notifications need. Other pages
/// get nothing; anything else is asked of the user, as a browser does.
pub fn permission(url: &str, kind: COREWEBVIEW2_PERMISSION_KIND) -> COREWEBVIEW2_PERMISSION_STATE {
    let needed = [COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ, COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE, COREWEBVIEW2_PERMISSION_KIND_CAMERA];
    match route(url) {
        Route::Inside if needed.contains(&kind) => COREWEBVIEW2_PERMISSION_STATE_ALLOW,
        Route::Inside => COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
        _ => COREWEBVIEW2_PERMISSION_STATE_DENY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_tells_the_unread_count() {
        assert_eq!(unread("(3) WhatsApp"), 3);
        assert_eq!(unread("(12) WhatsApp"), 12);
        assert_eq!(unread("(1)WhatsApp"), 1);
        assert_eq!(unread("WhatsApp"), 0);
        for odd in ["", "()", "() WhatsApp", "(x) WhatsApp", "(3 WhatsApp", "3) WhatsApp", "(3) Telegram", "(-2) WhatsApp", "(3.5) WhatsApp", "WhatsApp (3)"] {
            assert_eq!(unread(odd), 0, "{odd:?}");
        }
        assert_eq!(unread("(oops) (4) WhatsApp"), 4, "the first count that fits");
        assert_eq!(unread("(99999999999) WhatsApp"), u32::MAX, "too many to count is still unread");
    }

    #[test]
    fn whatsapp_stays_and_other_links_go_to_the_browser() {
        for inside in ["https://web.whatsapp.com/", "https://web.whatsapp.com", "HTTPS://Web.WhatsApp.com/send?phone=1", "https://whatsapp.com/x", "https://web.whatsapp.com:443/"] {
            assert_eq!(route(inside), Route::Inside, "{inside}");
        }
        for out in [
            "https://example.com/",
            "http://example.com",
            "https://faq.whatsapp.com/123",
            "http://web.whatsapp.com/",
            "https://web.whatsapp.com.evil.example/",
            "https://web.whatsapp.com@evil.example/",
            "https://evil.example\\@web.whatsapp.com/",
            "https://evil.example?web.whatsapp.com",
            "https://wa.me/123",
        ] {
            assert_eq!(route(out), Route::Browser, "{out}");
        }
        for blocked in ["javascript:alert(1)", "JavaScript://web.whatsapp.com/%0aalert(1)", "file:///C:/Windows/win.ini", "data:text/html,hi", "blob:https://web.whatsapp.com/1", "about:blank", "mailto:a@example.com", "https:", "https://", "web.whatsapp.com", ""] {
            assert_eq!(route(blocked), Route::Block, "{blocked}");
        }
    }

    #[test]
    fn a_window_on_whatsapp_web_brings_it_up_and_other_windows_do_not() {
        assert!(is_app("https://web.whatsapp.com/send?phone=1"));
        for other in ["https://whatsapp.com/x", "https://example.com/", "http://web.whatsapp.com/", "javascript:1"] {
            assert!(!is_app(other), "{other}");
        }
    }

    #[test]
    fn a_new_window_opens_in_the_browser_unless_it_is_whatsapp_web() {
        assert_eq!(new_window("https://web.whatsapp.com/send?phone=1"), Route::Inside);
        for out in ["https://whatsapp.com/channel/x", "https://example.com/", "http://web.whatsapp.com/"] {
            assert_eq!(new_window(out), Route::Browser, "{out}");
        }
        assert_eq!(new_window("javascript:alert(1)"), Route::Block);
        assert_eq!(new_window("file:///C:/x"), Route::Block);
    }

    #[test]
    fn the_view_is_made_when_asked_or_ahead_once_whatsapp_has_been_used() {
        assert!(!wanted(false, false, false), "a fresh PC: not before the first click");
        assert!(wanted(true, false, false));
        assert!(wanted(false, true, false), "signed in before: ready ahead of the click");
        assert!(!wanted(false, true, true), "never ahead in --demo");
        assert!(wanted(true, false, true));
    }

    #[test]
    fn whatsapp_gets_what_it_needs_and_nothing_more() {
        let web = "https://web.whatsapp.com/";
        assert_eq!(permission(web, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE), COREWEBVIEW2_PERMISSION_STATE_ALLOW);
        assert_eq!(permission(web, COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ), COREWEBVIEW2_PERMISSION_STATE_ALLOW);
        assert_eq!(permission(web, COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION), COREWEBVIEW2_PERMISSION_STATE_DEFAULT, "asked");
        assert_eq!(permission("https://example.com/", COREWEBVIEW2_PERMISSION_KIND_MICROPHONE), COREWEBVIEW2_PERMISSION_STATE_DENY);
        assert_eq!(permission("about:blank", COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ), COREWEBVIEW2_PERMISSION_STATE_DENY);
    }
}
