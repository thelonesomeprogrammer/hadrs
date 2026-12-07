//! Server-side page and grid rendering (maud). The page is written for T0 and
//! enhanced upward: T1 and T2 get the same markup plus one inline script.

use maud::{DOCTYPE, Markup, PreEscaped, html};

use crate::config::{Config, Kind, Tier, Widget};
use crate::state::Cache;
use crate::theme;
use crate::widget::{self, View, fmt_num};

/// Per-device static parts, built once at startup.
pub struct Profile {
    /// Inline CSS per tier (index = tier as usize).
    pub css: [String; 3],
    /// Inline SVG sprite with only this device's icons (empty if icons are off).
    pub sprite: String,
    pub icons: bool,
}

impl Profile {
    pub fn build_all(cfg: &Config) -> Vec<Profile> {
        cfg.devices
            .iter()
            .map(|d| {
                let t = theme::resolve(&d.theme);
                let css = [Tier::T0, Tier::T1, Tier::T2]
                    .map(|tier| theme::css(&t, d.columns, d.no_horizontal_gestures, tier));
                let sprite = if t.icons {
                    crate::icons::sprite(
                        d.widgets
                            .iter()
                            .filter_map(|&i| cfg.widgets[i].icon.as_deref()),
                    )
                } else {
                    String::new()
                };
                Profile {
                    css,
                    sprite,
                    icons: t.icons,
                }
            })
            .collect()
    }
}

/// The T1 script; `__POLL__` and `__ETAG__` are filled in per page.
pub const SCRIPT: &str = include_str!("page.js");

pub struct Ctx<'a> {
    pub cfg: &'a Config,
    pub cache: &'a Cache,
    pub device: usize,
    pub profile: &'a Profile,
    pub tier: Tier,
    /// T0 was forced with `?t=0`: keep it on form posts and redirects.
    pub forced_t0: bool,
}

fn icon(cx: &Ctx, w: &Widget) -> Markup {
    match (&w.icon, cx.profile.icons) {
        (Some(name), true) => PreEscaped(format!(
            "<svg class=\"i\"><use xlink:href=\"#i-{name}\" href=\"#i-{name}\"/></svg>"
        )),
        _ => PreEscaped(String::new()),
    }
}

fn act_url(cx: &Ctx, w: &Widget) -> String {
    if cx.forced_t0 {
        format!("/act/{}?t=0", w.id)
    } else {
        format!("/act/{}", w.id)
    }
}

fn tile(cx: &Ctx, w: &Widget) -> Markup {
    let v: View = widget::view(w, cx.cache);
    let class = format!("t {}", v.state.class());
    let action = act_url(cx, w);
    html! {
        div.c {
            @match w.kind {
                Kind::Toggle | Kind::Button => {
                    form method="post" action=(action) {
                        button class=(class) type="submit" disabled[v.disabled] {
                            (icon(cx, w))
                            span.l { (w.label) }
                            span.v { (v.text) }
                        }
                    }
                }
                Kind::Slider => {
                    div class=(class) {
                        (icon(cx, w))
                        span.l { (w.label) }
                        span.v { (v.text) }
                        div.s {
                            form method="post" action=(action) {
                                input type="hidden" name="value" value=(v.minus.map(fmt_num).unwrap_or_default());
                                button type="submit" aria-label="Down" disabled[v.disabled || v.minus.is_none()] { "−" }
                            }
                            form method="post" action=(action) {
                                input type="hidden" name="value" value=(v.plus.map(fmt_num).unwrap_or_default());
                                button type="submit" aria-label="Up" disabled[v.disabled || v.plus.is_none()] { "+" }
                            }
                        }
                    }
                }
                Kind::Fx => {
                    div class=(class) {
                        form.h method="post" action=(action) {
                            input type="hidden" name="value" value="!";
                            button.h type="submit" disabled[v.disabled] {
                                (icon(cx, w))
                                span.l { (w.label) }
                                span.v { (v.text) }
                            }
                        }
                        div.s {
                            form method="post" action=(action) {
                                input type="hidden" name="value" value="-";
                                button type="submit" aria-label="Down" disabled[v.disabled] { "−" }
                            }
                            form method="post" action=(action) {
                                input type="hidden" name="value" value="+";
                                button type="submit" aria-label="Up" disabled[v.disabled] { "+" }
                            }
                        }
                    }
                }
                Kind::Sensor => {
                    div class=(class) {
                        (icon(cx, w))
                        span.l { (w.label) }
                        span.v { (v.text) }
                    }
                }
            }
        }
    }
}

/// The tile grid: exactly what `/?frag=1` returns and what the page embeds.
pub fn grid(cx: &Ctx) -> String {
    let dev = &cx.cfg.devices[cx.device];
    html! {
        div #g {
            @for &i in &dev.widgets { (tile(cx, &cx.cfg.widgets[i])) }
        }
    }
    .into_string()
}

/// The full page. `frag_etag` seeds the script's first poll.
pub fn page(cx: &Ctx, frag_etag: &str) -> String {
    let dev = &cx.cfg.devices[cx.device];
    let poll = dev.poll_s;
    let script = if cx.tier == Tier::T0 {
        None
    } else {
        Some(
            SCRIPT
                .replace("__POLL__", &(poll as u64 * 1000).to_string())
                .replace("__ETAG__", &frag_etag.replace(['\\', '\''], "")),
        )
    };
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width,initial-scale=1";
                title { "hadrs" }
                style { (PreEscaped(&cx.profile.css[cx.tier as usize])) }
                @if cx.tier == Tier::T0 {
                    meta http-equiv="refresh" content=(poll);
                } @else {
                    noscript { meta http-equiv="refresh" content=(poll); }
                }
            }
            body {
                (PreEscaped(&cx.profile.sprite))
                div #w {
                    (PreEscaped(grid(cx)))
                    div #m {}
                }
                @if let Some(s) = script {
                    script { (PreEscaped(s)) }
                }
            }
        }
    }
    .into_string()
}
