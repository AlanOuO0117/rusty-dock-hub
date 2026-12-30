# rusty-dock-hub

Google Calendar and WhatsApp, one click away in the bottom-left corner of Windows 11.

Rusty Dock Hub is a native Rust add-on for the Dock of [RustyFiles](https://github.com/gelenmedya/rustyfiles): a **HyperGlass** capsule beside the Start button, with a panel that rises above it.

- **The real sites:** live [Google Calendar](https://calendar.google.com) and [WhatsApp Web](https://web.whatsapp.com), each in a WebView2 tab of its own. There is nothing to set up beyond signing in.
- **One rising panel:** 900 x 650 logical px on both tabs, smaller where the screen is.
- **Native notifications:** Windows toasts; a click on one opens the panel on the right tab.
- **Unread dot:** the WhatsApp button shows when chats are waiting.
- **No system tray icon.**

This is an independent project, not affiliated with RustyFiles, Google or WhatsApp.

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
| `--calendar`, `--whatsapp` | Opens the panel on that tab |
| `--demo` | Starts with a made-up calendar page and a made-up WhatsApp page, in data folders of their own. Nothing is loaded from Google or WhatsApp. End a running copy first. |
| `--quit` | Ends the running copy |
| `--diagnose-dock` | Prints the Dock islands, the look files and the calculated rectangles, then exits. In PowerShell add `\| Out-String` so that the shell waits for the output. |

Tests and lints:

```powershell
cargo test
cargo clippy --all-targets
```

If a page does not show, set `RUSTY_DOCK_HUB_LOG` to a file path before starting the program. It records where each web view goes and whether loading worked, without the query part of addresses.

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

This quits the program and removes the task, the shortcut and `%LOCALAPPDATA%\rusty-dock-hub`, including both sign-ins. `-PurgeData` also deletes `%APPDATA%\rusty-dock-hub`, where earlier versions kept files.

## Sign in

- **Calendar:** open the tab and sign in to your Google account on Google's own page. The tab starts at Google's sign-in address, which goes straight on to the calendar once you are signed in.
- **WhatsApp:** open the tab and scan the code with your phone (WhatsApp > Linked devices).

The sign-ins stay after a restart.

Google refuses sign-in in some embedded browsers ("This browser or app may not be secure"). If it does here, Dock Hub cannot work around it.

## Privacy

Your Google Calendar and WhatsApp sessions stay 100% local, inside per-user WebView2 profiles under `%LOCALAPPDATA%\rusty-dock-hub\webview2\`, one folder per site. Dock Hub has no server, no telemetry and no API keys; the pages talk only to Google and WhatsApp, as they do in a browser. Uninstalling deletes both profiles.

## Use

- Click **Calendar** or **WhatsApp** on the capsule to open the panel, switch its tab, or close it with a click on the active tab.
- The header has the two tabs, **Refresh** (loads the tab's page anew, from its start page), **Pin** and **Close**. Ctrl+Tab switches tabs.
- Esc or a click elsewhere closes the panel, unless it is pinned. Esc goes to the page first while you are in a box or a dialog of it.
- Switching tabs only shows and hides; nothing is reloaded.
- The calendar is loaded shortly after the start. WhatsApp is loaded at the first opening of its tab, and from then on after each start too.
- Clicking a WhatsApp or Calendar notification opens the panel on that tab and passes the click to the page. The toasts are shown by Dock Hub, under the name **Dock Hub** in Windows' notification settings. Each site has its own notification switch: turn on desktop notifications in Google Calendar's settings, or it only shows alerts inside its page.
- A dot on the WhatsApp button says that there are unread chats, as long as its page is running.
- Links that leave the site (a Meet or Zoom link, a document, a link in a chat) open in your default browser. Google's sign-in pages stay in the panel.
- The panel stays while the file picker is open and while you type with an input method. To drag a file in from Explorer, pin the panel first.
- Both pages follow the panel's light or dark tone if their own theme setting is "device default".
- Notifications and pasting are allowed for both sites without a prompt, and microphone and camera for WhatsApp.
- Right-click the capsule for Open Calendar, Open WhatsApp, Toggle Pin, Refresh Dock Position and Quit.

## Where the capsule goes

1. Beside the left island, 8 dock units from it, at the island's height and corner radius.
2. With icons only, if the names do not fit.
3. Above the left island, if the icons do not fit either.
4. At the bottom left of the work area, if RustyFiles is not running.

The pinned apps grow under the pointer. The room they grow into counts as taken, so the capsule never covers them.

To make room beside Start, hide the Dock's search in RustyFiles (Settings > Dock). If you have dragged the left island to a width of your own, double-click its right edge as well: RustyFiles keeps a custom width even without the search.

## File map

- `Cargo.toml`: manifest. `rf-glass` is pinned to a RustyFiles commit; Win32, Direct2D and DirectComposition come from `windows`.
- `src/main.rs`: entry point, single instance, command line, both windows and their messages, the two pages' life, the menu, `--diagnose-dock`
- `src/dock.rs`: finds the Dock's islands, places the capsule, follows the Dock as it hides, moves and restarts
- `src/look.rs`: reads `look.json`, RustyFiles' `settings.toml` and the system's tone; colours, glass values, motion setting
- `src/glass.rs`: a window's `rf-glass` backdrop and the Direct2D / DirectWrite picture in front of it, with the two icons
- `src/capsule.rs`: the capsule's buttons, widths and painting
- `src/popup.rs`: the panel's state (tab, pin, dismiss), place and motion, which web view is shown; paints the header
- `src/webview.rs`: a WebView2 under the header
- `src/toast.rs`: the pages' notifications as Windows toasts, and what a click on one does
- `src/site.rs`: what both web views share: where links go, data folders, the messages a page may send
- `src/calendar.rs`: Google Calendar's address, the sign-in hosts that stay in the panel, its permissions
- `src/whatsapp.rs`: WhatsApp's address, links and permissions, and the unread count
- `ui/page.js`: the small script run in both pages: keys, file picker, fading, scrollbars
- `ui/calendar-demo.html`, `ui/whatsapp-demo.html`: the made-up pages of `--demo`
- `scripts/install.ps1`, `scripts/uninstall.ps1`: per-user install, Start menu shortcut and logon task
- `LICENSE`: the MIT license

## Limits

- Both pages belong to their sites: a change there can affect links, sign-in or how Esc behaves.
- A link that opens an empty window first and fills it afterwards does nothing.
- The main monitor and a Dock at the bottom or the top only, like other RustyFiles add-ons.
- The Dock publishes no position for add-ons. Its islands are recognised by their windows' class and shape, so a RustyFiles update can break this. `--diagnose-dock` shows what is found.
- The panel's wash is denser than that of RustyFiles' Start panel (black at 56 % instead of 28 %), which keeps its small text at a contrast of 4.5:1 or more over a white window. A test checks this with the real glass.

## License

[MIT](LICENSE)
