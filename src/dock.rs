//! Where the RustyFiles Dock is, and where the capsule goes beside it.
//!
//! The Dock publishes no position for add-ons, so its islands are found from outside: windows of `rustyfiles.exe` of GPUI's class
//! whose region (the glass) is a rounded shape lying along the bottom or the top edge of the main monitor.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{COMPLEXREGION, GetMonitorInfoW, GetWindowRgnBox, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow, NULLREGION};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible};
use windows::core::{BOOL, PWSTR};

/// The gap the Dock keeps between its islands and under its panels, in dock units.
pub const GAP: f32 = 8.0;
/// The height of a side island in dock units: its glass height divided by this is the size of one unit in device px.
pub const ISLAND_HEIGHT: f32 = 48.0;
/// RustyFiles makes an island's window region 1 px larger than the glass on every side, to keep its smooth edge.
const REGION_SLACK: i32 = 1;

pub fn width(r: &RECT) -> i32 {
    r.right - r.left
}

pub fn height(r: &RECT) -> i32 {
    r.bottom - r.top
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Island {
    pub hwnd: isize,
    pub pid: u32,
    /// The visible glass, screen px.
    pub glass: RECT,
    /// The whole window: the room the island may grow into under the pointer, with a transparent margin.
    pub window: RECT,
    pub visible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dock {
    /// The leftmost island: Start, or Start and Search.
    pub left: Island,
    /// The next island to the right (the pinned apps), if there is one.
    pub next: Option<Island>,
    pub at_top: bool,
    /// The background RustyFiles draws behind all islands when it shows one bar.
    pub backdrop: Option<(isize, RECT)>,
}

impl Dock {
    pub fn unit(&self) -> f32 {
        height(&self.left.glass) as f32 / ISLAND_HEIGHT
    }

    /// How far right the capsule's surroundings are free, even while the pinned apps grow under the pointer.
    /// An island's window is wider than its glass by a fixed margin and by the room it grows into; the left island only has the margin.
    pub fn reach(&self, screen: &Screen) -> i32 {
        let Some(next) = &self.next else { return screen.monitor.right };
        let margin = (self.left.glass.left - self.left.window.left).max(0);
        let growth = (next.glass.left - next.window.left - margin).max(0);
        next.glass.left - growth
    }

    pub fn shares_background(&self, capsule: &RECT) -> bool {
        self.backdrop.is_some_and(|(_, band)| {
            band.left <= capsule.left && band.top <= capsule.top && band.right >= capsule.right && band.bottom >= capsule.bottom
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub monitor: RECT,
    pub work: RECT,
    /// Device px per logical px.
    pub scale: f32,
}

/// The main monitor.
pub fn screen() -> Option<Screen> {
    unsafe {
        let monitor: HMONITOR = MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let (mut x, mut y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        Some(Screen { monitor: info.rcMonitor, work: info.rcWork, scale: x as f32 / 96.0 })
    }
}

/// Every resting island on the main monitor, from left to right, and the shared backgrounds.
pub fn islands(screen: &Screen) -> (Vec<Island>, Vec<(u32, isize, RECT)>) {
    unsafe extern "system" fn each(h: HWND, list: LPARAM) -> BOOL {
        let mut class = [0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut class) } as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        let backdrop = matches!(class.as_str(), "rustyfiles.DockBackdropGlass" | "rustyfiles.DockBackdropLayered");
        if backdrop || class == "GPUI::Window" {
            unsafe { (*(list.0 as *mut Vec<(HWND, bool)>)).push((h, backdrop)) };
        }
        true.into()
    }
    let mut windows: Vec<(HWND, bool)> = Vec::new();
    let mut found = Vec::new();
    let mut backdrops = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&raw mut windows as isize));
        for (h, backdrop) in windows {
            let (mut window, mut region) = (RECT::default(), RECT::default());
            let kind = GetWindowRgnBox(h, &mut region);
            if GetWindowRect(h, &mut window).is_err() {
                continue;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let visible = IsWindowVisible(h).as_bool();
            let shape = RECT { left: window.left + region.left, top: window.top + region.top, right: window.left + region.right, bottom: window.top + region.bottom };
            if backdrop {
                if visible && kind != NULLREGION {
                    backdrops.push((pid, h.0 as isize, if kind.0 == 0 { window } else { shape }));
                }
                continue;
            }
            if kind != COMPLEXREGION {
                continue;
            }
            let glass = RECT { left: shape.left + REGION_SLACK, top: shape.top + REGION_SLACK, right: shape.right - REGION_SLACK, bottom: shape.bottom - REGION_SLACK };
            if on_edge(&glass, &screen.monitor, screen.scale) && is_rustyfiles(pid) {
                found.push(Island { hwnd: h.0 as isize, pid, glass, window, visible });
            }
        }
    }
    found.sort_by_key(|i| i.glass.left);
    (found, backdrops)
}

pub fn find(screen: &Screen) -> Option<Dock> {
    let (islands, backdrops) = islands(screen);
    let mut dock = pick(&islands, &screen.monitor)?;
    let g = dock.left.glass;
    dock.backdrop = backdrops
        .into_iter()
        .find(|(pid, _, b)| *pid == dock.left.pid && b.top <= g.top && b.bottom >= g.bottom && b.left <= g.left && b.right > g.right)
        .map(|(_, h, b)| (h, b));
    Some(dock)
}

/// Whether this glass is an island at rest: low, and along the monitor's bottom or top edge. (An open panel is taller, a preview is
/// higher up.)
fn on_edge(g: &RECT, monitor: &RECT, scale: f32) -> bool {
    let near = |a: i32, b: i32| ((a - b).abs() as f32) <= 16.0 * scale;
    let h = height(g) as f32;
    g.left >= monitor.left && g.right <= monitor.right && h >= 20.0 * scale && h <= 110.0 * scale && (near(g.bottom, monitor.bottom) || near(g.top, monitor.top))
}

/// The left island and its neighbour. Visible islands count first; a Dock that is wholly hidden is still a Dock (not shown).
fn pick(found: &[Island], monitor: &RECT) -> Option<Dock> {
    let any_visible = found.iter().any(|i| i.visible);
    let candidates = || found.iter().filter(move |i| i.visible || !any_visible);
    let first = candidates().min_by_key(|i| i.glass.left)?;
    let at_top = first.glass.top - monitor.top < monitor.bottom - first.glass.bottom;
    let edge = |g: &RECT| if at_top { g.top } else { g.bottom };
    // A panel that grows out of the island starts as a second window in the same corner: the island is the smaller one.
    let left = candidates()
        .filter(|i| i.pid == first.pid && i.glass.left.abs_diff(first.glass.left) <= 1 && edge(&i.glass).abs_diff(edge(&first.glass)) <= 1)
        .min_by_key(|i| (height(&i.glass), width(&i.glass)))?;
    let next = candidates()
        .filter(|i| i.pid == left.pid && i.glass.left >= left.glass.right - 1 && edge(&i.glass).abs_diff(edge(&left.glass)) <= 2)
        .min_by_key(|i| i.glass.left);
    Some(Dock { left: *left, next: next.copied(), at_top, backdrop: None })
}

fn is_rustyfiles(pid: u32) -> bool {
    program(pid).ends_with("\\rustyfiles.exe")
}

/// The path of a process's program, in small letters; empty when Windows does not say.
pub fn program(pid: u32) -> String {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut path = [0u16; 1024];
        let mut n = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(process);
        if ok { String::from_utf16_lossy(&path[..n as usize]).to_lowercase() } else { String::new() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// Between the left island and the pinned apps.
    Beside,
    /// Over the left island: there is no room beside it.
    Above,
    /// No Dock on the screen: the bottom left corner of the work area.
    Free,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub rect: RECT,
    /// Icons without their names.
    pub compact: bool,
    pub spot: Spot,
    /// Device px per dock unit.
    pub unit: f32,
}

/// The capsule's place for the widths (dock units) it wants with and without names.
pub fn place(dock: &Dock, screen: &Screen, full: f32, compact: f32) -> Slot {
    let g = dock.left.glass;
    let unit = dock.unit();
    let gap = (GAP * unit).round() as i32;
    let px = |w: f32| (w * unit).ceil() as i32;
    let left = g.right + gap;
    let room = dock.reach(screen) - gap - left;
    for (w, is_compact) in [(px(full), false), (px(compact), true)] {
        if w <= room {
            return Slot { rect: RECT { left, top: g.top, right: left + w, bottom: g.bottom }, compact: is_compact, spot: Spot::Beside, unit };
        }
    }
    let top = if dock.at_top { g.bottom + gap } else { g.top - gap - height(&g) };
    let left = g.left.min(screen.monitor.right - px(full)).max(screen.monitor.left);
    Slot { rect: RECT { left, top, right: left + px(full), bottom: top + height(&g) }, compact: false, spot: Spot::Above, unit }
}

/// The capsule's place without a Dock: the bottom left of the work area, above the Windows taskbar.
pub fn place_free(screen: &Screen, full: f32) -> Slot {
    let unit = screen.scale;
    let px = |v: f32| (v * unit).round() as i32;
    let (left, bottom) = (screen.work.left + px(12.0), screen.work.bottom - px(GAP));
    let rect = RECT { left, top: bottom - px(ISLAND_HEIGHT), right: left + (full * unit).ceil() as i32, bottom };
    Slot { rect, compact: false, spot: Spot::Free, unit }
}

/// What has become of an island's window that is no longer found on the edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    Gone,
    /// Hidden, or slid off the screen: the Dock hides itself.
    Away,
    /// Still on the screen, but not a resting island.
    Elsewhere,
}

pub fn fate(hwnd: isize, screen: &Screen) -> Fate {
    let h = HWND(hwnd as _);
    let mut r = RECT::default();
    unsafe {
        if !IsWindow(Some(h)).as_bool() || GetWindowRect(h, &mut r).is_err() {
            return Fate::Gone;
        }
        let seen = r.bottom.min(screen.monitor.bottom) - r.top.max(screen.monitor.top);
        if IsWindowVisible(h).as_bool() && seen * 2 > height(&r) { Fate::Elsewhere } else { Fate::Away }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    Dock(Dock),
    /// The Dock is there but not shown.
    Hidden,
    /// There is no Dock.
    Free,
}

/// Follows the Dock over time: what one look at the windows says can be a moment in the middle of a change.
#[derive(Default)]
pub struct Tracker {
    dock: Option<Dock>,
    /// The left island is another one, farther along, since then.
    swapped: Option<Instant>,
    lost: Option<Instant>,
}

/// The islands show and hide one after the other: for this long, the pinned apps are not taken for the left island.
const SWAP: Duration = Duration::from_millis(700);
/// RustyFiles restarts its Dock after an update or a crash: for this long, the capsule waits for it.
const LOST: Duration = Duration::from_millis(1500);

impl Tracker {
    pub fn dock(&self) -> Option<&Dock> {
        self.dock.as_ref()
    }

    pub fn step(&mut self, found: Option<Dock>, fate: impl Fn(isize) -> Fate, now: Instant) -> Anchor {
        if let Some(d) = found {
            self.lost = None;
            let swapped = self.dock.is_some_and(|old| {
                old.left.hwnd != d.left.hwnd && d.left.glass.left > old.left.glass.right && fate(old.left.hwnd) != Fate::Gone
            });
            if swapped && now - *self.swapped.get_or_insert(now) < SWAP {
                return Anchor::Hidden;
            }
            self.swapped = None;
            self.dock = Some(d);
            return if d.left.visible { Anchor::Dock(d) } else { Anchor::Hidden };
        }
        self.swapped = None;
        let Some(old) = self.dock else { return Anchor::Free };
        if fate(old.left.hwnd) == Fate::Away {
            self.lost = None;
            return Anchor::Hidden;
        }
        if now - *self.lost.get_or_insert(now) < LOST {
            return Anchor::Hidden;
        }
        self.dock = None;
        self.lost = None;
        Anchor::Free
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn r(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    /// 2560 x 1440 at 125 %, as measured on a live Dock (RustyFiles 1.3.5) with the search field on.
    pub const SCREEN: Screen = Screen { monitor: RECT { left: 0, top: 0, right: 2560, bottom: 1440 }, work: RECT { left: 0, top: 0, right: 2560, bottom: 1380 }, scale: 1.25 };
    const FULL: f32 = 190.0;
    const COMPACT: f32 = 96.0;

    fn island(hwnd: isize, window: RECT, glass: RECT) -> Island {
        Island { hwnd, pid: 7, glass, window, visible: true }
    }

    fn measured() -> Vec<Island> {
        vec![
            island(3, r(2046, 1375, 2559, 1449), r(2060, 1380, 2545, 1440)),
            island(2, r(335, 1307, 2114, 1449), r(399, 1380, 2050, 1440)),
            island(1, r(1, 1375, 403, 1449), r(15, 1380, 389, 1440)),
        ]
    }

    /// The same Dock with the left island `w` px wide.
    pub fn dock(w: i32) -> Dock {
        let mut all = measured();
        all[2].glass.right = 15 + w;
        all[2].window.right = 29 + w;
        pick(&all, &SCREEN.monitor).unwrap()
    }

    #[test]
    fn the_leftmost_island_and_its_neighbour_are_found_in_any_order() {
        for turn in 0..3 {
            let mut all = measured();
            all.rotate_left(turn);
            let d = pick(&all, &SCREEN.monitor).unwrap();
            assert_eq!((d.left.hwnd, d.next.unwrap().hwnd, d.at_top), (1, 2, false));
            assert_eq!(d.unit(), 1.25);
        }
        assert!(pick(&[], &SCREEN.monitor).is_none());
    }

    #[test]
    fn a_wide_gap_takes_the_names_and_the_islands_own_height() {
        let s = place(&dock(60), &SCREEN, FULL, COMPACT);
        assert_eq!((s.spot, s.compact), (Spot::Beside, false));
        assert_eq!(s.rect, r(85, 1380, 85 + 238, 1440), "8 units right of Start, 190 units wide");
    }

    #[test]
    fn a_narrower_gap_takes_the_icons_only() {
        let s = place(&dock(130), &SCREEN, FULL, COMPACT);
        assert_eq!((s.spot, s.compact), (Spot::Beside, true));
        assert_eq!(s.rect, r(155, 1380, 275, 1440));
    }

    #[test]
    fn without_room_it_stands_above_the_left_island_and_touches_nothing() {
        let d = dock(374);
        let s = place(&d, &SCREEN, FULL, COMPACT);
        assert_eq!((s.spot, s.compact), (Spot::Above, false));
        assert_eq!(s.rect, r(15, 1310, 253, 1370));
        assert!(s.rect.bottom < d.left.glass.top);
    }

    #[test]
    fn the_capsule_never_reaches_the_pinned_apps_even_when_they_grow() {
        // 64 px of the window's margin less the 14 every island has: the apps grow 50 px
        assert_eq!(dock(60).reach(&SCREEN), 349);
        for w in 40..380 {
            let s = place(&dock(w), &SCREEN, FULL, COMPACT);
            if s.spot == Spot::Beside {
                assert!(s.rect.left == 15 + w + 10 && s.rect.right + 10 <= 349, "left island {w} px wide");
            }
        }
    }

    #[test]
    fn a_merged_dock_has_the_rest_of_the_screen() {
        let d = pick(&measured()[2..], &SCREEN.monitor).unwrap();
        assert!(d.next.is_none());
        let s = place(&d, &SCREEN, FULL, COMPACT);
        assert_eq!((s.spot, s.rect.left), (Spot::Beside, 399));
        let wide = Dock { left: Island { glass: r(15, 1380, 2540, 1440), ..d.left }, ..d };
        assert_eq!(place(&wide, &SCREEN, FULL, COMPACT).spot, Spot::Above);
    }

    #[test]
    fn it_scales_with_the_dock_at_every_dpi() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
            let px = |v: f32| (v * scale) as i32;
            let screen = Screen { monitor: r(0, 0, px(2048.0), px(1152.0)), work: r(0, 0, px(2048.0), px(1104.0)), scale };
            let glass = r(px(12.0), px(1104.0), px(72.0), px(1152.0));
            let left = island(1, glass, glass);
            let apps = r(px(400.0), px(1104.0), px(900.0), px(1152.0));
            let d = Dock { left, next: Some(island(2, apps, apps)), at_top: false, backdrop: None };
            assert_eq!(d.unit(), scale);
            assert_eq!(place(&d, &screen, FULL, COMPACT).rect, r(px(80.0), px(1104.0), px(80.0) + (190.0 * scale).ceil() as i32, px(1152.0)));
            assert!(on_edge(&glass, &screen.monitor, scale));
        }
    }

    #[test]
    fn a_dock_at_the_top_has_the_capsule_under_it() {
        let mut d = dock(374);
        for i in [&mut d.left, d.next.as_mut().unwrap()] {
            (i.glass.top, i.glass.bottom) = (0, 60);
        }
        d.at_top = true;
        assert_eq!(place(&d, &SCREEN, FULL, COMPACT).rect, r(15, 70, 253, 130));
    }

    #[test]
    fn without_a_dock_it_stands_in_the_corner_of_the_work_area() {
        assert_eq!(place_free(&SCREEN, FULL).rect, r(15, 1310, 253, 1370));
    }

    #[test]
    fn open_panels_and_tooltips_are_no_islands() {
        assert!(!on_edge(&r(15, 440, 818, 1440), &SCREEN.monitor, 1.25), "the Start panel");
        assert!(!on_edge(&r(315, 1180, 570, 1360), &SCREEN.monitor, 1.25), "a preview");
        let mut all = measured();
        all.push(island(9, r(1, 1200, 800, 1449), r(15, 1330, 700, 1440)));
        let d = pick(&all, &SCREEN.monitor).unwrap();
        assert_eq!(d.left.hwnd, 1, "a panel growing out of the island is not the island");
        assert_eq!(d.next.unwrap().hwnd, 2);
    }

    #[test]
    fn the_capsule_hides_with_the_dock_and_waits_for_one_that_restarts() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut t = Tracker::default();
        assert_eq!(t.step(None, |_| Fate::Gone, t0), Anchor::Free, "no Dock at the start: at once");
        let d = dock(60);
        assert_eq!(t.step(Some(d), |_| Fate::Elsewhere, at(1)), Anchor::Dock(d));
        assert_eq!(t.step(None, |_| Fate::Away, at(9_000)), Anchor::Hidden, "hidden for as long as it likes");
        assert_eq!(t.step(None, |_| Fate::Gone, at(9_100)), Anchor::Hidden);
        assert_eq!(t.step(None, |_| Fate::Gone, at(10_700)), Anchor::Free);
        let hidden = Dock { left: Island { visible: false, ..d.left }, ..d };
        assert_eq!(t.step(Some(hidden), |_| Fate::Away, at(10_800)), Anchor::Hidden);
    }

    #[test]
    fn the_pinned_apps_are_not_the_left_island_while_the_dock_hides() {
        let t0 = Instant::now();
        let mut t = Tracker::default();
        let d = dock(60);
        t.step(Some(d), |_| Fate::Elsewhere, t0);
        let mut all = measured();
        all[2].visible = false;
        let apps_only = pick(&all, &SCREEN.monitor).unwrap();
        assert_eq!(apps_only.left.hwnd, 2);
        assert_eq!(t.step(Some(apps_only), |_| Fate::Away, t0), Anchor::Hidden);
        let later = t0 + Duration::from_secs(1);
        assert_eq!(t.step(Some(apps_only), |_| Fate::Away, later), Anchor::Dock(apps_only), "Start is switched off for good");
    }
}
