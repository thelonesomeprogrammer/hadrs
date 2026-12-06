//! A small built-in icon set. Each page carries an inline SVG sprite with only
//! the icons its widgets use.

/// (name, path data on a 24×24 grid)
const ICONS: &[(&str, &str)] = &[
    (
        "bulb",
        "M12 2a7 7 0 0 0-4 12.7V17h8v-2.3A7 7 0 0 0 12 2zM9 19h6v1.5a1.5 1.5 0 0 1-1.5 1.5h-3A1.5 1.5 0 0 1 9 20.5z",
    ),
    (
        "power",
        "M11 2h2v10h-2zM6.3 5.3l1.4 1.4A7 7 0 1 0 16.3 6.7l1.4-1.4A9 9 0 1 1 6.3 5.3z",
    ),
    (
        "thermo",
        "M10 3a2 2 0 0 1 4 0v10.3a4.5 4.5 0 1 1-4 0zM12 14a2.5 2.5 0 1 0 .01 0z",
    ),
    (
        "garage",
        "M2 9l10-6 10 6v12h-3v-9H5v9H2zM6 13h12v2H6zm0 3h12v2H6zm0 3h12v2H6z",
    ),
    ("play", "M7 4l13 8-13 8z"),
    (
        "fan",
        "M11 11c-1-4 0-8 3-8 3 0 2 5-1 8zm2 2c1 4 0 8-3 8-3 0-2-5 1-8zm-2 0c-4 1-8 0-8-3 0-3 5-2 8 1zm2-2c4-1 8 0 8 3 0 3-5 2-8-1z",
    ),
    (
        "lock",
        "M7 10V7a5 5 0 0 1 10 0v3h1a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V11a1 1 0 0 1 1-1zm2 0h6V7a3 3 0 0 0-6 0z",
    ),
    ("drop", "M12 2s7 7.6 7 12.5a7 7 0 0 1-14 0C5 9.6 12 2 12 2z"),
    (
        "blind",
        "M3 3h18v2H3zm1 3h16v3H4zm0 4h16v3H4zm0 4h16v3H4zm7 4h2v3h-2z",
    ),
    (
        "plug",
        "M8 2h2v5h4V2h2v5h2v5a6 6 0 0 1-5 5.9V22h-2v-4.1A6 6 0 0 1 6 12V7h2z",
    ),
];

pub const NAMES: &[&str] = &[
    "bulb", "power", "thermo", "garage", "play", "fan", "lock", "drop", "blind", "plug",
];

pub fn exists(name: &str) -> bool {
    ICONS.iter().any(|(n, _)| *n == name)
}

/// An inline `<svg>` sprite with the named icons, or empty if none.
pub fn sprite<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let mut used: Vec<&str> = names.into_iter().collect();
    used.sort_unstable();
    used.dedup();
    if used.is_empty() {
        return String::new();
    }
    let mut s = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\" style=\"display:none\">");
    for (n, d) in ICONS.iter().filter(|(n, _)| used.contains(n)) {
        s.push_str("<symbol id=\"i-");
        s.push_str(n);
        s.push_str("\" viewBox=\"0 0 24 24\"><path d=\"");
        s.push_str(d);
        s.push_str("\"/></symbol>");
    }
    s.push_str("</svg>");
    s
}
