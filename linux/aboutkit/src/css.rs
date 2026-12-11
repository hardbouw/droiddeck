//! The page's stylesheet. Every selector starts with the page's own class (`.aboutkit-pN`), so
//! it can't restyle anything in the app around it.

use crate::color::{lerp, Palette, Rgba, CLAUDE};
use crate::notes::RAND_NOTES;

/// A per-colour class for glyph tiles (apps without an icon, the "+" tile).
pub(crate) fn tile_class(color: Rgba) -> String {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("ak-tile-{:02x}{:02x}{:02x}", c(color.r), c(color.g), c(color.b))
}

pub(crate) fn stylesheet(p: &str, c: &Palette, tile_colors: &[Rgba]) -> String {
    let bg = c.background.css();
    let panel = c.panel.css();
    let panel_border = c.panel_border.css();
    let line = c.line.css();
    let control = c.control.css();
    let control_border = c.control_border.css();
    let text = c.text.css();
    let soft = c.text_soft.css();
    let muted = c.muted.css();
    let dim = c.dim.css();
    let accent = c.accent.css();
    let acc = |a: f32| c.accent.alpha(a).css();
    let hover = c.text.alpha(if c.is_light() { 0.05 } else { 0.06 }).css();
    let control_hover = lerp(c.control, c.text, 0.06).css();
    let love = c.love();
    let love_fill = c.love_fill();
    let love_border = love.alpha(if c.is_light() { 0.6 } else { 0.45 }).css();
    let love_bg = love.alpha(love_fill).css();
    let love_bg_on = love.alpha(love_fill * 2.0).css();
    let love_text = c.love_text().css();
    let gold = c.gold().css();
    let claude_bg = CLAUDE.alpha(0.15).css();
    let claude_border = CLAUDE.alpha(0.6).css();
    let claude = CLAUDE.css();
    let selection = c.accent.alpha(0.3).css();

    let mut css = format!(
        r#"
.{p} {{ background-color: {bg}; color: {text}; }}
.{p} scrolledwindow, .{p} viewport {{ background: none; }}
.{p} label {{ font-family: inherit; }}
.{p} label selection {{ background-color: {selection}; }}
/* The card's 1 px border is an inset shadow, not a CSS border: a border makes GTK measure the
   wrapped text inside 2 px narrower than it lays it out, which cut off the end of a card. */
.{p} .ak-card {{ background-color: {panel}; box-shadow: inset 0 0 0 1px {panel_border}; border-radius: 13px; }}
.{p} .ak-line {{ background-color: {line}; min-height: 1px; }}
.{p} .ak-eyebrow {{ font-family: monospace; font-size: 10px; letter-spacing: 1.4px; color: {accent}; }}
.{p} .ak-text {{ color: {text}; }}
.{p} .ak-soft {{ color: {soft}; }}
.{p} .ak-muted {{ color: {muted}; }}
.{p} .ak-dim {{ color: {dim}; }}
.{p} .ak-accent {{ color: {accent}; }}
.{p} .ak-gold {{ color: {gold}; }}
.{p} .ak-black-text {{ color: #000000; }}
.{p} .ak-mono {{ font-family: monospace; }}
.{p} .ak-semibold {{ font-weight: 600; }}
.{p} .ak-bold {{ font-weight: 700; }}
.{p} .ak-heavy {{ font-weight: 900; }}
.{p} .ak-normal {{ font-weight: 400; }}
.{p} .ak-s8 {{ font-size: 8px; letter-spacing: 0.6px; }}
.{p} .ak-s10 {{ font-size: 10px; }}
.{p} .ak-s11 {{ font-size: 11px; }}
.{p} .ak-s12 {{ font-size: 12px; }}
.{p} .ak-s13 {{ font-size: 13px; }}
.{p} .ak-s14 {{ font-size: 14px; }}
.{p} .ak-s15 {{ font-size: 15px; }}
.{p} .ak-s16 {{ font-size: 16px; }}
.{p} .ak-s18 {{ font-size: 18px; }}
.{p} .ak-s19 {{ font-size: 19px; }}
.{p} .ak-s20 {{ font-size: 20px; }}
.{p} .ak-s22 {{ font-size: 22px; }}
.{p} .ak-s26 {{ font-size: 26px; }}
.{p} .ak-s28 {{ font-size: 28px; }}
.{p} .ak-s30 {{ font-size: 30px; }}
.{p} .ak-s20title {{ font-size: 22px; font-weight: 400; }}
.{p} .ak-spaced {{ letter-spacing: 1.2px; }}

/* Buttons: no theme frame, our own colours. */
.{p} button.ak-flat, .{p} button.ak-chip, .{p} button.ak-love, .{p} button.ak-action, .{p} button.ak-copy,
.{p} button.ak-bar, .{p} button.ak-dialog-button {{
  min-height: 0; min-width: 0; padding: 0; margin: 0; box-shadow: none; background-image: none;
  font-weight: 400; color: {text}; outline-color: {acc50};
}}
.{p} button.ak-flat {{ background-color: transparent; border: none; border-radius: 8px; }}
.{p} button.ak-flat:hover {{ background-color: {hover}; }}
.{p} button.ak-flat:active {{ background-color: {hover2}; }}
.{p} button.ak-fold-head {{ border-radius: 13px; }}
.{p} button.ak-chip {{ padding: 7px 12px; border-radius: 16px; background-color: {control}; border: 1px solid {control_border}; color: {soft}; font-size: 12px; }}
.{p} button.ak-chip:hover {{ background-color: {control_hover}; }}
.{p} button.ak-chip.ak-hi {{ background-color: {acc14}; border-color: {acc50}; color: {accent}; }}
.{p} button.ak-chip.ak-hi:hover {{ background-color: {acc20}; }}
.{p} button.ak-love {{ padding: 12px 0; border-radius: 10px; background-color: {love_bg}; border: 1px solid {love_border}; color: {love_text}; }}
.{p} button.ak-love:hover {{ background-color: {love_bg_on}; }}
.{p} button.ak-love.ak-loved {{ background-color: {love_bg_on}; }}
.{p} button.ak-love label {{ color: {love_text}; }}
.{p} button.ak-action {{ min-height: 40px; padding: 0 14px; border-radius: 8px; background-color: {acc10}; border: 1px solid {acc38}; color: {accent}; }}
.{p} button.ak-action:hover {{ background-color: {acc16}; }}
.{p} button.ak-action label {{ color: {accent}; }}
.{p} button.ak-copy {{ padding: 10px 14px; border-radius: 10px; background-color: {control}; border: 1px solid {control_border}; }}
.{p} button.ak-copy:hover {{ background-color: {control_hover}; }}
.{p} button.ak-bar {{ padding: 12px 16px; border-radius: 0; background-color: {panel}; border: none; border-top: 1px solid {panel_border}; }}
.{p} button.ak-bar:hover {{ background-color: {bar_hover}; }}
.{p} button.ak-dialog-button {{ padding: 8px 14px; border-radius: 20px; background-color: transparent; border: none; color: {accent}; font-weight: 600; font-size: 14px; }}
.{p} button.ak-dialog-button:hover {{ background-color: {acc10}; }}
.{p} button.ak-dialog-button.ak-quiet {{ color: {muted}; }}
.{p} button.ak-dialog-button.ak-quiet:hover {{ background-color: {hover}; }}

.{p} .ak-chevron {{ color: {muted}; transition: -gtk-icon-transform 220ms ease; }}
.{p} .ak-chevron.ak-open {{ color: {accent}; -gtk-icon-transform: rotate(0.5turn); }}
.{p} .ak-icon, .{p} .ak-glyph-tile {{ border-radius: 10px; }}
.{p} .ak-glyph-tile.ak-big {{ border-radius: 14px; }}
.{p} .ak-lh {{ line-height: 1.4; }}
.{p} .ak-icon-big {{ border-radius: 14px; }}
.{p} .ak-logo {{ border-radius: 10px; }}
.{p} .ak-pill {{ font-family: monospace; font-size: 12px; font-weight: 600; color: {accent}; background-color: {acc12}; border: 1px solid {acc40}; border-radius: 6px; padding: 3px 8px; }}
.{p} .ak-claude {{ min-width: 46px; min-height: 46px; border-radius: 12px; background-color: {claude_bg}; border: 1px solid {claude_border}; color: {claude}; font-size: 26px; }}
.{p} .ak-sponsor-icon {{ border-radius: 8px; border-width: 2px; border-style: solid; }}
.{p}.ak-dialog {{ background-color: {panel}; color: {text}; }}
.{p}.ak-dialog headerbar {{ background: none; box-shadow: none; color: {text}; }}
.{p}.ak-window headerbar, .{p}.ak-window {{ background-color: {bg}; color: {text}; }}
.{p} textview.ak-licence-text, .{p} textview.ak-licence-text text {{ background: none; font-family: monospace; font-size: 10px; color: {soft}; }}
.{p} textview.ak-licence-text text selection {{ background-color: {selection}; }}
"#,
        acc10 = acc(0.10),
        acc12 = acc(0.12),
        acc14 = acc(0.14),
        acc16 = acc(0.18),
        acc20 = acc(0.22),
        acc38 = acc(0.38),
        acc40 = acc(0.40),
        acc50 = acc(0.50),
        hover2 = c.text.alpha(0.1).css(),
        bar_hover = lerp(c.panel, c.text, 0.04).css(),
    );

    for (i, (_, hex)) in RAND_NOTES.iter().enumerate() {
        css += &format!(".{p} .ak-band-{i} {{ background-color: {}; min-height: 4px; }}\n", Rgba::hex(*hex).css());
    }
    for (_, _, hex) in crate::color::TIERS {
        let t = c.tier(Rgba::hex(hex));
        css += &format!(
            ".{p} .ak-tier-{hex:06x} {{ color: {}; border-color: {}; }}\n",
            t.css(),
            t.css()
        );
    }
    let mut seen = Vec::new();
    let tiles = tile_colors.iter().map(|c| (tile_class(*c), *c)).chain(std::iter::once(("ak-tile-accent".to_string(), c.accent)));
    for (class, color) in tiles {
        if seen.contains(&class) {
            continue;
        }
        css += &format!(
            ".{p} .{class} {{ background-color: {}; border: 1px solid {}; color: {}; }}\n.{p} .{class}.ak-ask {{ background-color: {}; }}\n",
            color.alpha(0.18).css(),
            color.alpha(0.5).css(),
            color.css(),
            color.alpha(0.08).css(),
        );
        seen.push(class);
    }
    css
}
