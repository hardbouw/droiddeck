//! The five rand notes in their colours, fanned out like money held up to give (RandNotes.kt).
//! Drawn, not copied: only the colours and values, no portraits or banknote artwork.

use std::f64::consts::PI;

use crate::color::{lerp, Rgba, BLACK, WHITE};
use crate::gtk::cairo;

/// From R200 at the back to R10 in front.
pub(crate) const RAND_NOTES: [(&str, u32); 5] =
    [("200", 0xE8A13A), ("100", 0x5B86C9), ("50", 0xD9534A), ("20", 0xB87A3D), ("10", 0x4FA65A)];

fn source(cr: &cairo::Context, c: Rgba) {
    cr.set_source_rgba(c.r as f64, c.g as f64, c.b as f64, c.a as f64);
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

/// Draws the fan into a `width` × `height` area (about 3:2).
pub(crate) fn draw_fan(cr: &cairo::Context, width: f64, height: f64, shadow: Rgba) {
    let note_h = height * 0.8;
    let note_w = note_h * 0.5;
    // All notes turn around one point under the middle, like a hand holding them.
    let (px, py) = (width / 2.0, height * 0.9);
    let top = py - note_h;
    let left = px - note_w / 2.0;
    let corner = note_w * 0.1;
    let step = 19f64.to_radians();
    for (i, (value, hex)) in RAND_NOTES.iter().enumerate() {
        let color = Rgba::hex(*hex);
        let _ = cr.save();
        cr.translate(px, py);
        cr.rotate((i as f64 - 2.0) * step);
        cr.translate(-px, -py);

        source(cr, shadow);
        rounded(cr, left + note_w * 0.05, top + note_w * 0.04, note_w, note_h, corner);
        let _ = cr.fill();

        let grad = cairo::LinearGradient::new(left, top, left + note_w, top + note_h);
        for (offset, c) in [(0.0, lerp(color, WHITE, 0.28)), (0.5, color), (1.0, lerp(color, BLACK, 0.12))] {
            grad.add_color_stop_rgba(offset, c.r as f64, c.g as f64, c.b as f64, c.a as f64);
        }
        let _ = cr.set_source(&grad);
        rounded(cr, left, top, note_w, note_h, corner);
        let _ = cr.fill();

        // A thin inner frame and a pale round watermark, as on a real note.
        let inset = note_w * 0.09;
        source(cr, WHITE.alpha(0.45));
        cr.set_line_width(note_w * 0.025);
        rounded(cr, left + inset, top + inset, note_w - inset * 2.0, note_h - inset * 2.0, note_w * 0.05);
        let _ = cr.stroke();
        source(cr, WHITE.alpha(0.3));
        cr.arc(left + note_w / 2.0, top + note_h * 0.56, note_w * 0.24, 0.0, 2.0 * PI);
        let _ = cr.fill();

        // The value in the top-left corner: the part the notes in front leave visible.
        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(note_w * 0.22);
        let ascent = cr.font_extents().map(|e| e.ascent()).unwrap_or(note_w * 0.2);
        source(cr, WHITE);
        cr.move_to(left + inset * 1.6, top + inset * 1.5 + ascent);
        let _ = cr.show_text(value);
        let _ = cr.restore();
    }
}
