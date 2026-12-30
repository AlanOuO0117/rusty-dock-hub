//! The panel that rises over the capsule: its state, dynamic size & live drag-resize bounds,
//! motion, dynamic header tab strip (apps + unread dots + Settings toggle), and WebView2 bounds.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::RECT;
use windows::core::Result;

use crate::config::{AppEntry, DEFAULT_HEIGHT, DEFAULT_WIDTH, MAX_HEIGHT, MAX_WIDTH, MIN_HEIGHT, MIN_WIDTH};
use crate::dock::{GAP, Screen, height, width};
use crate::glass::{Align, Box2, Canvas, Fonts, Type};
use crate::look::{Color, Look, Palette, fade};

/// Which content the popup currently displays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    App(String),
    Settings,
}

impl Default for View {
    fn default() -> Self {
        View::App("calendar".to_string())
    }
}

// ---- State

/// What the window has to do after something happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    None,
    Open,
    /// It stays open and shows another view, or the pin toggled.
    Redraw,
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub open: bool,
    pub view: View,
    /// Last active app ID, so closing Settings returns cleanly to it.
    pub last_app: String,
    /// A pinned panel stays when the user works elsewhere and at Esc.
    pub pinned: bool,
}

impl Default for State {
    fn default() -> Self {
        Self::new("calendar")
    }
}

impl State {
    pub fn new(initial_app: impl Into<String>) -> Self {
        let id = initial_app.into();
        Self { open: false, view: View::App(id.clone()), last_app: id, pinned: false }
    }

    pub fn active_app(&self) -> Option<&str> {
        match &self.view {
            View::App(id) => Some(id.as_str()),
            View::Settings => None,
        }
    }

    /// Clicking a capsule button: opens that app, switches to it, or closes the panel if already showing it.
    pub fn press_app(&mut self, id: &str) -> Change {
        if self.open && self.view == View::App(id.to_string()) {
            self.close()
        } else {
            self.show_app(id)
        }
    }

    /// Opens the panel on `id`; if already showing `id`, stays open without change.
    pub fn show_app(&mut self, id: &str) -> Change {
        let target = View::App(id.to_string());
        let was_open = self.open;
        let same = self.view == target;
        self.open = true;
        self.view = target;
        self.last_app = id.to_string();
        match (was_open, same) {
            (false, _) => Change::Open,
            (true, false) => Change::Redraw,
            (true, true) => Change::None,
        }
    }

    /// Opens the panel directly on Settings.
    pub fn show_settings(&mut self) -> Change {
        let was_open = self.open;
        let same = self.view == View::Settings;
        self.open = true;
        self.view = View::Settings;
        match (was_open, same) {
            (false, _) => Change::Open,
            (true, false) => Change::Redraw,
            (true, true) => Change::None,
        }
    }

    /// Toggles the Settings view in the header.
    pub fn toggle_settings(&mut self) -> Change {
        if self.open && self.view == View::Settings {
            let back = self.last_app.clone();
            self.show_app(&back)
        } else {
            self.show_settings()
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

    /// The close button or active capsule button: closes even when pinned.
    pub fn close(&mut self) -> Change {
        if std::mem::take(&mut self.open) { Change::Close } else { Change::None }
    }

    /// Ensures `view` and `last_app` still point to an existing app after an app is deleted.
    pub fn ensure_valid(&mut self, apps: &[AppEntry]) {
        let Some(first) = apps.first() else { return };
        if !apps.iter().any(|a| a.id == self.last_app) {
            self.last_app = first.id.clone();
        }
        if let View::App(id) = &self.view
            && !apps.iter().any(|a| &a.id == id)
        {
            self.view = View::App(first.id.clone());
        }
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
    /// A file picker is open: its dialog may come to the front, and the panel waits for it.
    pub picking: bool,
}

/// Whether the pid of a window is that of one of the web views' browsers.
pub fn of_browser(pid: u32, browsers: &[Option<u32>]) -> bool {
    pid != 0 && browsers.contains(&Some(pid))
}

/// Whether the web view for `view` should be visible right now.
pub fn visible(view: &View, state: &State, moving: bool, ready: bool) -> bool {
    ready && *view == state.view && (state.open || moving)
}

// ---- Place & Live Drag-Resize

#[cfg(test)]
pub const WIDTH: f32 = DEFAULT_WIDTH as f32;
#[cfg(test)]
pub const HEIGHT: f32 = DEFAULT_HEIGHT as f32;
pub const RADIUS: f32 = 8.0;

/// Places the panel at default size (`900 x 650`).
#[allow(dead_code)]
pub fn place(capsule: &RECT, apps: Option<&RECT>, screen: &Screen, at_top: bool) -> RECT {
    place_sized(capsule, apps, screen, at_top, DEFAULT_WIDTH, DEFAULT_HEIGHT)
}

/// Places the panel at `target_w x target_h` logical px, clamped to valid bounds and monitor work area.
pub fn place_sized(capsule: &RECT, apps: Option<&RECT>, screen: &Screen, at_top: bool, target_w: i32, target_h: i32) -> RECT {
    let gap = (GAP * height(capsule) as f32 / 48.0).round() as i32;
    let work = &screen.work;
    let lw = target_w.clamp(MIN_WIDTH, MAX_WIDTH) as f32;
    let lh = target_h.clamp(MIN_HEIGHT, MAX_HEIGHT) as f32;
    let w = ((lw * screen.scale).round() as i32).min(width(work)).max(1);
    let h = ((lh * screen.scale).round() as i32).max(1);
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

/// Which free border/corner of the popup is under the pointer for drag-resizing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeEdge {
    Top,
    Bottom,
    Right,
    TopRight,
    BottomRight,
}

/// Hit-tests the popup's resize grip in client pixels.
/// Keeps clear of the Close button (`12px` right margin, `8px` top margin).
pub fn hit_test_resize(x: i32, y: i32, w: i32, h: i32, scale: f32, at_top: bool) -> Option<ResizeEdge> {
    if x < 0 || y < 0 || x > w || y > h {
        return None;
    }
    let grip = (8.0 * scale).round().max(6.0) as i32;
    let corner = (11.0 * scale).round().max(9.0) as i32;
    let on_right = x >= w - grip;
    if at_top {
        let on_bottom = y >= h - grip;
        if (x >= w - corner && on_bottom) || (on_right && y >= h - corner) {
            Some(ResizeEdge::BottomRight)
        } else if on_bottom {
            Some(ResizeEdge::Bottom)
        } else if on_right {
            Some(ResizeEdge::Right)
        } else {
            None
        }
    } else {
        let on_top = y < grip;
        if (x >= w - corner && on_top) || (on_right && y < corner) {
            Some(ResizeEdge::TopRight)
        } else if on_top {
            Some(ResizeEdge::Top)
        } else if on_right {
            Some(ResizeEdge::Right)
        } else {
            None
        }
    }
}

/// Clamps a live drag-resize rectangle to configured min/max logical bounds and monitor work area,
/// keeping the Dock-anchored corner (`left` + `bottom`, or `left` + `top` for top Dock) stationary.
pub fn clamp_drag_rect(proposed: RECT, anchor: RECT, work: &RECT, scale: f32, at_top: bool) -> RECT {
    let left = anchor.left;
    let min_w = ((MIN_WIDTH as f32 * scale).round() as i32).min(work.right - left).max(1);
    let max_w = ((MAX_WIDTH as f32 * scale).round() as i32).min(work.right - left).max(min_w);
    let w = width(&proposed).clamp(min_w, max_w);

    if at_top {
        let top = anchor.top;
        let min_h = ((MIN_HEIGHT as f32 * scale).round() as i32).min(work.bottom - top).max(1);
        let max_h = ((MAX_HEIGHT as f32 * scale).round() as i32).min(work.bottom - top).max(min_h);
        let h = height(&proposed).clamp(min_h, max_h);
        RECT { left, top, right: left + w, bottom: top + h }
    } else {
        let bottom = anchor.bottom;
        let min_h = ((MIN_HEIGHT as f32 * scale).round() as i32).min(bottom - work.top).max(1);
        let max_h = ((MAX_HEIGHT as f32 * scale).round() as i32).min(bottom - work.top).max(min_h);
        let h = height(&proposed).clamp(min_h, max_h);
        RECT { left, top: bottom - h, right: left + w, bottom }
    }
}

// ---- Motion

pub const OPENING: f32 = 180.0;
pub const CLOSING: f32 = 130.0;
/// How far the panel rises, logical px.
const RISE: f32 = 16.0;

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

    pub fn shown(&self) -> f32 {
        1.0 - (1.0 - self.at).powi(3)
    }

    pub fn offset(&self, scale: f32) -> i32 {
        (RISE * scale * (1.0 - self.shown())).round() as i32
    }
}

pub const GLASS_WAIT: Duration = Duration::from_millis(200);

// ---- Picture (logical px)

pub const HEADER: f32 = 44.0;
const TAB_Y: f32 = 8.0;
const TAB_H: f32 = 28.0;
const TAB_PAD: f32 = 2.0;
const TAB_GAP: f32 = 2.0;
const TAB_ICON: f32 = 14.0;
const COMPACT_TAB_W: f32 = 34.0;
const RIGHT_MARGIN: f32 = 12.0;
const BTN_SIZE: f32 = 28.0;
const BTN_STEP: f32 = 32.0;

fn right_buttons(w: f32) -> [(Box2, Part); 4] {
    let close = Box2::new(w - RIGHT_MARGIN - BTN_SIZE, TAB_Y, BTN_SIZE, BTN_SIZE);
    let pin = Box2::new(close.x - BTN_STEP, TAB_Y, BTN_SIZE, BTN_SIZE);
    let settings = Box2::new(pin.x - BTN_STEP, TAB_Y, BTN_SIZE, BTN_SIZE);
    let refresh = Box2::new(settings.x - BTN_STEP, TAB_Y, BTN_SIZE, BTN_SIZE);
    [
        (refresh, Part::Refresh),
        (settings, Part::Settings),
        (pin, Part::Pin),
        (close, Part::Close),
    ]
}

/// Computed tab layout inside the popup header (logical px).
#[derive(Clone, Debug)]
pub struct HeaderTabs {
    pub strip: Box2,
    pub tabs: Vec<Box2>,
    pub compact: bool,
    pub content_width: f32,
}

impl HeaderTabs {
    pub fn compute(apps: &[AppEntry], panel_w: f32, fonts: Option<&Fonts>, look: Option<&Look>) -> HeaderTabs {
        let refresh_x = panel_w - RIGHT_MARGIN - BTN_SIZE - 3.0 * BTN_STEP;
        let max_strip_w = (refresh_x - 12.0 - 12.0).max(38.0);
        let n = apps.len();
        if n == 0 {
            return HeaderTabs { strip: Box2::new(12.0, TAB_Y, 0.0, TAB_H), tabs: vec![], compact: false, content_width: 0.0 };
        }

        let named_widths: Vec<f32> = apps
            .iter()
            .map(|app| {
                let text_w = match (fonts, look) {
                    (Some(f), Some(l)) => {
                        let k = l.text.min(1.25);
                        f.measure(&app.name, &l.font, Type::new(12.5 * k * 8.0).bold()) / 8.0
                    }
                    _ => app.name.chars().count() as f32 * 6.8,
                };
                (8.0 + TAB_ICON + 6.0 + text_w.ceil() + 8.0).clamp(68.0, 128.0)
            })
            .collect();
        let named_total: f32 = 2.0 * TAB_PAD + named_widths.iter().sum::<f32>() + (n.saturating_sub(1) as f32) * TAB_GAP;

        let (compact, widths) = if named_total <= max_strip_w {
            (false, named_widths)
        } else {
            let compact_total = 2.0 * TAB_PAD + (n as f32) * COMPACT_TAB_W + (n.saturating_sub(1) as f32) * TAB_GAP;
            let tab_w = if compact_total <= max_strip_w {
                COMPACT_TAB_W
            } else {
                // Keep comfortable touch target; horizontal scroll handles overflow if very many apps.
                COMPACT_TAB_W.min(((max_strip_w - 2.0 * TAB_PAD - (n.saturating_sub(1) as f32) * TAB_GAP) / n as f32).max(28.0))
            };
            (true, vec![tab_w; n])
        };

        let content_width = 2.0 * TAB_PAD + widths.iter().sum::<f32>() + (n.saturating_sub(1) as f32) * TAB_GAP;
        let strip = Box2::new(12.0, TAB_Y, content_width.min(max_strip_w), TAB_H);
        let mut tabs = Vec::with_capacity(n);
        let mut x = strip.x + TAB_PAD;
        for w in widths {
            tabs.push(Box2::new(x, TAB_Y + TAB_PAD, w, TAB_H - 2.0 * TAB_PAD));
            x += w + TAB_GAP;
        }
        HeaderTabs { strip, tabs, compact, content_width }
    }

    pub fn max_scroll(&self) -> f32 {
        (self.content_width - self.strip.w).max(0.0)
    }
}

/// The page's place under the header and its line, in device px of the panel.
pub fn page(size: (u32, u32), scale: f32) -> RECT {
    let foot = (RADIUS * scale).round() as i32;
    RECT { left: 0, top: header_end(scale), right: size.0 as i32, bottom: (size.1 as i32 - foot).max(header_end(scale) + 1) }
}

fn header_end(scale: f32) -> i32 {
    ((HEADER + 1.0) * scale).round() as i32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Tab(usize),
    Refresh,
    Settings,
    Pin,
    Close,
}

/// The control under a point of the panel, in logical px; `w` is the panel's width.
pub fn part_at(x: f32, y: f32, w: f32, tabs: &HeaderTabs, scroll: f32) -> Option<Part> {
    if tabs.strip.contains(x, y) {
        let sx = x + scroll.clamp(0.0, tabs.max_scroll());
        for (i, b) in tabs.tabs.iter().enumerate() {
            if b.contains(sx, y) {
                return Some(Part::Tab(i));
            }
        }
    }
    right_buttons(w).into_iter().find(|(b, _)| b.contains(x, y)).map(|(_, p)| p)
}

/// What is under the header.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Content<'a> {
    /// A web page (app or Settings): wash is painted only on the header and bottom corner strip.
    Page,
    /// A centered message while loading or on error.
    Note(&'a str),
}

pub struct Face<'a> {
    pub state: &'a State,
    pub apps: &'a [AppEntry],
    pub badges: &'a [bool],
    pub tabs: &'a HeaderTabs,
    pub tab_scroll: f32,
    pub look: &'a Look,
    pub palette: Palette,
    /// The wash over the glass, or the fill in its place.
    pub ground: Color,
    pub scale: f32,
    pub at_top: bool,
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

    fn text(&self, s: &str, t: Type, r: Box2, c: Color) -> Result<()> {
        let k = self.f.look.text.min(1.25);
        self.c.text(s, &self.f.look.font, Type { size: t.size * k * self.f.scale, ..t }, r.scaled(self.f.scale), c)
    }

    fn symbol(&self, glyph: &str, size: f32, r: Box2, c: Color) -> Result<()> {
        self.c.symbol(glyph, size * self.f.scale, r.scaled(self.f.scale), c)
    }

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
        match face.content {
            Content::Page => {
                c.clipped(Box2::new(0.0, 0.0, w, header_end(face.scale) as f32), || ground(c))?;
                let foot = page(size, face.scale).bottom as f32;
                c.clipped(Box2::new(0.0, foot, w, h - foot), || ground(c))?;
            }
            Content::Note(_) => ground(c)?,
        }
        let pen = Pen { c, f: face };
        header(&pen, w / face.scale, h / face.scale)?;
        match face.content {
            Content::Page => Ok(()),
            Content::Note(text) => pen.text(
                text,
                Type::new(13.0).align(Align::Center).wrap(),
                Box2::new(60.0, h / face.scale / 2.0 - 10.0, (w / face.scale - 120.0).max(40.0), 80.0),
                face.palette.text_secondary,
            ),
        }
    })
}

fn header(pen: &Pen, w: f32, h: f32) -> Result<()> {
    let p = &pen.f.palette;
    let tabs = pen.f.tabs;
    let scroll = pen.f.tab_scroll.clamp(0.0, tabs.max_scroll());

    if !tabs.tabs.is_empty() {
        pen.fill(tabs.strip, 6.0, fade(p.hover, 0.8))?;
        let s = pen.f.scale;
        pen.c.clipped(tabs.strip.scaled(s), || {
            for (i, app) in pen.f.apps.iter().enumerate() {
                let Some(&raw_r) = tabs.tabs.get(i) else { break };
                let r = Box2::new(raw_r.x - scroll, raw_r.y, raw_r.w, raw_r.h);
                if r.x + r.w < tabs.strip.x || r.x > tabs.strip.x + tabs.strip.w {
                    continue;
                }
                let on = pen.f.state.active_app() == Some(app.id.as_str());
                if on {
                    pen.fill(r, 4.5, p.hover)?;
                } else {
                    pen.plate(Part::Tab(i), r, 4.5)?;
                }
                let ink = if on { p.text } else { p.text_secondary };
                let icon_px = TAB_ICON * s;
                let iy = (r.y + (r.h - TAB_ICON) / 2.0) * s;
                if tabs.compact {
                    let ix = (r.x + (r.w - TAB_ICON) / 2.0) * s;
                    pen.c.app_icon(&app.icon, ix, iy, icon_px, ink)?;
                    if pen.f.badges.get(i).copied().unwrap_or(false) {
                        pen.c.circle(ix + icon_px * 0.92, iy + icon_px * 0.14, 2.7 * s, p.accent)?;
                    }
                } else {
                    let ix = (r.x + 8.0) * s;
                    pen.c.app_icon(&app.icon, ix, iy, icon_px, ink)?;
                    if pen.f.badges.get(i).copied().unwrap_or(false) {
                        pen.c.circle(ix + icon_px * 0.92, iy + icon_px * 0.14, 2.6 * s, p.accent)?;
                    }
                    let tx = r.x + 8.0 + TAB_ICON + 6.0;
                    let text_box = Box2::new(tx, r.y, (r.x + r.w - tx - 6.0).max(1.0), r.h);
                    let t = Type::new(12.5).align(Align::Left);
                    pen.text(&app.name, if on { t.bold() } else { t }, text_box, ink)?;
                }
            }
            Ok(())
        })?;
    }

    let [(refresh, _), (settings, _), (pin, _), (close, _)] = right_buttons(w);
    let in_settings = pen.f.state.view == View::Settings;
    let pinned = pen.f.state.pinned;

    pen.plate(Part::Refresh, refresh, 5.0)?;
    pen.symbol("\u{E72C}", 13.0, refresh, p.text_secondary)?;

    if in_settings {
        pen.fill(settings, 5.0, p.pressed)?;
    }
    pen.plate(Part::Settings, settings, 5.0)?;
    pen.symbol("\u{E713}", 13.0, settings, if in_settings { p.accent } else { p.text_secondary })?;

    if pinned {
        pen.fill(pin, 5.0, p.pressed)?;
    }
    pen.plate(Part::Pin, pin, 5.0)?;
    pen.symbol(if pinned { "\u{E840}" } else { "\u{E718}" }, 13.0, pin, if pinned { p.accent } else { p.text_secondary })?;

    pen.plate(Part::Close, close, 5.0)?;
    pen.symbol("\u{E8BB}", 10.0, close, p.text_secondary)?;

    // Subtle 2-stroke corner resize cue (top-right for bottom Dock, bottom-right for top Dock).
    let s = pen.f.scale;
    let cue = fade(p.text_secondary, 0.35);
    if pen.f.at_top {
        pen.c.line((w - 8.5) * s, (h - 2.5) * s, (w - 2.5) * s, (h - 8.5) * s, 1.1 * s, cue)?;
        pen.c.line((w - 5.2) * s, (h - 2.5) * s, (w - 2.5) * s, (h - 5.2) * s, 1.1 * s, cue)?;
    } else {
        pen.c.line((w - 8.5) * s, 2.5 * s, (w - 2.5) * s, 8.5 * s, 1.1 * s, cue)?;
        pen.c.line((w - 5.2) * s, 2.5 * s, (w - 2.5) * s, 5.2 * s, 1.1 * s, cue)?;
    }

    pen.fill(Box2::new(0.0, HEADER, w, 1.0), 0.0, p.divider)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock;
    use crate::dock::tests::{SCREEN, r};
    use crate::presets;

    #[test]
    fn a_button_opens_switches_and_closes() {
        let mut s = State::default();
        assert_eq!(s.press_app("calendar"), Change::Open);
        assert_eq!(s.press_app("whatsapp"), Change::Redraw);
        assert!(s.open && s.active_app() == Some("whatsapp"));
        assert_eq!(s.press_app("whatsapp"), Change::Close);
        assert!(!s.open);
        assert_eq!(s.press_app("whatsapp"), Change::Open);
        assert_eq!(s.show_app("whatsapp"), Change::None, "the menu's Open never closes");
    }

    #[test]
    fn settings_toggle_returns_to_last_active_app() {
        let mut s = State::new("calendar");
        s.show_app("whatsapp");
        assert_eq!(s.toggle_settings(), Change::Redraw);
        assert_eq!(s.view, View::Settings);
        assert_eq!(s.toggle_settings(), Change::Redraw);
        assert_eq!(s.view, View::App("whatsapp".into()));
    }

    #[test]
    fn a_click_elsewhere_and_esc_close_it_unless_it_is_pinned() {
        let mut s = State::default();
        assert_eq!(s.dismiss(), Change::None, "nothing is open");
        s.press_app("calendar");
        assert_eq!(s.toggle_pin(), Change::Redraw);
        assert_eq!(s.dismiss(), Change::None);
        assert!(s.open);
        assert_eq!(s.press_app("whatsapp"), Change::Redraw);
        assert_eq!(s.close(), Change::Close, "the close button closes a pinned one too");
        assert!(s.pinned, "the pin stays for the next time");
        assert_eq!(s.toggle_pin(), Change::None);
        s.press_app("calendar");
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
    fn custom_sizes_and_drag_resize_clamping_work_within_bounds_and_monitor() {
        let capsule = r(85, 1380, 323, 1440);
        let p = place_sized(&capsule, None, &SCREEN, false, 520, 650);
        assert_eq!((dock::width(&p), dock::height(&p)), (650, 813));

        // Dragging beyond max/min and work area clamps cleanly while anchoring bottom-left.
        let anchor = r(85, 557, 1210, 1370);
        let too_small = clamp_drag_rect(r(85, 1200, 200, 1370), anchor, &SCREEN.work, 1.25, false);
        assert_eq!(too_small.left, 85);
        assert_eq!(too_small.bottom, 1370);
        assert_eq!(dock::width(&too_small), (MIN_WIDTH as f32 * 1.25).round() as i32);
        assert_eq!(dock::height(&too_small), (MIN_HEIGHT as f32 * 1.25).round() as i32);

        let too_large = clamp_drag_rect(r(85, -500, 4000, 1370), anchor, &SCREEN.work, 1.25, false);
        assert_eq!(too_large.left, 85);
        assert_eq!(too_large.bottom, 1370);
        assert_eq!(too_large.top, SCREEN.work.top, "clamps cleanly inside monitor work area when MAX_HEIGHT exceeds available height");
        assert!(too_large.right <= SCREEN.work.right);
        assert_eq!(dock::width(&too_large), (MAX_WIDTH as f32 * 1.25).round() as i32);
        assert_eq!(dock::height(&too_large), 1370);

        // On a taller display, MAX_HEIGHT is the binding cap.
        let tall_work = r(0, 0, 3840, 2100);
        let tall_anchor = r(85, 1000, 1210, 2000);
        let capped = clamp_drag_rect(r(85, 0, 3000, 2000), tall_anchor, &tall_work, 1.0, false);
        assert_eq!((dock::width(&capped), dock::height(&capped)), (MAX_WIDTH, MAX_HEIGHT));
    }

    #[test]
    fn resize_hit_test_finds_top_right_edges_without_blocking_close_button() {
        let (w, h, scale) = (900, 650, 1.0);
        assert_eq!(hit_test_resize(896, 3, w, h, scale, false), Some(ResizeEdge::TopRight));
        assert_eq!(hit_test_resize(400, 3, w, h, scale, false), Some(ResizeEdge::Top));
        assert_eq!(hit_test_resize(896, 300, w, h, scale, false), Some(ResizeEdge::Right));
        // Close button center (900 - 26 = 874, y = 22) must NOT trigger resize!
        assert_eq!(hit_test_resize(874, 22, w, h, scale, false), None);
        // Top dock flips vertical grip to bottom-right.
        assert_eq!(hit_test_resize(896, 646, w, h, scale, true), Some(ResizeEdge::BottomRight));
        assert_eq!(hit_test_resize(400, 646, w, h, scale, true), Some(ResizeEdge::Bottom));
        assert_eq!(hit_test_resize(400, 3, w, h, scale, true), None);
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
        let apps = presets::default_apps();
        let tabs = HeaderTabs::compute(&apps, WIDTH, None, None);
        assert!(!tabs.compact);
        assert_eq!(part_at(tabs.tabs[0].x + 10.0, 22.0, WIDTH, &tabs, 0.0), Some(Part::Tab(0)));
        assert_eq!(part_at(tabs.tabs[1].x + 10.0, 22.0, WIDTH, &tabs, 0.0), Some(Part::Tab(1)));
        for (w, part) in [(WIDTH, Part::Refresh), (WIDTH, Part::Settings), (WIDTH, Part::Pin), (WIDTH, Part::Close), (520.0, Part::Close)] {
            let from_right = match part {
                Part::Refresh => 122.0,
                Part::Settings => 90.0,
                Part::Pin => 58.0,
                _ => 26.0,
            };
            let t = HeaderTabs::compute(&apps, w, None, None);
            assert_eq!(part_at(w - from_right, 22.0, w, &t, 0.0), Some(part));
        }
        assert_eq!(part_at(200.0, 300.0, WIDTH, &tabs, 0.0), None);
    }

    #[test]
    fn header_switches_to_compact_tabs_when_many_apps_fill_narrow_width() {
        let apps: Vec<AppEntry> = presets::CATALOG.iter().take(8).map(|p| p.to_entry()).collect();
        let tabs = HeaderTabs::compute(&apps, 480.0, None, None);
        assert!(tabs.compact, "8 apps at 480px switches to compact icons");
        assert_eq!(tabs.tabs.len(), 8);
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
        let browsers = [Some(5), Some(7)];
        assert!(of_browser(7, &browsers) && of_browser(5, &[Some(5), None]));
        assert!(!of_browser(9, &browsers) && !of_browser(0, &[None, None]) && !of_browser(0, &[Some(0), None]));
        let mut s = State::default();
        s.press_app("whatsapp");
        for (pid, ends) in [(7, false), (5, false), (9, true)] {
            let whose = Whose { browser: of_browser(pid, &browsers), ..Whose::default() };
            let change = if whose.ends_panel(true, Hold::default()) { s.dismiss() } else { Change::None };
            assert_eq!(change == Change::Close, ends, "pid {pid}");
        }
    }

    #[test]
    fn a_switch_shows_one_view_and_hides_the_other_and_reloads_neither() {
        let mut s = State::new("calendar");
        let cal = View::App("calendar".into());
        let wa = View::App("whatsapp".into());
        assert!(!visible(&cal, &s, false, true));
        s.press_app("calendar");
        assert!(visible(&cal, &s, true, true));
        assert!(!visible(&wa, &s, true, true));
        s.press_app("whatsapp");
        assert!(!visible(&cal, &s, false, true));
        assert!(visible(&wa, &s, false, true));
        assert!(!visible(&wa, &s, false, false), "not before its page is ready");
        s.press_app("whatsapp");
        assert!(visible(&wa, &s, true, true), "stays while closing animation runs");
        assert!(!visible(&wa, &s, false, true));
    }
}
