//! Built-in 1-click web app presets, host-based navigation routing, and WebView2 permission rules.

use serde::Serialize;
use webview2_com::Microsoft::Web::WebView2::Win32::*;

use crate::calendar;
use crate::config::AppEntry;
use crate::site::{self, Route};
use crate::whatsapp;

#[derive(Clone, Debug, Serialize)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub icon: &'static str,
    pub in_app_hosts: &'static [&'static str],
}

const GOOGLE_AUTH_HOSTS: &[&str] = &[
    "accounts.google.com",
    "accounts.youtube.com",
    "myaccount.google.com",
    "consent.google.com",
    "gds.google.com",
    "workspace.google.com",
];

const GOOGLE_CALENDAR_HOSTS: &[&str] = &[
    "calendar.google.com",
    "workspace.google.com",
    "accounts.google.com",
    "accounts.youtube.com",
    "myaccount.google.com",
    "consent.google.com",
    "gds.google.com",
];

const GMAIL_HOSTS: &[&str] = &[
    "mail.google.com",
    "accounts.google.com",
    "accounts.youtube.com",
    "myaccount.google.com",
    "consent.google.com",
    "gds.google.com",
    "workspace.google.com",
];

const OUTLOOK_HOSTS: &[&str] = &[
    "outlook.office.com",
    "outlook.office365.com",
    "outlook.live.com",
    "login.microsoftonline.com",
    "login.live.com",
    "account.live.com",
    "login.microsoft.com",
    "sts.windows.net",
    "*.office.com",
    "*.live.com",
];

const DISCORD_HOSTS: &[&str] = &["discord.com", "*.discord.com"];

const NOTION_HOSTS: &[&str] = &[
    "notion.so",
    "*.notion.so",
    "accounts.google.com",
    "consent.google.com",
    "appleid.apple.com",
];

const CHATGPT_HOSTS: &[&str] = &[
    "chatgpt.com",
    "*.chatgpt.com",
    "auth.openai.com",
    "auth0.openai.com",
    "*.openai.com",
    "accounts.google.com",
    "consent.google.com",
    "appleid.apple.com",
    "login.microsoftonline.com",
];

const CLAUDE_HOSTS: &[&str] = &[
    "claude.ai",
    "*.claude.ai",
    "accounts.google.com",
    "consent.google.com",
];

const GEMINI_HOSTS: &[&str] = &[
    "gemini.google.com",
    "accounts.google.com",
    "accounts.youtube.com",
    "myaccount.google.com",
    "consent.google.com",
    "gds.google.com",
];

const YTMUSIC_HOSTS: &[&str] = &[
    "music.youtube.com",
    "accounts.google.com",
    "accounts.youtube.com",
    "consent.youtube.com",
    "consent.google.com",
    "myaccount.google.com",
];

const SPOTIFY_HOSTS: &[&str] = &[
    "open.spotify.com",
    "accounts.spotify.com",
    "login.spotify.com",
    "accounts.google.com",
    "appleid.apple.com",
];

const WHATSAPP_HOSTS: &[&str] = &["web.whatsapp.com", "whatsapp.com"];

pub const CATALOG: &[Preset] = &[
    Preset {
        id: "calendar",
        name: "Calendar",
        url: calendar::URL,
        icon: "calendar",
        in_app_hosts: GOOGLE_CALENDAR_HOSTS,
    },
    Preset {
        id: "whatsapp",
        name: "WhatsApp",
        url: whatsapp::URL,
        icon: "chat",
        in_app_hosts: WHATSAPP_HOSTS,
    },
    Preset {
        id: "gmail",
        name: "Gmail",
        url: "https://mail.google.com/",
        icon: "mail",
        in_app_hosts: GMAIL_HOSTS,
    },
    Preset {
        id: "outlook",
        name: "Outlook",
        url: "https://outlook.office.com/mail/",
        icon: "outlook",
        in_app_hosts: OUTLOOK_HOSTS,
    },
    Preset {
        id: "discord",
        name: "Discord",
        url: "https://discord.com/app",
        icon: "discord",
        in_app_hosts: DISCORD_HOSTS,
    },
    Preset {
        id: "notion",
        name: "Notion",
        url: "https://www.notion.so/",
        icon: "notes",
        in_app_hosts: NOTION_HOSTS,
    },
    Preset {
        id: "chatgpt",
        name: "ChatGPT",
        url: "https://chatgpt.com/",
        icon: "spark",
        in_app_hosts: CHATGPT_HOSTS,
    },
    Preset {
        id: "claude",
        name: "Claude",
        url: "https://claude.ai/",
        icon: "spark",
        in_app_hosts: CLAUDE_HOSTS,
    },
    Preset {
        id: "gemini",
        name: "Gemini",
        url: "https://gemini.google.com/",
        icon: "spark",
        in_app_hosts: GEMINI_HOSTS,
    },
    Preset {
        id: "ytmusic",
        name: "YouTube Music",
        url: "https://music.youtube.com/",
        icon: "music",
        in_app_hosts: YTMUSIC_HOSTS,
    },
    Preset {
        id: "spotify",
        name: "Spotify",
        url: "https://open.spotify.com/",
        icon: "music",
        in_app_hosts: SPOTIFY_HOSTS,
    },
];

impl Preset {
    pub fn to_entry(&self) -> AppEntry {
        AppEntry {
            id: self.id.to_string(),
            name: self.name.to_string(),
            url: self.url.to_string(),
            icon: self.icon.to_string(),
            in_app_hosts: self.in_app_hosts.iter().map(|s| (*s).to_string()).collect(),
            width: None,
            height: None,
            notifications: true,
            show_badge: true,
        }
    }
}

/// Default initial apps when no `config.json` exists: preserves `calendar` & `whatsapp` profile IDs.
pub fn default_apps() -> Vec<AppEntry> {
    vec![CATALOG[0].to_entry(), CATALOG[1].to_entry()]
}

#[cfg(test)]
pub fn by_id(id: &str) -> Option<AppEntry> {
    CATALOG.iter().find(|p| p.id == id).map(Preset::to_entry)
}

/// Matches Google's country-specific sign-in hosts such as `accounts.google.com.tw`,
/// `accounts.google.co.uk`, and `accounts.google.de`, rejecting arbitrary domains.
fn is_google_country_auth(host: &str) -> bool {
    let country = |suffix: &str| match suffix.split_once('.') {
        Some(("com" | "co", cc)) => cc.len() == 2 && cc.bytes().all(|b| b.is_ascii_alphabetic()),
        _ => suffix.len() == 2 && suffix.bytes().all(|b| b.is_ascii_alphabetic()),
    };
    host.strip_prefix("accounts.google.").is_some_and(country)
}

fn host_matches(host: &str, pattern: &str) -> bool {
    if let Some(base) = pattern.strip_prefix("*.") {
        host == base || host.ends_with(&format!(".{base}"))
    } else if let Some(suffix) = pattern.strip_prefix('.') {
        host.ends_with(&format!(".{suffix}"))
    } else if pattern == "accounts.google.com" {
        host == pattern || is_google_country_auth(host)
    } else {
        host == pattern
    }
}

/// The primary host of an app (for Calendar's ServiceLogin start URL, `calendar.google.com`).
pub fn primary_host(app: &AppEntry) -> Option<String> {
    if app.id == "calendar" && app.url.contains("calendar.google.com") {
        return Some("calendar.google.com".to_string());
    }
    site::host(&app.url).map(|(h, _)| h)
}

/// Routes a navigation URL for any configured app.
/// - Non-HTTP(S) schemes are always `Route::Block`.
/// - HTTPS apps allow only HTTPS for their own host + configured `in_app_hosts`.
/// - Custom HTTP apps (e.g. local dev server) allow HTTP/HTTPS for their own host + `in_app_hosts`.
/// - All other web URLs open in the user's default browser (`Route::Browser`).
pub fn route_app(app: &AppEntry, url: &str) -> Route {
    let Some((host, secure)) = site::host(url) else {
        return Route::Block;
    };
    let app_origin = site::host(&app.url);
    let require_https = app_origin.as_ref().is_none_or(|(_, s)| *s);
    if require_https && !secure {
        return Route::Browser;
    }
    let matches_start = app_origin.as_ref().is_some_and(|(h, _)| host == *h);
    let matches_extra = app.in_app_hosts.iter().any(|pat| host_matches(&host, pat));
    if matches_start || matches_extra {
        Route::Inside
    } else {
        Route::Browser
    }
}

/// Routing for links that request a new window (`window.open` / `target="_blank"`).
pub fn new_window_app(app: &AppEntry, url: &str) -> Route {
    if primary_host(app).as_deref() == Some("web.whatsapp.com") {
        return match route_app(app, url) {
            Route::Inside if !url.starts_with(whatsapp::URL) => Route::Browser,
            other => other,
        };
    }
    route_app(app, url)
}

/// Whether `url` belongs to the app itself (not a generic auth host), used to summon the panel
/// when a notification triggers a window request.
pub fn is_app_url(app: &AppEntry, url: &str) -> bool {
    let Some((host, secure)) = site::host(url) else {
        return false;
    };
    let require_https = site::host(&app.url).is_none_or(|(_, s)| s);
    if require_https && !secure {
        return false;
    }
    if primary_host(app).as_deref() == Some("web.whatsapp.com") {
        return host == "web.whatsapp.com" && url.starts_with(whatsapp::URL);
    }
    if let Some(primary) = primary_host(app)
        && host == primary
    {
        return true;
    }
    // Non-auth in-app hosts (like outlook.live.com or *.discord.com) also count as app URLs.
    app.in_app_hosts.iter().any(|pat| {
        !GOOGLE_AUTH_HOSTS.contains(&pat.as_str())
            && !pat.starts_with("login.")
            && !pat.starts_with("auth")
            && !pat.starts_with("account.")
            && !pat.starts_with("appleid.")
            && !pat.starts_with("sts.")
            && host_matches(&host, pat)
    })
}

/// WebView2 permission policy for any configured app.
pub fn permission_app(app: &AppEntry, url: &str, kind: COREWEBVIEW2_PERMISSION_KIND) -> COREWEBVIEW2_PERMISSION_STATE {
    if route_app(app, url) != Route::Inside {
        return COREWEBVIEW2_PERMISSION_STATE_DENY;
    }
    if !is_app_url(app, url) {
        return COREWEBVIEW2_PERMISSION_STATE_DEFAULT;
    }
    let comms = matches!(app.icon.as_str(), "chat" | "discord")
        || matches!(primary_host(app).as_deref(), Some("web.whatsapp.com" | "discord.com"));
    match kind {
        COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => COREWEBVIEW2_PERMISSION_STATE_ALLOW,
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => {
            if app.notifications {
                COREWEBVIEW2_PERMISSION_STATE_ALLOW
            } else {
                COREWEBVIEW2_PERMISSION_STATE_DENY
            }
        }
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE | COREWEBVIEW2_PERMISSION_KIND_CAMERA if comms => {
            COREWEBVIEW2_PERMISSION_STATE_ALLOW
        }
        _ => COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_presets_keep_auth_inside_and_send_external_links_to_browser() {
        for id in ["calendar", "gmail", "gemini", "ytmusic"] {
            let app = by_id(id).unwrap();
            assert_eq!(route_app(&app, "https://accounts.google.com/v3/signin/identifier"), Route::Inside, "{id}");
            assert_eq!(route_app(&app, "https://accounts.google.com.tw/accounts/SetSID"), Route::Inside, "{id}");
            assert_eq!(route_app(&app, "https://accounts.google.co.uk/accounts/SetSID"), Route::Inside, "{id}");
            assert_eq!(route_app(&app, "https://accounts.google.evil.example/"), Route::Browser, "{id}");
            assert_eq!(route_app(&app, "https://example.com/article"), Route::Browser, "{id}");
            assert_eq!(route_app(&app, "javascript:alert(1)"), Route::Block, "{id}");
        }
        let cal = by_id("calendar").unwrap();
        assert_eq!(route_app(&cal, "https://calendar.google.com/calendar/u/0/r"), Route::Inside);
        assert_eq!(route_app(&cal, "https://workspace.google.com/intl/en-US/products/calendar/"), Route::Inside);
        assert_eq!(route_app(&cal, "https://meet.google.com/abc-defg-hij"), Route::Browser);
    }

    #[test]
    fn outlook_discord_notion_and_custom_urls_route_correctly() {
        let outlook = by_id("outlook").unwrap();
        assert_eq!(route_app(&outlook, "https://outlook.office.com/mail/inbox"), Route::Inside);
        assert_eq!(route_app(&outlook, "https://login.microsoftonline.com/common/oauth2"), Route::Inside);
        assert_eq!(route_app(&outlook, "https://outlook.live.com/mail/0/"), Route::Inside);
        assert_eq!(route_app(&outlook, "https://example.com/doc"), Route::Browser);

        let discord = by_id("discord").unwrap();
        assert_eq!(route_app(&discord, "https://discord.com/channels/@me"), Route::Inside);
        assert_eq!(route_app(&discord, "https://ptb.discord.com/app"), Route::Inside);
        assert_eq!(route_app(&discord, "https://discord.com.evil.example/"), Route::Browser);
        assert_eq!(route_app(&discord, "https://github.com/"), Route::Browser);

        let notion = by_id("notion").unwrap();
        assert_eq!(route_app(&notion, "https://www.notion.so/workspace"), Route::Inside);
        assert_eq!(route_app(&notion, "https://team.notion.so/page"), Route::Inside);
        assert_eq!(route_app(&notion, "https://accounts.google.com/o/oauth2/v2/auth"), Route::Inside);
        assert_eq!(route_app(&notion, "https://example.org/ref"), Route::Browser);

        let custom = AppEntry {
            id: "my-tool".into(),
            name: "My Tool".into(),
            url: "https://app.example.com/dashboard".into(),
            icon: "globe".into(),
            in_app_hosts: vec![],
            width: None,
            height: None,
            notifications: true,
            show_badge: true,
        };
        assert_eq!(route_app(&custom, "https://app.example.com/settings"), Route::Inside);
        assert_eq!(route_app(&custom, "https://other.example.com/"), Route::Browser);
        assert_eq!(route_app(&custom, "http://app.example.com/"), Route::Browser);
        assert_eq!(route_app(&custom, "file:///C:/Windows/win.ini"), Route::Block);
    }

    #[test]
    fn permissions_respect_notifications_flag_and_comms_apps() {
        let mut cal = by_id("calendar").unwrap();
        assert_eq!(
            permission_app(&cal, "https://calendar.google.com/", COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS),
            COREWEBVIEW2_PERMISSION_STATE_ALLOW
        );
        cal.notifications = false;
        assert_eq!(
            permission_app(&cal, "https://calendar.google.com/", COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS),
            COREWEBVIEW2_PERMISSION_STATE_DENY
        );
        assert_eq!(
            permission_app(&cal, "https://accounts.google.com/", COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS),
            COREWEBVIEW2_PERMISSION_STATE_DEFAULT
        );
        assert_eq!(
            permission_app(&cal, "https://example.com/", COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ),
            COREWEBVIEW2_PERMISSION_STATE_DENY
        );

        let discord = by_id("discord").unwrap();
        assert_eq!(
            permission_app(&discord, "https://discord.com/app", COREWEBVIEW2_PERMISSION_KIND_MICROPHONE),
            COREWEBVIEW2_PERMISSION_STATE_ALLOW
        );
    }
}
