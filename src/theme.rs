//! Theme presets and the per-profile inline CSS, compiled once at startup.
//!
//! The CSS uses no custom properties, no grid and no flexbox gaps, so the
//! oldest WebViews render it.

use std::fmt::Write;

use crate::config::{ThemeOverrides, Tier};

/// Colours of one preset, taken from Home Assistant's default themes.
#[derive(Clone, Copy)]
pub struct Palette {
    pub background: &'static str,
    pub card: &'static str,
    pub text: &'static str,
    pub text_secondary: &'static str,
    pub accent: &'static str,
    pub on: &'static str,
    pub off: &'static str,
    pub unavailable: &'static str,
    pub offline: &'static str,
}

/// HA dark: primary-background #111111, card #1c1c1c, primary-text #e1e1e1,
/// secondary-text #9b9b9b, primary #03a9f4, active state amber #ffc107.
const HA_DARK: Palette = Palette {
    background: "#111111",
    card: "#1c1c1c",
    text: "#e1e1e1",
    text_secondary: "#9b9b9b",
    accent: "#03a9f4",
    on: "#ffc107",
    off: "#44739e",
    unavailable: "#6f6f6f",
    offline: "#db4437",
};

/// HA light: primary-background #fafafa, card #ffffff, primary-text #212121,
/// secondary-text #727272.
const HA_LIGHT: Palette = Palette {
    background: "#fafafa",
    card: "#ffffff",
    text: "#212121",
    text_secondary: "#727272",
    accent: "#03a9f4",
    on: "#ffc107",
    off: "#44739e",
    unavailable: "#bdbdbd",
    offline: "#db4437",
};

pub fn preset(name: &str) -> Option<Palette> {
    match name {
        "ha-dark" => Some(HA_DARK),
        "ha-light" => Some(HA_LIGHT),
        _ => None,
    }
}

pub fn valid_color(c: &str) -> bool {
    let Some(h) = c.strip_prefix('#') else {
        return false;
    };
    (h.len() == 3 || h.len() == 6) && h.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A theme with every field filled in.
pub struct Resolved {
    pub background: String,
    pub card: String,
    pub text: String,
    pub text_secondary: String,
    pub accent: String,
    pub on: String,
    pub off: String,
    pub unavailable: String,
    pub offline: String,
    pub radius_px: u32,
    pub font_scale: f64,
    pub tile_px: u32,
    pub icons: bool,
}

pub fn resolve(t: &ThemeOverrides) -> Resolved {
    let p = preset(t.preset.as_deref().unwrap_or("ha-dark")).unwrap_or(HA_DARK);
    let c = |o: &Option<String>, d: &str| o.clone().unwrap_or_else(|| d.to_string());
    Resolved {
        background: c(&t.background, p.background),
        card: c(&t.card, p.card),
        text: c(&t.text, p.text),
        text_secondary: c(&t.text_secondary, p.text_secondary),
        accent: c(&t.accent, p.accent),
        on: c(&t.on, p.on),
        off: c(&t.off, p.off),
        unavailable: c(&t.unavailable, p.unavailable),
        offline: c(&t.offline, p.offline),
        radius_px: t.radius_px.unwrap_or(12),
        font_scale: t.font_scale.unwrap_or(1.0),
        tile_px: t.tile_px.unwrap_or(96),
        icons: t.icons.unwrap_or(true),
    }
}

/// Build the inline CSS for one device profile and tier.
pub fn css(t: &Resolved, columns: u32, no_horizontal_gestures: bool, tier: Tier) -> String {
    let fs = 16.0 * t.font_scale;
    let w = 100.0 / columns as f64;
    let r = t.radius_px;
    // Tall enough for label, value and the slider steppers at this font size.
    let h = t.tile_px.max((fs * 2.8 + 72.0).ceil() as u32);
    let ta = if no_horizontal_gestures {
        "pan-y"
    } else {
        "manipulation"
    };
    let mut s = String::with_capacity(2048);
    let _ = write!(
        s,
        "html,body{{margin:0;padding:0;background:{bg};color:{tx};font-family:-apple-system,Roboto,\"Segoe UI\",Arial,sans-serif;font-size:{fs:.1}px;-webkit-text-size-adjust:100%}}\
*{{box-sizing:border-box;-webkit-tap-highlight-color:transparent}}\
body{{touch-action:{ta}}}\
#w{{padding:4px}}\
#g:after{{content:\"\";display:table;clear:both}}\
.c{{float:left;width:{w:.4}%;padding:4px}}\
.t{{display:block;position:relative;width:100%;height:{h}px;margin:0;padding:10px 12px;border:0;border-radius:{r}px;background:{card};color:{tx};text-align:left;font:inherit;overflow:hidden;touch-action:manipulation}}\
.h{{position:absolute;left:0;top:0;right:0;bottom:52px;margin:0;padding:0;border:0;border-radius:{r}px {r}px 0 0;background:transparent;color:inherit;font:inherit;text-align:left;cursor:pointer;-webkit-appearance:none;appearance:none}}\
.h:active{{background:{acc};color:#fff}}\
button.t,.s button{{cursor:pointer;-webkit-appearance:none;appearance:none}}\
form{{margin:0}}\
.l{{position:absolute;left:12px;right:44px;top:10px;line-height:1.3;font-size:.95em;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
.v{{position:absolute;left:12px;right:12px;top:{vt}px;line-height:1.3;font-size:.85em;color:{tx2};white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
.i{{position:absolute;right:10px;top:10px;width:24px;height:24px;fill:{tx2}}}\
.on .i{{fill:{on}}}.on .v{{color:{on}}}\
.on.t,.on .t{{box-shadow:inset 0 -3px 0 {on}}}\
.off .i{{fill:{off}}}\
.unavailable .v{{color:{un}}}.unavailable .i{{fill:{un}}}\
.offline .v{{color:{ol}}}.offline .i{{fill:{ol}}}\
.pending .v{{color:{tx2}}}\
button.t:active,.s button:active,.p{{background:{acc};color:#fff}}\
button[disabled]{{opacity:.5}}\
.s{{position:absolute;left:8px;right:8px;bottom:8px;height:40px}}\
.s form{{float:left;width:50%;padding:0 4px}}\
.s button{{width:100%;height:40px;border:0;border-radius:{r2}px;background:{bg};color:{tx};font:inherit;font-size:1.3em;line-height:40px;padding:0}}\
.stale #g{{opacity:.45}}\
#m{{display:none;position:fixed;right:8px;bottom:8px;width:10px;height:10px;border-radius:5px;background:{ol}}}\
.stale #m{{display:block}}",
        bg = t.background,
        tx = t.text,
        tx2 = t.text_secondary,
        card = t.card,
        acc = t.accent,
        on = t.on,
        off = t.off,
        un = t.unavailable,
        ol = t.offline,
        r2 = r.min(h / 6),
        vt = (10.0 + fs * 0.95 * 1.3 + 4.0).round() as u32,
    );
    if tier == Tier::T2 {
        s.push_str(".t{transition:background-color .15s}@media (max-width:480px){.c{width:50%}}");
    }
    s
}
