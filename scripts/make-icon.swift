// Renders the DroidDeck app icon PNGs for the Mac asset catalog.
// Usage: swift scripts/make-icon.swift mac/DroidDeck/Assets.xcassets/AppIcon.appiconset
import AppKit

let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "."
let sizes: [(Int, Int)] = [(16,1),(16,2),(32,1),(32,2),(128,1),(128,2),(256,1),(256,2),(512,1),(512,2)]
var images: [[String: String]] = []
for (pt, scale) in sizes {
    let px = pt * scale
    // Draw into a bitmap of exactly px×px pixels (NSImage.lockFocus would use the
    // screen's 2× backing scale and produce icons twice the declared size).
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = NSSize(width: px, height: px)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let r = NSRect(x: 0, y: 0, width: px, height: px).insetBy(dx: CGFloat(px) * 0.08, dy: CGFloat(px) * 0.08)
    let bg = NSBezierPath(roundedRect: r, xRadius: CGFloat(px) * 0.2, yRadius: CGFloat(px) * 0.2)
    NSGradient(starting: NSColor(calibratedRed: 0.20, green: 0.75, blue: 0.45, alpha: 1), ending: NSColor(calibratedRed: 0.05, green: 0.40, blue: 0.30, alpha: 1))!.draw(in: bg, angle: -90)
    // phone
    let pw = r.width * 0.36, ph = r.height * 0.62
    let phone = NSRect(x: r.midX - pw * 0.95, y: r.midY - ph / 2, width: pw, height: ph)
    NSColor.white.setFill()
    NSBezierPath(roundedRect: phone, xRadius: pw * 0.18, yRadius: pw * 0.18).fill()
    NSColor(calibratedRed: 0.10, green: 0.50, blue: 0.35, alpha: 1).setFill()
    NSBezierPath(roundedRect: phone.insetBy(dx: pw * 0.1, dy: ph * 0.08), xRadius: pw * 0.08, yRadius: pw * 0.08).fill()
    // laptop
    let lw = r.width * 0.42, lh = r.height * 0.28
    let screen = NSRect(x: r.midX + r.width * 0.02, y: r.midY - lh * 0.2, width: lw * 0.85, height: lh)
    NSColor.white.setFill()
    NSBezierPath(roundedRect: screen, xRadius: lw * 0.05, yRadius: lw * 0.05).fill()
    NSBezierPath(roundedRect: NSRect(x: screen.minX - lw * 0.08, y: screen.minY - lh * 0.16, width: lw, height: lh * 0.12), xRadius: lh * 0.05, yRadius: lh * 0.05).fill()
    NSGraphicsContext.restoreGraphicsState()
    let name = "icon_\(pt)x\(pt)\(scale == 2 ? "@2x" : "").png"
    try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: out).appendingPathComponent(name))
    images.append(["size": "\(pt)x\(pt)", "idiom": "mac", "filename": name, "scale": "\(scale)x"])
}
let json: [String: Any] = ["images": images, "info": ["version": 1, "author": "xcode"]]
try! JSONSerialization.data(withJSONObject: json, options: [.prettyPrinted, .sortedKeys]).write(to: URL(fileURLWithPath: out).appendingPathComponent("Contents.json"))
print("icons written to \(out)")
