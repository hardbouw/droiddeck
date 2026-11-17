import AVFoundation
import CoreMedia
import SwiftUI
import VideoToolbox

/// Screen mirroring + remote control. Decoding happens in
/// AVSampleBufferDisplayLayer (VideoToolbox, hardware H.264).
struct MirrorView: View {
    @EnvironmentObject var model: AppModel
    let serial: String
    @StateObject private var state = MirrorState()

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Button { state.press("back") } label: { Image(systemName: "chevron.backward") }.help("Back")
                Button { state.press("home") } label: { Image(systemName: "circle") }.help("Home")
                Button { state.press("app_switch") } label: { Image(systemName: "square.on.square") }.help("Recent apps")
                Divider().frame(height: 16)
                Button { try? state.session?.notificationsPanel() } label: { Image(systemName: "bell") }.help("Notifications")
                Button { try? state.session?.rotate() } label: { Image(systemName: "rotate.right") }.help("Rotate")
                Button { state.press("volume_down") } label: { Image(systemName: "speaker.wave.1") }
                Button { state.press("volume_up") } label: { Image(systemName: "speaker.wave.3") }
                Button { state.press("power") } label: { Image(systemName: "power") }.help("Power")
                Toggle("Screen off", isOn: $state.screenOff)
                    .onChange(of: state.screenOff) { _, v in try? state.session?.displayPower(on: !v) }
                    .toggleStyle(.checkbox)
                Spacer()
                Text(state.status).font(.caption).foregroundStyle(.secondary)
            }
            .buttonStyle(.borderless)
            .padding(6)
            MirrorSurface(state: state)
                .background(Color.black)
        }
        .frame(minWidth: 320, minHeight: 500)
        .navigationTitle("\(model.name(for: serial)) — Mirror")
        .onAppear { state.start(core: model.core, serial: serial) }
        .onDisappear { state.stop() }
    }
}

struct MirrorLauncher: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.openWindow) var openWindow
    var body: some View {
        VStack(spacing: 12) {
            Image(systemName: "rectangle.on.rectangle").font(.system(size: 48)).foregroundStyle(.secondary)
            Text("Mirror and control your phone with mouse and keyboard.")
            Text("Click = tap · drag = swipe · right-click = back · scroll = scroll · type to send text").font(.caption).foregroundStyle(.secondary)
            Button("action.mirror") {
                if let d = model.selectedDevice { openWindow(id: "mirror", value: d.serial) }
            }
            .buttonStyle(.borderedProminent)
            .disabled(model.selectedDevice == nil || model.selectedDevice?.transport == .mtp)
            Text("With adb (USB or wireless debugging) DroidDeck uses scrcpy-server. Without adb it mirrors through the companion app: approve the screen-capture prompt on the phone, and turn on DroidDeck remote control under Accessibility to tap and type.")
                .font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center).frame(maxWidth: 460)
        }
    }
}

final class MirrorState: ObservableObject, MirrorSink, @unchecked Sendable {
    @Published var status = "Starting…"
    @Published var screenOff = false
    @Published var videoSize = CGSize(width: 1080, height: 2340)
    var session: MirrorSession?
    let layer = AVSampleBufferDisplayLayer()
    private var format: CMVideoFormatDescription?
    private let queue = DispatchQueue(label: "dd.mirror.decode")

    init() {
        layer.videoGravity = .resizeAspect
        layer.backgroundColor = NSColor.black.cgColor
    }

    func start(core: DroidDeck?, serial: String) {
        guard let core, session == nil else { return }
        if serial.hasPrefix("link:") { status = "Approve the screen-capture prompt on the phone…" }
        let opts = MirrorOptions(maxSize: 1920, bitRate: 8_000_000, maxFps: 60, turnScreenOff: false, stayAwake: true, control: true, camera: false, cameraFacing: "back")
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                let s = try core.startMirror(serial: serial, options: opts, sink: self)
                DispatchQueue.main.async { self.session = s }
            } catch {
                DispatchQueue.main.async { self.status = AppModel.describe(error) }
            }
        }
    }

    func stop() {
        session?.stop()
        session = nil
    }

    func press(_ name: String) {
        let s = session
        DispatchQueue.global().async { try? s?.press(name: name) }
    }

    // MARK: MirrorSink (background thread)

    func onStarted(deviceName: String, codecId: UInt32) {
        DispatchQueue.main.async { self.status = "Connected to \(deviceName)" }
    }

    func onSession(width: UInt32, height: UInt32) {
        DispatchQueue.main.async {
            self.videoSize = CGSize(width: Int(width), height: Int(height))
            self.status = "\(width)×\(height)"
        }
    }

    func onPacket(data: Data, ptsUs: UInt64, config: Bool, keyFrame: Bool) {
        queue.sync {
            let nals = MirrorState.splitAnnexB(data)
            if config {
                let sps = nals.first { ($0.first ?? 0) & 0x1f == 7 }
                let pps = nals.first { ($0.first ?? 0) & 0x1f == 8 }
                if let sps, let pps { makeFormat(sps: sps, pps: pps) }
                return
            }
            // Some encoders put SPS/PPS inline in key frames.
            if keyFrame, let sps = nals.first(where: { ($0.first ?? 0) & 0x1f == 7 }), let pps = nals.first(where: { ($0.first ?? 0) & 0x1f == 8 }) {
                makeFormat(sps: sps, pps: pps)
            }
            guard let format else { return }
            var avcc = Data()
            for n in nals where ![7, 8, 9].contains(Int((n.first ?? 0) & 0x1f)) {
                var len = UInt32(n.count).bigEndian
                avcc.append(Data(bytes: &len, count: 4))
                avcc.append(n)
            }
            guard !avcc.isEmpty, let sb = makeSample(avcc, format: format, pts: ptsUs) else { return }
            let renderer = layer.sampleBufferRenderer
            if renderer.status == .failed { renderer.flush() }
            renderer.enqueue(sb)
        }
    }

    func onStopped(reason: String) {
        DispatchQueue.main.async { self.status = "Stopped: \(reason)" }
    }

    private func makeFormat(sps: Data, pps: Data) {
        var fmt: CMFormatDescription?
        sps.withUnsafeBytes { s in
            pps.withUnsafeBytes { p in
                let ptrs: [UnsafePointer<UInt8>] = [s.bindMemory(to: UInt8.self).baseAddress!, p.bindMemory(to: UInt8.self).baseAddress!]
                let sizes = [sps.count, pps.count]
                CMVideoFormatDescriptionCreateFromH264ParameterSets(allocator: kCFAllocatorDefault, parameterSetCount: 2, parameterSetPointers: ptrs, parameterSetSizes: sizes, nalUnitHeaderLength: 4, formatDescriptionOut: &fmt)
            }
        }
        if let fmt { format = fmt }
    }

    private func makeSample(_ data: Data, format: CMVideoFormatDescription, pts: UInt64) -> CMSampleBuffer? {
        var block: CMBlockBuffer?
        let len = data.count
        guard CMBlockBufferCreateWithMemoryBlock(allocator: kCFAllocatorDefault, memoryBlock: nil, blockLength: len, blockAllocator: kCFAllocatorDefault, customBlockSource: nil, offsetToData: 0, dataLength: len, flags: 0, blockBufferOut: &block) == noErr, let block else { return nil }
        data.withUnsafeBytes { raw in
            _ = CMBlockBufferReplaceDataBytes(with: raw.baseAddress!, blockBuffer: block, offsetIntoDestination: 0, dataLength: len)
        }
        var timing = CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: CMTime(value: CMTimeValue(pts), timescale: 1_000_000), decodeTimeStamp: .invalid)
        var sizes = [len]
        var sb: CMSampleBuffer?
        CMSampleBufferCreateReady(allocator: kCFAllocatorDefault, dataBuffer: block, formatDescription: format, sampleCount: 1, sampleTimingEntryCount: 1, sampleTimingArray: &timing, sampleSizeEntryCount: 1, sampleSizeArray: &sizes, sampleBufferOut: &sb)
        if let sb, let atts = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: true) {
            let dict = unsafeBitCast(CFArrayGetValueAtIndex(atts, 0), to: CFMutableDictionary.self)
            CFDictionarySetValue(dict, Unmanaged.passUnretained(kCMSampleAttachmentKey_DisplayImmediately).toOpaque(), Unmanaged.passUnretained(kCFBooleanTrue).toOpaque())
        }
        return sb
    }

    static func splitAnnexB(_ d: Data) -> [Data] {
        let b = [UInt8](d)
        var out: [Data] = []
        var i = 0
        var start = -1
        while i + 3 <= b.count {
            let sc3 = b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1
            let sc4 = i + 4 <= b.count && b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 0 && b[i + 3] == 1
            if sc3 || sc4 {
                if start >= 0 {
                    var end = i
                    while end > start && b[end - 1] == 0 { end -= 1 }
                    out.append(Data(b[start..<end]))
                }
                i += sc4 ? 4 : 3
                start = i
            } else {
                i += 1
            }
        }
        if start >= 0 && start < b.count { out.append(Data(b[start...])) }
        return out
    }
}

struct MirrorSurface: NSViewRepresentable {
    @ObservedObject var state: MirrorState

    func makeNSView(context: Context) -> MirrorNSView {
        let v = MirrorNSView()
        v.state = state
        v.wantsLayer = true
        v.layer = CALayer()
        v.layer?.addSublayer(state.layer)
        return v
    }

    func updateNSView(_ v: MirrorNSView, context: Context) {
        v.needsLayout = true
    }
}

final class MirrorNSView: NSView {
    weak var state: MirrorState?
    private var dragging = false

    override var acceptsFirstResponder: Bool { true }
    override func viewDidMoveToWindow() { window?.makeFirstResponder(self) }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        state?.layer.frame = bounds
        CATransaction.commit()
    }

    /// Map a view point to video pixel coordinates (aspect-fit, flipped Y).
    private func videoPoint(_ e: NSEvent) -> (Int32, Int32)? {
        guard let s = state, s.videoSize.width > 0 else { return nil }
        let p = convert(e.locationInWindow, from: nil)
        let vw = s.videoSize.width, vh = s.videoSize.height
        let scale = min(bounds.width / vw, bounds.height / vh)
        let w = vw * scale, h = vh * scale
        let ox = (bounds.width - w) / 2, oy = (bounds.height - h) / 2
        let x = (p.x - ox) / scale
        let y = (bounds.height - p.y - oy) / scale
        guard x >= 0, y >= 0, x <= vw, y <= vh else { return nil }
        return (Int32(x), Int32(y))
    }

    private func touch(_ action: UInt8, _ e: NSEvent) {
        guard let s = state?.session, let (x, y) = videoPoint(e) else { return }
        let buttons: Int32 = action == 1 ? 0 : 1
        DispatchQueue.global(qos: .userInteractive).async { try? s.touch(action: action, x: x, y: y, buttons: buttons) }
    }

    override func mouseDown(with e: NSEvent) { window?.makeFirstResponder(self); dragging = true; touch(0, e) }
    override func mouseDragged(with e: NSEvent) { if dragging { touch(2, e) } }
    override func mouseUp(with e: NSEvent) { if dragging { touch(1, e) }; dragging = false }
    override func rightMouseDown(with e: NSEvent) { state?.press("back") }
    override func otherMouseDown(with e: NSEvent) { state?.press("home") }

    override func scrollWheel(with e: NSEvent) {
        guard let s = state?.session, let (x, y) = videoPoint(e) else { return }
        let dx = Float(e.scrollingDeltaX) / (e.hasPreciseScrollingDeltas ? 30 : 1)
        let dy = Float(e.scrollingDeltaY) / (e.hasPreciseScrollingDeltas ? 30 : 1)
        DispatchQueue.global(qos: .userInteractive).async { try? s.scroll(x: x, y: y, dx: dx, dy: dy) }
    }

    override func keyDown(with e: NSEvent) {
        guard let s = state?.session else { return }
        let special: [UInt16: String] = [36: "enter", 51: "backspace", 117: "delete", 53: "escape", 48: "tab", 123: "left", 124: "right", 125: "down", 126: "up", 115: "move_home", 119: "move_end", 116: "page_up", 121: "page_down"]
        if e.modifierFlags.contains(.command) {
            // ⌘V pastes the Mac clipboard into the phone; ⌘C/⌘X/⌘A go through as Ctrl+key.
            if e.charactersIgnoringModifiers == "v", let t = NSPasteboard.general.string(forType: .string) {
                DispatchQueue.global().async { try? s.paste(text: t, paste: true) }
                return
            }
            if let c = e.charactersIgnoringModifiers, ["a", "c", "x", "z"].contains(c) {
                let codes: [String: Int32] = ["a": 29, "c": 31, "x": 52, "z": 54]
                let meta: Int32 = 0x1000 | 0x2000
                let code = codes[c]!
                DispatchQueue.global().async {
                    try? s.key(action: 0, keycode: code, meta: meta)
                    try? s.key(action: 1, keycode: code, meta: meta)
                }
            }
            return
        }
        if let name = special[e.keyCode] {
            DispatchQueue.global().async { try? s.press(name: name) }
        } else if let chars = e.characters, !chars.isEmpty, chars.unicodeScalars.allSatisfy({ !CharacterSet.controlCharacters.contains($0) }) {
            DispatchQueue.global().async { try? s.text(text: chars) }
        }
    }
}
