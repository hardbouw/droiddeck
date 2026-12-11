import AppKit
import SwiftUI

/// The three colours the About page takes from the app: its background, its text and its accent.
/// Everything else (panels, borders, greys) is mixed from them, as `AboutColors.fromTheme()` does
/// on Android. Leave it out of `AboutView` to use the system's colours and the app's accent colour.
public struct AboutTheme {
    public var background: Color
    public var text: Color
    public var accent: Color

    public init(background: Color, text: Color, accent: Color) {
        self.background = background
        self.text = text
        self.accent = accent
    }

    /// Colours as 0xRRGGBB numbers, e.g. `AboutTheme(background: 0xF7F3F2, text: 0x1F1A1A, accent: 0xC62828)`.
    public init(background: UInt32, text: UInt32, accent: UInt32) {
        self.init(background: AboutRGB(hex: background).color, text: AboutRGB(hex: text).color, accent: AboutRGB(hex: accent).color)
    }
}

/// An sRGB colour, for mixing.
struct AboutRGB: Equatable {
    var r, g, b, a: Double

    init(r: Double, g: Double, b: Double, a: Double = 1) {
        self.r = r; self.g = g; self.b = b; self.a = a
    }

    init(hex: UInt32) {
        self.init(r: Double((hex >> 16) & 0xFF) / 255, g: Double((hex >> 8) & 0xFF) / 255, b: Double(hex & 0xFF) / 255)
    }

    /// "#FFA94D" or "FFA94D"; nil if it isn't one.
    init?(hexString: String) {
        let s = hexString.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: "#", with: "")
        guard s.count == 6, let v = UInt32(s, radix: 16) else { return nil }
        self.init(hex: v)
    }

    /// Resolves any SwiftUI colour (also dynamic system colours) in a light or dark appearance.
    init(_ color: Color, dark: Bool) {
        var out = AboutRGB(r: 0, g: 0, b: 0)
        let appearance = NSAppearance(named: dark ? .darkAqua : .aqua) ?? NSAppearance.currentDrawing()
        appearance.performAsCurrentDrawingAppearance {
            if let c = NSColor(color).usingColorSpace(.sRGB) {
                out = AboutRGB(r: Double(c.redComponent), g: Double(c.greenComponent), b: Double(c.blueComponent), a: Double(c.alphaComponent))
            }
        }
        self = out
    }

    static let white = AboutRGB(r: 1, g: 1, b: 1)
    static let black = AboutRGB(r: 0, g: 0, b: 0)

    func lerp(_ to: AboutRGB, _ t: Double) -> AboutRGB {
        AboutRGB(r: r + (to.r - r) * t, g: g + (to.g - g) * t, b: b + (to.b - b) * t, a: a + (to.a - a) * t)
    }

    /// Relative luminance, as Compose's `Color.luminance()`.
    var luminance: Double {
        func lin(_ v: Double) -> Double { v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4) }
        return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }

    /// Without transparency: laid over [base].
    func flattened(over base: AboutRGB) -> AboutRGB {
        a >= 1 ? self : AboutRGB(r: base.r + (r - base.r) * a, g: base.g + (g - base.g) * a, b: base.b + (b - base.b) * a)
    }

    var color: Color { Color(.sRGB, red: r, green: g, blue: b, opacity: a) }
    func opacity(_ o: Double) -> Color { Color(.sRGB, red: r, green: g, blue: b, opacity: o) }
}

/// The page's colours, mixed from an `AboutTheme` exactly like `AboutColors.fromTheme()` (AboutKit.kt).
struct AboutPalette {
    let background, panel, panelBorder, line, control, controlBorder, text, textSoft, muted, dim, accent: AboutRGB
    /// The popups' background: the page's background with a little of the accent, like Material 3 dialogs.
    let dialog: AboutRGB
    let isLight: Bool

    init(background bg: AboutRGB, text fgIn: AboutRGB, accent accentIn: AboutRGB) {
        let bg = bg.flattened(over: .white)
        let fg = fgIn.flattened(over: bg)
        let accent = accentIn.flattened(over: bg)
        let light = bg.luminance > 0.5
        func mix(_ t: Double) -> AboutRGB { bg.lerp(fg, t) }
        background = bg
        // Light pages get white cards; grey ones looked faded.
        panel = light ? bg.lerp(.white, 0.85) : mix(0.045)
        panelBorder = mix(0.14)
        line = mix(0.11)
        control = mix(0.08)
        controlBorder = mix(0.17)
        text = fg
        textSoft = fg.lerp(bg, 0.08)
        muted = fg.lerp(bg, 0.42)
        dim = fg.lerp(bg, 0.55)
        self.accent = accent
        dialog = bg.lerp(accent, light ? 0.06 : 0.08)
        isLight = light
    }

    init(theme: AboutTheme, dark: Bool) {
        self.init(background: AboutRGB(theme.background, dark: dark), text: AboutRGB(theme.text, dark: dark), accent: AboutRGB(theme.accent, dark: dark))
    }

    /// From the system: the window background, the label colour and the app's accent colour.
    static func system(dark: Bool) -> AboutPalette {
        AboutPalette(theme: AboutTheme(background: Color(nsColor: .windowBackgroundColor), text: Color(nsColor: .labelColor), accent: .accentColor), dark: dark)
    }

    // Fixed colours that need a darker shade to stay readable on a light page.
    var love: AboutRGB { isLight ? AboutRGB(hex: 0xD81B60) : AboutRGB(hex: 0xFF6B81) }
    var loveFill: Double { isLight ? 0.12 : 0.08 }
    var loveText: AboutRGB { isLight ? AboutRGB(hex: 0xAD1457) : AboutRGB(hex: 0xFFB3C0) }
    var gold: AboutRGB { isLight ? AboutRGB(hex: 0x9A6200) : AboutRGB(hex: 0xFFC94D) }
    func tier(_ c: AboutRGB) -> AboutRGB { isLight ? c.lerp(.black, 0.5) : c }
    /// The rand notes' drop shadow: softer on a light page.
    var noteShadow: Color { Color.black.opacity(isLight ? 0.16 : 0.35) }
}
