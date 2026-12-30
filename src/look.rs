//! RustyFiles' look: `look.json` (its docs/addons/look.md) and the Dock's own settings in `settings.toml`.

use std::path::PathBuf;
use std::time::SystemTime;

use rf_glass::LookParams;
use serde_json::Value;
use toml::Table;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
use windows::core::{BOOL, w};

pub type Color = [f32; 4];

pub fn fade(c: Color, by: f32) -> Color {
    [c[0], c[1], c[2], c[3] * by]
}

const fn grey(v: u8, a: f32) -> Color {
    let v = v as f32 / 255.0;
    [v, v, v, a]
}

/// The colour as a style sheet has it.
pub fn css(c: Color) -> String {
    let [r, g, b] = [c[0], c[1], c[2]].map(|v| (v * 255.0).round());
    format!("rgb({r} {g} {b} / {:.3})", c[3])
}

/// The colours that go with one tone of the glass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub text: Color,
    pub text_secondary: Color,
    pub accent: Color,
    pub accent_text: Color,
    pub hover: Color,
    pub pressed: Color,
    pub border: Color,
    pub divider: Color,
    pub danger: Color,
    /// Under the panel's contents while its glass runs. RustyFiles' Start panel has black at 28 % and white at 45 %; small text needs
    /// more to keep a contrast of 4.5 to 1 over a white (or black) window, see the test.
    pub wash: Color,
    /// In place of the glass where there is none.
    pub solid: Color,
}

impl Palette {
    /// The Dock's own colours (RustyFiles' `dock/look.rs`).
    fn dock(dark: bool, accent: Option<Color>) -> Palette {
        if dark {
            Palette {
                text: grey(255, 0.94),
                text_secondary: grey(255, 0.70),
                accent: accent.unwrap_or([0.298, 0.761, 1.0, 1.0]),
                accent_text: grey(0, 0.9),
                hover: grey(255, 0.10),
                pressed: grey(255, 0.16),
                border: grey(255, 0.14),
                divider: grey(255, 0.12),
                danger: [1.0, 0.6, 0.643, 1.0],
                wash: grey(0, 0.56),
                solid: [28.0 / 255.0, 28.0 / 255.0, 30.0 / 255.0, 1.0],
            }
        } else {
            Palette {
                text: grey(26, 0.92),
                text_secondary: grey(0, 0.62),
                accent: accent.unwrap_or([0.0, 0.373, 0.722, 1.0]),
                accent_text: grey(255, 1.0),
                hover: grey(0, 0.08),
                pressed: grey(0, 0.13),
                border: grey(0, 0.14),
                divider: grey(0, 0.10),
                danger: [0.769, 0.169, 0.11, 1.0],
                wash: grey(255, 0.60),
                solid: [245.0 / 255.0, 245.0 / 255.0, 247.0 / 255.0, 1.0],
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    System,
    On,
    Off,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// The Dock follows the system's tone, not the app's theme.
    pub dark: bool,
    /// The Dock paints a plain fill, no glass.
    pub solid: bool,
    /// The Dock turns light or dark with what is behind it.
    pub adaptive: bool,
    radius: f32,
    motion: Motion,
    pub font: String,
    pub text: f32,
    /// The language of the dates; the rest of the program is in English.
    pub locale: String,
    pub glass: LookParams,
    /// The Dock's text colour, when the user chose one.
    dock_text: Option<Color>,
    accent: Option<Color>,
    /// The palette of look.json and whether it is a dark one.
    theme: Option<(bool, Value)>,
}

impl Look {
    /// The corner radius of an island this high.
    pub fn radius_px(&self, height: f32) -> f32 {
        (self.radius * height / 48.0).min(height / 2.0)
    }

    pub fn animated(&self) -> bool {
        match self.motion {
            Motion::On => true,
            Motion::Off => false,
            Motion::System => {
                let mut on = BOOL(1);
                let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
                on.as_bool()
            }
        }
    }

    /// The capsule's colours: the Dock's.
    pub fn capsule(&self, dark: bool) -> Palette {
        let mut p = Palette::dock(dark, self.accent.filter(|_| self.fits(dark)));
        if let Some(c) = self.dock_text {
            (p.text, p.text_secondary) = (c, c);
        }
        p
    }

    /// The panel's colours: those of look.json where the app's theme has the tone of the Dock, the Dock's own otherwise.
    pub fn panel(&self, dark: bool) -> Palette {
        let mut p = Palette::dock(dark, self.accent.filter(|_| self.fits(dark)));
        if let Some((_, colors)) = self.theme.as_ref().filter(|_| self.fits(dark)) {
            let slots = [
                ("text", &mut p.text),
                ("accent_text", &mut p.accent_text),
                ("danger", &mut p.danger),
            ];
            for (name, slot) in slots {
                if let Some(c) = colors[name].as_str().and_then(hex) {
                    *slot = c;
                }
            }
        }
        p.text_secondary = fade(p.text, 0.9);
        p
    }

    /// An accent made for a dark theme cannot be read on light glass, and the other way round.
    fn fits(&self, dark: bool) -> bool {
        self.theme.as_ref().is_some_and(|(theme, _)| *theme == dark)
    }
}

pub fn path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RUSTYFILES_LOOK") {
        return Some(p.into());
    }
    // <root>/<id>/<version>/<id>.exe
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.ancestors().nth(3)?.join("look.json")));
    beside.filter(|p| p.exists()).or_else(|| Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"rustyfiles-addons\look.json")))
}

pub fn settings_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"rustyfiles\settings.toml"))
}

/// Changes when something the look is made of has changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp {
    look: Option<SystemTime>,
    settings: Option<SystemTime>,
    dark: bool,
}

pub fn stamp() -> Stamp {
    let modified = |path: Option<PathBuf>| std::fs::metadata(path?).ok()?.modified().ok();
    let mut light = 1u32;
    let mut bytes = size_of::<u32>() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut bytes),
        )
    };
    Stamp { look: modified(path()), settings: modified(settings_path()), dark: result.is_ok() && light == 0 }
}

/// Keeps the last good files, so that one caught half written changes nothing.
#[derive(Default)]
pub struct Reader {
    look: Value,
    settings: Table,
}

impl Reader {
    pub fn read(&mut self, stamp: Stamp) -> Look {
        let text = |path: Option<PathBuf>| std::fs::read_to_string(path?).ok();
        self.take(text(path()), text(settings_path()));
        parse(&self.look, &self.settings, stamp.dark)
    }

    fn take(&mut self, look: Option<String>, settings: Option<String>) {
        if let Some(v) = look.and_then(|t| serde_json::from_str(&t).ok()) {
            self.look = v;
        }
        if let Some(t) = settings.and_then(|t| t.parse().ok()) {
            self.settings = t;
        }
    }
}

fn parse(v: &Value, settings: &Table, dark: bool) -> Look {
    let on = |name| settings.get(name).and_then(toml::Value::as_bool).unwrap_or(false);
    let number = |name: &str| settings.get(name).and_then(|n| n.as_float().or_else(|| n.as_integer().map(|i| i as f64)));
    // look.json has the glass values only while the app's own windows are glass; the Dock always takes them from the settings.
    let glass = |name: &str, or: f32| number(&format!("hg_{name}")).or_else(|| v["glass"][name].as_f64()).map_or(or, |n| n as f32);
    let d = LookParams::DEFAULT;
    let theme_dark = match v["theme"].as_str() {
        Some("light") => Some(false),
        Some("dark" | "black") => Some(true),
        _ => None,
    };
    Look {
        dark,
        solid: on("dock_opaque") || on("dock_performance"),
        adaptive: on("dock_adaptive_tone"),
        radius: number("dock_corner_radius").unwrap_or(24.0).clamp(0.0, 32.0) as f32,
        motion: match settings.get("animations").and_then(toml::Value::as_str) {
            _ if on("dock_performance") => Motion::Off,
            Some("off") => Motion::Off,
            Some("on") => Motion::On,
            _ => Motion::System,
        },
        font: v["font"].as_str().filter(|f| !f.trim().is_empty()).unwrap_or("Segoe UI").to_string(),
        text: v["text_percent"].as_f64().unwrap_or(100.0).clamp(50.0, 200.0) as f32 / 100.0,
        locale: v["language"].as_str().filter(|l| *l == "en" || l.starts_with("en-")).unwrap_or("en-GB").to_string(),
        glass: LookParams { frost: glass("frost", d.frost), tint: glass("tint", d.tint), refraction: glass("refraction", d.refraction), saturation: glass("saturation", d.saturation) }.clamped(),
        dock_text: settings.get("dock_text_color").and_then(toml::Value::as_str).and_then(hex),
        accent: v["accent"].as_str().or(v["colors"]["accent"].as_str()).and_then(hex),
        theme: theme_dark.map(|t| (t, v["colors"].clone())),
    }
}

/// `#RRGGBB` or `#RRGGBBAA`.
fn hex(s: &str) -> Option<Color> {
    let s = s.strip_prefix('#').filter(|s| s.is_ascii() && (s.len() == 6 || s.len() == 8))?;
    let mut c = [1.0; 4];
    for (i, slot) in c.iter_mut().enumerate().take(s.len() / 2) {
        *slot = f32::from(u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?) / 255.0;
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_files_still_give_something_to_draw() {
        let l = parse(&Value::Null, &Table::new(), true);
        assert!(l.dark && !l.solid && !l.adaptive);
        assert_eq!((l.font.as_str(), l.text, l.glass), ("Segoe UI", 1.0, LookParams::DEFAULT));
        assert_eq!((l.radius_px(60.0), l.locale.as_str()), (30.0, "en-GB"));
        assert_eq!(l.panel(true).wash, [0.0, 0.0, 0.0, 0.56]);
        assert_eq!(l.panel(false).wash, [1.0, 1.0, 1.0, 0.60]);
    }

    #[test]
    fn a_look_is_read() {
        let v = json!({"theme":"dark","accent":"#4CC2FF","font":"Segoe UI Variable Text","text_percent":125,"material":"mica","glass":null,
            "colors":{"text":"#FFFFFFF0","text_secondary":"#FFFFFFB3","accent":"#4CC2FF","accent_text":"#000000E6"}});
        let l = parse(&v, &Table::new(), true);
        assert_eq!((l.font.as_str(), l.text), ("Segoe UI Variable Text", 1.25));
        let p = l.panel(true);
        assert_eq!(p.accent, hex("#4CC2FF").unwrap());
        assert_eq!(p.text[3], 240.0 / 255.0);
        assert_ne!(l.panel(false).accent, p.accent, "a dark theme's accent is not put on light glass");
        assert_eq!(l.panel(false).text, Palette::dock(false, None).text);
    }

    #[test]
    fn the_glass_values_come_from_the_dock_settings_then_the_look_then_the_defaults() {
        let v = json!({"glass":{"frost":10,"tint":20}});
        let settings = "hg_frost = 80\nhg_refraction = 500".parse().unwrap();
        let g = parse(&v, &settings, true).glass;
        assert_eq!((g.frost, g.tint, g.refraction, g.saturation), (80.0, 20.0, 100.0, LookParams::DEFAULT.saturation));
    }

    #[test]
    fn the_dock_settings_are_read() {
        let l = parse(&Value::Null, &"dock_opaque = true\ndock_corner_radius = 8\ndock_adaptive_tone = true\ndock_text_color = \"#FF0000\"\nanimations = \"off\"".parse().unwrap(), false);
        assert!(l.solid && l.adaptive && !l.animated());
        assert_eq!(l.radius_px(60.0), 10.0);
        assert_eq!(l.capsule(false).text, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(l.panel(false).text, Palette::dock(false, None).text);
        assert!(parse(&Value::Null, &"dock_performance = true".parse().unwrap(), true).solid);
    }

    #[test]
    fn a_half_written_file_keeps_the_last_good_one() {
        let mut r = Reader::default();
        r.take(Some(r#"{"font":"Inter"}"#.into()), Some("hg_frost = 5".into()));
        r.take(Some(r#"{"font":"#.into()), Some("hg_frost = ".into()));
        r.take(None, None);
        let l = parse(&r.look, &r.settings, true);
        assert_eq!((l.font.as_str(), l.glass.frost), ("Inter", 5.0));
    }

    #[test]
    fn colours_are_written_for_the_page() {
        assert_eq!(css([1.0, 0.0, 0.5, 0.56]), "rgb(255 0 128 / 0.560)");
    }

    #[test]
    fn odd_colours_are_no_colours() {
        assert_eq!((hex("#12"), hex("#GG0000"), hex("112233"), hex("")), (None, None, None, None));
        assert_eq!(hex("#00FF0080"), Some([0.0, 1.0, 0.0, 128.0 / 255.0]));
    }

    fn over(top: Color, under: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| top[i] * top[3] + under[i] * (1.0 - top[3]))
    }

    /// WCAG 2's contrast ratio.
    fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
        let light = |c: [f32; 3]| {
            let [r, g, b] = c.map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        let (a, b) = (light(a), light(b));
        a.max(b) / a.min(b)
    }

    /// The real glass, drawn over windows of one colour: the worst that can lie behind the panel.
    #[test]
    fn the_panels_text_can_be_read_over_any_window() {
        let l = parse(&Value::Null, &Table::new(), true);
        for (dark, behind) in [(true, [255u8, 255, 255]), (true, [0, 255, 255]), (false, [0, 0, 0]), (false, [160, 0, 0])] {
            let source = [behind[0], behind[1], behind[2], 255].repeat(400 * 400);
            let drawn = rf_glass::render_offscreen(&source, 400, 400, (50, 50, 300, 300), 8.0, 1.0, dark).unwrap();
            let at = (150 * 300 + 150) * 4;
            let glass = [2, 1, 0].map(|i| f32::from(drawn[at + i]) / 255.0);
            let p = l.panel(dark);
            let ground = over(p.wash, glass);
            let card = over(fade(p.hover, 0.7), ground);
            let track = over(fade(p.hover, 0.8), ground);
            let tab = over(p.hover, track);
            let both = [p.text, p.text_secondary];
            // (the page's cards, fields and buttons use the same three plates)
            for (name, ground, inks) in [("ground", ground, &both[..]), ("card", card, &both), ("tabs", track, &both), ("tab", tab, &both[..1]), ("field", over(p.hover, ground), &both)] {
                for &ink in inks {
                    let c = contrast(over(ink, ground), ground);
                    assert!(c >= 4.5, "dark {dark}, over {behind:?}, on the {name}: {c:.2}");
                }
            }
        }
    }
}
