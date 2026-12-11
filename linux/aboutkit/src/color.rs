//! Colours and the page palette, mixed from the theme exactly like `AboutColors.fromTheme()`
//! in the Compose version (Compose's `lerp` mixes in Oklab, so this does too).

/// An sRGB colour with alpha, each 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

pub(crate) const WHITE: Rgba = Rgba::rgb(1.0, 1.0, 1.0);
pub(crate) const BLACK: Rgba = Rgba::rgb(0.0, 0.0, 0.0);

impl Rgba {
    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Rgba { r, g, b, a: 1.0 }
    }

    /// 0xRRGGBB.
    pub const fn hex(v: u32) -> Self {
        Rgba::rgb(((v >> 16) & 0xff) as f32 / 255.0, ((v >> 8) & 0xff) as f32 / 255.0, (v & 0xff) as f32 / 255.0)
    }

    /// "#RGB", "#RRGGBB" or "#AARRGGBB" (as in about-app.json's "color").
    pub fn parse(s: &str) -> Option<Self> {
        let h = s.trim().trim_start_matches('#');
        let n = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(|v| v as f32 / 255.0);
        match h.len() {
            3 => {
                let d = |i: usize| u8::from_str_radix(&h[i..i + 1], 16).ok().map(|v| (v * 17) as f32 / 255.0);
                Some(Rgba::rgb(d(0)?, d(1)?, d(2)?))
            }
            6 => Some(Rgba::rgb(n(0)?, n(2)?, n(4)?)),
            8 => Some(Rgba { a: n(0)?, r: n(2)?, g: n(4)?, b: n(6)? }),
            _ => None,
        }
    }

    pub fn alpha(self, a: f32) -> Self {
        Rgba { a, ..self }
    }

    /// Relative luminance, as Compose's `Color.luminance()`.
    pub fn luminance(self) -> f32 {
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }

    /// This colour drawn over an opaque `bg` (for theme colours with alpha, like Adwaita's text).
    pub fn over(self, bg: Rgba) -> Rgba {
        let a = self.a;
        Rgba::rgb(self.r * a + bg.r * (1.0 - a), self.g * a + bg.g * (1.0 - a), self.b * a + bg.b * (1.0 - a))
    }

    pub fn css(self) -> String {
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("rgba({},{},{},{:.3})", c(self.r), c(self.g), c(self.b), self.a.clamp(0.0, 1.0))
    }
}

fn lin(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn gamma(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

fn to_oklab(c: Rgba) -> [f32; 4] {
    let (r, g, b) = (lin(c.r), lin(c.g), lin(c.b));
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_99 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        c.a,
    ]
}

fn from_oklab(v: [f32; 4]) -> Rgba {
    let [ll, a, b, alpha] = v;
    let l = (ll + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (ll - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (ll - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    Rgba {
        r: gamma(4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s),
        g: gamma(-1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s),
        b: gamma(-0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s),
        a: alpha.clamp(0.0, 1.0),
    }
}

/// Compose's `lerp(start, stop, fraction)` for colours: mixed in Oklab.
pub fn lerp(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let (x, y) = (to_oklab(a), to_oklab(b));
    from_oklab([0, 1, 2, 3].map(|i| x[i] + (y[i] - x[i]) * t))
}

/// The page's colours: `AboutColors` in AboutKit.kt.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Palette {
    pub background: Rgba,
    pub panel: Rgba,
    pub panel_border: Rgba,
    pub line: Rgba,
    pub control: Rgba,
    pub control_border: Rgba,
    pub text: Rgba,
    pub text_soft: Rgba,
    pub muted: Rgba,
    pub dim: Rgba,
    pub accent: Rgba,
}

impl Palette {
    /// `AboutColors.fromTheme()`: everything mixed from background, text and accent.
    pub fn from_theme(bg: Rgba, fg: Rgba, accent: Rgba) -> Palette {
        let bg = bg.alpha(1.0);
        let fg = fg.over(bg);
        let accent = accent.over(bg);
        let mix = |t: f32| lerp(bg, fg, t);
        Palette {
            background: bg,
            // Light pages get white cards; grey ones looked faded.
            panel: if bg.luminance() > 0.5 { lerp(bg, WHITE, 0.85) } else { mix(0.045) },
            panel_border: mix(0.14),
            line: mix(0.11),
            control: mix(0.08),
            control_border: mix(0.17),
            text: fg,
            text_soft: lerp(fg, bg, 0.08),
            muted: lerp(fg, bg, 0.42),
            dim: lerp(fg, bg, 0.55),
            accent,
        }
    }

    /// True on a light page: the fixed colours switch to darker shades.
    pub fn is_light(&self) -> bool {
        self.background.luminance() > 0.5
    }
    pub fn love(&self) -> Rgba {
        if self.is_light() { Rgba::hex(0xD81B60) } else { Rgba::hex(0xFF6B81) }
    }
    pub fn love_fill(&self) -> f32 {
        if self.is_light() { 0.12 } else { 0.08 }
    }
    pub fn love_text(&self) -> Rgba {
        if self.is_light() { Rgba::hex(0xAD1457) } else { Rgba::hex(0xFFB3C0) }
    }
    pub fn gold(&self) -> Rgba {
        if self.is_light() { Rgba::hex(0x9A6200) } else { Rgba::hex(0xFFC94D) }
    }
    pub fn tier(&self, c: Rgba) -> Rgba {
        if self.is_light() { lerp(c, BLACK, 0.5) } else { c }
    }
    /// The rand notes' drop shadow: softer on a light page.
    pub fn note_shadow(&self) -> Rgba {
        BLACK.alpha(if self.is_light() { 0.16 } else { 0.35 })
    }
}

/// Sponsor tiers (AboutApp.kt `Tier`), best first.
pub(crate) const TIERS: [(&str, &str, u32); 5] = [
    ("diamond", "Diamond", 0xB9F2FF),
    ("platinum", "Platinum", 0xE5E4E2),
    ("gold", "Gold", 0xFFD36B),
    ("silver", "Silver", 0xC9CED6),
    ("bronze", "Bronze", 0xD9A066),
];

/// Claude's terracotta, for the "How these apps are made" tile.
pub(crate) const CLAUDE: Rgba = Rgba::hex(0xD97757);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lerp_ends() {
        let a = Rgba::hex(0x101311);
        let b = Rgba::hex(0xF1F3ED);
        let x = lerp(a, b, 0.0);
        assert!((x.r - a.r).abs() < 1e-3 && (x.g - a.g).abs() < 1e-3);
        let y = lerp(a, b, 1.0);
        assert!((y.b - b.b).abs() < 1e-3);
    }
}
