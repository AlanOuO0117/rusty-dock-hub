//! Dock Hub: Calendar and WhatsApp beside the RustyFiles Start button. An add-on: a program of its own, with no tray icon.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod calendar;
mod capsule;
mod dock;
mod glass;
// (`look::css` told the old calendar page its colours; the live pages only take the tone)
#[allow(dead_code)]
mod look;
mod popup;
mod site;
mod toast;
mod webview;
mod whatsapp;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use rf_glass::GlassState;
use serde_json::json;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL, VK_ESCAPE, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HSTRING, PCWSTR, Result, w};

use capsule::Buttons;
use dock::{Anchor, Dock, Screen, Slot, Spot, Tracker, height, width};
use glass::{Canvas, Fonts, Glass};
use look::{Look, Reader, Stamp};
use popup::{Change, Content, Hold, Motion, Part, State, Tab, Whose};
use site::{Message, Route};
use webview::Host;

const CAPSULE_CLASS: PCWSTR = w!("RustyDockHub.Capsule");
const POPUP_CLASS: PCWSTR = w!("RustyDockHub.Popup");
const MUTEX: PCWSTR = w!(r"Local\rusty-dock-hub-singleton");

/// The Dock's windows have moved, shown or hidden.
const WM_DOCK: u32 = WM_APP + 1;
/// A mouse button went down somewhere; the parameters are the point.
const WM_PRESSED: u32 = WM_APP + 2;
/// The panel is not the active window any more.
const WM_INACTIVE: u32 = WM_APP + 3;
/// A `Command`, from the menu or from a second start of the program.
const WM_DO: u32 = WM_APP + 4;
/// A page has said something: see `FROM_PAGES`.
const WM_MAIL: u32 = WM_APP + 5;
/// A web view is made, or could not be: see `MADE`. The parameter is the tab's index.
const WM_MADE: u32 = WM_APP + 6;
/// A web view's browser has gone away, or its first page could not be loaded. The parameter is the tab's index.
const WM_LOST: u32 = WM_APP + 7;
/// The panel has the keyboard: the page wants it.
const WM_FOCUS: u32 = WM_APP + 8;
/// WhatsApp's title has changed; the parameter is the number of unread chats.
const WM_UNREAD: u32 = WM_APP + 9;
/// A toast has been clicked; the parameter is its number.
const WM_TOAST: u32 = WM_APP + 10;
/// A page wants to be seen; the parameter is the tab's index.
const WM_SUMMON: u32 = WM_APP + 11;

/// For so long after a notification has opened the panel, another window coming to the front does not close it: Windows is
/// still putting the toast away and may give the front back to the window that had it.
const SETTLING: Duration = Duration::from_millis(800);

const TICK: usize = 1;
/// The Dock is moving: look again soon.
const FOLLOW: usize = 2;
/// The glass has been asked for and has not drawn yet.
const GLASS: usize = 3;
const MOTION: usize = 4;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Command {
    Toggle = 1,
    Calendar,
    WhatsApp,
    Pin,
    Refresh,
    Quit,
}

impl Command {
    fn from(n: usize) -> Option<Command> {
        [Command::Toggle, Command::Calendar, Command::WhatsApp, Command::Pin, Command::Refresh, Command::Quit].into_iter().find(|c| *c as usize == n)
    }

    fn of_args(args: impl Iterator<Item = String>) -> Option<Command> {
        args.filter_map(|a| match a.as_str() {
            "--calendar" => Some(Command::Calendar),
            "--whatsapp" => Some(Command::WhatsApp),
            "--quit" => Some(Command::Quit),
            _ => None,
        })
        .last()
    }
}

/// One of the two windows: its glass, its picture, and what of it is on the screen.
struct Pane {
    hwnd: HWND,
    glass: Glass,
    canvas: Option<Canvas>,
    rect: RECT,
    /// Whether the last picture was drawn for a running glass; `None` when it has to be drawn again.
    painted: Option<bool>,
}

impl Pane {
    fn new(hwnd: HWND) -> Pane {
        Pane { hwnd, glass: Glass::new(hwnd), canvas: None, rect: RECT::default(), painted: None }
    }

    fn size(&self) -> (u32, u32) {
        (width(&self.rect).max(1) as u32, height(&self.rect).max(1) as u32)
    }

    fn canvas(&mut self, other: &Pane) -> Option<&mut Canvas> {
        if self.canvas.is_none() {
            self.canvas = Canvas::new(self.hwnd, other.canvas.as_ref()).ok();
        }
        self.canvas.as_mut()
    }

    /// Takes the outcome of a painting. The graphics device can go away: the next one is drawn by a new one.
    fn drawn(&mut self, result: Result<()>, running: bool) {
        self.painted = result.is_ok().then_some(running);
        if result.is_err() {
            self.canvas = None;
        }
    }

    fn forget_canvas(&mut self) {
        self.canvas = None;
        self.painted = None;
    }
}

/// A tab's page, in a web view of its own. The calendar's is made soon after the start, WhatsApp's when it is wanted
/// (`whatsapp::wanted`); both stay.
#[derive(Default)]
struct Page {
    host: Option<Host>,
    starting: bool,
    /// The page has loaded and listens.
    ready: bool,
    /// An input method is composing in it.
    composing: bool,
    /// Its file picker is open.
    picking: bool,
    failures: u32,
    /// Not before then, after a failure.
    again: Option<Instant>,
}

struct App {
    capsule: Pane,
    popup: Pane,
    reader: Reader,
    stamp: Stamp,
    look: Look,
    /// The glass failed: plain fills until the look changes or the user asks for a refresh.
    no_glass: bool,
    /// The light glass with dark text.
    light: bool,
    named: Buttons,

    screen: Screen,
    tracker: Tracker,
    /// The Dock process whose windows are watched.
    hook: Option<(u32, HWINEVENTHOOK)>,
    slot: Option<Slot>,
    shown: bool,
    pointer: bool,
    hover: Option<Tab>,
    pressed: Option<Tab>,

    state: State,
    motion: Motion,
    /// The panel is up but waits for its glass since then.
    waiting: Option<Instant>,
    /// Where the panel rests when it is open.
    rest: RECT,
    part_hover: Option<Part>,
    part_pressed: Option<Part>,
    /// The window that had the keyboard before the panel.
    before: HWND,
    mouse: Option<HHOOK>,
    webview: Option<String>,
    /// By `Tab::index`.
    pages: [Page; 2],
    demo: bool,
    /// The WhatsApp tab has been opened since the start.
    asked_whatsapp: bool,
    /// WhatsApp had been opened on this PC before the start.
    used_whatsapp: bool,
    unread: u32,
    /// Until then another window coming to the front leaves the panel: see `SETTLING`.
    settling: Option<Instant>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static MADE: RefCell<[Option<Result<Host>>; 2]> = const { RefCell::new([None, None]) };
}

/// It waits here because a page can speak while the app is at work.
static FROM_PAGES: Mutex<VecDeque<(Tab, String)>> = Mutex::new(VecDeque::new());

fn put<T>(mail: &Mutex<VecDeque<T>>, item: T) {
    mail.lock().unwrap_or_else(|p| p.into_inner()).push_back(item);
    post(WM_MAIL, 0, 0);
}

fn next<T>(mail: &Mutex<VecDeque<T>>) -> Option<T> {
    mail.lock().unwrap_or_else(|p| p.into_inner()).pop_front()
}

/// The capsule's window, for the hooks.
static CAPSULE: AtomicIsize = AtomicIsize::new(0);
static DOCK_PENDING: AtomicBool = AtomicBool::new(false);

/// Runs `f` on the app. A message that arrives while the app is at work is left out: the next tick looks at everything again.
fn with<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

fn post(msg: u32, wp: usize, lp: isize) {
    let _ = unsafe { PostMessageW(Some(HWND(CAPSULE.load(Ordering::Relaxed) as _)), msg, WPARAM(wp), LPARAM(lp)) };
}

fn main() -> Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        if std::env::args().any(|a| a == "--diagnose-dock") {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
            let _ = std::io::stdout().write_all(diagnose().as_bytes());
            return Ok(());
        }
        let command = Command::of_args(std::env::args().skip(1));
        // (held until the process ends)
        let _mutex = CreateMutexW(None, false, MUTEX)?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            tell_running(command.unwrap_or(Command::Toggle));
            return Ok(());
        }
        if command == Some(Command::Quit) {
            return Ok(());
        }
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        toast::register();
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW { lpfnWndProc: Some(capsule_proc), hInstance: instance, lpszClassName: CAPSULE_CLASS, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
        RegisterClassW(&class);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(popup_proc), lpszClassName: POPUP_CLASS, ..class });
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let capsule = CreateWindowExW(ex | WS_EX_NOACTIVATE, CAPSULE_CLASS, w!("Dock Hub"), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance), None)?;
        // (the panel is an ordinary window that takes the keyboard. It must not have WS_CLIPCHILDREN: that cuts the glass out where the
        // web view is, and the windows behind would show through it unblurred)
        let popup = CreateWindowExW(ex, POPUP_CLASS, w!("Dock Hub"), WS_POPUP, 0, 0, 1, 1, Some(capsule), None, Some(instance), None)?;
        CAPSULE.store(capsule.0 as isize, Ordering::Relaxed);

        let Some(screen) = dock::screen() else { return Err(Error::from_thread()) };
        let mut reader = Reader::default();
        let stamp = look::stamp();
        let look = reader.read(stamp);
        let named = Buttons::named(&Fonts::new()?, &look);
        let demo = std::env::args().any(|a| a == "--demo");
        let used_whatsapp = site::data_dir("whatsapp", false).is_some_and(|d| d.exists());
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                capsule: Pane::new(capsule),
                popup: Pane::new(popup),
                light: !look.dark,
                reader,
                stamp,
                look,
                no_glass: false,
                named,
                screen,
                tracker: Tracker::default(),
                hook: None,
                slot: None,
                shown: false,
                pointer: false,
                hover: None,
                pressed: None,
                state: State::default(),
                motion: Motion::shut(Instant::now()),
                waiting: None,
                rest: RECT::default(),
                part_hover: None,
                part_pressed: None,
                before: HWND::default(),
                mouse: None,
                webview: webview_version(),
                pages: Default::default(),
                demo,
                asked_whatsapp: false,
                used_whatsapp,
                unread: 0,
                settling: None,
            });
        });
        with(App::follow);
        SetTimer(Some(capsule), TICK, 500, None);
        if let Some(c) = command {
            post(WM_DO, c as usize, 0);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

/// Gives a command to the copy that runs already. This process was started by the user, so it may hand on the right to come forward.
fn tell_running(command: Command) {
    for _ in 0..40 {
        if let Ok(h) = unsafe { FindWindowW(CAPSULE_CLASS, None) } {
            unsafe {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let _ = PostMessageW(Some(h), WM_DO, WPARAM(command as usize), LPARAM(0));
            }
            return;
        }
        // (it has only just been started)
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl App {
    // ---- The Dock and the capsule

    /// Looks at the Dock again and puts the capsule where it belongs.
    fn follow(&mut self) {
        let Some(screen) = dock::screen() else { return };
        self.screen = screen;
        let found = dock::find(&screen);
        let anchor = self.tracker.step(found, |h| dock::fate(h, &screen), Instant::now());
        self.watch();
        let full = self.named.width();
        let slot = match &anchor {
            Anchor::Dock(d) => Some(dock::place(d, &screen, full, capsule::COMPACT_WIDTH)),
            Anchor::Free if !fullscreen(&screen) => Some(dock::place_free(&screen, full)),
            _ => None,
        };
        let Some(slot) = slot else {
            // A Dock that hides itself does not take the capsule from under the pointer, nor the panel from its user.
            if !self.pointer && !self.state.open && self.motion.done() {
                self.hide_capsule();
            }
            return;
        };
        let moved = self.slot.is_some_and(|old| old.rect != slot.rect);
        let backdrop = match &anchor {
            Anchor::Dock(d) if d.shares_background(&slot.rect) => d.backdrop.map(|b| b.0),
            _ => None,
        };
        self.show_capsule(slot, backdrop);
        unsafe {
            // An island that grows changes its shape without an event: look again until it rests.
            if moved {
                SetTimer(Some(self.capsule.hwnd), FOLLOW, 33, None);
            } else {
                let _ = KillTimer(Some(self.capsule.hwnd), FOLLOW);
            }
        }
        if self.state.open {
            self.place_popup();
        }
    }

    /// Hears at once when the Dock shows, hides or moves; the tick is the net under it.
    fn watch(&mut self) {
        let pid = self.tracker.dock().map(|d| d.left.pid);
        if self.hook.map(|h| h.0) == pid {
            return;
        }
        unsafe {
            if let Some((_, h)) = self.hook.take() {
                let _ = UnhookWinEvent(h);
            }
            if let Some(pid) = pid {
                self.hook = Some((pid, SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_LOCATIONCHANGE, None, Some(dock_moved), pid, 0, WINEVENT_OUTOFCONTEXT)));
            }
        }
    }

    fn hide_capsule(&mut self) {
        if self.shown {
            let _ = unsafe { ShowWindow(self.capsule.hwnd, SW_HIDE) };
            self.shown = false;
            self.hover = None;
            self.pressed = None;
        }
        self.slot = None;
    }

    fn show_capsule(&mut self, slot: Slot, backdrop: Option<isize>) {
        let old = self.slot.replace(slot);
        let r = slot.rect;
        let sized = old.is_none_or(|o| (width(&o.rect), height(&o.rect), o.compact) != (width(&r), height(&r), slot.compact));
        unsafe {
            if self.capsule.rect != r || !self.shown {
                self.capsule.rect = r;
                let _ = SetWindowPos(self.capsule.hwnd, Some(HWND_TOPMOST), r.left, r.top, width(&r), height(&r), SWP_NOACTIVATE);
            } else if backdrop.is_some_and(|b| is_above(HWND(b as _), self.capsule.hwnd)) {
                let _ = SetWindowPos(self.capsule.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        if sized || self.capsule.painted.is_none() {
            self.cut_capsule();
            self.paint_capsule();
        }
        // On the Dock's one bar the capsule has no glass of its own, like the islands.
        self.capsule.glass.set_opacity(if backdrop.is_some() { 0.0 } else { 1.0 });
        if !self.shown {
            let _ = unsafe { ShowWindow(self.capsule.hwnd, SW_SHOWNOACTIVATE) };
            self.capsule.glass.shown();
            self.shown = true;
        }
    }

    fn plain(&self) -> bool {
        self.look.solid || self.no_glass
    }

    fn cut_capsule(&mut self) {
        if self.plain() {
            return self.capsule.glass.remove();
        }
        let radius = self.look.radius_px(height(&self.capsule.rect) as f32);
        self.capsule.glass.cut(!self.light, radius, self.look.glass);
        self.await_glass();
    }

    fn await_glass(&self) {
        unsafe { SetTimer(Some(self.capsule.hwnd), GLASS, 30, None) };
    }

    fn paint_capsule(&mut self) {
        let Some(slot) = self.slot else { return };
        let running = self.capsule.glass.running();
        let palette = self.look.capsule(!self.light);
        let face = capsule::Face {
            buttons: if slot.compact { Buttons::COMPACT } else { self.named },
            look: &self.look,
            palette,
            fill: (!running).then_some(palette.solid),
            hover: self.hover,
            pressed: self.pressed,
            active: self.state.open.then_some(self.state.tab),
            unread: self.unread,
        };
        let size = self.capsule.size();
        let Some(canvas) = self.capsule.canvas(&self.popup) else { return };
        let result = capsule::paint(canvas, size, &face);
        let lost = result.is_err();
        self.capsule.drawn(result, running);
        if lost {
            // (they share the device)
            self.popup.forget_canvas();
        }
    }

    /// Draws again what was drawn for a glass that has come or gone since, until every glass has settled.
    fn glass_frame(&mut self) {
        let states = [self.capsule.glass.state(), self.popup.glass.state()];
        if states.iter().any(|s| matches!(s, GlassState::Failed(_))) && !self.no_glass {
            self.no_glass = true;
            self.cut_capsule();
            self.popup.glass.remove();
        }
        if self.shown && self.capsule.painted != Some(self.capsule.glass.running()) {
            self.paint_capsule();
        }
        if self.state.open && self.popup.painted != Some(self.popup.glass.running()) {
            self.paint_popup();
        }
        if !states.contains(&GlassState::Starting) {
            let _ = unsafe { KillTimer(Some(self.capsule.hwnd), GLASS) };
        }
    }

    fn tick(&mut self) {
        let stamp = look::stamp();
        if stamp != self.stamp {
            self.stamp = stamp;
            self.read_look();
        }
        if self.look.adaptive
            && self.shown
            && let Some(luma) = self.capsule.glass.luma()
        {
            let light = wants_light(self.light, luma);
            if light != self.light {
                self.light = light;
                self.repaint_all();
            }
        }
        self.glass_frame();
        self.follow();
        // (made ahead of the first click, which would have to wait for it)
        if self.shown {
            self.popup.canvas(&self.capsule);
            self.make_page(Tab::Calendar);
            self.make_page(Tab::WhatsApp);
        }
        if self.state.open && self.popup.painted.is_none() {
            self.paint_popup();
        }
    }

    fn read_look(&mut self) {
        self.look = self.reader.read(self.stamp);
        self.light = !self.look.dark;
        self.no_glass = false;
        if let Ok(fonts) = Fonts::new() {
            self.named = Buttons::named(&fonts, &self.look);
        }
        self.repaint_all();
    }

    fn repaint_all(&mut self) {
        self.capsule.painted = None;
        if self.state.open {
            self.cut_popup();
            self.paint_popup();
        }
    }

    fn set_hover(&mut self, tab: Option<Tab>) {
        if tab != self.hover {
            self.hover = tab;
            self.paint_capsule();
        }
    }

    fn capsule_button(&self, x: i32) -> Option<Tab> {
        let slot = self.slot?;
        let buttons = if slot.compact { Buttons::COMPACT } else { self.named };
        Some(buttons.at(x as f32 / slot.unit))
    }

    // ---- The panel

    fn act(&mut self, change: Change) {
        if change != Change::None {
            site::log(|| format!("panel {change:?}, tab {:?}", self.state.tab));
        }
        match change {
            Change::None => {}
            Change::Open => self.open_popup(),
            Change::Redraw => {
                self.visit();
                self.place_page();
                self.paint_popup();
                self.focus_page();
            }
            Change::Close => self.close_popup(),
        }
        self.paint_capsule();
        self.sync_mouse();
    }

    fn place_popup(&mut self) {
        let apps = self.tracker.dock().and_then(|d| d.next).map(|n| n.glass);
        let at_top = self.tracker.dock().is_some_and(|d| d.at_top);
        let rest = popup::place(&self.capsule.rect, apps.as_ref(), &self.screen, at_top);
        if rest != self.rest {
            let sized = (width(&rest), height(&rest)) != (width(&self.rest), height(&self.rest));
            self.rest = rest;
            self.move_popup();
            if sized {
                self.place_page();
                self.cut_popup();
                self.paint_popup();
            }
        }
    }

    /// Puts the panel where its motion has it.
    fn move_popup(&mut self) {
        let up = !self.tracker.dock().is_some_and(|d| d.at_top);
        let offset = self.motion.offset(self.screen.scale) * if up { 1 } else { -1 };
        let r = RECT { top: self.rest.top + offset, bottom: self.rest.bottom + offset, ..self.rest };
        if r != self.popup.rect {
            self.popup.rect = r;
            let _ = unsafe { SetWindowPos(self.popup.hwnd, Some(HWND_TOPMOST), r.left, r.top, width(&r), height(&r), SWP_NOACTIVATE) };
        }
        let shown = self.motion.shown();
        self.popup.glass.set_opacity(shown);
        if let Some(c) = &self.popup.canvas {
            let _ = c.set_opacity(shown);
        }
    }

    // ---- The pages in the panel

    /// The open panel shows a tab: its web view is made now if there is none, also after it has given up.
    fn visit(&mut self) {
        let tab = self.state.tab;
        self.asked_whatsapp |= tab == Tab::WhatsApp;
        let p = &mut self.pages[tab.index()];
        if p.host.is_none() && !p.starting {
            (p.failures, p.again) = (0, None);
            self.make_page(tab);
        }
    }

    /// Makes a tab's web view if it is wanted, or makes it again some time after it failed.
    fn make_page(&mut self, tab: Tab) {
        if tab == Tab::WhatsApp && !whatsapp::wanted(self.asked_whatsapp, self.used_whatsapp, self.demo) {
            return;
        }
        let i = tab.index();
        let p = &self.pages[i];
        if p.host.is_some() || p.starting || p.failures > 5 || p.again.is_some_and(|t| Instant::now() < t) || self.webview.is_none() {
            return;
        }
        let (name, url, demo): (&str, &str, &str) = match tab {
            Tab::Calendar => ("calendar", calendar::URL, calendar::DEMO),
            Tab::WhatsApp => ("whatsapp", whatsapp::URL, whatsapp::DEMO),
        };
        let lost = move || post(WM_LOST, i, 0);
        let mut events = webview::Events::new(Box::new(move |m| put(&FROM_PAGES, (tab, m))), Box::new(lost));
        events.own = Some(Box::new(move |url| match tab {
            Tab::Calendar => calendar::route(url) == Route::Inside,
            Tab::WhatsApp => whatsapp::route(url) == Route::Inside,
        }));
        match tab {
            Tab::Calendar => {
                events.leave = Some(links(calendar::route));
                events.window = Some(windows(calendar::route, calendar::is_app, tab));
                events.allow = Some(Box::new(calendar::permission));
            }
            Tab::WhatsApp => {
                events.leave = Some(links(whatsapp::route));
                events.window = Some(windows(whatsapp::new_window, whatsapp::is_app, tab));
                events.allow = Some(Box::new(whatsapp::permission));
                events.title = Some(Box::new(|title| post(WM_UNREAD, whatsapp::unread(&title) as usize, 0)));
            }
        }
        events.notify = Some(Box::new(move |notification| {
            let shown = toast::show(tab, notification, |id| post(WM_TOAST, id as usize, 0));
            site::log(|| format!("{tab:?} notification, toast {}", if shown.is_ok() { "shown" } else { "failed" }));
            shown.is_ok()
        }));
        events.failed = Some(Box::new(lost));
        let load = if self.demo { webview::Load::Html(demo) } else { webview::Load::Url(url) };
        let options = webview::Options { load, script: Some(site::SCRIPT), menus: true, zoom: 1.0 };
        let Some(data) = site::data_dir(name, self.demo) else { return };
        let done = move |made| {
            MADE.with(|m| m.borrow_mut()[i] = Some(made));
            post(WM_MADE, i, 0);
        };
        self.pages[i].starting = true;
        if webview::start(self.popup.hwnd, &data, &self.look.locale, options, events, done).is_err() {
            self.page_lost(tab);
        }
    }

    fn page_made(&mut self, tab: Tab, made: Result<Host>) {
        self.pages[tab.index()].starting = false;
        match made {
            Ok(host) => {
                host.scheme(!self.light);
                site::log(|| format!("{tab:?} web view made"));
                self.pages[tab.index()].host = Some(host);
            }
            Err(_) => self.page_lost(tab),
        }
    }

    fn page_lost(&mut self, tab: Tab) {
        site::log(|| format!("{tab:?} page lost"));
        let failures = self.pages[tab.index()].failures + 1;
        self.pages[tab.index()] = Page { failures, again: Some(Instant::now() + Duration::from_secs(2 << failures.min(6))), ..Page::default() };
        if tab == Tab::WhatsApp {
            self.set_unread(0);
        }
        if self.state.open {
            self.paint_popup();
            self.focus_page();
        }
    }

    /// The header's refresh button: the tab's web view is made anew, which also leads it back to its start page.
    fn reload(&mut self) {
        let tab = self.state.tab;
        self.pages[tab.index()] = Page::default();
        if tab == Tab::WhatsApp {
            self.set_unread(0);
        }
        self.make_page(tab);
        self.paint_popup();
        self.focus_page();
    }

    /// A document has loaded in a tab's page.
    fn page_ready(&mut self, tab: Tab) {
        let p = &mut self.pages[tab.index()];
        site::log(|| format!("{tab:?} ready, host {}", p.host.is_some()));
        if p.host.is_none() {
            return;
        }
        (p.ready, p.composing, p.picking) = (true, false, false);
        // (a page starts out visible)
        self.tell(tab, &fade_to(self.state.open, 0));
        self.place_page();
        if self.state.open && self.state.tab == tab {
            self.paint_popup();
            self.focus_page();
        }
    }

    /// Shows the page of the tab the panel has open, and hides the other one.
    fn place_page(&self) {
        for tab in Tab::ALL {
            let p = &self.pages[tab.index()];
            if let Some(h) = &p.host {
                h.place(popup::page(self.popup.size(), self.screen.scale), popup::visible(tab, self.state, !self.motion.done(), p.ready));
            }
        }
    }

    /// The pages fade themselves, in step with the panel: the panel's own opacity does not reach a child window.
    fn reveal_page(&self, show: bool, ms: u32) {
        for tab in Tab::ALL {
            self.tell(tab, &fade_to(show, ms));
        }
    }

    fn tell(&self, tab: Tab, text: &str) {
        let p = &self.pages[tab.index()];
        if let Some(h) = p.host.as_ref().filter(|_| p.ready) {
            h.tell(text);
        }
    }

    /// The pages follow the panel's tone by `prefers-color-scheme`.
    fn tell_look(&self) {
        for h in self.pages.iter().filter_map(|p| p.host.as_ref()) {
            h.scheme(!self.light);
        }
    }

    /// The keyboard goes to the tab's page, or to the panel itself (for Esc) where there is none.
    fn focus_page(&self) {
        if unsafe { GetForegroundWindow() } != self.popup.hwnd {
            return;
        }
        match self.pages[self.state.tab.index()].host.as_ref().filter(|h| h.shown()) {
            Some(h) => h.focus(),
            None => {
                let _ = unsafe { SetFocus(Some(self.popup.hwnd)) };
            }
        }
    }

    /// Esc from the panel or a page.
    fn escape(&mut self) {
        let change = self.state.dismiss();
        self.act(change);
    }

    fn next_tab(&mut self) {
        let change = self.state.show(self.state.tab.other());
        self.act(change);
    }

    /// One message of the script in a page.
    fn page_says(&mut self, tab: Tab, message: Message) {
        site::log(|| format!("{tab:?} says {message:?}"));
        match message {
            Message::Ready => self.page_ready(tab),
            Message::Escape => self.escape(),
            Message::NextTab => self.next_tab(),
            Message::Composing { on } => self.pages[tab.index()].composing = on,
            Message::Picking { on } => self.pages[tab.index()].picking = on,
            // (a page can bring up its own tab only)
            Message::OpenTab { tab: wanted } if wanted == tab => self.summon(tab),
            Message::OpenTab { .. } => {}
        }
    }

    /// A notification has been clicked: the panel opens on its tab and comes to the front, also from being hidden.
    fn summon(&mut self, tab: Tab) {
        site::log(|| format!("{tab:?} summoned"));
        self.settling = Some(Instant::now() + SETTLING);
        self.run(match tab {
            Tab::Calendar => Command::Calendar,
            Tab::WhatsApp => Command::WhatsApp,
        });
        // (it is topmost, so it is seen even where Windows does not let it take the keyboard)
        let _ = unsafe { SetForegroundWindow(self.popup.hwnd) };
        self.focus_page();
    }

    /// What the pages are busy with that keeps the panel.
    fn hold(&self) -> Hold {
        Hold { composing: self.pages[self.state.tab.index()].composing, picking: self.pages.iter().any(|p| p.picking) }
    }

    fn set_unread(&mut self, unread: u32) {
        if unread != self.unread {
            self.unread = unread;
            self.paint_capsule();
        }
    }

    fn cut_popup(&mut self) {
        if self.plain() {
            return self.popup.glass.remove();
        }
        self.popup.glass.cut(!self.light, popup::RADIUS * self.screen.scale, self.look.glass);
        self.popup.glass.set_opacity(self.motion.shown());
        self.await_glass();
    }

    /// What is under the header of the panel.
    fn content(&self) -> Content<'static> {
        let page = &self.pages[self.state.tab.index()];
        let failed = page.failures > 0 && !page.starting;
        match self.state.tab {
            _ if page.ready => Content::Page,
            _ if self.webview.is_none() => Content::Note("Dock Hub needs the Microsoft Edge WebView2 Runtime, which is not installed on this PC."),
            Tab::Calendar if failed => Content::Note("Google Calendar could not be opened. Check the connection, then press Refresh."),
            Tab::Calendar => Content::Note("Opening your calendar\u{2026}"),
            Tab::WhatsApp if failed => Content::Note("WhatsApp could not be opened. Check the connection, then press Refresh."),
            Tab::WhatsApp => Content::Note("Opening WhatsApp\u{2026}"),
        }
    }

    fn paint_popup(&mut self) {
        let running = self.popup.glass.running();
        let palette = self.look.panel(!self.light);
        let face = popup::Face {
            state: self.state,
            look: &self.look,
            palette,
            ground: if running { palette.wash } else { palette.solid },
            scale: self.screen.scale,
            hover: self.part_hover,
            pressed: self.part_pressed,
            content: self.content(),
        };
        let size = self.popup.size();
        let Some(canvas) = self.popup.canvas(&self.capsule) else { return };
        let result = popup::paint(canvas, size, &face);
        let lost = result.is_err();
        self.popup.drawn(result, running);
        if lost {
            self.capsule.forget_canvas();
        }
        self.tell_look();
        let _ = unsafe { SetWindowTextW(self.popup.hwnd, &HSTRING::from(capsule::name(self.state.tab))) };
    }

    fn open_popup(&mut self) {
        self.visit();
        self.part_hover = None;
        self.part_pressed = None;
        let front = unsafe { GetForegroundWindow() };
        if !is_ours(front) {
            self.before = front;
        }
        self.place_popup();
        self.cut_popup();
        self.move_popup();
        self.paint_popup();
        self.move_popup();
        self.motion.turn(true, Instant::now());
        self.place_page();
        unsafe {
            let _ = ShowWindow(self.popup.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.popup.hwnd);
        }
        self.popup.glass.shown();
        if self.look.animated() && unsafe { SetTimer(Some(self.popup.hwnd), MOTION, 16, None) } != 0 {
            self.waiting = Some(Instant::now());
        } else {
            self.motion.finish();
            self.move_popup();
            self.reveal_page(true, 0);
            self.popup_rests();
        }
    }

    fn close_popup(&mut self) {
        self.waiting = None;
        self.motion.turn(false, Instant::now());
        self.reveal_page(false, if self.look.animated() { popup::CLOSING as u32 } else { 0 });
        for p in &mut self.pages {
            (p.composing, p.picking) = (false, false);
        }
        unsafe {
            // The keyboard goes back to the window that had it, unless the user has given it to another one meanwhile.
            if GetForegroundWindow() == self.popup.hwnd && IsWindow(Some(self.before)).as_bool() {
                let _ = SetForegroundWindow(self.before);
            }
            if !self.look.animated() || SetTimer(Some(self.popup.hwnd), MOTION, 16, None) == 0 {
                self.motion.finish();
                self.popup_closed();
            }
        }
    }

    fn popup_closed(&mut self) {
        let _ = unsafe { ShowWindow(self.popup.hwnd, SW_HIDE) };
        self.place_page();
        self.move_popup();
        // (a Dock that hid itself meanwhile takes the capsule along now)
        self.follow();
    }

    /// The panel has arrived.
    fn popup_rests(&self) {
        for h in self.pages.iter().filter_map(|p| p.host.as_ref()) {
            h.moved();
        }
    }

    fn motion_frame(&mut self) {
        let now = Instant::now();
        if let Some(since) = self.waiting {
            if !self.plain() && !self.popup.glass.running() && since.elapsed() < popup::GLASS_WAIT {
                return;
            }
            self.waiting = None;
            if self.popup.painted != Some(self.popup.glass.running()) {
                self.paint_popup();
            }
            self.motion.turn(true, now);
            self.reveal_page(true, popup::OPENING as u32);
        }
        self.motion.step(now);
        self.move_popup();
        if self.motion.done() {
            let _ = unsafe { KillTimer(Some(self.popup.hwnd), MOTION) };
            if self.state.open {
                self.popup_rests();
            } else {
                self.popup_closed();
            }
        }
    }

    /// The Dock's windows never become active, so a click on them takes nothing from the panel: while the panel closes at a click
    /// elsewhere, every press of a mouse button is looked at.
    fn sync_mouse(&mut self) {
        let wanted = self.state.open && !self.state.pinned;
        if wanted == self.mouse.is_some() {
            return;
        }
        unsafe {
            if let Some(h) = self.mouse.take() {
                let _ = UnhookWindowsHookEx(h);
            }
            if wanted {
                let module = GetModuleHandleW(None).ok().map(HINSTANCE::from);
                self.mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_pressed), module, 0).ok();
            }
        }
    }

    fn part_at(&self, x: i32, y: i32) -> Option<Part> {
        let s = self.screen.scale;
        popup::part_at(x as f32 / s, y as f32 / s, self.popup.size().0 as f32 / s)
    }

    fn part_moved(&mut self, part: Option<Part>) {
        if part != self.part_hover {
            self.part_hover = part;
            self.paint_popup();
        }
    }

    fn part_clicked(&mut self, part: Part) {
        let change = match part {
            Part::Tab(tab) => self.state.show(tab),
            Part::Refresh => return self.reload(),
            Part::Pin => self.state.toggle_pin(),
            Part::Close => self.state.close(),
        };
        self.act(change);
    }

    fn run(&mut self, command: Command) {
        let change = match command {
            Command::Toggle => self.state.press(self.state.tab),
            Command::Calendar => self.state.show(Tab::Calendar),
            Command::WhatsApp => self.state.show(Tab::WhatsApp),
            Command::Pin => self.state.toggle_pin(),
            Command::Refresh => {
                self.tracker = Tracker::default();
                self.capsule.forget_canvas();
                self.popup.forget_canvas();
                self.stamp = look::stamp();
                self.read_look();
                self.follow();
                return;
            }
            Command::Quit => return,
        };
        // (a second start while the Dock hides: the panel needs the capsule's place)
        if change == Change::Open && self.slot.is_none() {
            let full = self.named.width();
            let slot = match self.tracker.dock() {
                Some(d) => dock::place(d, &self.screen, full, capsule::COMPACT_WIDTH),
                None => dock::place_free(&self.screen, full),
            };
            self.show_capsule(slot, None);
        }
        self.act(change);
    }
}

/// Tells a page to fade in or out over `ms`.
fn fade_to(show: bool, ms: u32) -> String {
    json!({"type": if show { "show" } else { "hide" }, "ms": ms}).to_string()
}

fn contains(r: &RECT, x: i32, y: i32) -> bool {
    (0..width(r)).contains(&x) && (0..height(r)).contains(&y)
}

fn is_ours(h: HWND) -> bool {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

/// Whether `h` is this window, a window in it, or one that belongs to it.
fn descends(h: HWND, from: HWND) -> bool {
    unsafe { h == from || GetAncestor(h, GA_ROOT) == from || GetAncestor(h, GA_ROOTOWNER) == from }
}

/// Whether `pid` is `ancestor` or was started by it, directly or not. `parents` maps each process to the one that started it.
fn started_by(pid: u32, ancestor: u32, parents: &HashMap<u32, u32>) -> bool {
    // (ids are used again: the walk must end even if they make a circle)
    let mut at = pid;
    for _ in 0..16 {
        if at == ancestor {
            return true;
        }
        match parents.get(&at) {
            Some(&parent) if parent != 0 && parent != at => at = parent,
            _ => break,
        }
    }
    false
}

fn process_parents() -> HashMap<u32, u32> {
    let mut parents = HashMap::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return parents };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    parents
}

/// Whether the window, or one that owns it, is `of`.
fn owned_by(h: HWND, of: impl Fn(HWND) -> bool) -> bool {
    let mut at = h;
    for _ in 0..8 {
        if of(at) {
            return true;
        }
        match unsafe { GetWindow(at, GW_OWNER) } {
            Ok(owner) if !owner.is_invalid() => at = owner,
            _ => break,
        }
    }
    false
}

/// Whose window this is, for the panel. The web views' windows are of another process, so the process alone does not say it.
fn whose(h: HWND) -> Whose {
    let (panes, browsers) = with(|a| ([a.popup.hwnd, a.capsule.hwnd], a.pages.each_ref().map(|p| p.host.as_ref().map(|h| h.browser)))).unwrap_or_default();
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let ours = is_ours(h) || owned_by(h, |w| panes.iter().any(|p| !p.is_invalid() && descends(w, *p)));
    let program = dock::program(pid);
    // (a dialog of a web view's: of its browser, or of a process that one has started. Only web view processes count: a
    // browser started for a link is a child of this program too)
    let browser = popup::of_browser(pid, &browsers)
        || (!ours && program.ends_with("\\msedgewebview2.exe") && started_by(pid, unsafe { GetCurrentProcessId() }, &process_parents()));
    Whose { ours, browser, input: program.ends_with("\\textinputhost.exe") }
}

/// Closes the panel when `h`, which has been pressed or has come to the front, is somebody else's.
fn touched(h: HWND, pressed: bool) {
    let whose = whose(h);
    with(|a| {
        let settling = !pressed && a.settling.is_some_and(|t| Instant::now() < t);
        if !settling && whose.ends_panel(pressed, a.hold()) {
            if a.state.open {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
                site::log(|| format!("elsewhere: {} by {}", if pressed { "a press" } else { "the front" }, dock::program(pid)));
            }
            let change = a.state.dismiss();
            a.act(change);
        }
    });
}

/// Where a tab's links go: `Inside` stays in the panel, `Browser` opens the user's own and stays put.
fn links(route: fn(&str) -> Route) -> webview::Links {
    Box::new(move |url| {
        let to = route(url);
        if to == Route::Browser {
            site::open_in_browser(url);
        }
        to == Route::Inside
    })
}

/// Where a tab's links that ask for a window go. One on the site's own app also brings the panel up: that is what a page
/// does when its notification is clicked.
fn windows(route: fn(&str) -> Route, is_app: fn(&str) -> bool, tab: Tab) -> webview::Links {
    let link = links(route);
    Box::new(move |url| {
        if is_app(url) {
            post(WM_SUMMON, tab.index(), 0);
        }
        link(url)
    })
}

/// Hands the pages' messages to the app.
fn deliver() {
    while let Some((tab, text)) = next(&FROM_PAGES) {
        // (the pages are somebody else's: what is not one of their few messages is left out)
        if let Ok(message) = serde_json::from_str(&text) {
            with(|a| a.page_says(tab, message));
        }
    }
}

/// Whether `candidate` is over `window`. Both are topmost, and RustyFiles changes the order when it shows its own background.
fn is_above(candidate: HWND, window: HWND) -> bool {
    let mut at = window;
    // (the order can change under the walk, which would then never end)
    for _ in 0..2000 {
        let Ok(above) = (unsafe { GetWindow(at, GW_HWNDPREV) }) else { break };
        if above == candidate {
            return true;
        }
        at = above;
    }
    false
}

/// Without a Dock to follow, the capsule makes way for a window that fills the screen by itself.
fn fullscreen(screen: &Screen) -> bool {
    unsafe {
        let front = GetForegroundWindow();
        let mut class = [0u16; 32];
        let n = GetClassNameW(front, &mut class) as usize;
        let desktop = matches!(String::from_utf16_lossy(&class[..n]).as_str(), "Progman" | "WorkerW" | "");
        let mut r = RECT::default();
        !desktop && GetWindowRect(front, &mut r).is_ok() && r.left <= screen.monitor.left && r.top <= screen.monitor.top && r.right >= screen.monitor.right && r.bottom >= screen.monitor.bottom
    }
}

/// Light glass with dark text over a bright backdrop, with the Dock's own two limits.
fn wants_light(now: bool, luma: f32) -> bool {
    if now { luma >= 0.46 } else { luma > 0.58 }
}

fn registry_text(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut text = [0u16; 128];
    let mut bytes = size_of_val(&text) as u32;
    unsafe { RegGetValueW(root, key, name, RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut bytes)) }.ok().ok()?;
    let n = text.iter().position(|&c| c == 0)?;
    Some(String::from_utf16_lossy(&text[..n]))
}

/// The installed WebView2 runtime, by the registry value Microsoft documents for it.
fn webview_version() -> Option<String> {
    let machine = w!(r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}");
    let user = w!(r"Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}");
    [(HKEY_LOCAL_MACHINE, machine), (HKEY_CURRENT_USER, user)]
        .into_iter()
        .filter_map(|(root, key)| registry_text(root, key, w!("pv")))
        .find(|v| !v.is_empty() && v != "0.0.0.0")
}

unsafe extern "system" fn dock_moved(_: HWINEVENTHOOK, _: u32, _: HWND, object: i32, _: i32, _: u32, _: u32) {
    // (the caret and the pointer move too; of a burst of events one look is enough)
    if object == OBJID_WINDOW.0 && !DOCK_PENDING.swap(true, Ordering::Relaxed) {
        post(WM_DOCK, 0, 0);
    }
}

unsafe extern "system" fn mouse_pressed(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && matches!(wp.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN) {
        let at = unsafe { (*(lp.0 as *const MSLLHOOKSTRUCT)).pt };
        post(WM_PRESSED, at.x as usize, at.y as isize);
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

fn point(lp: LPARAM) -> (i32, i32) {
    (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32)
}

fn track_leave(hwnd: HWND) {
    let mut leave = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
    let _ = unsafe { TrackMouseEvent(&mut leave) };
}

unsafe extern "system" fn capsule_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = point(lp);
    match msg {
        WM_TIMER => {
            with(|a| match wp.0 {
                TICK => a.tick(),
                FOLLOW => a.follow(),
                GLASS => a.glass_frame(),
                _ => {}
            });
        }
        WM_DOCK => {
            DOCK_PENDING.store(false, Ordering::Relaxed);
            with(App::follow);
        }
        WM_PRESSED => {
            let at = POINT { x: wp.0 as i32, y: lp.0 as i32 };
            touched(unsafe { WindowFromPoint(at) }, true);
        }
        WM_INACTIVE => {
            touched(unsafe { GetForegroundWindow() }, false);
        }
        WM_MAIL => deliver(),
        WM_MADE => {
            if let Some(tab) = Tab::of_index(wp.0)
                && let Some(made) = MADE.with(|m| m.borrow_mut()[wp.0].take())
            {
                with(|a| a.page_made(tab, made));
            }
        }
        WM_LOST => {
            if let Some(tab) = Tab::of_index(wp.0) {
                with(|a| a.page_lost(tab));
            }
        }
        WM_UNREAD => {
            with(|a| a.set_unread(u32::try_from(wp.0).unwrap_or(u32::MAX)));
        }
        WM_FOCUS => {
            with(|a| a.focus_page());
        }
        // (the page hears of the click first, while the app is not at work: it answers with messages of its own)
        WM_TOAST => {
            if let Some(tab) = u32::try_from(wp.0).ok().and_then(toast::clicked) {
                with(|a| a.summon(tab));
            }
        }
        WM_SUMMON => {
            if let Some(tab) = Tab::of_index(wp.0) {
                with(|a| a.summon(tab));
            }
        }
        WM_DO => match Command::from(wp.0) {
            Some(Command::Quit) => {
                let _ = unsafe { DestroyWindow(hwnd) };
            }
            Some(c) => {
                with(|a| a.run(c));
            }
            None => {}
        },
        WM_MOUSEMOVE => {
            with(|a| {
                if !a.pointer {
                    a.pointer = true;
                    a.capsule.glass.pointer_over();
                    track_leave(hwnd);
                }
                a.set_hover(a.capsule_button(x));
            });
        }
        WM_MOUSELEAVE => {
            with(|a| {
                a.pointer = false;
                a.pressed = None;
                a.set_hover(None);
            });
        }
        WM_LBUTTONDOWN => {
            with(|a| {
                a.pressed = a.capsule_button(x);
                a.paint_capsule();
            });
        }
        WM_LBUTTONUP => {
            with(|a| {
                let pressed = a.pressed.take();
                match a.capsule_button(x).filter(|t| pressed == Some(*t) && contains(&a.capsule.rect, x, y)) {
                    Some(tab) => {
                        let change = a.state.press(tab);
                        a.act(change);
                    }
                    None => a.paint_capsule(),
                }
            });
        }
        WM_RBUTTONUP => menu(hwnd),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => post(WM_DOCK, 0, 0),
        WM_DESTROY => {
            with(|a| {
                a.state = State::default();
                a.sync_mouse();
                a.pages = Default::default();
                a.capsule.glass.remove();
                a.popup.glass.remove();
                if let Some((_, h)) = a.hook.take() {
                    let _ = unsafe { UnhookWinEvent(h) };
                }
            });
            unsafe { PostQuitMessage(0) };
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = point(lp);
    match msg {
        WM_TIMER => {
            with(App::motion_frame);
        }
        WM_SETFOCUS => post(WM_FOCUS, 0, 0),
        WM_ACTIVATE if wp.0 as u32 & 0xFFFF == WA_INACTIVE => post(WM_INACTIVE, 0, 0),
        WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => {
            with(App::escape);
        }
        WM_KEYDOWN if wp.0 as u16 == VK_TAB.0 && unsafe { GetKeyState(VK_CONTROL.0.into()) } < 0 => {
            with(App::next_tab);
        }
        WM_MOUSEMOVE => {
            track_leave(hwnd);
            with(|a| a.part_moved(a.part_at(x, y)));
        }
        WM_MOUSELEAVE => {
            with(|a| {
                a.part_pressed = None;
                a.part_moved(None);
            });
        }
        WM_LBUTTONDOWN => {
            with(|a| {
                a.part_pressed = a.part_at(x, y);
                a.paint_popup();
            });
        }
        WM_LBUTTONUP => {
            with(|a| {
                let pressed = a.part_pressed.take();
                match a.part_at(x, y).filter(|p| a.state.open && pressed == Some(*p)) {
                    Some(part) => a.part_clicked(part),
                    None => a.paint_popup(),
                }
            });
        }
        // (Alt+F4 closes the panel, not the program)
        WM_CLOSE => {
            with(|a| {
                let change = a.state.close();
                a.act(change);
            });
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

/// The right click's menu. The app is not borrowed while it is open: its messages go on.
fn menu(hwnd: HWND) {
    let pinned = with(|a| a.state.pinned).unwrap_or_default();
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let pin = if pinned { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(m, MF_STRING, Command::Calendar as usize, w!("Open Calendar"));
        let _ = AppendMenuW(m, MF_STRING, Command::WhatsApp as usize, w!("Open WhatsApp"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, pin, Command::Pin as usize, w!("Toggle Pin"));
        let _ = AppendMenuW(m, MF_STRING, Command::Refresh as usize, w!("Refresh Dock Position"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, Command::Quit as usize, w!("Quit"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let before = GetForegroundWindow();
        // (without this a click elsewhere does not close the menu)
        let _ = SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN, at.x, at.y, None, hwnd, None);
        let _ = DestroyMenu(m);
        if GetForegroundWindow() == hwnd {
            let _ = SetForegroundWindow(before);
        }
        if choice.0 > 0 {
            post(WM_DO, choice.0 as usize, 0);
        }
    }
}

/// What `--diagnose-dock` prints: what is found of the Dock and what follows from it. Changes nothing and shows no window.
fn diagnose() -> String {
    let show = |r: &RECT| format!("({}, {}) - ({}, {})  {} x {}", r.left, r.top, r.right, r.bottom, width(r), height(r));
    let mut out = String::from("\nrusty-dock-hub: Dock diagnosis\n");
    let mut line = |name: &str, value: String| out.push_str(&format!("  {name:<18}{value}\n"));
    let exists = |p: Option<std::path::PathBuf>| p.map_or("no path".into(), |p| format!("{} ({})", p.display(), if p.exists() { "found" } else { "missing" }));
    line("look.json", exists(look::path()));
    line("settings.toml", exists(look::settings_path()));
    let look = Reader::default().read(look::stamp());
    line("look", format!("dark {}, plain fill {}, adaptive tone {}, animated {}, font {}, text {:.0} %", look.dark, look.solid, look.adaptive, look.animated(), look.font, look.text * 100.0));
    line("glass", format!("frost {}, tint {}, refraction {}, saturation {}", look.glass.frost, look.glass.tint, look.glass.refraction, look.glass.saturation));
    line("WebView2", webview_version().unwrap_or_else(|| "not installed".into()));
    let Some(screen) = dock::screen() else { return out + "  no monitor\n" };
    line("monitor", format!("{}, scale {}", show(&screen.monitor), screen.scale));
    line("work area", show(&screen.work));
    for i in dock::islands(&screen).0 {
        line("island", format!("{}, {}, pid {}, window {}", show(&i.glass), if i.visible { "visible" } else { "hidden" }, i.pid, show(&i.window)));
    }
    let Ok(fonts) = Fonts::new() else { return out + "  no DirectWrite\n" };
    let full = Buttons::named(&fonts, &look).width();
    let found: Option<Dock> = dock::find(&screen);
    let slot = match &found {
        Some(d) => {
            line("left island", format!("{}, corner radius {}", show(&d.left.glass), look.radius_px(height(&d.left.glass) as f32)));
            line("middle island", d.next.map_or("none".into(), |n| show(&n.glass)));
            let gap = (dock::GAP * d.unit()).round() as i32;
            let edge = d.next.map_or(screen.monitor.right, |n| n.glass.left);
            let need = |w: f32| (w * d.unit()).ceil();
            line("gap", format!("{} px between the islands, {} px usable (pinned apps need room to grow)", edge - d.left.glass.right, (d.reach(&screen) - d.left.glass.right - 2 * gap).max(0)));
            line("capsule needs", format!("{} px with names, {} px with icons only", need(full), need(capsule::COMPACT_WIDTH)));
            dock::place(d, &screen, full, capsule::COMPACT_WIDTH)
        }
        None => {
            line("Dock", "not found".into());
            dock::place_free(&screen, full)
        }
    };
    let spot = match slot.spot {
        Spot::Beside => "beside the left island",
        Spot::Above => "above the left island",
        Spot::Free => "bottom left of the work area",
    };
    line("capsule", format!("{}, {spot}, {}", show(&slot.rect), if slot.compact { "icons only" } else { "with names" }));
    let apps = found.and_then(|d| d.next).map(|n| n.glass);
    line("popup", show(&popup::place(&slot.rect, apps.as_ref(), &screen, found.is_some_and(|d| d.at_top))));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real windows: a panel with a child that has a child (as the web view has), a window of the panel's, and a stranger.
    #[test]
    fn the_web_views_windows_belong_to_the_panel() {
        let make = |style, parent: Option<HWND>| unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), style, 0, 0, 10, 10, parent, None, None, None) }.unwrap();
        let panel = make(WS_POPUP, None);
        let child = make(WS_CHILD, Some(panel));
        let inner = make(WS_CHILD, Some(child));
        let owned = make(WS_POPUP, Some(panel));
        let stranger = make(WS_POPUP, None);
        for h in [panel, child, inner, owned] {
            assert!(descends(h, panel));
        }
        assert!(!descends(stranger, panel) && !descends(HWND::default(), panel));
        let mut state = State::default();
        state.press(Tab::Calendar);
        for (h, ends) in [(inner, false), (owned, false), (stranger, true)] {
            let whose = Whose { ours: descends(h, panel), ..Whose::default() };
            let change = if whose.is_elsewhere(false) { state.dismiss() } else { Change::None };
            assert_eq!(change == Change::Close, ends);
        }
        for h in [stranger, panel] {
            let _ = unsafe { DestroyWindow(h) };
        }
    }

    #[test]
    fn a_dialog_of_a_process_the_program_started_is_its_own() {
        let parents = HashMap::from([(30, 20), (20, 10), (10, 4), (40, 4), (50, 60), (60, 50)]);
        assert!(started_by(30, 10, &parents) && started_by(20, 10, &parents) && started_by(10, 10, &parents));
        assert!(!started_by(40, 10, &parents) && !started_by(99, 10, &parents));
        assert!(!started_by(50, 10, &parents), "a circle ends");
        let me = unsafe { GetCurrentProcessId() };
        assert!(process_parents().contains_key(&me));
    }

    /// `install.ps1` is run by Windows PowerShell 5.1, which leaves `$PSScriptRoot` empty in a parameter's default.
    #[test]
    fn the_install_scripts_read_as_powershell() {
        let scripts = concat!(env!("CARGO_MANIFEST_DIR"), r"\scripts");
        let check = format!(
            "foreach ($f in 'install.ps1','uninstall.ps1') {{ $e = $null; $a = [System.Management.Automation.Language.Parser]::ParseFile(\"{scripts}\\$f\", [ref]$null, [ref]$e); if ($e.Count -or $a.ParamBlock.Extent.Text -match 'PSScriptRoot') {{ exit 1 }} }}"
        );
        let status = std::process::Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &check]).status().unwrap();
        assert!(status.success());
    }

    #[test]
    fn mail_arrives_in_order() {
        let mail = Mutex::new(VecDeque::new());
        for n in ["1", "2"] {
            put(&mail, n.to_string());
        }
        assert_eq!((next(&mail), next(&mail), next(&mail)), (Some("1".into()), Some("2".into()), None));
    }

    #[test]
    fn arguments_become_commands() {
        let of = |args: &[&str]| Command::of_args(args.iter().map(|a| a.to_string()));
        assert_eq!(of(&[]), None);
        assert_eq!(of(&["--calendar"]), Some(Command::Calendar));
        assert_eq!(of(&["--whatsapp", "--quit"]), Some(Command::Quit));
        for c in 1..=6 {
            assert_eq!(Command::from(c).unwrap() as usize, c);
        }
        assert_eq!((Command::from(0), Command::from(7)), (None, None));
    }

    #[test]
    fn the_tone_turns_at_the_docks_own_limits() {
        assert!(!wants_light(false, 0.55) && wants_light(false, 0.6));
        assert!(wants_light(true, 0.5) && !wants_light(true, 0.4));
    }
}
