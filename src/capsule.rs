//! The capsule beside the Start button: two buttons, Calendar and WhatsApp, over its glass.

use windows::core::Result;

use crate::glass::{Box2, Canvas, Fonts, Type};
use crate::look::{Look, Palette};
use crate::popup::Tab;

/// Lengths in dock units (the capsule is 48 high).
pub const COMPACT_WIDTH: f32 = 96.0;
const PAD: f32 = 4.0;
const BETWEEN: f32 = 2.0;
const ICON: f32 = 18.0;
const SIDE: f32 = 8.0;
const NAME_GAP: f32 = 5.0;
const NAME_SIZE: f32 = 12.0;
/// The unread dot's radius, in dock units.
const DOT: f32 = 3.2;

/// The unread dot's centre: on the bubble's top right, where a badge sits.
fn dot(x: f32, y: f32, icon: f32) -> (f32, f32) {
    (x + icon * 0.9, y + icon * 0.14)
}

pub fn name(tab: Tab) -> &'static str {
    match tab {
        Tab::Calendar => "Calendar",
        Tab::WhatsApp => "WhatsApp",
    }
}

/// Where the two buttons are, in dock units from the capsule's left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Buttons {
    /// The width of each name; `None` in the compact capsule.
    names: Option<[f32; 2]>,
}

impl Buttons {
    pub const COMPACT: Buttons = Buttons { names: None };

    pub fn named(fonts: &Fonts, look: &Look) -> Buttons {
        // (measured large, so that the hinting of a small size does not count)
        let width = |tab| fonts.measure(name(tab), &look.font, Type::new(NAME_SIZE * look.text * 8.0).bold()) / 8.0;
        Buttons { names: Some([width(Tab::Calendar).ceil(), width(Tab::WhatsApp).ceil()]) }
    }

    fn widths(&self) -> [f32; 2] {
        match self.names {
            Some(n) => n.map(|n| SIDE + ICON + NAME_GAP + n + SIDE),
            None => [(COMPACT_WIDTH - 2.0 * PAD - BETWEEN) / 2.0; 2],
        }
    }

    pub fn width(&self) -> f32 {
        let [a, b] = self.widths();
        2.0 * PAD + a + BETWEEN + b
    }

    fn plate(&self, tab: Tab) -> Box2 {
        let [a, b] = self.widths();
        match tab {
            Tab::Calendar => Box2::new(PAD, PAD, a, 48.0 - 2.0 * PAD),
            Tab::WhatsApp => Box2::new(PAD + a + BETWEEN, PAD, b, 48.0 - 2.0 * PAD),
        }
    }

    /// The button under a point. Together they fill the capsule: its edge and the gap between them belong to the nearer one.
    pub fn at(&self, x: f32) -> Tab {
        if x < self.plate(Tab::WhatsApp).x - BETWEEN / 2.0 { Tab::Calendar } else { Tab::WhatsApp }
    }

    /// The left of a button's icon, in the units of `plate`.
    fn icon_x(&self, plate: Box2, unit: f32) -> f32 {
        if self.names.is_some() { plate.x + SIDE * unit } else { plate.x + (plate.w - ICON * unit) / 2.0 }
    }
}

pub struct Face<'a> {
    pub buttons: Buttons,
    pub look: &'a Look,
    pub palette: Palette,
    /// Fill the capsule itself: there is no glass.
    pub fill: Option<[f32; 4]>,
    pub hover: Option<Tab>,
    pub pressed: Option<Tab>,
    /// The tab the open panel shows.
    pub active: Option<Tab>,
    /// Unread WhatsApp chats: a dot on its button.
    pub unread: u32,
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
        for tab in Tab::ALL {
            let plate = face.buttons.plate(tab).scaled(unit);
            let inner = (radius - PAD * unit).max(3.0 * unit).min(plate.h / 2.0);
            if face.pressed == Some(tab) || face.active == Some(tab) {
                c.fill(plate, inner, p.pressed)?;
            } else if face.hover == Some(tab) {
                c.fill(plate, inner, p.hover)?;
            }
            let icon = ICON * unit;
            let x = face.buttons.icon_x(plate, unit);
            let y = (h - icon) / 2.0;
            match tab {
                Tab::Calendar => c.calendar_icon(x, y, icon, p.text)?,
                Tab::WhatsApp => c.chat_icon(x, y, icon, p.text)?,
            }
            if tab == Tab::WhatsApp && face.unread > 0 {
                let (cx, cy) = dot(x, y, icon);
                c.circle(cx, cy, DOT * unit, p.accent)?;
            }
            if face.buttons.names.is_some() {
                let left = x + icon + NAME_GAP * unit;
                let room = Box2::new(left, 0.0, plate.x + plate.w - left - (SIDE - 2.0) * unit, h);
                c.text(name(tab), &face.look.font, Type::new(NAME_SIZE * face.look.text * unit).bold(), room, p.text)?;
            }
            if face.active == Some(tab) {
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

    #[test]
    fn the_compact_capsule_is_96_units_and_splits_in_the_middle() {
        let b = Buttons::COMPACT;
        assert_eq!(b.width(), COMPACT_WIDTH);
        assert_eq!((b.at(0.0), b.at(47.9), b.at(48.1), b.at(96.0)), (Tab::Calendar, Tab::Calendar, Tab::WhatsApp, Tab::WhatsApp));
    }

    #[test]
    fn the_named_capsule_holds_both_names() {
        let b = Buttons { names: Some([50.0, 60.0]) };
        assert_eq!(b.width(), 4.0 + 89.0 + 2.0 + 99.0 + 4.0);
        assert_eq!(b.plate(Tab::WhatsApp).x + b.plate(Tab::WhatsApp).w, b.width() - PAD);
        assert_eq!((b.at(93.0), b.at(95.0)), (Tab::Calendar, Tab::WhatsApp));
    }

    #[test]
    fn the_unread_dot_sits_on_the_whatsapp_button() {
        for b in [Buttons::COMPACT, Buttons { names: Some([50.0, 60.0]) }] {
            let plate = b.plate(Tab::WhatsApp);
            let (x, y) = dot(b.icon_x(plate, 1.0), (48.0 - ICON) / 2.0, ICON);
            assert!(x - DOT >= plate.x && x + DOT <= plate.x + plate.w && y - DOT >= plate.y, "{b:?}");
            assert_eq!(b.at(x), Tab::WhatsApp);
        }
    }
}
