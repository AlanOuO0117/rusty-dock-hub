# rusty-dock-hub

A customizable **HyperGlass** web-widget dock in the bottom-left corner of Windows 11, built for the [RustyFiles](https://github.com/gelenmedya/rustyfiles) Dock.

Pin Google Calendar, WhatsApp Web, Gmail, Outlook, Discord, Notion, ChatGPT, Claude, Gemini, YouTube Music, Spotify, or any custom web app one click away beside Start — with a rising HyperGlass panel, live drag-to-resize, built-in Settings, smart unread badges, and per-tab memory control.

- **Customizable web-widget dock:** ships with Google Calendar and WhatsApp out of the box (preserving existing v1 sign-in profiles automatically), plus 1-click presets and custom URL support in Settings.
- **Built-in Settings UI:** click the gear (`⚙`) in the popup header or right-click the capsule to add, edit, reorder, or remove apps, pick vector icons, tune popup size and capsule density, and configure notifications.
- **Live drag-to-resize:** drag the top edge, right edge, or top-right corner of the popup to resize smoothly; dimensions save automatically to `%APPDATA%\rusty-dock-hub\config.json` (globally or per app).
- **Smart unread badge:** defaults to **New activity** mode — lights up on new notifications or unread count increases while a tab is hidden, and clears immediately when you open the tab so muted/archived threads never leave a stuck dot. Also supports **Title count** and **Off** modes.
- **Lazy loading & RAM control:** each web app spawns its WebView2 controller on first click, switches tabs with zero reload, and can be unloaded from RAM anytime via **Unload inactive tabs**.
- **Native Windows notifications:** toasts work for every configured app; clicking a toast opens the popup straight to that app.
- **No system tray icon.**

This is an independent project, not affiliated with RustyFiles, Google, WhatsApp, or any listed web service.

## Requirements

- Windows 11
- [RustyFiles](https://github.com/gelenmedya/rustyfiles) with its Dock switched on
- The [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) (part of Windows 11)
- To build from source: [Rust](https://rustup.rs) (stable, MSVC) and the Visual Studio C++ Build Tools

## Build and run

The first build takes a few minutes.

```powershell
git clone https://github.com/AlanOuO0117/rusty-dock-hub.git
cd rusty-dock-hub
cargo build --release
.\target\release\rusty-dock-hub.exe
```

| Argument | What it does |
|---|---|
| (none) | Starts the program. If it runs already, opens or closes its panel. |
| `--calendar`, `--whatsapp` | Opens the panel on that app tab |
| `--settings` | Opens the panel directly on Settings |
| `--demo` | Starts with offline demo pages in separate data folders. Nothing is loaded from the network. End a running copy first. |
| `--quit` | Ends the running copy |
| `--diagnose-dock` | Prints config summary, Dock islands, look files, and calculated rectangles, then exits. In PowerShell add `\| Out-String` so the shell waits for output. |

Tests and lints:

```powershell
cargo test
cargo clippy --all-targets
```

If a page does not show, set `RUSTY_DOCK_HUB_LOG` to a file path before starting the program. It records where each web view navigates and whether loading succeeded, without URL query strings or fragments.

## Install and uninstall

For your user only; no administrator rights and no UAC prompt.

```powershell
cargo build --release
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1
```

This copies the program to `%LOCALAPPDATA%\rusty-dock-hub\rusty-dock-hub.exe`, adds **Rusty Dock Hub** to the Start menu, registers the task `Rusty Dock Hub instant start` (at your sign-in, no delay, also on battery, no time limit) and starts it. Run it again to update. `-NoStart` skips the start, `-WhatIf` only shows the steps.

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\uninstall.ps1
```

This quits the program and removes the task, the shortcut and `%LOCALAPPDATA%\rusty-dock-hub`, including WebView2 sign-in profiles. `-PurgeData` also deletes `%APPDATA%\rusty-dock-hub` (`config.json`).

## Privacy

Your web sessions stay 100% local inside per-user WebView2 profiles under `%LOCALAPPDATA%\rusty-dock-hub\webview2\<app-id>`, and your configuration stays local in `%APPDATA%\rusty-dock-hub\config.json`. Dock Hub has no server, no telemetry, and no API keys; pages communicate only with their own websites, and external links open in your default browser.

## Use

- Click any app on the bottom-left capsule to open the panel, switch tabs, or close the panel by clicking the active app again.
- The popup header includes dynamic app tabs (switching automatically to compact icons when needed), **Refresh**, **Settings (`⚙`)**, **Pin**, and **Close**. `Ctrl+Tab` cycles apps.
- Drag the top edge, right edge, or top-right corner of the popup to resize live (or choose presets / custom dimensions in Settings).
- Right-click the capsule to open any configured app, **Unload inactive tabs**, open **Settings…**, toggle **Pin**, **Refresh Dock Position**, or **Quit**.
- Capsule density can be set to **Auto** (icons + names for 1–2 apps when space allows, compact icons for 3+ apps), **Icons + Names**, or **Icons Only**.
- Unread badge mode can be set to **New activity** (default, clears immediately on open), **Title count**, or **Off**, plus per-app toggles.
- Esc and clicks outside the panel close it by default (both configurable in Settings, and paused while pinned, composing with an IME, or using a file picker).

## Where the capsule goes

1. Beside the left island, 8 dock units from it, at the island's height and corner radius.
2. With icons only, when configured as **Icons Only**, when **Auto** has 3+ apps, or when names do not fit beside the pinned apps.
3. Above the left island, if there is no room beside it.
4. At the bottom left of the work area, if RustyFiles is not running.

The pinned apps grow under the pointer. The room they grow into counts as taken, so the capsule never covers them.

## File map

- `Cargo.toml`: manifest (`rf-glass` pinned to RustyFiles, `windows`, `webview2-com`, `serde`, `serde_json`, `toml`)
- `src/main.rs`: entry point, single instance, CLI args, capsule & popup windows, live drag-resize handling, lazy WebView2 lifecycle, Settings IPC, context menu, `--diagnose-dock`
- `src/config.rs`: `%APPDATA%\rusty-dock-hub\config.json` schema, atomic save, validation/clamping, default migration
- `src/presets.rs`: built-in 1-click presets (Calendar, WhatsApp, Gmail, Outlook, Discord, Notion, ChatGPT, Claude, Gemini, YouTube Music, Spotify), host-based link routing, permission policy
- `src/unread.rs`: generic page-title unread parser and per-app unread badge state machine (`new_activity`, `title_count`, `off`)
- `src/dock.rs`: discovers RustyFiles Dock islands, places the capsule, follows hide/move/restart
- `src/look.rs`: reads `look.json`, RustyFiles' `settings.toml`, and system tone; colors, glass parameters, animation preference
- `src/glass.rs`: `rf-glass` HyperGlass backdrop, Direct2D / DirectWrite canvas, and 12 built-in vector icons
- `src/capsule.rs`: dynamic N-app capsule layout, density modes, and painting
- `src/popup.rs`: panel state, dynamic sizing & drag-resize clamping, motion, dynamic header tabs, and painting
- `src/webview.rs`: WebView2 child host with navigation filtering, title syncing, notifications, and dark/light scheme
- `src/toast.rs`: Windows toast notifications for all configured apps and click-to-open routing
- `src/site.rs`: shared URL host parsing, default browser launch, profile paths, injected script, and IPC schemas
- `src/calendar.rs`, `src/whatsapp.rs`: default Calendar and WhatsApp URLs, demo assets, and routing tests
- `ui/page.js`: lightweight injected script for web apps (keys, file picker detection, fade sync, scrollbars)
- `ui/settings.html`: offline HyperGlass Settings interface synced live with `look.json` and `config.json`
- `ui/calendar-demo.html`, `ui/whatsapp-demo.html`: offline pages for `--demo`
- `scripts/install.ps1`, `scripts/uninstall.ps1`: per-user install, Start menu shortcut, and logon task
- `LICENSE`: the MIT license

## License

[MIT](LICENSE)
