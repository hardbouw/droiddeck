// Builds all app icons from the source artwork in artwork/:
//   artwork/desktop-icon.jpg → Mac asset catalog (also used by the Fedora installer)
//   artwork/android-icon.jpg → Android adaptive + legacy launcher icons
// Usage (from the repo root): swift scripts/make-icons.swift
import AppKit

let root = FileManager.default.currentDirectoryPath

func load(_ path: String) -> NSBitmapImageRep {
    guard let data = FileManager.default.contents(atPath: "\(root)/\(path)"),
          let rep = NSBitmapImageRep(data: data) else { fatalError("cannot read \(path)") }
    return rep
}

func canvas(_ px: Int, _ draw: () -> Void) -> NSBitmapImageRep {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = NSSize(width: px, height: px)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSGraphicsContext.current?.imageInterpolation = .high
    draw()
    NSGraphicsContext.restoreGraphicsState()
    return rep
}

func save(_ rep: NSBitmapImageRep, _ path: String) {
    let url = URL(fileURLWithPath: "\(root)/\(path)")
    try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try! rep.representation(using: .png, properties: [:])!.write(to: url)
}

/// Bounding box (in image pixel coords, origin top-left) of pixels darker than `maxLuma`.
func darkBounds(_ rep: NSBitmapImageRep, maxLuma: CGFloat) -> NSRect {
    var minX = rep.pixelsWide, minY = rep.pixelsHigh, maxX = 0, maxY = 0
    for y in stride(from: 0, to: rep.pixelsHigh, by: 2) {
        for x in stride(from: 0, to: rep.pixelsWide, by: 2) {
            guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.deviceRGB) else { continue }
            if 0.299 * c.redComponent + 0.587 * c.greenComponent + 0.114 * c.blueComponent < maxLuma {
                minX = min(minX, x); maxX = max(maxX, x); minY = min(minY, y); maxY = max(maxY, y)
            }
        }
    }
    return NSRect(x: minX, y: minY, width: maxX - minX + 1, height: maxY - minY + 1)
}

// ---------------- Mac / Fedora ----------------
let desktop = load("artwork/desktop-icon.jpg")
let tile = darkBounds(desktop, maxLuma: 0.35)            // the dark rounded square
let desktopImage = NSImage(size: NSSize(width: desktop.pixelsWide, height: desktop.pixelsHigh))
desktopImage.addRepresentation(desktop)
// NSImage source rects use a bottom-left origin.
// Square crop slightly inside the tile so the JPEG's soft light edge is cut off.
let side0 = min(tile.width, tile.height) * 0.97
let tileSrc = NSRect(x: tile.midX - side0 / 2, y: CGFloat(desktop.pixelsHigh) - tile.midY - side0 / 2, width: side0, height: side0)

let appiconset = "mac/DroidDeck/Assets.xcassets/AppIcon.appiconset"
var images: [[String: String]] = []
for (pt, scale) in [(16, 1), (16, 2), (32, 1), (32, 2), (128, 1), (128, 2), (256, 1), (256, 2), (512, 1), (512, 2)] {
    let px = pt * scale
    let rep = canvas(px) {
        // macOS icon grid: the tile fills ~80% of the canvas, centred, with a continuous-corner mask.
        let side = CGFloat(px) * 0.805
        let r = NSRect(x: (CGFloat(px) - side) / 2, y: (CGFloat(px) - side) / 2, width: side, height: side)
        NSBezierPath(roundedRect: r, xRadius: side * 0.225, yRadius: side * 0.225).addClip()
        desktopImage.draw(in: r, from: tileSrc, operation: .copy, fraction: 1)
    }
    let name = "icon_\(pt)x\(pt)\(scale == 2 ? "@2x" : "").png"
    save(rep, "\(appiconset)/\(name)")
    images.append(["size": "\(pt)x\(pt)", "idiom": "mac", "filename": name, "scale": "\(scale)x"])
}
let json: [String: Any] = ["images": images, "info": ["version": 1, "author": "xcode"]]
try! JSONSerialization.data(withJSONObject: json, options: [.prettyPrinted, .sortedKeys])
    .write(to: URL(fileURLWithPath: "\(root)/\(appiconset)/Contents.json"))

// ---------------- Android ----------------
let android = load("artwork/android-icon.jpg")
let androidImage = NSImage(size: NSSize(width: android.pixelsWide, height: android.pixelsHigh))
androidImage.addRepresentation(android)
let bg = android.colorAt(x: 6, y: 6)!.usingColorSpace(.deviceRGB)!
let full = NSRect(x: 0, y: 0, width: android.pixelsWide, height: android.pixelsHigh)
let res = "android/app/src/main/res"

// Adaptive icon foreground (108 dp): artwork scaled into the 66 dp safe zone.
for (dir, px) in [("mdpi", 108), ("hdpi", 162), ("xhdpi", 216), ("xxhdpi", 324), ("xxxhdpi", 432)] {
    let fg = canvas(px) {
        let side = CGFloat(px) * 0.80
        let r = NSRect(x: (CGFloat(px) - side) / 2, y: (CGFloat(px) - side) / 2, width: side, height: side)
        androidImage.draw(in: r, from: full, operation: .sourceOver, fraction: 1)
    }
    save(fg, "\(res)/mipmap-\(dir)/ic_launcher_foreground.png")
}
// Legacy icons (48 dp) for launchers without adaptive icons.
for (dir, px) in [("mdpi", 48), ("hdpi", 72), ("xhdpi", 96), ("xxhdpi", 144), ("xxxhdpi", 192)] {
    for round in [false, true] {
        let rep = canvas(px) {
            let r = NSRect(x: 0, y: 0, width: px, height: px)
            (round ? NSBezierPath(ovalIn: r) : NSBezierPath(roundedRect: r, xRadius: CGFloat(px) * 0.18, yRadius: CGFloat(px) * 0.18)).addClip()
            bg.setFill(); r.fill()
            androidImage.draw(in: r.insetBy(dx: CGFloat(px) * 0.04, dy: CGFloat(px) * 0.04), from: full, operation: .sourceOver, fraction: 1)
        }
        save(rep, "\(res)/mipmap-\(dir)/\(round ? "ic_launcher_round" : "ic_launcher").png")
    }
}
let hex = String(format: "#%02X%02X%02X", Int(bg.redComponent * 255), Int(bg.greenComponent * 255), Int(bg.blueComponent * 255))
let colors = """
<?xml version="1.0" encoding="utf-8"?>
<!-- Generated by scripts/make-icons.swift -->
<resources>
    <color name="ic_launcher_background">\(hex)</color>
</resources>

"""
try! colors.write(toFile: "\(root)/\(res)/values/ic_launcher_background.xml", atomically: true, encoding: .utf8)
print("Mac icon tile \(Int(tile.width))×\(Int(tile.height)) px; Android background \(hex)")
