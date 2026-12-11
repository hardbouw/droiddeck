import SwiftUI

/// The five rand notes in their colours, from R200 at the back to R10 in front. Drawn, not copied:
/// only the colours and values, no portraits or banknote artwork.
let aboutRandNotes: [(value: String, rgb: AboutRGB)] = [
    ("200", AboutRGB(hex: 0xE8A13A)),
    ("100", AboutRGB(hex: 0x5B86C9)),
    ("50", AboutRGB(hex: 0xD9534A)),
    ("20", AboutRGB(hex: 0xB87A3D)),
    ("10", AboutRGB(hex: 0x4FA65A)),
]

/// A hand of rand notes fanned out, like money held up to give. Give it a frame of about 3:2 (wide).
struct AboutRandNotesFan: View {
    var shadow: Color = Color.black.opacity(0.25)

    var body: some View {
        Canvas { context, size in
            let noteH = size.height * 0.8
            let noteW = noteH * 0.5
            // All notes turn around one point under the middle, like a hand holding them.
            let pivot = CGPoint(x: size.width / 2, y: size.height * 0.9)
            let top = pivot.y - noteH
            let left = pivot.x - noteW / 2
            let corner = noteW * 0.1
            let inset = noteW * 0.09
            for (i, note) in aboutRandNotes.enumerated() {
                var ctx = context
                ctx.translateBy(x: pivot.x, y: pivot.y)
                ctx.rotate(by: .degrees(Double(i - 2) * 19))
                ctx.translateBy(x: -pivot.x, y: -pivot.y)
                let rect = CGRect(x: left, y: top, width: noteW, height: noteH)
                ctx.fill(Path(roundedRect: rect.offsetBy(dx: noteW * 0.05, dy: noteW * 0.04), cornerRadius: corner), with: .color(shadow))
                ctx.fill(
                    Path(roundedRect: rect, cornerRadius: corner),
                    with: .linearGradient(
                        Gradient(colors: [note.rgb.lerp(.white, 0.28).color, note.rgb.color, note.rgb.lerp(.black, 0.12).color]),
                        startPoint: CGPoint(x: left, y: top), endPoint: CGPoint(x: left + noteW, y: top + noteH)
                    )
                )
                // A thin inner frame and a pale round watermark, as on a real note.
                ctx.stroke(
                    Path(roundedRect: rect.insetBy(dx: inset, dy: inset), cornerRadius: noteW * 0.05),
                    with: .color(.white.opacity(0.45)), lineWidth: noteW * 0.025
                )
                let r = noteW * 0.24
                let centre = CGPoint(x: left + noteW / 2, y: top + noteH * 0.56)
                ctx.fill(Path(ellipseIn: CGRect(x: centre.x - r, y: centre.y - r, width: r * 2, height: r * 2)), with: .color(.white.opacity(0.3)))
                // The value in the top-left corner: the part the notes in front leave visible.
                ctx.draw(
                    Text(note.value).font(.system(size: noteW * 0.22, weight: .black)).foregroundColor(.white),
                    at: CGPoint(x: left + inset * 1.6, y: top + inset * 1.5), anchor: .topLeading
                )
            }
        }
    }
}
