//! The panel that rises over the capsule: its state, its place, its motion, which of its two web views is shown, and the native part
//! of its picture (the header, and a note while there is no page). Calendar and WhatsApp are web views, see `webview.rs`.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::RECT;
use windows::core::Result;

use crate::dock::{GAP, Screen, height, width};
use crate::glass::{Align, Box2, Canvas, Type};
use crate::look::{Color, Look, Palette, fade};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tab {
    #[default]
    Calendar,
    WhatsApp,
}

impl Tab {
    pub const ALL: [Tab; 2] = [Tab::Calendar, Tab::WhatsApp];

    pub fn other(self) -> Tab {
        if self == Tab::Calendar { Tab::WhatsApp } else { Tab::Calendar }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn of_index(i: usize) -> Option<Tab> {
        Tab::ALL.get(i).copied()
    }
}

// ---- State

/// What the window has to do after something happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    None,
    Open,
    /// It stays open and shows the other tab, or the pin turned.
    Redraw,
    Close,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub open: bool,
    pub tab: Tab,
    /// A pinned panel stays when the user works elsewhere and at Esc.
    pub pinned: bool,
}

impl State {
    /// A capsule button: opens its tab, switches to it, or closes the panel that shows it already.
    pub fn press(&mut self, tab: Tab) -> Change {
        if self.open && self.tab == tab { self.close() } else { self.show(tab) }
    }

    /// Opens the panel on this tab; one that shows it already stays.
    pub fn show(&mut self, tab: Tab) -> Change {
        let was = *self;
        (self.open, self.tab) = (true, tab);
        match (was.open, was.tab == tab) {
            (false, _) => Change::Open,
            (true, false) => Change::Redraw,
            (true, true) => Change::None,
        }
    }

    pub fn toggle_pin(&mut self) -> Change {
        self.pinned = !self.pinned;
        if self.open { Change::Redraw } else { Change::None }
    }

    /// Esc, a click elsewhere, or another window taking over.
    pub fn dismiss(&mut self) -> Change {
        if self.pinned { Change::None } else { self.close() }
    }

    /// The close button, or the active capsule button: also a pinned panel.
    pub fn close(&mut self) -> Change {
        if std::mem::take(&mut self.open) { Change::Close } else { Change::None }
    }
}

/// Whose window has been touched, or has come to the front.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Whose {
    /// The panel, the capsule, a window in or of one of them (the web view's too), or another window of this program (the menu).
    pub ours: bool,
    /// A window of the web view's browser: a date picker, a list.
    pub browser: bool,
    /// The system's input panel: candidates, emoji.
    pub input: bool,
}

impl Whose {
    /// Whether this ends the panel. While an input method is composing, a press can be on its list of candidates, whoever made it.
    pub fn is_elsewhere(self, composing: bool) -> bool {
        !(self.ours || self.browser || self.input || composing)
    }

    /// Whether a press (`pressed`) or another window coming to the front ends the panel, given what its pages are busy with.
    pub fn ends_panel(self, pressed: bool, hold: Hold) -> bool {
        !hold.picking && self.is_elsewhere(pressed && hold.composing)
    }
}

/// What a page is busy with that keeps the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hold {
    /// An input method is composing in one of them.
    pub composing: bool,
    /// WhatsApp's file picker is open: its dialog may come to the front, and the panel waits for it.
    pub picking: bool,
}

/// Whether the pid of a window is that of one of the web views' browsers. Each web view has a browser of its own.
pub fn of_browser(pid: u32, browsers: &[Option<u32>]) -> bool {
    pid != 0 && browsers.contains(&Some(pid))
}

// ---- The two web views

/// Whether the web view of `view` is on the screen: only the open tab's, once its page is there, while the panel is open or on its
/// way. A switch of tabs shows one and hides the other; neither is ever made again or reloaded for it.
pub fn visible(view: Tab, state: State, moving: bool, ready: bool) -> bool {
    ready && view == state.tab && (state.open || moving)
}

// ---- Place

/// Logical px, for both tabs.
pub const WIDTH: f32 = 900.0;
pub const HEIGHT: f32 = 650.0;
pub const RADIUS: f32 = 8.0;

/// The panel's rectangle: lined up with the capsule's left edge, one gap above it (under it for a Dock at the top), clear of the
/// pinned apps and inside the work area. Where the screen is too small the panel is smaller, it never covers the capsule.
pub fn place(capsule: &RECT, apps: Option<&RECT>, screen: &Screen, at_top: bool) -> RECT {
    let gap = (GAP * height(capsule) as f32 / 48.0).round() as i32;
    let work = &screen.work;
    let w = ((WIDTH * screen.scale).round() as i32).min(width(work));
    let h = (HEIGHT * screen.scale).round() as i32;
    let left = capsule.left.min(work.right - w).max(work.left);
    let apps = apps.filter(|a| a.left < left + w && a.right > left);
    if at_top {
        let top = apps.map_or(capsule.bottom, |a| a.bottom.max(capsule.bottom)) + gap;
        let top = top.max(work.top);
        RECT { left, top, right: left + w, bottom: (top + h).min(work.bottom).max(top + 1) }
    } else {
        let bottom = apps.map_or(capsule.top, |a| a.top.min(capsule.top)) - gap;
        let bottom = bottom.min(work.bottom);
        RECT { left, top: (bottom - h).max(work.top).min(bottom - 1), right: left + w, bottom }
    }
}

// ---- Motion

pub const OPENING: f32 = 180.0;
pub const CLOSING: f32 = 130.0;
/// How far the panel rises, logical px.
const RISE: f32 = 16.0;

/// The way between shut (0) and open (1). A change of mind on the way turns it round where it is.
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    at: f32,
    opening: bool,
    last: Instant,
}

impl Motion {
    pub fn shut(now: Instant) -> Motion {
        Motion { at: 0.0, opening: false, last: now }
    }

    pub fn turn(&mut self, opening: bool, now: Instant) {
        (self.opening, self.last) = (opening, now);
    }

    pub fn finish(&mut self) {
        self.at = if self.opening { 1.0 } else { 0.0 };
    }

    pub fn step(&mut self, now: Instant) {
        let ms = now.saturating_duration_since(self.last).as_secs_f32() * 1000.0;
        self.last = now;
        self.at = if self.opening { (self.at + ms / OPENING).min(1.0) } else { (self.at - ms / CLOSING).max(0.0) };
    }

    pub fn done(&self) -> bool {
        self.at == if self.opening { 1.0 } else { 0.0 }
    }

    /// How much of the panel is there: a cubic that opens fast and settles, and the same backwards, which leaves gently.
    pub fn shown(&self) -> f32 {
        1.0 - (1.0 - self.at).powi(3)
    }

    /// How far the panel still is from its place, device px.
    pub fn offset(&self, scale: f32) -> i32 {
        (RISE * scale * (1.0 - self.shown())).round() as i32
    }
}

/// The panel waits this long for its glass before it starts to rise, so that it does not come up as a plain box first.
pub const GLASS_WAIT: Duration = Duration::from_millis(200);

// ---- Picture (logical px)

const HEADER: f32 = 44.0;
const TAB_W: f32 = 92.0;
const TABS: Box2 = Box2::new(12.0, 8.0, 2.0 * TAB_W + 4.0, 28.0);
const REFRESH: Box2 = Box2::new(WIDTH - 12.0 - 92.0, 8.0, 28.0, 28.0);
const PIN: Box2 = Box2::new(WIDTH - 12.0 - 60.0, 8.0, 28.0, 28.0);
const CLOSE: Box2 = Box2::new(WIDTH - 12.0 - 28.0, 8.0, 28.0, 28.0);

/// The buttons on the right keep their distance from the right edge of a panel that is narrower than `WIDTH`.
fn right(b: Box2, w: f32) -> Box2 {
    Box2::new(b.x - (WIDTH - w), b.y, b.w, b.h)
}

fn tab_box(tab: Tab) -> Box2 {
    let i = if tab == Tab::Calendar { 0.0 } else { 1.0 };
    Box2::new(TABS.x + 2.0 + i * TAB_W, TABS.y + 2.0, TAB_W, TABS.h - 4.0)
}

/// The page's place under the header and its line, in device px of the panel. The header is drawn over it: a gap would show.
/// The pages have opaque grounds of their own: they end above the panel's round corners, which their square ones would cover.
pub fn page(size: (u32, u32), scale: f32) -> RECT {
    let foot = (RADIUS * scale).round() as i32;
    RECT { left: 0, top: header_end(scale), right: size.0 as i32, bottom: size.1 as i32 - foot }
}

fn header_end(scale: f32) -> i32 {
    ((HEADER + 1.0) * scale).round() as i32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Tab(Tab),
    Refresh,
    Pin,
    Close,
}

/// The control under a point of the panel, in logical px; `w` is the panel's width.
pub fn part_at(x: f32, y: f32, w: f32) -> Option<Part> {
    let tabs = Tab::ALL.into_iter().map(|t| (tab_box(t), Part::Tab(t)));
    let buttons = [(REFRESH, Part::Refresh), (PIN, Part::Pin), (CLOSE, Part::Close)].map(|(b, p)| (right(b, w), p));
    tabs.chain(buttons).find(|(b, _)| b.contains(x, y)).map(|(_, p)| p)
}

/// What is under the header.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Content<'a> {
    /// A web page, which has an opaque ground of its own: the wash is only around it.
    Page,
    /// A sentence while there is no page.
    Note(&'a str),
}

pub struct Face<'a> {
    pub state: State,
    pub look: &'a Look,
    pub palette: Palette,
    /// The wash over the glass, or the fill in its place.
    pub ground: Color,
    pub scale: f32,
    pub hover: Option<Part>,
    pub pressed: Option<Part>,
    pub content: Content<'a>,
}

struct Pen<'a> {
    c: &'a Canvas,
    f: &'a Face<'a>,
}

impl Pen<'_> {
    fn fill(&self, r: Box2, radius: f32, c: Color) -> Result<()> {
        self.c.fill(r.scaled(self.f.scale), radius * self.f.scale, c)
    }

    /// `size` is that of the text at 100 %.
    fn text(&self, s: &str, t: Type, r: Box2, c: Color) -> Result<()> {
        // (the panel's boxes keep their size: past this the text would be cut)
        let k = self.f.look.text.min(1.25);
        self.c.text(s, &self.f.look.font, Type { size: t.size * k * self.f.scale, ..t }, r.scaled(self.f.scale), c)
    }

    fn symbol(&self, glyph: &str, size: f32, r: Box2, c: Color) -> Result<()> {
        self.c.symbol(glyph, size * self.f.scale, r.scaled(self.f.scale), c)
    }

    /// The plate under a control that is pointed at or held down.
    fn plate(&self, part: Part, r: Box2, radius: f32) -> Result<()> {
        let p = &self.f.palette;
        match () {
            _ if self.f.hover != Some(part) => Ok(()),
            _ if self.f.pressed == Some(part) => self.fill(r, radius, p.pressed),
            _ => self.fill(r, radius, p.hover),
        }
    }
}

pub fn paint(canvas: &mut Canvas, size: (u32, u32), face: &Face) -> Result<()> {
    canvas.render(size, |c| {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let ground = |c: &Canvas| c.fill(Box2::new(0.0, 0.0, w, h), RADIUS * face.scale, face.ground);
        // (this picture is over the web views: what it paints where a page is would tint the page)
        match face.content {
            Content::Page => {
                c.clipped(Box2::new(0.0, 0.0, w, header_end(face.scale) as f32), || ground(c))?;
                let foot = page(size, face.scale).bottom as f32;
                c.clipped(Box2::new(0.0, foot, w, h - foot), || ground(c))?;
            }
            Content::Note(_) => ground(c)?,
        }
        let pen = Pen { c, f: face };
        header(&pen, w / face.scale)?;
        match face.content {
            Content::Page => Ok(()),
            Content::Note(text) => pen.text(text, Type::new(13.0).align(Align::Center).wrap(), Box2::new(60.0, h / face.scale / 2.0 - 10.0, w / face.scale - 120.0, 80.0), face.palette.text_secondary),
        }
    })
}

fn header(pen: &Pen, w: f32) -> Result<()> {
    let p = &pen.f.palette;
    pen.fill(TABS, 6.0, fade(p.hover, 0.8))?;
    for tab in Tab::ALL {
        let r = tab_box(tab);
        let on = pen.f.state.tab == tab;
        if on {
            pen.fill(r, 4.5, p.hover)?;
        } else {
            pen.plate(Part::Tab(tab), r, 4.5)?;
        }
        let t = Type::new(12.5).align(Align::Center);
        pen.text(crate::capsule::name(tab), if on { t.bold() } else { t }, r, if on { p.text } else { p.text_secondary })?;
    }
    let pinned = pen.f.state.pinned;
    let [refresh, pin, close] = [REFRESH, PIN, CLOSE].map(|b| right(b, w));
    pen.plate(Part::Refresh, refresh, 5.0)?;
    pen.symbol("\u{E72C}", 13.0, refresh, p.text_secondary)?;
    if pinned {
        pen.fill(pin, 5.0, p.pressed)?;
    }
    pen.plate(Part::Pin, pin, 5.0)?;
    pen.symbol(if pinned { "\u{E840}" } else { "\u{E718}" }, 13.0, pin, if pinned { p.accent } else { p.text_secondary })?;
    pen.plate(Part::Close, close, 5.0)?;
    pen.symbol("\u{E8BB}", 10.0, close, p.text_secondary)?;
    pen.fill(Box2::new(0.0, HEADER, w, 1.0), 0.0, p.divider)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock;
    use crate::dock::tests::{SCREEN, r};

    #[test]
    fn a_button_opens_switches_and_closes() {
        let mut s = State::default();
        assert_eq!(s.press(Tab::Calendar), Change::Open);
        assert_eq!(s.press(Tab::WhatsApp), Change::Redraw);
        assert!(s.open && s.tab == Tab::WhatsApp);
        assert_eq!(s.press(Tab::WhatsApp), Change::Close);
        assert!(!s.open);
        assert_eq!(s.press(Tab::WhatsApp), Change::Open);
        assert_eq!(s.show(Tab::WhatsApp), Change::None, "the menu's Open never closes");
    }

    #[test]
    fn a_click_elsewhere_and_esc_close_it_unless_it_is_pinned() {
        let mut s = State::default();
        assert_eq!(s.dismiss(), Change::None, "nothing is open");
        s.press(Tab::Calendar);
        assert_eq!(s.toggle_pin(), Change::Redraw);
        assert_eq!(s.dismiss(), Change::None);
        assert!(s.open);
        assert_eq!(s.press(Tab::WhatsApp), Change::Redraw);
        assert_eq!(s.close(), Change::Close, "the close button closes a pinned one too");
        assert!(s.pinned, "the pin stays for the next time");
        assert_eq!(s.toggle_pin(), Change::None);
        s.press(Tab::Calendar);
        assert_eq!(s.dismiss(), Change::Close);
        assert_eq!(s.dismiss(), Change::None);
    }

    #[test]
    fn it_stands_one_gap_above_the_capsule_and_lines_up_with_it() {
        let capsule = r(85, 1380, 323, 1440);
        assert_eq!(place(&capsule, None, &SCREEN, false), r(85, 557, 1210, 1370), "900 x 650 at 125 %");
        let above = r(15, 1310, 253, 1370);
        assert_eq!(place(&above, None, &SCREEN, false), r(15, 487, 1140, 1300));
    }

    #[test]
    fn it_keeps_clear_of_pinned_apps_that_are_taller() {
        let capsule = r(85, 1380, 323, 1440);
        assert_eq!(place(&capsule, Some(&r(399, 1350, 2050, 1440)), &SCREEN, false).bottom, 1340);
        assert_eq!(place(&capsule, Some(&r(1500, 1350, 2050, 1440)), &SCREEN, false).bottom, 1370, "those are beside it");
    }

    #[test]
    fn it_stays_inside_the_work_area() {
        let screen = Screen { monitor: r(0, 0, 1366, 768), work: r(0, 0, 1366, 720), scale: 1.25 };
        let p = place(&r(600, 720, 720, 768), None, &screen, false);
        assert_eq!(p, r(241, 0, 1366, 712), "moved left and made lower");
        let p = place(&r(-40, 720, 80, 768), None, &screen, false);
        assert_eq!(p.left, 0);
        let tiny = Screen { monitor: r(0, 0, 800, 600), work: r(0, 0, 800, 552), scale: 1.0 };
        let p = place(&r(12, 552, 108, 600), None, &tiny, false);
        assert_eq!(p, r(0, 0, 800, 544), "and narrower");
    }

    #[test]
    fn under_a_dock_at_the_top_it_hangs_down() {
        let screen = Screen { work: r(0, 60, 2560, 1440), ..SCREEN };
        assert_eq!(place(&r(85, 0, 323, 60), None, &screen, true), r(85, 70, 1210, 883));
    }

    #[test]
    fn it_scales_with_the_monitor() {
        for scale in [1.0f32, 1.5, 2.0] {
            let screen = Screen { monitor: r(0, 0, 3840, 2160), work: r(0, 0, 3840, 2000), scale };
            let h = (48.0 * scale) as i32;
            let p = place(&r(100, 2000, 300, 2000 + h), None, &screen, false);
            assert_eq!((dock::width(&p), dock::height(&p)), ((900.0 * scale) as i32, (650.0 * scale) as i32));
            assert_eq!(p.bottom, 2000 - (8.0 * scale) as i32);
        }
    }

    #[test]
    fn it_opens_in_180_ms_closes_in_130_and_turns_round_on_the_way() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut m = Motion::shut(t0);
        assert!(m.done() && m.shown() == 0.0 && m.offset(1.25) == 20);
        m.turn(true, t0);
        m.step(at(90));
        assert!((m.shown() - 0.875).abs() < 0.01, "an eased rise is nearly there half way");
        m.turn(false, at(90));
        assert!((m.shown() - 0.875).abs() < 0.01, "no jump");
        m.step(at(220));
        assert!(m.done() && m.shown() == 0.0);
        m.turn(true, at(300));
        m.step(at(481));
        assert!(m.done() && m.shown() == 1.0 && m.offset(1.25) == 0);
    }

    #[test]
    fn a_click_finds_its_control() {
        assert_eq!(part_at(40.0, 22.0, WIDTH), Some(Part::Tab(Tab::Calendar)));
        assert_eq!(part_at(150.0, 22.0, WIDTH), Some(Part::Tab(Tab::WhatsApp)));
        for (w, part) in [(WIDTH, Part::Refresh), (WIDTH, Part::Pin), (WIDTH, Part::Close), (640.0, Part::Close)] {
            let from_right = match part {
                Part::Refresh => 90.0,
                Part::Pin => 58.0,
                _ => 26.0,
            };
            assert_eq!(part_at(w - from_right, 22.0, w), Some(part));
        }
        assert_eq!(part_at(200.0, 300.0, WIDTH), None);
    }

    #[test]
    fn the_pages_fill_the_panel_between_the_header_and_the_round_corners() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let size = ((WIDTH * scale) as u32, (HEIGHT * scale) as u32);
            let p = page(size, scale);
            assert_eq!((p.left, p.right, p.bottom), (0, size.0 as i32, size.1 as i32 - (RADIUS * scale).round() as i32));
            assert!(p.top as f32 >= HEADER * scale && p.top as f32 <= (HEADER + 2.0) * scale);
        }
    }

    #[test]
    fn only_a_window_that_is_somebody_elses_ends_the_panel() {
        let nobody = Whose::default();
        assert!(nobody.is_elsewhere(false));
        assert!(!nobody.is_elsewhere(true), "the candidates of an input method");
        for inside in [Whose { ours: true, ..nobody }, Whose { browser: true, ..nobody }, Whose { input: true, ..nobody }] {
            assert!(!inside.is_elsewhere(false), "{inside:?}");
        }
    }

    #[test]
    fn the_file_picker_and_an_input_method_keep_the_panel() {
        let stranger = Whose::default();
        assert!(stranger.ends_panel(true, Hold::default()) && stranger.ends_panel(false, Hold::default()));
        let picking = Hold { picking: true, ..Hold::default() };
        assert!(!stranger.ends_panel(true, picking) && !stranger.ends_panel(false, picking), "the picker's dialog, and clicks while it is open");
        let composing = Hold { composing: true, ..Hold::default() };
        assert!(!stranger.ends_panel(true, composing), "a press on the candidates");
        assert!(stranger.ends_panel(false, composing), "another window that comes to the front still ends it");
        // (either web view's browser owns windows: the file dialog, lists, the download list)
        let browsers = [Some(5), Some(7)];
        assert!(of_browser(7, &browsers) && of_browser(5, &[Some(5), None]));
        assert!(!of_browser(9, &browsers) && !of_browser(0, &[None, None]) && !of_browser(0, &[Some(0), None]));
        let mut s = State::default();
        s.press(Tab::WhatsApp);
        for (pid, ends) in [(7, false), (5, false), (9, true)] {
            let whose = Whose { browser: of_browser(pid, &browsers), ..Whose::default() };
            let change = if whose.ends_panel(true, Hold::default()) { s.dismiss() } else { Change::None };
            assert_eq!(change == Change::Close, ends, "pid {pid}");
        }
    }

    /// The two web views as `main.rs` drives them: the calendar's is made at the start, WhatsApp's at its first opening, and after
    /// that a switch only shows one and hides the other.
    #[derive(Debug, Default)]
    struct Model {
        made: [u32; 2],
        shown: [bool; 2],
        asked: bool,
    }

    impl Model {
        fn step(&mut self, s: State, moving: bool) {
            self.asked |= s.open && s.tab == Tab::WhatsApp;
            for tab in Tab::ALL {
                let i = tab.index();
                if self.made[i] == 0 && (tab == Tab::Calendar || crate::whatsapp::wanted(self.asked, false, false)) {
                    self.made[i] += 1;
                }
                self.shown[i] = visible(tab, s, moving, self.made[i] > 0);
            }
        }
    }

    #[test]
    fn a_switch_shows_one_view_and_hides_the_other_and_reloads_neither() {
        let (mut s, mut m) = (State::default(), Model::default());
        m.step(s, false);
        assert_eq!((m.made, m.shown), ([1, 0], [false, false]), "the calendar is made ahead, WhatsApp is not");
        s.press(Tab::Calendar);
        m.step(s, true);
        assert_eq!(m.shown, [true, false]);
        assert_eq!(s.press(Tab::WhatsApp), Change::Redraw);
        m.step(s, false);
        assert_eq!((m.made, m.shown), ([1, 1], [false, true]), "made at its first opening");
        for _ in 0..5 {
            s.show(Tab::Calendar);
            m.step(s, false);
            assert_eq!(m.shown, [true, false]);
            s.show(Tab::WhatsApp);
            m.step(s, false);
            assert_eq!(m.shown, [false, true]);
        }
        assert_eq!(m.made, [1, 1], "switching never makes a view again");
        s.press(Tab::WhatsApp);
        m.step(s, true);
        assert_eq!(m.shown, [false, true], "it stays while the panel leaves");
        m.step(s, false);
        assert_eq!(m.shown, [false, false]);
        s.press(Tab::Calendar);
        m.step(s, false);
        assert_eq!((m.made, m.shown), ([1, 1], [true, false]));
        assert!(!visible(Tab::WhatsApp, State { open: true, tab: Tab::WhatsApp, pinned: false }, false, false), "not before its page is there");
    }

    #[test]
    fn tabs_have_indexes() {
        for tab in Tab::ALL {
            assert_eq!(Tab::of_index(tab.index()), Some(tab));
        }
        assert_eq!(Tab::of_index(2), None);
    }
}
