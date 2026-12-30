//! Google Calendar in the panel: its address, which links stay with it (Google's sign-in) and what it may ask for.

use webview2_com::Microsoft::Web::WebView2::Win32::*;

use crate::site::{self, Route};

/// Google's sign-in, which goes straight on to the calendar for who is signed in. The calendar's own address does not do: it
/// sends everyone else on to an advertisement on `workspace.google.com`.
pub const URL: &str = "https://accounts.google.com/ServiceLogin?service=cl&continue=https%3A%2F%2Fcalendar.google.com%2Fcalendar%2Fu%2F0%2Fr";
/// The made-up calendar of `--demo`: nothing is loaded from the network.
pub const DEMO: &str = include_str!("../ui/calendar-demo.html");

/// Whether a host belongs to the calendar or to signing in to Google. Signing in sets cookies on the country's own
/// `accounts.google.…` address too, such as `accounts.google.com.tw`.
fn is_google_sign_in(host: &str) -> bool {
    // (workspace.google.com is where Google sends a visitor who has signed out; its button leads back to the sign-in)
    const HOSTS: [&str; 7] = ["workspace.google.com", "calendar.google.com", "accounts.google.com", "accounts.youtube.com", "myaccount.google.com", "consent.google.com", "gds.google.com"];
    let country = |suffix: &str| match suffix.split_once('.') {
        Some(("com" | "co", cc)) => cc.len() == 2,
        _ => suffix.len() == 2,
    };
    HOSTS.contains(&host) || host.strip_prefix("accounts.google.").is_some_and(country)
}

pub fn route(url: &str) -> Route {
    site::route(url, is_google_sign_in)
}

/// Whether an address is the calendar itself: a window asked for on it is the calendar wanting to be seen.
pub fn is_app(url: &str) -> bool {
    site::host(url).is_some_and(|(host, secure)| secure && host == "calendar.google.com")
}

/// The calendar may show notifications and read what is pasted; other hosts that stay get nothing without the user's yes, and
/// anything else gets nothing.
pub fn permission(url: &str, kind: COREWEBVIEW2_PERMISSION_KIND) -> COREWEBVIEW2_PERMISSION_STATE {
    let needed = [COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ, COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS];
    let calendar = site::host(url).is_some_and(|(host, _)| host == "calendar.google.com");
    match route(url) {
        Route::Inside if calendar && needed.contains(&kind) => COREWEBVIEW2_PERMISSION_STATE_ALLOW,
        Route::Inside => COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
        _ => COREWEBVIEW2_PERMISSION_STATE_DENY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calendar_and_googles_sign_in_stay_and_other_links_go_to_the_browser() {
        for inside in [
            URL,
            "https://calendar.google.com/calendar/u/0/r/week",
            "https://accounts.google.com/v3/signin/identifier",
            "https://accounts.youtube.com/accounts/SetSID",
            "https://accounts.google.com.tw/accounts/SetSID",
            "https://accounts.google.co.uk/accounts/SetSID",
            "https://accounts.google.de/accounts/SetSID",
            "https://myaccount.google.com/",
        ] {
            assert_eq!(route(inside), Route::Inside, "{inside}");
        }
        for out in [
            "https://meet.google.com/abc-defg-hij",
            "https://zoom.us/j/1",
            "https://docs.google.com/document/d/1",
            "https://drive.google.com/file/d/1",
            "https://www.google.com/url?q=https://example.com",
            "https://example.com/",
            "http://calendar.google.com/",
            "https://calendar.google.com.evil.example/",
            "https://accounts.google.com@evil.example/",
            "https://accounts.google.evil.example/",
            "https://accounts.google.example/",
        ] {
            assert_eq!(route(out), Route::Browser, "{out}");
        }
        for blocked in ["javascript:alert(1)", "file:///C:/Windows/win.ini", "data:text/html,hi", "about:blank"] {
            assert_eq!(route(blocked), Route::Block, "{blocked}");
        }
    }

    #[test]
    fn no_step_on_the_way_to_the_calendar_is_turned_away() {
        for step in [
            URL,
            "https://calendar.google.com/calendar/u/0/r",
            "https://accounts.google.com/ServiceLogin?service=cl&passive=1209600",
            "https://accounts.google.com/v3/signin/identifier?continue=x",
            "https://workspace.google.com/intl/en-US/products/calendar/",
        ] {
            assert_eq!(route(step), Route::Inside, "{step}");
        }
        assert!(URL.starts_with("https://accounts.google.com/ServiceLogin?") && !URL.contains("passive"), "a passive sign-in ends on the advertisement");
    }

    #[test]
    fn a_window_on_the_calendar_brings_it_up_and_other_windows_do_not() {
        assert!(is_app("https://calendar.google.com/calendar/u/0/r/eventedit/1"));
        for other in ["https://accounts.google.com/", "https://meet.google.com/x", "http://calendar.google.com/", "javascript:1"] {
            assert!(!is_app(other), "{other}");
        }
    }

    #[test]
    fn only_the_calendar_gets_notifications_and_paste_unasked() {
        let notify = COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS;
        assert_eq!(permission("https://calendar.google.com/", notify), COREWEBVIEW2_PERMISSION_STATE_ALLOW);
        assert_eq!(permission("https://calendar.google.com/", COREWEBVIEW2_PERMISSION_KIND_MICROPHONE), COREWEBVIEW2_PERMISSION_STATE_DEFAULT);
        assert_eq!(permission("https://accounts.google.com/", notify), COREWEBVIEW2_PERMISSION_STATE_DEFAULT);
        assert_eq!(permission("https://example.com/", notify), COREWEBVIEW2_PERMISSION_STATE_DENY);
    }
}
