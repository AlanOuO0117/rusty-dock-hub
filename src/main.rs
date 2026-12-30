//! Dock Hub v2: customizable HyperGlass web-widget dock beside the RustyFiles Start button.
//! An add-on: a program of its own, with no tray icon.
#![cfg_attr(not(test), windows_subsystem = "windows")]

#[allow(dead_code)]
mod calendar;
mod capsule;
mod config;
mod dock;
mod glass;
mod look;
mod popup;
mod presets;
mod site;
mod toast;
mod unread;
mod webview;
#[allow(dead_code)]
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
use config::{AppConfig, MAX_HEIGHT, MAX_WIDTH, MIN_HEIGHT, MIN_WIDTH};
use dock::{Anchor, Dock, Screen, Settle, Slot, Spot, Step, Tracker, height, width};
use glass::{Canvas, Fonts, Glass};
use look::{Look, Reader, Stamp};
use popup::{Change, Content, HeaderTabs, Hold, Motion, Part, ResizeEdge, State, View, Whose};
use site::{Message, Route, SettingsCommand};
use unread::UnreadMap;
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
/// An app web view finished initializing: see `MADE_PAGES`.
const WM_MADE: u32 = WM_APP + 6;
/// An app web view crashed or failed its first load: see `LOST_PAGES`.
const WM_LOST: u32 = WM_APP + 7;
/// The panel has the keyboard: the page wants it.
const WM_FOCUS: u32 = WM_APP + 8;
/// An app's `document.title` changed: see `TITLE_UPDATES`.
const WM_TITLE: u32 = WM_APP + 9;
/// A toast has been clicked; the parameter is its number.
const WM_TOAST: u32 = WM_APP + 10;
/// An app wants to be seen: see `SUMMON_QUEUE`.
const WM_SUMMON: u32 = WM_APP + 11;
/// An app sent a desktop notification: see `NOTIFY_UPDATES`.
const WM_NOTIFY: u32 = WM_APP + 12;
/// The Settings web view sent an IPC command: see `FROM_SETTINGS`.
const WM_SETTINGS_MAIL: u32 = WM_APP + 13;
/// The Settings web view finished initializing: see `MADE_SETTINGS`.
const WM_SETTINGS_MADE: u32 = WM_APP + 14;
/// The Settings web view process failed.
const WM_SETTINGS_LOST: u32 = WM_APP + 15;

/// For so long after a notification has opened the panel, another window coming to the front does not close it.
const SETTLING: Duration = Duration::from_millis(800);

const TICK: usize = 1;
const FOLLOW: usize = 2;
const GLASS: usize = 3;
const MOTION: usize = 4;

const CMD_APP_BASE: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Toggle,
    Calendar,
    WhatsApp,
    Settings,
    UnloadInactive,
    Pin,
    Refresh,
    Quit,
    AppIndex(usize),
}

impl Command {
    fn to_raw(self) -> usize {
        match self {
            Command::Toggle => 1,
            Command::Calendar => 2,
            Command::WhatsApp => 3,
            Command::Settings => 4,
            Command::UnloadInactive => 5,
            Command::Pin => 6,
            Command::Refresh => 7,
            Command::Quit => 8,
            Command::AppIndex(i) => CMD_APP_BASE + i,
        }
    }

    fn from_raw(n: usize) -> Option<Command> {
        match n {
            1 => Some(Command::Toggle),
            2 => Some(Command::Calendar),
            3 => Some(Command::WhatsApp),
            4 => Some(Command::Settings),
            5 => Some(Command::UnloadInactive),
            6 => Some(Command::Pin),
            7 => Some(Command::Refresh),
            8 => Some(Command::Quit),
            k if k >= CMD_APP_BASE => Some(Command::AppIndex(k - CMD_APP_BASE)),
            _ => None,
        }
    }

    fn of_args(args: impl Iterator<Item = String>) -> Option<Command> {
        args.filter_map(|a| match a.as_str() {
            "--calendar" => Some(Command::Calendar),
            "--whatsapp" => Some(Command::WhatsApp),
            "--settings" => Some(Command::Settings),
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

/// One WebView2 instance (an app tab or the Settings view).
#[derive(Default)]
struct Page {
    host: Option<Host>,
    starting: bool,
    ready: bool,
    composing: bool,
    picking: bool,
    failures: u32,
    again: Option<Instant>,
}

struct App {
    capsule: Pane,
    popup: Pane,
    config: AppConfig,
    reader: Reader,
    stamp: Stamp,
    look: Look,
    no_glass: bool,
    light: bool,
    named: Buttons,

    screen: Screen,
    tracker: Tracker,
    hook: Option<(u32, HWINEVENTHOOK)>,
    slot: Option<Slot>,
    /// The last place taken, also after hiding: what the next one is compared with.
    placed: Option<Slot>,
    settle: Settle,
    /// The capsule's own contents have changed: place it anew at once.
    reflow: bool,
    shown: bool,
    pointer: bool,
    hover: Option<usize>,
    pressed: Option<usize>,

    state: State,
    motion: Motion,
    waiting: Option<Instant>,
    rest: RECT,
    resizing: bool,
    drag_anchor: RECT,
    header_tabs: HeaderTabs,
    tab_scroll: f32,
    part_hover: Option<Part>,
    part_pressed: Option<Part>,
    before: HWND,
    mouse: Option<HHOOK>,
    webview: Option<String>,

    /// Lazily spawned app WebView2s keyed by `app.id`.
    pages: HashMap<String, Page>,
    /// Transparent offline Settings WebView2.
    settings: Page,
    demo: bool,
    unread: UnreadMap,
    settling: Option<Instant>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static MADE_PAGES: RefCell<VecDeque<(String, Result<Host>)>> = const { RefCell::new(VecDeque::new()) };
    static MADE_SETTINGS: RefCell<Option<Result<Host>>> = const { RefCell::new(None) };
}

static FROM_PAGES: Mutex<VecDeque<(String, String)>> = Mutex::new(VecDeque::new());
static FROM_SETTINGS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static LOST_PAGES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static TITLE_UPDATES: Mutex<VecDeque<(String, String)>> = Mutex::new(VecDeque::new());
static NOTIFY_UPDATES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static SUMMON_QUEUE: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

fn enqueue<T>(queue: &Mutex<VecDeque<T>>, item: T, msg: u32) {
    queue.lock().unwrap_or_else(|p| p.into_inner()).push_back(item);
    post(msg, 0, 0);
}

fn dequeue<T>(queue: &Mutex<VecDeque<T>>) -> Option<T> {
    queue.lock().unwrap_or_else(|p| p.into_inner()).pop_front()
}

/// The capsule's window, for the hooks.
static CAPSULE: AtomicIsize = AtomicIsize::new(0);
static DOCK_PENDING: AtomicBool = AtomicBool::new(false);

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
        let class = WNDCLASSW {
            lpfnWndProc: Some(capsule_proc),
            hInstance: instance,
            lpszClassName: CAPSULE_CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(popup_proc), lpszClassName: POPUP_CLASS, ..class });
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let capsule = CreateWindowExW(ex | WS_EX_NOACTIVATE, CAPSULE_CLASS, w!("Dock Hub"), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance), None)?;
        let popup = CreateWindowExW(ex, POPUP_CLASS, w!("Dock Hub"), WS_POPUP, 0, 0, 1, 1, Some(capsule), None, Some(instance), None)?;
        CAPSULE.store(capsule.0 as isize, Ordering::Relaxed);

        let Some(screen) = dock::screen() else { return Err(Error::from_thread()) };
        let demo = std::env::args().any(|a| a == "--demo");
        let config = if demo { AppConfig::default() } else { AppConfig::load() };
        let mut reader = Reader::default();
        let stamp = look::stamp();
        let look = reader.read(stamp);
        let fonts = Fonts::new()?;
        let named = Buttons::named(&config.apps, &fonts, &look);
        let first_id = config.first_id();
        let header_tabs = HeaderTabs::compute(&config.apps, config.default_width as f32, Some(&fonts), Some(&look));

        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                capsule: Pane::new(capsule),
                popup: Pane::new(popup),
                config,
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
                placed: None,
                settle: Settle::default(),
                reflow: false,
                shown: false,
                pointer: false,
                hover: None,
                pressed: None,
                state: State::new(first_id),
                motion: Motion::shut(Instant::now()),
                waiting: None,
                rest: RECT::default(),
                resizing: false,
                drag_anchor: RECT::default(),
                header_tabs,
                tab_scroll: 0.0,
                part_hover: None,
                part_pressed: None,
                before: HWND::default(),
                mouse: None,
                webview: webview_version(),
                pages: HashMap::new(),
                settings: Page::default(),
                demo,
                unread: UnreadMap::default(),
                settling: None,
            });
        });
        with(App::follow);
        SetTimer(Some(capsule), TICK, 500, None);
        if let Some(c) = command {
            post(WM_DO, c.to_raw(), 0);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn tell_running(command: Command) {
    for _ in 0..40 {
        if let Ok(h) = unsafe { FindWindowW(CAPSULE_CLASS, None) } {
            unsafe {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let _ = PostMessageW(Some(h), WM_DO, WPARAM(command.to_raw()), LPARAM(0));
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl App {
    // ---- The Dock and the capsule

    fn current_badges(&self) -> Vec<bool> {
        let mode = self.config.unread_badge_mode;
        self.config
            .apps
            .iter()
            .map(|app| self.unread.show_dot(&app.id, mode, app.show_badge))
            .collect()
    }

    fn capsule_buttons(&self, slot: Slot) -> Buttons {
        if slot.compact {
            Buttons::compact(self.config.apps.len())
        } else {
            self.named.clone()
        }
    }

    fn rebuild_layout_metrics(&mut self) {
        if let Ok(fonts) = Fonts::new() {
            self.named = Buttons::named(&self.config.apps, &fonts, &self.look);
            let panel_w = (self.popup.size().0 as f32 / self.screen.scale).max(MIN_WIDTH as f32);
            self.header_tabs = HeaderTabs::compute(&self.config.apps, panel_w, Some(&fonts), Some(&self.look));
        } else {
            let panel_w = (self.popup.size().0 as f32 / self.screen.scale).max(MIN_WIDTH as f32);
            self.header_tabs = HeaderTabs::compute(&self.config.apps, panel_w, None, None);
        }
        self.tab_scroll = self.tab_scroll.clamp(0.0, self.header_tabs.max_scroll());
    }

    fn follow(&mut self) {
        let Some(screen) = dock::screen() else { return };
        self.screen = screen;
        let found = dock::find(&screen);
        let anchor = self.tracker.step(found, |h| dock::fate(h, &screen), Instant::now());
        self.watch();
        let full = self.named.width();
        let count = self.config.apps.len();
        let density = self.config.pill_density;
        let current = self.placed.filter(|_| !self.reflow);
        let target = match &anchor {
            Anchor::Dock(d) => Some(capsule::place_dock(d, &screen, full, count, density, current.as_ref())),
            Anchor::Free if !fullscreen(&screen) => Some(capsule::place_free(&screen, full, count, density)),
            Anchor::Hold => return self.follow_again(true),
            _ => None,
        };
        let Some(target) = target else {
            self.settle.clear();
            self.follow_again(false);
            if !self.pointer && !self.state.open && self.motion.done() {
                self.hide_capsule();
            }
            return;
        };
        let step = if std::mem::take(&mut self.reflow) { Step::Apply(target) } else { self.settle.step(self.slot.as_ref(), target, Instant::now()) };
        let slot = match step {
            Step::Apply(slot) => slot,
            Step::Same => self.slot.unwrap_or(target),
            Step::Wait => return self.follow_again(true),
        };
        self.follow_again(false);
        let backdrop = match &anchor {
            Anchor::Dock(d) if d.shares_background(&slot.rect) => d.backdrop.map(|b| b.0),
            _ => None,
        };
        self.show_capsule(slot, backdrop);
        if self.state.open && !self.resizing {
            self.place_popup();
        }
    }

    /// Looks at the Dock again shortly, while a change is under way.
    fn follow_again(&self, on: bool) {
        unsafe {
            if on {
                SetTimer(Some(self.capsule.hwnd), FOLLOW, 33, None);
            } else {
                let _ = KillTimer(Some(self.capsule.hwnd), FOLLOW);
            }
        }
    }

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
        self.placed = Some(slot);
        let r = slot.rect;
        let sized = old.is_none_or(|o| (width(&o.rect), height(&o.rect), o.compact) != (width(&r), height(&r), slot.compact));
        unsafe {
            if self.capsule.rect != r || !self.shown {
                // (a move alone leaves the size and the order be)
                let moved_only = self.shown && (width(&self.capsule.rect), height(&self.capsule.rect)) == (width(&r), height(&r));
                let flags = if moved_only { SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE } else { SWP_NOACTIVATE };
                self.capsule.rect = r;
                let _ = SetWindowPos(self.capsule.hwnd, Some(HWND_TOPMOST), r.left, r.top, width(&r), height(&r), flags);
            } else if backdrop.is_some_and(|b| is_above(HWND(b as _), self.capsule.hwnd)) {
                let _ = SetWindowPos(self.capsule.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        if sized || self.capsule.painted.is_none() {
            self.cut_capsule();
            self.paint_capsule();
        }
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
        let buttons = self.capsule_buttons(slot);
        let badges = self.current_badges();
        let active = if self.state.open {
            self.state.active_app().and_then(|id| self.config.app_index(id))
        } else {
            None
        };
        let face = capsule::Face {
            apps: &self.config.apps,
            buttons: &buttons,
            look: &self.look,
            palette,
            fill: (!running).then_some(palette.solid),
            hover: self.hover,
            pressed: self.pressed,
            active,
            badges: &badges,
        };
        let size = self.capsule.size();
        let Some(canvas) = self.capsule.canvas(&self.popup) else { return };
        let result = capsule::paint(canvas, size, &face);
        let lost = result.is_err();
        self.capsule.drawn(result, running);
        if lost {
            self.popup.forget_canvas();
        }
    }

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
            self.push_settings_state(None);
        }
        if !states.contains(&GlassState::Starting) {
            let _ = unsafe { KillTimer(Some(self.capsule.hwnd), GLASS) };
        }
    }

    fn tick(&mut self) {
        let stamp = look::stamp();
        if stamp != self.stamp {
            self.stamp = stamp;
            self.read_look(false);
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
        if !self.resizing {
            self.follow();
        }
        if self.shown {
            self.popup.canvas(&self.capsule);
        }
        if self.state.open && self.popup.painted.is_none() {
            self.paint_popup();
        }
    }

    /// A file written again with the same contents changes nothing, unless `anew` asks for it.
    fn read_look(&mut self, anew: bool) {
        let look = self.reader.read(self.stamp);
        if look == self.look && !anew {
            return;
        }
        // (with adaptive tone, the tone is what is behind the glass, not the theme)
        if anew || !look.adaptive || look.dark != self.look.dark {
            self.light = !look.dark;
        }
        self.look = look;
        self.no_glass = false;
        self.reflow = true;
        self.rebuild_layout_metrics();
        self.repaint_all();
    }

    fn repaint_all(&mut self) {
        self.capsule.painted = None;
        if self.shown {
            self.cut_capsule();
        }
        if self.state.open {
            self.cut_popup();
            self.paint_popup();
            self.push_settings_state(None);
        }
    }

    fn set_hover(&mut self, idx: Option<usize>) {
        if idx != self.hover {
            self.hover = idx;
            self.paint_capsule();
        }
    }

    fn capsule_button(&self, x: i32) -> Option<usize> {
        let slot = self.slot?;
        let buttons = self.capsule_buttons(slot);
        let idx = buttons.at(x as f32 / slot.unit);
        (idx < self.config.apps.len()).then_some(idx)
    }

    // ---- Unread badge syncing

    fn visible_app_id(&self) -> Option<String> {
        if self.state.open {
            self.state.active_app().map(str::to_string)
        } else {
            None
        }
    }

    fn is_app_visible(&self, id: &str) -> bool {
        self.state.open && self.state.active_app() == Some(id)
    }

    fn sync_title_of(&self, id: &str) -> Option<String> {
        self.pages.get(id).and_then(|p| p.host.as_ref()).and_then(Host::document_title)
    }

    fn sync_unread_transition(&mut self, prev: Option<String>, next: Option<String>) {
        if prev == next {
            return;
        }
        if let Some(id) = prev {
            let title = self.sync_title_of(&id);
            self.unread.on_hidden(&id, title.as_deref());
        }
        if let Some(id) = next {
            let title = self.sync_title_of(&id);
            self.unread.on_viewed(&id, title.as_deref());
        }
    }

    fn on_title_update(&mut self, app_id: &str, title: &str) {
        let vis = self.is_app_visible(app_id);
        let badges = self.current_badges();
        self.unread.on_title(app_id, title, vis);
        if badges != self.current_badges() {
            self.paint_capsule();
        }
        if self.state.open {
            self.paint_popup();
        }
    }

    fn on_notify_activity(&mut self, app_id: &str) {
        let vis = self.is_app_visible(app_id);
        let badges = self.current_badges();
        self.unread.on_notification(app_id, vis);
        if badges != self.current_badges() {
            self.paint_capsule();
        }
        if self.state.open {
            self.paint_popup();
        }
    }

    // ---- The panel

    fn act(&mut self, change: Change, prev_visible: Option<String>) {
        if change != Change::None {
            site::log(|| format!("panel {change:?}, view {:?}", self.state.view));
        }
        let now_visible = self.visible_app_id();
        self.sync_unread_transition(prev_visible, now_visible);

        match change {
            Change::None => {}
            Change::Open => self.open_popup(),
            Change::Redraw => {
                self.visit();
                self.place_popup();
                self.place_page();
                self.paint_popup();
                self.focus_page();
                if self.state.view == View::Settings {
                    self.push_settings_state(None);
                }
            }
            Change::Close => self.close_popup(),
        }
        self.paint_capsule();
        self.sync_mouse();
    }

    fn place_popup(&mut self) {
        let apps_island = self.tracker.dock().and_then(|d| d.next).map(|n| n.glass);
        let at_top = self.tracker.dock().is_some_and(|d| d.at_top);
        let (target_w, target_h) = self.config.size_for(self.state.active_app());
        let rest = popup::place_sized(&self.capsule.rect, apps_island.as_ref(), &self.screen, at_top, target_w, target_h);
        if rest != self.rest {
            let sized = (width(&rest), height(&rest)) != (width(&self.rest), height(&self.rest));
            self.rest = rest;
            self.move_popup();
            if sized {
                self.rebuild_layout_metrics();
                self.place_page();
                self.cut_popup();
                self.paint_popup();
            }
        }
    }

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

    // ---- Pages (lazy app WebView2s + Settings WebView2)

    fn visit(&mut self) {
        match self.state.view.clone() {
            View::App(id) => {
                let needs = self.pages.get(&id).is_none_or(|p| p.host.is_none() && !p.starting);
                if needs {
                    let p = self.pages.entry(id.clone()).or_default();
                    (p.failures, p.again) = (0, None);
                    self.make_app_page(&id);
                }
            }
            View::Settings => {
                if self.settings.host.is_none() && !self.settings.starting {
                    (self.settings.failures, self.settings.again) = (0, None);
                    self.make_settings_page();
                }
            }
        }
    }

    fn make_app_page(&mut self, id: &str) {
        let Some(app) = self.config.app(id).cloned() else { return };
        if self.webview.is_none() {
            return;
        }
        let entry = self.pages.entry(app.id.clone()).or_default();
        if entry.host.is_some() || entry.starting || entry.failures > 5 || entry.again.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let app_id = app.id.clone();
        let lost_id = app_id.clone();
        let lost_cb = move || enqueue(&LOST_PAGES, lost_id.clone(), WM_LOST);
        let msg_id = app_id.clone();
        let mut events = webview::Events::new(
            Box::new(move |m| enqueue(&FROM_PAGES, (msg_id.clone(), m), WM_MAIL)),
            Box::new(lost_cb.clone()),
        );
        let own_app = app.clone();
        events.own = Some(Box::new(move |url| presets::route_app(&own_app, url) == Route::Inside));
        let leave_app = app.clone();
        events.leave = Some(Box::new(move |url| {
            let to = presets::route_app(&leave_app, url);
            if to == Route::Browser {
                site::open_in_browser(url);
            }
            to == Route::Inside
        }));
        let win_app = app.clone();
        let win_id = app_id.clone();
        events.window = Some(Box::new(move |url| {
            if presets::is_app_url(&win_app, url) {
                enqueue(&SUMMON_QUEUE, win_id.clone(), WM_SUMMON);
            }
            let to = presets::new_window_app(&win_app, url);
            if to == Route::Browser {
                site::open_in_browser(url);
            }
            to == Route::Inside
        }));
        let perm_app = app.clone();
        events.allow = Some(Box::new(move |url, kind| presets::permission_app(&perm_app, url, kind)));
        let title_id = app_id.clone();
        events.title = Some(Box::new(move |title| enqueue(&TITLE_UPDATES, (title_id.clone(), title), WM_TITLE)));
        let notify_id = app_id.clone();
        let initial_notify_enabled = app.notifications;
        events.notify = Some(Box::new(move |notification| {
            let enabled = with(|a| a.config.app(&notify_id).is_some_and(|e| e.notifications)).unwrap_or(initial_notify_enabled);
            if !enabled {
                return true; // swallow silently when notifications are disabled for this app
            }
            enqueue(&NOTIFY_UPDATES, notify_id.clone(), WM_NOTIFY);
            let shown = toast::show(notify_id.clone(), notification, |tid| post(WM_TOAST, tid as usize, 0));
            site::log(|| format!("{notify_id} notification, toast {}", if shown.is_ok() { "shown" } else { "failed" }));
            shown.is_ok()
        }));
        events.failed = Some(Box::new(lost_cb));

        let load = if self.demo && app.id == "calendar" {
            webview::Load::Html(calendar::DEMO.to_string())
        } else if self.demo && app.id == "whatsapp" {
            webview::Load::Html(whatsapp::DEMO.to_string())
        } else {
            webview::Load::Url(app.url.clone())
        };
        let options = webview::Options { load, script: Some(site::SCRIPT), menus: true, zoom: 1.0 };
        let Some(data) = site::data_dir(&app.id, self.demo) else { return };
        let done_id = app_id.clone();
        let done = move |made| {
            MADE_PAGES.with(|m| m.borrow_mut().push_back((done_id, made)));
            post(WM_MADE, 0, 0);
        };
        self.pages.entry(app_id.clone()).or_default().starting = true;
        if webview::start(self.popup.hwnd, &data, &self.look.locale, options, events, done).is_err() {
            self.page_lost(&app_id);
        }
    }

    fn make_settings_page(&mut self) {
        if self.settings.host.is_some() || self.settings.starting || self.webview.is_none() {
            return;
        }
        let mut events = webview::Events::new(
            Box::new(|m| enqueue(&FROM_SETTINGS, m, WM_SETTINGS_MAIL)),
            Box::new(|| post(WM_SETTINGS_LOST, 0, 0)),
        );
        events.leave = Some(Box::new(|_| false));
        events.window = Some(Box::new(|_| false));
        events.failed = Some(Box::new(|| post(WM_SETTINGS_LOST, 0, 0)));
        let options = webview::Options { load: webview::Load::Html(site::SETTINGS_HTML.to_string()), script: None, menus: false, zoom: 1.0 };
        let Some(data) = site::data_dir("settings", self.demo) else { return };
        self.settings.starting = true;
        if webview::start(self.popup.hwnd, &data, &self.look.locale, options, events, |made| {
            MADE_SETTINGS.with(|m| *m.borrow_mut() = Some(made));
            post(WM_SETTINGS_MADE, 0, 0);
        })
        .is_err()
        {
            self.settings_lost();
        }
    }

    fn page_made(&mut self, id: String, made: Result<Host>) {
        // If the app was deleted while its WebView2 was initializing, drop the host immediately.
        if self.config.app(&id).is_none() {
            self.pages.remove(&id);
            return;
        }
        let p = self.pages.entry(id.clone()).or_default();
        p.starting = false;
        match made {
            Ok(host) => {
                host.scheme(!self.light);
                site::log(|| format!("{id} web view made"));
                p.host = Some(host);
                self.push_settings_state(None);
            }
            Err(_) => self.page_lost(&id),
        }
    }

    fn page_lost(&mut self, id: &str) {
        site::log(|| format!("{id} page lost"));
        let failures = self.pages.get(id).map_or(0, |p| p.failures) + 1;
        self.pages.insert(
            id.to_string(),
            Page { failures, again: Some(Instant::now() + Duration::from_secs(2 << failures.min(6))), ..Page::default() },
        );
        self.unread.clear(id);
        self.paint_capsule();
        if self.state.open {
            self.paint_popup();
            self.focus_page();
        }
        self.push_settings_state(None);
    }

    fn settings_made(&mut self, made: Result<Host>) {
        self.settings.starting = false;
        match made {
            Ok(host) => {
                host.scheme(!self.light);
                self.settings.host = Some(host);
            }
            Err(_) => self.settings_lost(),
        }
    }

    fn settings_lost(&mut self) {
        let failures = self.settings.failures + 1;
        self.settings = Page { failures, again: Some(Instant::now() + Duration::from_secs(2)), ..Page::default() };
        if self.state.open && self.state.view == View::Settings {
            self.paint_popup();
        }
    }

    fn reload(&mut self) {
        match self.state.view.clone() {
            View::App(id) => {
                self.pages.remove(&id);
                self.unread.clear(&id);
                self.make_app_page(&id);
                self.paint_capsule();
                self.paint_popup();
                self.focus_page();
                self.push_settings_state(None);
            }
            View::Settings => {
                self.read_look(true);
                self.push_settings_state(None);
            }
        }
    }

    fn unload_inactive_tabs(&mut self) {
        let keep = self.visible_app_id();
        let drop_ids: Vec<String> = self
            .pages
            .keys()
            .filter(|id| keep.as_deref() != Some(id.as_str()))
            .cloned()
            .collect();
        for id in drop_ids {
            self.pages.remove(&id);
            self.unread.clear(&id);
        }
        self.paint_capsule();
        if self.state.open {
            self.paint_popup();
        }
        self.push_settings_state(None);
    }

    fn unload_tab(&mut self, id: &str) {
        self.pages.remove(id);
        self.unread.clear(id);
        self.paint_capsule();
        if self.state.open {
            self.paint_popup();
        }
        self.push_settings_state(None);
    }

    fn page_ready(&mut self, id: &str) {
        let Some(p) = self.pages.get_mut(id) else { return };
        site::log(|| format!("{id} ready, host {}", p.host.is_some()));
        if p.host.is_none() {
            return;
        }
        (p.ready, p.composing, p.picking) = (true, false, false);
        let title = p.host.as_ref().and_then(Host::document_title);
        if let Some(t) = title.as_deref() {
            let vis = self.is_app_visible(id);
            self.unread.on_title(id, t, vis);
        }
        self.tell_app(id, &fade_to(self.state.open, 0));
        self.place_page();
        self.paint_capsule();
        if self.state.open && self.state.active_app() == Some(id) {
            self.paint_popup();
            self.focus_page();
        }
    }

    fn settings_ready(&mut self) {
        if self.settings.host.is_none() {
            return;
        }
        self.settings.ready = true;
        self.tell_settings(&fade_to(self.state.open, 0));
        self.push_settings_state(None);
        self.place_page();
        if self.state.open && self.state.view == View::Settings {
            self.paint_popup();
            self.focus_page();
        }
    }

    fn place_page(&self) {
        let bounds = popup::page(self.popup.size(), self.screen.scale);
        let moving = !self.motion.done();
        for (id, p) in &self.pages {
            if let Some(h) = &p.host {
                let show = popup::visible(&View::App(id.clone()), &self.state, moving, p.ready);
                h.place(bounds, show);
            }
        }
        if let Some(h) = &self.settings.host {
            let show = popup::visible(&View::Settings, &self.state, moving, self.settings.ready);
            h.place(bounds, show);
        }
    }

    fn reveal_page(&self, show: bool, ms: u32) {
        let msg = fade_to(show, ms);
        for id in self.pages.keys() {
            self.tell_app(id, &msg);
        }
        self.tell_settings(&msg);
    }

    fn tell_app(&self, id: &str, text: &str) {
        if let Some(p) = self.pages.get(id)
            && let Some(h) = p.host.as_ref().filter(|_| p.ready)
        {
            h.tell(text);
        }
    }

    fn tell_settings(&self, text: &str) {
        if let Some(h) = self.settings.host.as_ref().filter(|_| self.settings.ready) {
            h.tell(text);
        }
    }

    fn tell_look(&self) {
        for h in self.pages.values().filter_map(|p| p.host.as_ref()) {
            h.scheme(!self.light);
        }
        if let Some(h) = &self.settings.host {
            h.scheme(!self.light);
        }
    }

    fn push_settings_state(&self, error: Option<&str>) {
        if !self.settings.ready {
            return;
        }
        let running = self.popup.glass.running();
        let palette = self.look.panel(!self.light);
        let wash = if running { palette.wash } else { palette.solid };
        let loaded: Vec<&str> = self
            .config
            .apps
            .iter()
            .filter(|a| self.pages.get(&a.id).is_some_and(|p| p.host.is_some()))
            .map(|a| a.id.as_str())
            .collect();
        let payload = json!({
            "type": "state",
            "config": self.config,
            "presets": presets::CATALOG,
            "loaded": loaded,
            "activeApp": self.state.last_app,
            "error": error,
            "theme": {
                "dark": !self.light,
                "font": self.look.font,
                "textScale": self.look.text,
                "text": look::css(palette.text),
                "textSecondary": look::css(palette.text_secondary),
                "accent": look::css(palette.accent),
                "accentText": look::css(palette.accent_text),
                "hover": look::css(palette.hover),
                "pressed": look::css(palette.pressed),
                "border": look::css(palette.border),
                "divider": look::css(palette.divider),
                "danger": look::css(palette.danger),
                "wash": look::css(wash),
            }
        });
        self.tell_settings(&payload.to_string());
    }

    fn focus_page(&mut self) {
        if unsafe { GetForegroundWindow() } != self.popup.hwnd {
            return;
        }
        if let Some(id) = self.visible_app_id() {
            let title = self.sync_title_of(&id);
            self.unread.on_viewed(&id, title.as_deref());
            self.paint_capsule();
        }
        let host = match &self.state.view {
            View::App(id) => self.pages.get(id).and_then(|p| p.host.as_ref()).filter(|h| h.shown()),
            View::Settings => self.settings.host.as_ref().filter(|h| h.shown()),
        };
        match host {
            Some(h) => h.focus(),
            None => {
                let _ = unsafe { SetFocus(Some(self.popup.hwnd)) };
            }
        }
    }

    fn escape(&mut self) {
        if !self.config.esc_closes_popup {
            return;
        }
        let prev = self.visible_app_id();
        let change = self.state.dismiss();
        self.act(change, prev);
    }

    fn next_tab(&mut self) {
        if self.config.apps.is_empty() {
            return;
        }
        let next_id = match &self.state.view {
            View::App(cur) => {
                let idx = self.config.app_index(cur).map_or(0, |i| (i + 1) % self.config.apps.len());
                self.config.apps[idx].id.clone()
            }
            View::Settings => self.state.last_app.clone(),
        };
        let prev = self.visible_app_id();
        let change = self.state.show_app(&next_id);
        self.act(change, prev);
    }

    fn page_says(&mut self, id: String, message: Message) {
        site::log(|| format!("{id} says {message:?}"));
        match message {
            Message::Ready => self.page_ready(&id),
            Message::Escape => self.escape(),
            Message::NextTab => self.next_tab(),
            Message::Composing { on } => {
                if let Some(p) = self.pages.get_mut(&id) {
                    p.composing = on;
                }
            }
            Message::Picking { on } => {
                if let Some(p) = self.pages.get_mut(&id) {
                    p.picking = on;
                }
            }
            Message::OpenTab { tab } => {
                if tab.is_none() || tab.as_deref() == Some(id.as_str()) {
                    self.summon_app(&id);
                }
            }
        }
    }

    fn settings_says(&mut self, cmd: SettingsCommand) {
        let mut error: Option<String> = None;
        let mut changed_config = false;

        match cmd {
            SettingsCommand::Ready => {
                self.settings_ready();
                return;
            }
            SettingsCommand::Escape => {
                self.escape();
                return;
            }
            SettingsCommand::ConfigSave { patch } => {
                self.config.apply_patch(patch);
                changed_config = true;
            }
            SettingsCommand::AppAdd { app } => match self.config.add_app(app) {
                Ok(_) => changed_config = true,
                Err(e) => error = Some(e),
            },
            SettingsCommand::AppUpdate { id, app } => {
                let old_url = self.config.app(&id).map(|a| a.url.clone());
                match self.config.update_app(&id, app) {
                    Ok(updated) => {
                        changed_config = true;
                        // If the URL changed for an already-loaded tab, drop it so next visit loads the new URL.
                        if old_url.as_deref() != Some(updated.url.as_str()) {
                            self.pages.remove(&id);
                        }
                    }
                    Err(e) => error = Some(e),
                }
            }
            SettingsCommand::AppDelete { id, clear_session } => match self.config.delete_app(&id) {
                Ok(_) => {
                    self.pages.remove(&id);
                    self.unread.clear(&id);
                    self.state.ensure_valid(&self.config.apps);
                    if clear_session && let Some(dir) = site::data_dir(&id, self.demo) {
                        clear_profile_dir_async(dir);
                    }
                    changed_config = true;
                }
                Err(e) => error = Some(e),
            },
            SettingsCommand::AppReorder { ids } => {
                self.config.reorder_apps(&ids);
                changed_config = true;
            }
            SettingsCommand::TabsUnloadInactive => {
                self.unload_inactive_tabs();
                return;
            }
            SettingsCommand::TabUnload { id } => {
                self.unload_tab(&id);
                return;
            }
            SettingsCommand::TabOpen { id } => {
                if self.config.app(&id).is_some() {
                    let prev = self.visible_app_id();
                    let change = self.state.show_app(&id);
                    self.act(change, prev);
                }
                return;
            }
        }

        if changed_config {
            if !self.demo {
                let _ = self.config.save();
            }
            self.rebuild_layout_metrics();
            self.capsule.painted = None;
            self.reflow = true;
            self.follow();
            if self.state.open {
                self.place_popup();
                self.paint_popup();
            }
            self.paint_capsule();
            self.sync_mouse();
        }
        self.push_settings_state(error.as_deref());
    }

    fn summon_app(&mut self, id: &str) {
        if self.config.app(id).is_none() {
            return;
        }
        site::log(|| format!("{id} summoned"));
        self.settling = Some(Instant::now() + SETTLING);
        let prev = self.visible_app_id();
        let change = self.state.show_app(id);
        self.ensure_capsule_for_open(change);
        self.act(change, prev);
        let _ = unsafe { SetForegroundWindow(self.popup.hwnd) };
        self.focus_page();
    }

    fn hold(&self) -> Hold {
        let composing = self
            .state
            .active_app()
            .and_then(|id| self.pages.get(id))
            .is_some_and(|p| p.composing);
        let picking = self.pages.values().any(|p| p.picking);
        Hold { composing, picking }
    }

    fn cut_popup(&mut self) {
        if self.plain() {
            return self.popup.glass.remove();
        }
        self.popup.glass.cut(!self.light, popup::RADIUS * self.screen.scale, self.look.glass);
        self.popup.glass.set_opacity(self.motion.shown());
        self.await_glass();
    }

    fn content(&self) -> Content<'static> {
        if self.webview.is_none() {
            return Content::Note("Dock Hub needs the Microsoft Edge WebView2 Runtime, which is not installed on this PC.");
        }
        match &self.state.view {
            View::Settings => {
                if self.settings.ready {
                    Content::Page
                } else if self.settings.failures > 0 && !self.settings.starting {
                    Content::Note("Settings could not be opened. Press Refresh to try again.")
                } else {
                    Content::Note("Opening Settings\u{2026}")
                }
            }
            View::App(id) => match self.pages.get(id) {
                Some(p) if p.ready => Content::Page,
                Some(p) if p.failures > 0 && !p.starting => Content::Note("This app could not be opened. Check the connection, then press Refresh."),
                _ => Content::Note("Loading\u{2026}"),
            },
        }
    }

    fn paint_popup(&mut self) {
        let running = self.popup.glass.running();
        let palette = self.look.panel(!self.light);
        let badges = self.current_badges();
        let at_top = self.tracker.dock().is_some_and(|d| d.at_top);
        let face = popup::Face {
            state: &self.state,
            apps: &self.config.apps,
            badges: &badges,
            tabs: &self.header_tabs,
            tab_scroll: self.tab_scroll,
            look: &self.look,
            palette,
            ground: if running { palette.wash } else { palette.solid },
            scale: self.screen.scale,
            at_top,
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
        let title = match &self.state.view {
            View::Settings => "Settings",
            View::App(id) => self.config.app(id).map_or("Dock Hub", |a| a.name.as_str()),
        };
        let _ = unsafe { SetWindowTextW(self.popup.hwnd, &HSTRING::from(title)) };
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
        if self.state.view == View::Settings {
            self.push_settings_state(None);
        }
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
        self.resizing = false;
        self.motion.turn(false, Instant::now());
        self.reveal_page(false, if self.look.animated() { popup::CLOSING as u32 } else { 0 });
        for p in self.pages.values_mut() {
            (p.composing, p.picking) = (false, false);
        }
        unsafe {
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
        self.follow();
    }

    fn popup_rests(&self) {
        for h in self.pages.values().filter_map(|p| p.host.as_ref()) {
            h.moved();
        }
        if let Some(h) = &self.settings.host {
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
                self.push_settings_state(None);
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

    fn sync_mouse(&mut self) {
        let wanted = self.state.open && !self.state.pinned && self.config.auto_hide_outside_click;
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
        popup::part_at(x as f32 / s, y as f32 / s, self.popup.size().0 as f32 / s, &self.header_tabs, self.tab_scroll)
    }

    fn part_moved(&mut self, part: Option<Part>) {
        if part != self.part_hover {
            self.part_hover = part;
            self.paint_popup();
        }
    }

    fn part_clicked(&mut self, part: Part) {
        let prev = self.visible_app_id();
        let change = match part {
            Part::Tab(idx) => {
                let Some(app) = self.config.apps.get(idx) else { return };
                let id = app.id.clone();
                self.state.show_app(&id)
            }
            Part::Refresh => return self.reload(),
            Part::Settings => self.state.toggle_settings(),
            Part::Pin => self.state.toggle_pin(),
            Part::Close => self.state.close(),
        };
        self.act(change, prev);
    }

    fn ensure_capsule_for_open(&mut self, change: Change) {
        if change == Change::Open && self.slot.is_none() {
            let full = self.named.width();
            let count = self.config.apps.len();
            let density = self.config.pill_density;
            let slot = match self.tracker.dock() {
                Some(d) => capsule::place_dock(d, &self.screen, full, count, density, self.placed.as_ref()),
                None => capsule::place_free(&self.screen, full, count, density),
            };
            self.show_capsule(slot, None);
        }
    }

    fn run(&mut self, command: Command) {
        let prev = self.visible_app_id();
        let change = match command {
            Command::Toggle => {
                if self.state.open {
                    self.state.close()
                } else {
                    let target = self.state.last_app.clone();
                    self.state.show_app(&target)
                }
            }
            Command::Calendar => {
                let target = if self.config.app("calendar").is_some() { "calendar".to_string() } else { self.config.first_id() };
                self.state.show_app(&target)
            }
            Command::WhatsApp => {
                let target = if self.config.app("whatsapp").is_some() { "whatsapp".to_string() } else { self.config.first_id() };
                self.state.show_app(&target)
            }
            Command::Settings => self.state.show_settings(),
            Command::UnloadInactive => {
                self.unload_inactive_tabs();
                return;
            }
            Command::Pin => self.state.toggle_pin(),
            Command::Refresh => {
                self.tracker = Tracker::default();
                self.capsule.forget_canvas();
                self.popup.forget_canvas();
                self.stamp = look::stamp();
                self.placed = None;
                self.read_look(true);
                self.follow();
                return;
            }
            Command::Quit => return,
            Command::AppIndex(idx) => {
                let Some(app) = self.config.apps.get(idx) else { return };
                let id = app.id.clone();
                self.state.show_app(&id)
            }
        };
        self.ensure_capsule_for_open(change);
        self.act(change, prev);
    }

    // ---- Live Drag-to-Resize

    fn on_enter_size_move(&mut self) {
        self.resizing = true;
        self.drag_anchor = self.rest;
    }

    fn on_sizing(&mut self, proposed: &mut RECT) {
        let at_top = self.tracker.dock().is_some_and(|d| d.at_top);
        let clamped = popup::clamp_drag_rect(*proposed, self.drag_anchor, &self.screen.work, self.screen.scale, at_top);
        *proposed = clamped;
        self.rest = clamped;
        self.popup.rect = clamped;
        self.rebuild_layout_metrics();
        self.place_page();
        self.cut_popup();
        self.paint_popup();
    }

    fn on_exit_size_move(&mut self) {
        self.resizing = false;
        let mut r = RECT::default();
        if unsafe { GetWindowRect(self.popup.hwnd, &mut r) }.is_ok() {
            self.rest = r;
            self.popup.rect = r;
            let s = self.screen.scale.max(0.5);
            let lw = (width(&r) as f32 / s).round() as i32;
            let lh = (height(&r) as f32 / s).round() as i32;
            let active = self.state.active_app().map(str::to_string);
            self.config.apply_resized(active.as_deref(), lw, lh);
            if !self.demo {
                let _ = self.config.save();
            }
            self.rebuild_layout_metrics();
            self.cut_popup();
            self.place_page();
            self.paint_popup();
            self.push_settings_state(None);
            self.popup_rests();
        }
    }
}

/// Removes a deleted app's WebView2 profile folder cleanly in the background (retrying briefly
/// while WebView2 child processes release file locks).
fn clear_profile_dir_async(dir: std::path::PathBuf) {
    std::thread::spawn(move || {
        for _ in 0..10 {
            if !dir.exists() || std::fs::remove_dir_all(&dir).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });
}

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

fn descends(h: HWND, from: HWND) -> bool {
    unsafe { h == from || GetAncestor(h, GA_ROOT) == from || GetAncestor(h, GA_ROOTOWNER) == from }
}

fn started_by(pid: u32, ancestor: u32, parents: &HashMap<u32, u32>) -> bool {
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

fn whose(h: HWND) -> Whose {
    let (panes, browsers) = with(|a| {
        let mut b: Vec<Option<u32>> = a.pages.values().map(|p| p.host.as_ref().map(|h| h.browser)).collect();
        b.push(a.settings.host.as_ref().map(|h| h.browser));
        ([a.popup.hwnd, a.capsule.hwnd], b)
    })
    .unwrap_or_default();
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let ours = is_ours(h) || owned_by(h, |w| panes.iter().any(|p| !p.is_invalid() && descends(w, *p)));
    let program = dock::program(pid);
    let browser = popup::of_browser(pid, &browsers)
        || (!ours && program.ends_with("\\msedgewebview2.exe") && started_by(pid, unsafe { GetCurrentProcessId() }, &process_parents()));
    Whose { ours, browser, input: program.ends_with("\\textinputhost.exe") }
}

fn touched(h: HWND, pressed: bool) {
    let whose = whose(h);
    with(|a| {
        if a.resizing || !a.config.auto_hide_outside_click {
            return;
        }
        let settling = !pressed && a.settling.is_some_and(|t| Instant::now() < t);
        if !settling && whose.ends_panel(pressed, a.hold()) {
            if a.state.open {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
                site::log(|| format!("elsewhere: {} by {}", if pressed { "a press" } else { "the front" }, dock::program(pid)));
            }
            let prev = a.visible_app_id();
            let change = a.state.dismiss();
            a.act(change, prev);
        }
    });
}

fn deliver_pages() {
    while let Some((id, text)) = dequeue(&FROM_PAGES) {
        if let Ok(message) = serde_json::from_str::<Message>(&text) {
            with(|a| a.page_says(id, message));
        }
    }
}

fn deliver_settings() {
    while let Some(text) = dequeue(&FROM_SETTINGS) {
        if let Ok(cmd) = serde_json::from_str::<SettingsCommand>(&text) {
            with(|a| a.settings_says(cmd));
        }
    }
}

fn is_above(candidate: HWND, window: HWND) -> bool {
    let mut at = window;
    for _ in 0..2000 {
        let Ok(above) = (unsafe { GetWindow(at, GW_HWNDPREV) }) else { break };
        if above == candidate {
            return true;
        }
        at = above;
    }
    false
}

fn fullscreen(screen: &Screen) -> bool {
    unsafe {
        let front = GetForegroundWindow();
        let mut class = [0u16; 32];
        let n = GetClassNameW(front, &mut class) as usize;
        let desktop = matches!(String::from_utf16_lossy(&class[..n]).as_str(), "Progman" | "WorkerW" | "");
        let mut r = RECT::default();
        !desktop
            && GetWindowRect(front, &mut r).is_ok()
            && r.left <= screen.monitor.left
            && r.top <= screen.monitor.top
            && r.right >= screen.monitor.right
            && r.bottom >= screen.monitor.bottom
    }
}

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

fn webview_version() -> Option<String> {
    let machine = w!(r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}");
    let user = w!(r"Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}");
    [(HKEY_LOCAL_MACHINE, machine), (HKEY_CURRENT_USER, user)]
        .into_iter()
        .filter_map(|(root, key)| registry_text(root, key, w!("pv")))
        .find(|v| !v.is_empty() && v != "0.0.0.0")
}

unsafe extern "system" fn dock_moved(_: HWINEVENTHOOK, _: u32, _: HWND, object: i32, _: i32, _: u32, _: u32) {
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
        WM_MAIL => deliver_pages(),
        WM_SETTINGS_MAIL => deliver_settings(),
        WM_MADE => {
            while let Some((id, made)) = MADE_PAGES.with(|m| m.borrow_mut().pop_front()) {
                with(|a| a.page_made(id, made));
            }
        }
        WM_SETTINGS_MADE => {
            if let Some(made) = MADE_SETTINGS.with(|m| m.borrow_mut().take()) {
                with(|a| a.settings_made(made));
            }
        }
        WM_LOST => {
            while let Some(id) = dequeue(&LOST_PAGES) {
                with(|a| a.page_lost(&id));
            }
        }
        WM_SETTINGS_LOST => {
            with(App::settings_lost);
        }
        WM_TITLE => {
            while let Some((id, title)) = dequeue(&TITLE_UPDATES) {
                with(|a| a.on_title_update(&id, &title));
            }
        }
        WM_NOTIFY => {
            while let Some(id) = dequeue(&NOTIFY_UPDATES) {
                with(|a| a.on_notify_activity(&id));
            }
        }
        WM_FOCUS => {
            with(App::focus_page);
        }
        WM_TOAST => {
            if let Some(app_id) = u32::try_from(wp.0).ok().and_then(toast::clicked) {
                with(|a| a.summon_app(&app_id));
            }
        }
        WM_SUMMON => {
            while let Some(id) = dequeue(&SUMMON_QUEUE) {
                with(|a| a.summon_app(&id));
            }
        }
        WM_DO => match Command::from_raw(wp.0) {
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
                match a.capsule_button(x).filter(|idx| pressed == Some(*idx) && contains(&a.capsule.rect, x, y)) {
                    Some(idx) => {
                        if let Some(app) = a.config.apps.get(idx) {
                            let id = app.id.clone();
                            let prev = a.visible_app_id();
                            let change = a.state.press_app(&id);
                            a.act(change, prev);
                        }
                    }
                    None => a.paint_capsule(),
                }
            });
        }
        WM_RBUTTONUP => menu(hwnd),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        // (the picture is DirectComposition's: there is no background to erase)
        WM_ERASEBKGND => return LRESULT(1),
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => post(WM_DOCK, 0, 0),
        WM_DESTROY => {
            with(|a| {
                a.state = State::default();
                a.sync_mouse();
                a.pages.clear();
                a.settings = Page::default();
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
        WM_NCHITTEST => {
            let edge = with(|a| {
                let cx = x - a.popup.rect.left;
                let cy = y - a.popup.rect.top;
                let w = width(&a.popup.rect);
                let h = height(&a.popup.rect);
                let at_top = a.tracker.dock().is_some_and(|d| d.at_top);
                popup::hit_test_resize(cx, cy, w, h, a.screen.scale, at_top)
            })
            .flatten();
            return LRESULT(match edge {
                Some(ResizeEdge::Top) => HTTOP as isize,
                Some(ResizeEdge::Bottom) => HTBOTTOM as isize,
                Some(ResizeEdge::Right) => HTRIGHT as isize,
                Some(ResizeEdge::TopRight) => HTTOPRIGHT as isize,
                Some(ResizeEdge::BottomRight) => HTBOTTOMRIGHT as isize,
                None => HTCLIENT as isize,
            });
        }
        WM_GETMINMAXINFO => {
            if let Some((min_w, min_h, max_w, max_h)) = with(|a| {
                let s = a.screen.scale;
                let ww = width(&a.screen.work);
                let wh = height(&a.screen.work);
                (
                    ((MIN_WIDTH as f32 * s).round() as i32).min(ww),
                    ((MIN_HEIGHT as f32 * s).round() as i32).min(wh),
                    ((MAX_WIDTH as f32 * s).round() as i32).min(ww),
                    ((MAX_HEIGHT as f32 * s).round() as i32).min(wh),
                )
            }) {
                let info = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
                info.ptMinTrackSize = POINT { x: min_w, y: min_h };
                info.ptMaxTrackSize = POINT { x: max_w, y: max_h };
                return LRESULT(0);
            }
        }
        WM_ENTERSIZEMOVE => {
            with(App::on_enter_size_move);
        }
        WM_SIZING => {
            let rect = unsafe { &mut *(lp.0 as *mut RECT) };
            with(|a| a.on_sizing(rect));
            return LRESULT(1);
        }
        WM_EXITSIZEMOVE => {
            with(App::on_exit_size_move);
        }
        WM_SETFOCUS => post(WM_FOCUS, 0, 0),
        WM_ACTIVATE if wp.0 as u32 & 0xFFFF == WA_INACTIVE => post(WM_INACTIVE, 0, 0),
        WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => {
            with(App::escape);
        }
        WM_KEYDOWN if wp.0 as u16 == VK_TAB.0 && unsafe { GetKeyState(VK_CONTROL.0.into()) } < 0 => {
            with(App::next_tab);
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) as i16) as f32;
            with(|a| {
                let max_scroll = a.header_tabs.max_scroll();
                if max_scroll > 0.0 {
                    a.tab_scroll = (a.tab_scroll - delta * 0.25).clamp(0.0, max_scroll);
                    a.paint_popup();
                }
            });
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
        WM_CLOSE => {
            with(|a| {
                let prev = a.visible_app_id();
                let change = a.state.close();
                a.act(change, prev);
            });
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

/// Dynamic right-click menu on the capsule.
fn menu(hwnd: HWND) {
    let (apps, pinned, has_inactive) = with(|a| {
        let names: Vec<String> = a.config.apps.iter().map(|e| e.name.clone()).collect();
        let active = a.visible_app_id();
        let inactive = a.pages.keys().any(|id| active.as_deref() != Some(id.as_str()));
        (names, a.state.pinned, inactive)
    })
    .unwrap_or_default();
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        for (idx, name) in apps.iter().enumerate() {
            let label = HSTRING::from(format!("Open {name}"));
            let _ = AppendMenuW(m, MF_STRING, Command::AppIndex(idx).to_raw(), &label);
        }
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let unload_flags = if has_inactive { MF_STRING } else { MF_STRING | MF_GRAYED };
        let _ = AppendMenuW(m, unload_flags, Command::UnloadInactive.to_raw(), w!("Unload inactive tabs"));
        let _ = AppendMenuW(m, MF_STRING, Command::Settings.to_raw(), w!("Settings\u{2026}"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let pin = if pinned { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(m, pin, Command::Pin.to_raw(), w!("Toggle Pin"));
        let _ = AppendMenuW(m, MF_STRING, Command::Refresh.to_raw(), w!("Refresh Dock Position"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, Command::Quit.to_raw(), w!("Quit"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let before = GetForegroundWindow();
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

/// What `--diagnose-dock` prints: what is found of the Dock and what follows from it.
fn diagnose() -> String {
    let show = |r: &RECT| format!("({}, {}) - ({}, {})  {} x {}", r.left, r.top, r.right, r.bottom, width(r), height(r));
    let mut out = String::from("\nrusty-dock-hub: Dock diagnosis\n");
    let mut line = |name: &str, value: String| out.push_str(&format!("  {name:<18}{value}\n"));
    let exists = |p: Option<std::path::PathBuf>| p.map_or("no path".into(), |p| format!("{} ({})", p.display(), if p.exists() { "found" } else { "missing" }));
    let cfg = AppConfig::load();
    line("config.json", exists(config::config_path()));
    line(
        "config",
        format!(
            "{} apps, default {} x {}, density {:?}, badge {:?}",
            cfg.apps.len(),
            cfg.default_width,
            cfg.default_height,
            cfg.pill_density,
            cfg.unread_badge_mode
        ),
    );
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
    let full = Buttons::named(&cfg.apps, &fonts, &look).width();
    let compact = capsule::compact_width(cfg.apps.len());
    let found: Option<Dock> = dock::find(&screen);
    let slot = match &found {
        Some(d) => {
            line("left island", format!("{}, corner radius {}", show(&d.left.glass), look.radius_px(height(&d.left.glass) as f32)));
            line("middle island", d.next.map_or("none".into(), |n| show(&n.glass)));
            let gap = (dock::GAP * d.unit()).round() as i32;
            let edge = d.next.map_or(screen.monitor.right, |n| n.glass.left);
            let need = |w: f32| (w * d.unit()).ceil();
            line("gap", format!("{} px between the islands, {} px usable (pinned apps need room to grow)", edge - d.left.glass.right, (d.reach(&screen) - d.left.glass.right - 2 * gap).max(0)));
            line("capsule needs", format!("{} px with names, {} px with icons only", need(full), need(compact)));
            capsule::place_dock(d, &screen, full, cfg.apps.len(), cfg.pill_density, None)
        }
        None => {
            line("Dock", "not found".into());
            capsule::place_free(&screen, full, cfg.apps.len(), cfg.pill_density)
        }
    };
    let spot = match slot.spot {
        Spot::Beside => "beside the left island",
        Spot::Above => "above the left island",
        Spot::Free => "bottom left of the work area",
    };
    line("capsule", format!("{}, {spot}, {}", show(&slot.rect), if slot.compact { "icons only" } else { "with names" }));
    let apps_island = found.and_then(|d| d.next).map(|n| n.glass);
    let (pw, ph) = cfg.size_for(cfg.apps.first().map(|a| a.id.as_str()));
    line(
        "popup",
        show(&popup::place_sized(&slot.rect, apps_island.as_ref(), &screen, found.is_some_and(|d| d.at_top), pw, ph)),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
        state.press_app("calendar");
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
            enqueue(&mail, n.to_string(), WM_MAIL);
        }
        assert_eq!((dequeue(&mail), dequeue(&mail), dequeue(&mail)), (Some("1".into()), Some("2".into()), None));
    }

    #[test]
    fn arguments_become_commands() {
        let of = |args: &[&str]| Command::of_args(args.iter().map(|a| a.to_string()));
        assert_eq!(of(&[]), None);
        assert_eq!(of(&["--calendar"]), Some(Command::Calendar));
        assert_eq!(of(&["--settings"]), Some(Command::Settings));
        assert_eq!(of(&["--whatsapp", "--quit"]), Some(Command::Quit));
        for c in [
            Command::Toggle,
            Command::Calendar,
            Command::WhatsApp,
            Command::Settings,
            Command::UnloadInactive,
            Command::Pin,
            Command::Refresh,
            Command::Quit,
            Command::AppIndex(0),
            Command::AppIndex(5),
        ] {
            assert_eq!(Command::from_raw(c.to_raw()), Some(c));
        }
        assert_eq!((Command::from_raw(0), Command::from_raw(99)), (None, None));
    }

    #[test]
    fn the_tone_turns_at_the_docks_own_limits() {
        assert!(!wants_light(false, 0.55) && wants_light(false, 0.6));
        assert!(wants_light(true, 0.5) && !wants_light(true, 0.4));
    }
}
