import AppKit
import SwiftUI

// The small building blocks AboutView.swift uses (AboutKit.kt on Android), prefixed "About" so
// they can't clash with an app's own types once the files are copied into it.

/// What every part of the page needs: the content, the colours and the actions.
struct AboutEnv: @unchecked Sendable {
    let bundle: AboutBundle
    let version: String
    let palette: AboutPalette
    /// A short note at the bottom of the page ("ShapID copied").
    let message: (String) -> Void

    var shared: AboutSharedInfo { bundle.shared }
    var page: AboutPageInfo { bundle.page }
    var business: Bool { bundle.page.business }

    /// Opens a web page or mail link in the user's browser or mail app. Empty opens the website.
    func open(_ url: String) {
        let target = url.isEmpty ? shared.website : url
        guard let u = URL(string: target), NSWorkspace.shared.open(u) else {
            message("Nothing on this Mac can open \(target)")
            return
        }
    }

    /// A message to me with [subject]: WhatsApp if set, else e-mail, else the website.
    func contactURL(_ subject: String) -> String {
        if !shared.whatsapp.isEmpty { return "https://wa.me/\(shared.whatsapp)?text=" + aboutEncode(subject) }
        if !shared.email.isEmpty { return mailURL(subject) }
        return shared.website
    }

    func mailURL(_ subject: String) -> String { "mailto:\(shared.email)?subject=" + aboutEncode(subject) }

    func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }
}

/// Percent-encodes a query value (like Android's Uri.encode).
func aboutEncode(_ s: String) -> String {
    var allowed = CharacterSet.alphanumerics
    allowed.insert(charactersIn: "-._~")
    return s.addingPercentEncoding(withAllowedCharacters: allowed) ?? s
}

private struct AboutEnvKey: EnvironmentKey {
    static let defaultValue = AboutEnv(
        bundle: try! AboutBundle(files: ["about.json": Data("{}".utf8)]), version: "",
        palette: AboutPalette(background: AboutRGB(hex: 0x101311), text: AboutRGB(hex: 0xF1F3ED), accent: AboutRGB(hex: 0xC5F36D)),
        message: { _ in }
    )
}

extension EnvironmentValues {
    var aboutEnv: AboutEnv {
        get { self[AboutEnvKey.self] }
        set { self[AboutEnvKey.self] = newValue }
    }
}

func aboutMono(_ size: CGFloat, weight: Font.Weight = .regular) -> Font {
    .system(size: size, weight: weight, design: .monospaced)
}

/// A button with no chrome of its own that dims a little while pressed.
struct AboutPlainButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .contentShape(Rectangle())
            .opacity(configuration.isPressed ? 0.6 : 1)
    }
}

extension View {
    /// Makes the view a button (keyboard and accessibility included) that looks like itself.
    func aboutClickable(_ action: @escaping () -> Void) -> some View {
        Button(action: action) { self }.buttonStyle(AboutPlainButtonStyle())
    }

    /// A rounded fill with a 1 pt border, the look of every card, chip and tile.
    func aboutBox(_ fill: Color, border: Color, radius: CGFloat) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        return background(shape.fill(fill)).clipShape(shape).overlay(shape.strokeBorder(border, lineWidth: 1))
    }
}

/// A full-width panel: 13 pt corners, 1 pt border. Every section sits in one.
struct AboutCard<Content: View>: View {
    @Environment(\.aboutEnv) private var env
    @ViewBuilder var content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .frame(maxWidth: .infinity, alignment: .leading)
            .aboutBox(env.palette.panel.color, border: env.palette.panelBorder.color, radius: 13)
    }
}

/// Small upper-case monospace heading in the accent colour.
struct AboutEyebrow: View {
    @Environment(\.aboutEnv) private var env
    let text: String

    var body: some View {
        Text(text.uppercased()).font(aboutMono(10)).tracking(1.4).foregroundColor(env.palette.accent.color)
    }
}

/// A pill-shaped link button.
struct AboutChip: View {
    @Environment(\.aboutEnv) private var env
    let text: String
    var highlight = false
    let action: () -> Void

    var body: some View {
        let p = env.palette
        Text(text)
            .font(.system(size: 12))
            .lineLimit(1)
            .foregroundColor(highlight ? p.accent.color : p.textSoft.color)
            .padding(.horizontal, 12)
            .padding(.vertical, 7)
            .aboutBox(highlight ? p.accent.opacity(0.14) : p.control.color,
                      border: highlight ? p.accent.opacity(0.5) : p.controlBorder.color, radius: 16)
            .aboutClickable(action)
    }
}

/// A 40 pt accent-tinted button with a glyph, used for "Request bank details".
struct AboutActionButton: View {
    @Environment(\.aboutEnv) private var env
    let text: String
    var glyph = "◉"
    let action: () -> Void

    var body: some View {
        let c = env.palette.accent
        HStack(spacing: 8) {
            Text(glyph).font(.system(size: 12))
            Text(text).font(.system(size: 13, weight: .semibold))
        }
        .foregroundColor(c.color)
        .frame(maxWidth: .infinity, minHeight: 40)
        .padding(.horizontal, 14)
        .aboutBox(c.opacity(0.1), border: c.opacity(0.38), radius: 8)
        .aboutClickable(action)
    }
}

/// A 1 pt line between a section's header and its body.
struct AboutDivider: View {
    @Environment(\.aboutEnv) private var env

    var body: some View {
        Rectangle().fill(env.palette.line.color).frame(height: 1)
    }
}

/// Text with a line height in points, as Compose's `lineHeight`.
struct AboutText: View {
    let text: String
    var size: CGFloat
    var lineHeight: CGFloat
    var color: Color
    var weight: Font.Weight = .regular
    var alignment: TextAlignment = .leading

    var body: some View {
        let font = NSFont.systemFont(ofSize: size)
        let natural = font.ascender - font.descender + font.leading
        Text(text)
            .font(.system(size: size, weight: weight))
            .foregroundColor(color)
            .lineSpacing(max(0, lineHeight - natural))
            .multilineTextAlignment(alignment)
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// A picture from the bundle, or nothing.
struct AboutBundleImage: View {
    @Environment(\.aboutEnv) private var env
    let path: String
    let size: CGFloat

    var body: some View {
        if let image = env.bundle.image(path: path) {
            Image(nsImage: image).resizable().interpolation(.high).aspectRatio(contentMode: .fit).frame(width: size, height: size)
        } else {
            Color.clear.frame(width: size, height: size)
        }
    }
}

/// An app's icon, or its glyph on a coloured tile.
struct AboutAppIcon: View {
    @Environment(\.aboutEnv) private var env
    let app: AboutAppInfo
    let size: CGFloat

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: size / 4, style: .continuous)
        if let image = env.bundle.image(path: app.icon) {
            Image(nsImage: image).resizable().interpolation(.high).frame(width: size, height: size).clipShape(shape)
        } else {
            let c = AboutRGB(hexString: app.color) ?? env.palette.accent
            Text(app.glyph)
                .font(.system(size: size * (app.glyph.count == 1 ? 0.55 : 0.4), weight: .bold))
                .foregroundColor(c.color)
                .frame(width: size, height: size)
                .aboutBox(c.opacity(0.18), border: c.opacity(0.5), radius: size / 4)
        }
    }
}

/// The "+" tile at the end of the free apps.
struct AboutAskIcon: View {
    @Environment(\.aboutEnv) private var env

    var body: some View {
        let c = env.palette.accent
        Text("+").font(.system(size: 22)).foregroundColor(c.color)
            .frame(width: 40, height: 40)
            .aboutBox(c.opacity(0.08), border: c.opacity(0.5), radius: 10)
    }
}

/// A note at the bottom of the page for a moment, like an Android toast.
struct AboutToast: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 13))
            .foregroundColor(.white)
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .background(Capsule().fill(Color(.sRGB, red: 0x30 / 255.0, green: 0x30 / 255.0, blue: 0x33 / 255.0)))
            .shadow(color: .black.opacity(0.2), radius: 6, y: 2)
    }
}

/// Lays out a popup like a Material 3 dialog: a title, the body, then buttons at the bottom right.
struct AboutSheet<Content: View, Buttons: View>: View {
    @Environment(\.aboutEnv) private var env
    var width: CGFloat = 380
    @ViewBuilder var content: Content
    @ViewBuilder var buttons: Buttons

    var body: some View {
        VStack(spacing: 0) {
            content
            HStack(spacing: 8) {
                Spacer()
                buttons
            }
            .padding(.top, 20)
        }
        .padding(24)
        .frame(width: width)
        .background(env.palette.dialog.color.ignoresSafeArea())
        .environment(\.colorScheme, env.palette.isLight ? .light : .dark)
    }
}

/// A text button in a popup's button row.
struct AboutSheetButton: View {
    @Environment(\.aboutEnv) private var env
    let text: String
    var muted = false
    var isCancel = false
    let action: () -> Void

    var body: some View {
        let button = Text(text)
            .font(.system(size: 14, weight: .medium))
            .foregroundColor(muted ? env.palette.muted.color : env.palette.accent.color)
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .aboutClickable(action)
        if isCancel {
            button.keyboardShortcut(.cancelAction)
        } else {
            button
        }
    }
}
