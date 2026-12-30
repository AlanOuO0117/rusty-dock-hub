//! The capsule beside the Start button: dynamic N-app buttons over HyperGlass.

use windows::core::Result;

use crate::config::{AppEntry, PillDensity};
use crate::dock::{self, Dock, Screen, Slot};
use crate::glass::{Box2, Canvas, Fonts, Type};
use crate::look::{Look, Palette};

/// Lengths in dock units (the capsule is 48 high).
const PAD: f32 = 4.0;
const BETWEEN: f32 = 2.0;
const ICON: f32 = 18.0;
const SIDE: f32 = 8.0;
const NAME_GAP: f32 = 5.0;
const NAME_SIZE: f32 = 12.0;
const MAX_NAME_W: f32 = 96.0;
/// Each compact button width (2 buttons => 4 + 43 + 2 + 43 + 4 = 96.0, matching v1).
const COMPACT_BTN: f32 = 43.0;
/// The unread dot's radius, in dock units.
const DOT: f32 = 3.2;

/// The unread dot's centre: on the icon's top right, where a badge sits.
fn dot(x: f32, y: f32, icon: f32) -> (f32, f32) {
    (x + icon * 0.9, y + icon * 0.14)
}

/// Width of an `n`-button compact (icons-only) capsule in dock units.
pub fn compact_width(count: usize) -> f32 {
    let n = count.max(1) as f32;
    2.0 * PAD + n * COMPACT_BTN + (n - 1.0) * BETWEEN
}

/// Where each button sits, in dock units from the capsule's left.
#[derive(Clone, Debug, PartialEq)]
pub struct Buttons {
    /// Width of each button's text label; `None` when in icons-only mode.
    names: Option<Vec<f32>>,
    count: usize,
}

impl Buttons {
    pub fn compact(count: usize) -> Buttons {
        Buttons { names: None, count: count.max(1) }
    }

    pub fn named(apps: &[AppEntry], fonts: &Fonts, look: &Look) -> Buttons {
        // (measured large, so that the hinting of a small size does not count)
        let widths = apps
            .iter()
            .map(|app| {
                let w = fonts.measure(&app.name, &look.font, Type::new(NAME_SIZE * look.text * 8.0).bold()) / 8.0;
                w.ceil().min(MAX_NAME_W)
            })
            .collect::<Vec<_>>();
        let count = widths.len().max(1);
        Buttons { names: Some(widths), count }
    }

    #[cfg(test)]
    pub fn from_name_widths(widths: Vec<f32>) -> Buttons {
        let count = widths.len().max(1);
        Buttons { names: Some(widths), count }
    }

    pub fn is_compact(&self) -> bool {
        self.names.is_none()
    }

    fn widths(&self) -> Vec<f32> {
        match &self.names {
            Some(ns) if !ns.is_empty() => ns.iter().map(|n| SIDE + ICON + NAME_GAP + n + SIDE).collect(),
            _ => vec![COMPACT_BTN; self.count.max(1)],
        }
    }

    pub fn width(&self) -> f32 {
        let ws = self.widths();
        let sum: f32 = ws.iter().sum();
        2.0 * PAD + sum + (ws.len().saturating_sub(1) as f32) * BETWEEN
    }

    pub fn plate(&self, index: usize) -> Box2 {
        let ws = self.widths();
        let idx = index.min(ws.len().saturating_sub(1));
        let mut x = PAD;
        for w in ws.iter().take(idx) {
            x += *w + BETWEEN;
        }
        Box2::new(x, PAD, ws[idx], 48.0 - 2.0 * PAD)
    }

    /// The button index under a point (in dock units). Together they fill the capsule.
    pub fn at(&self, x: f32) -> usize {
        let ws = self.widths();
        let mut edge = PAD;
        for (i, w) in ws.iter().enumerate() {
            let next_mid = edge + *w + BETWEEN / 2.0;
            if x < next_mid || i + 1 == ws.len() {
                return i;
            }
            edge += *w + BETWEEN;
        }
        0
    }

    /// The left of a button's icon, in the units of `plate`.
    fn icon_x(&self, plate: Box2, unit: f32) -> f32 {
        if self.names.is_some() { plate.x + SIDE * unit } else { plate.x + (plate.w - ICON * unit) / 2.0 }
    }
}

/// Whether this density setting prefers compact icons-only layout regardless of gap width.
pub fn prefers_compact(app_count: usize, density: PillDensity) -> bool {
    match density {
        PillDensity::IconsOnly => true,
        PillDensity::IconsAndNames => false,
        PillDensity::Auto => app_count >= 3,
    }
}

/// Places the capsule according to `PillDensity`, available Dock gap, and app count.
pub fn place_dock(dock: &Dock, screen: &Screen, named_width: f32, app_count: usize, density: PillDensity, current: Option<&Slot>) -> Slot {
    let cw = compact_width(app_count);
    if prefers_compact(app_count, density) {
        let mut slot = dock::place(dock, screen, cw, cw, current);
        slot.compact = true;
        slot
    } else {
        dock::place(dock, screen, named_width, cw, current)
    }
}

/// Places the capsule when no RustyFiles Dock is running.
pub fn place_free(screen: &Screen, named_width: f32, app_count: usize, density: PillDensity) -> Slot {
    let cw = compact_width(app_count);
    if prefers_compact(app_count, density) {
        let mut slot = dock::place_free(screen, cw);
        slot.compact = true;
        slot
    } else {
        dock::place_free(screen, named_width)
    }
}

pub struct Face<'a> {
    pub apps: &'a [AppEntry],
    pub buttons: &'a Buttons,
    pub look: &'a Look,
    pub palette: Palette,
    /// Fill the capsule itself: there is no glass.
    pub fill: Option<[f32; 4]>,
    pub hover: Option<usize>,
    pub pressed: Option<usize>,
    /// The active app index shown in the open panel.
    pub active: Option<usize>,
    /// Per-app unread dot visibility (aligned with `apps`).
    pub badges: &'a [bool],
}

pub fn paint(canvas: &mut Canvas, size: (u32, u32), face: &Face) -> Result<()> {
    canvas.render(size, |c| {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let unit = h / 48.0;
        let radius = face.look.radius_px(h);
        let p = &face.palette;
        if let Some(fill) = face.fill {
            c.fill(Box2::new(0.0, 0.0, w, h), radius, fill)?;
        }
        for (i, app) in face.apps.iter().enumerate() {
            let plate = face.buttons.plate(i).scaled(unit);
            let inner = (radius - PAD * unit).max(3.0 * unit).min(plate.h / 2.0);
            if face.pressed == Some(i) || face.active == Some(i) {
                c.fill(plate, inner, p.pressed)?;
            } else if face.hover == Some(i) {
                c.fill(plate, inner, p.hover)?;
            }
            let icon = ICON * unit;
            let x = face.buttons.icon_x(plate, unit);
            let y = (h - icon) / 2.0;
            c.app_icon(&app.icon, x, y, icon, p.text)?;
            if face.badges.get(i).copied().unwrap_or(false) {
                let (cx, cy) = dot(x, y, icon);
                c.circle(cx, cy, DOT * unit, p.accent)?;
            }
            if !face.buttons.is_compact() {
                let left = x + icon + NAME_GAP * unit;
                let room = Box2::new(left, 0.0, (plate.x + plate.w - left - (SIDE - 2.0) * unit).max(1.0), h);
                c.text(&app.name, &face.look.font, Type::new(NAME_SIZE * face.look.text * unit).bold(), room, p.text)?;
            }
            if face.active == Some(i) {
                let (mark, thick) = (14.0 * unit, 3.0 * unit);
                c.fill(Box2::new(plate.x + (plate.w - mark) / 2.0, plate.y + plate.h - thick - 2.0 * unit, mark, thick), thick / 2.0, p.accent)?;
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock::Spot;
    use crate::dock::tests::{SCREEN, dock};

    #[test]
    fn the_compact_capsule_is_96_units_for_two_apps_and_scales_cleanly() {
        let b2 = Buttons::compact(2);
        assert_eq!(b2.width(), 96.0);
        assert_eq!((b2.at(0.0), b2.at(47.9), b2.at(48.1), b2.at(96.0)), (0, 0, 1, 1));

        let b4 = Buttons::compact(4);
        assert_eq!(b4.width(), 4.0 * 2.0 + 4.0 * 43.0 + 3.0 * 2.0);
        assert_eq!(b4.at(10.0), 0);
        assert_eq!(b4.at(60.0), 1);
        assert_eq!(b4.at(105.0), 2);
        assert_eq!(b4.at(155.0), 3);
    }

    #[test]
    fn the_named_capsule_holds_dynamic_names() {
        let b = Buttons::from_name_widths(vec![50.0, 60.0]);
        assert_eq!(b.width(), 4.0 + 89.0 + 2.0 + 99.0 + 4.0);
        assert_eq!(b.plate(1).x + b.plate(1).w, b.width() - PAD);
        assert_eq!((b.at(93.0), b.at(95.0)), (0, 1));
    }

    #[test]
    fn the_unread_dot_sits_inside_every_button_plate() {
        for b in [Buttons::compact(2), Buttons::from_name_widths(vec![50.0, 60.0])] {
            let plate = b.plate(1);
            let (x, y) = dot(b.icon_x(plate, 1.0), (48.0 - ICON) / 2.0, ICON);
            assert!(x - DOT >= plate.x && x + DOT <= plate.x + plate.w && y - DOT >= plate.y, "{b:?}");
            assert_eq!(b.at(x), 1);
        }
    }

    #[test]
    fn pill_density_auto_icons_and_names_and_icons_only() {
        let wide = dock(60);
        let narrow = dock(130);
        let packed = dock(374);

        // Auto with 2 apps in wide gap -> names shown
        let s = place_dock(&wide, &SCREEN, 190.0, 2, PillDensity::Auto, None);
        assert_eq!((s.spot, s.compact), (Spot::Beside, false));

        // Auto with 2 apps in narrow gap -> icons only
        let s = place_dock(&narrow, &SCREEN, 190.0, 2, PillDensity::Auto, None);
        assert_eq!((s.spot, s.compact), (Spot::Beside, true));

        // Auto with 3+ apps even in wide gap -> icons only!
        let s = place_dock(&wide, &SCREEN, 260.0, 3, PillDensity::Auto, None);
        assert_eq!((s.spot, s.compact), (Spot::Beside, true));

        // IconsAndNames with 3 apps in wide gap -> tries names first, falls back to icons only if too wide
        let s = place_dock(&wide, &SCREEN, 180.0, 3, PillDensity::IconsAndNames, None);
        assert_eq!((s.spot, s.compact), (Spot::Beside, false));
        let s = place_dock(&wide, &SCREEN, 320.0, 3, PillDensity::IconsAndNames, None);
        assert_eq!((s.spot, s.compact), (Spot::Beside, true));

        // IconsOnly always compact, even above left island or without Dock
        let s = place_dock(&wide, &SCREEN, 190.0, 2, PillDensity::IconsOnly, None);
        assert_eq!((s.spot, s.compact), (Spot::Beside, true));
        let s = place_dock(&packed, &SCREEN, 190.0, 2, PillDensity::IconsOnly, None);
        assert_eq!((s.spot, s.compact), (Spot::Above, true));
        let s = place_free(&SCREEN, 190.0, 2, PillDensity::IconsOnly);
        assert_eq!((s.spot, s.compact), (Spot::Free, true));
    }
}
