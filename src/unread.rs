//! Unread badge state machine and generic page-title unread count parser.
//!
//! Fixes the stuck unread dot bug: in `NewActivity` mode (the default), opening a tab records its
//! current title count as the baseline and immediately clears the dot, so muted/archived threads
//! keeping `(47) WhatsApp` in the title never leave a permanent dot on the Dock.

use std::collections::HashMap;

use crate::config::UnreadBadgeMode;

/// Parses a numeric unread count from a web app's `document.title`.
/// Supports leading counts like `(3) WhatsApp`, `(47) WhatsApp`, `(99+) Discord`,
/// inbox patterns like `Inbox (12) - Gmail` or `Inbox (1,234) - Mail`,
/// and trailing counts like `Mail - Outlook (5)` (ignoring 4-digit years like `(2026)`).
pub fn parse_title_unread(title: &str) -> u32 {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return 0;
    }

    // 1. Leading `(N)` or `(N+)` e.g. `(3) WhatsApp`, `(47) Discord`, `(99+) Slack`
    if let Some(rest) = trimmed.strip_prefix('(')
        && let Some((inside, _after)) = rest.split_once(')')
        && let Some(n) = parse_count_token(inside)
    {
        return n;
    }

    // 2. Any `(N)` preceded by an unread-related word, e.g. `Inbox (12) - Gmail`, `Unread (4)`
    for (idx, _) in trimmed.match_indices('(') {
        let before = trimmed[..idx].trim_end();
        let rest = &trimmed[idx + 1..];
        let Some((inside, after)) = rest.split_once(')') else {
            continue;
        };
        let Some(n) = parse_count_token(inside) else {
            continue;
        };
        // Also support WhatsApp's `(oops) (4) WhatsApp` pattern.
        if after.trim_start().starts_with("WhatsApp") {
            return n;
        }
        let prev_word = before.rsplit(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
        if matches!(
            prev_word.to_ascii_lowercase().as_str(),
            "inbox" | "unread" | "mail" | "messages" | "chats" | "notifications"
        ) {
            return n;
        }
    }

    // 3. Trailing `(N)` at the end of the title, e.g. `Mail - Outlook (5)`, excluding years 1900..=2099.
    if let Some(without_close) = trimmed.strip_suffix(')')
        && let Some(open) = without_close.rfind('(')
    {
        let inside = &without_close[open + 1..];
        if let Some(n) = parse_count_token(inside)
            && !(1900..=2099).contains(&n)
        {
            return n;
        }
    }

    0
}

fn parse_count_token(raw: &str) -> Option<u32> {
    let s = raw.trim().strip_suffix('+').unwrap_or(raw.trim());
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit() || b == b',') {
        return None;
    }
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    Some(digits.parse::<u32>().unwrap_or(u32::MAX))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AppUnread {
    /// Latest parsed `(N)` count from `document.title`.
    pub title_count: u32,
    /// Baseline count recorded when the tab was last viewed/hidden.
    pub baseline: u32,
    /// Whether new activity (notification or strict title count increase) arrived while hidden.
    pub has_new_activity: bool,
}

impl AppUnread {
    /// Updates state when `document.title` changes or is re-synced.
    pub fn on_title(&mut self, count: u32, is_visible: bool) {
        self.title_count = count;
        if is_visible {
            self.baseline = count;
            self.has_new_activity = false;
        } else if count > self.baseline {
            self.has_new_activity = true;
        } else if count < self.baseline {
            // If chats were read on another device, lower the baseline so a future new message triggers again.
            self.baseline = count;
        }
    }

    /// Updates state when a desktop notification arrives from the page.
    pub fn on_notification(&mut self, is_visible: bool) {
        if !is_visible {
            self.has_new_activity = true;
        }
    }

    /// Called when the user opens or switches to this tab: clears the dot immediately and syncs baseline.
    pub fn on_viewed(&mut self, synced_title_count: Option<u32>) {
        if let Some(count) = synced_title_count {
            self.title_count = count;
        }
        self.baseline = self.title_count;
        self.has_new_activity = false;
    }

    /// Called when this tab is hidden (panel closed or switched away): syncs baseline with latest title.
    pub fn on_hidden(&mut self, synced_title_count: Option<u32>) {
        if let Some(count) = synced_title_count {
            self.title_count = count;
        }
        self.baseline = self.title_count;
        self.has_new_activity = false;
    }

    /// Whether the unread dot should be painted for this app under `mode` and per-app `show_badge`.
    pub fn show_dot(&self, mode: UnreadBadgeMode, show_badge: bool) -> bool {
        if !show_badge {
            return false;
        }
        match mode {
            UnreadBadgeMode::NewActivity => self.has_new_activity,
            UnreadBadgeMode::TitleCount => self.title_count > 0,
            UnreadBadgeMode::Off => false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct UnreadMap {
    states: HashMap<String, AppUnread>,
}

impl UnreadMap {
    pub fn on_title(&mut self, app_id: &str, title: &str, is_visible: bool) {
        let count = parse_title_unread(title);
        self.states.entry(app_id.to_string()).or_default().on_title(count, is_visible);
    }

    pub fn on_notification(&mut self, app_id: &str, is_visible: bool) {
        self.states.entry(app_id.to_string()).or_default().on_notification(is_visible);
    }

    pub fn on_viewed(&mut self, app_id: &str, synced_title: Option<&str>) {
        let count = synced_title.map(parse_title_unread);
        self.states.entry(app_id.to_string()).or_default().on_viewed(count);
    }

    pub fn on_hidden(&mut self, app_id: &str, synced_title: Option<&str>) {
        let count = synced_title.map(parse_title_unread);
        self.states.entry(app_id.to_string()).or_default().on_hidden(count);
    }

    pub fn clear(&mut self, app_id: &str) {
        self.states.remove(app_id);
    }

    pub fn show_dot(&self, app_id: &str, mode: UnreadBadgeMode, show_badge: bool) -> bool {
        self.states.get(app_id).is_some_and(|s| s.show_dot(mode, show_badge))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unread_counts_across_common_web_apps() {
        assert_eq!(parse_title_unread("(3) WhatsApp"), 3);
        assert_eq!(parse_title_unread("(47) WhatsApp"), 47);
        assert_eq!(parse_title_unread("(1)WhatsApp"), 1);
        assert_eq!(parse_title_unread("(99+) Discord | #general"), 99);
        assert_eq!(parse_title_unread("Inbox (12) - example - Gmail"), 12);
        assert_eq!(parse_title_unread("Inbox (1,234) - Gmail"), 1234);
        assert_eq!(parse_title_unread("Mail - Outlook (5)"), 5);
        assert_eq!(parse_title_unread("(oops) (4) WhatsApp"), 4);
        assert_eq!(parse_title_unread("(99999999999) WhatsApp"), u32::MAX);
        for zero in ["", "WhatsApp", "Calendar (demo)", "Notes (2026)", "(-2) WhatsApp", "(3.5) WhatsApp", "() WhatsApp"] {
            assert_eq!(parse_title_unread(zero), 0, "{zero:?}");
        }
    }

    #[test]
    fn new_activity_mode_fixes_stuck_dot_for_muted_chats() {
        let mut u = AppUnread::default();
        let mode = UnreadBadgeMode::NewActivity;

        // Hidden tab gets (47) unread -> count increased from 0 to 47 -> dot lights up.
        u.on_title(47, false);
        assert!(u.show_dot(mode, true));

        // User opens the tab -> dot clears immediately and records 47 as baseline.
        u.on_viewed(Some(47));
        assert!(!u.show_dot(mode, true));

        // User closes popup; WhatsApp still has (47) muted chats in title.
        u.on_hidden(Some(47));
        assert!(!u.show_dot(mode, true));

        // Repeated title refreshes at (47) keep dot OFF (no stuck dot!).
        u.on_title(47, false);
        assert!(!u.show_dot(mode, true));

        // New message arrives -> count strictly increases to (48) -> dot lights up!
        u.on_title(48, false);
        assert!(u.show_dot(mode, true));

        // User opens tab -> clears immediately.
        u.on_viewed(Some(48));
        assert!(!u.show_dot(mode, true));

        // User hides tab -> desktop notification arrives (even without title change) -> dot lights up!
        u.on_hidden(Some(48));
        u.on_notification(false);
        assert!(u.show_dot(mode, true));

        // Opening clears again; notification while visible does NOT light dot.
        u.on_viewed(Some(48));
        u.on_notification(true);
        assert!(!u.show_dot(mode, true));

        // If user reads chats on phone (48 -> 45), baseline drops to 45, so a later 46 lights dot.
        u.on_hidden(Some(48));
        u.on_title(45, false);
        assert!(!u.show_dot(mode, true));
        u.on_title(46, false);
        assert!(u.show_dot(mode, true));
    }

    #[test]
    fn title_count_and_off_modes_and_per_app_toggle() {
        let mut u = AppUnread::default();
        u.on_title(47, true); // Viewed: has_new_activity is false, title_count is 47.
        assert!(!u.show_dot(UnreadBadgeMode::NewActivity, true));
        assert!(u.show_dot(UnreadBadgeMode::TitleCount, true));
        assert!(!u.show_dot(UnreadBadgeMode::TitleCount, false), "per-app show_badge=false hides dot");
        assert!(!u.show_dot(UnreadBadgeMode::Off, true));

        u.on_title(0, false);
        assert!(!u.show_dot(UnreadBadgeMode::TitleCount, true));
    }
}
