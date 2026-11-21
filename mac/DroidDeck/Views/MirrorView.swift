import AVFoundation
import CoreMedia
import SwiftUI
import VideoToolbox

/// What a mirror window shows.
enum MirrorMode: Hashable, Codable {
    /// The whole phone screen.
    case screen
    /// One app on its own virtual display (package, display name).
    case app(String, String)
    /// A phone camera (front/back) — webcam preview.
    case camera(String)
}

struct MirrorTarget: Hashable, Codable {
    let serial: String
    let mode: MirrorMode
}

extension MirrorQuality {
    var label: String {
        switch self {
        case .fast: return "Fast"
        case .balanced: return "Balanced"
        case .sharp: return "Sharp"
        }
    }
}

/// Screen mirroring + remote control. Decoding happens in
/// AVSampleBufferDisplayLayer (VideoToolbox, hardware H.264).
struct MirrorView: View {
    @EnvironmentObject var model: AppModel
    let target: MirrorTarget
    @StateObject private var state = MirrorState()
    @State private var quality: MirrorQuality = .balanced
    /// Connection in use; changes when the phone moves between USB and Wi-Fi.
    @State private var route: String = ""
    @State private var phoneId: String = ""

    func current() -> MirrorTarget { MirrorTarget(serial: route.isEmpty ? target.serial : route, mode: target.mode) }

    func defaultQuality(for serial: String) -> MirrorQuality {
        model.devices.first(where: { $0.serial == serial })?.transport == .usb ? .sharp : .fast
    }

    var isCamera: Bool { if case .camera = target.mode { return true } else { return false } }
    var isApp: Bool { if case .app = target.mode { return true } else { return false } }

    var title: String {
        switch target.mode {
        case .screen: return "\(model.name(for: target.serial)) — Mirror"
        case .app(_, let label): return label
        case .camera(let facing): return "\(model.name(for: target.serial)) — \(facing == "front" ? "Front" : "Back") camera"
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                if !isCamera {
                    Button { state.press("back") } label: { Image(systemName: "chevron.backward") }.help("Back")
                    if !isApp {
                        Button { state.press("home") } label: { Image(systemName: "circle") }.help("Home")
                        Button { state.press("app_switch") } label: { Image(systemName: "square.on.square") }.help("Recent apps")
                        Divider().frame(height: 16)
                        Button { try? state.session?.notificationsPanel() } label: { Image(systemName: "bell") }.help("Notifications")
                        Button { try? state.session?.rotate() } label: { Image(systemName: "rotate.right") }.help("Rotate")
                    }
                    Button { state.press("volume_down") } label: { Image(systemName: "speaker.wave.1") }
                    Button { state.press("volume_up") } label: { Image(systemName: "speaker.wave.3") }
                    if !isApp {
                        Button { state.press("power") } label: { Image(systemName: "power") }.help("Power")
                        Toggle("Screen off", isOn: $state.screenOff)
                            .onChange(of: state.screenOff) { _, v in try? state.session?.displayPower(on: !v) }
                            .toggleStyle(.checkbox)
                    }
                }
                if isCamera {
                    Button { state.rotate() } label: { Image(systemName: "rotate.right") }.help("Rotate 90°")
                    Button { state.takePhoto() } label: { Image(systemName: "camera") }.help("Take photo (saved to Pictures/DroidDeck)")
                    Button { state.toggleRecording() } label: {
                        Label(state.recording ? "Stop" : "Record", systemImage: state.recording ? "stop.circle.fill" : "record.circle")
                            .foregroundStyle(state.recording ? .red : .primary)
                    }
                    .help("Record video (saved to Movies/DroidDeck)")
                    Divider().frame(height: 16)
                }
                Picker("", selection: $quality) {
                    ForEach([MirrorQuality.fast, .balanced, .sharp], id: \.self) { Text($0.label).tag($0) }
                }
                .pickerStyle(.segmented)
                .frame(width: 210)
                .help("Fast suits Wi-Fi and Tailscale; Sharp suits USB")
                .onChange(of: quality) { _, q in state.restart(core: model.core, target: current(), quality: q) }
                Spacer()
                Text(state.status).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
            .buttonStyle(.borderless)
            .padding(6)
            MirrorSurface(state: state)
                .background(Color.black)
        }
        .frame(minWidth: 320, minHeight: 500)
        .navigationTitle(title)
        .onAppear {
            route = model.core?.bestRoute(serial: target.serial) ?? target.serial
            phoneId = model.devices.first(where: { $0.serial == route || $0.otherRoutes.contains(target.serial) })?.phoneId ?? ""
            // USB starts Sharp; slow links (Wi-Fi adb, Tailscale, companion link) start Fast.
            quality = defaultQuality(for: route)
            state.start(core: model.core, target: current(), quality: quality)
        }
        .onChange(of: model.devices) { _, devices in
            // Follow the phone when it switches between USB and Wi-Fi.
            guard let d = devices.first(where: { (!phoneId.isEmpty && $0.phoneId == phoneId) || $0.serial == route || $0.otherRoutes.contains(route) }),
                  d.state == .device, d.serial != route else { return }
            route = d.serial
            if phoneId.isEmpty { phoneId = d.phoneId }
            let q = d.transport == .usb ? MirrorQuality.sharp : .fast
            state.status = d.transport == .usb ? "Switched to USB" : "Switched to Wi-Fi"
            if q != quality {
                quality = q // onChange(of: quality) restarts on the new route
            } else {
                state.restart(core: model.core, target: current(), quality: q)
            }
        }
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
                if let d = model.selectedDevice { openWindow(id: "mirror", value: MirrorTarget(serial: d.serial, mode: .screen)) }
            }
            Text("Tip: Phone apps opens a single app in its own window; that's lighter than the whole screen.").font(.caption).foregroundStyle(.secondary)
            .buttonStyle(.borderedProminent)
            .disabled(model.selectedDevice == nil || model.selectedDevice?.transport == .mtp)
            Text("With adb (USB or wireless debugging) DroidDeck uses scrcpy-server. Without adb it mirrors through the companion app: approve the screen-capture prompt on the phone. That mirror is view-only; to tap and type, connect with wireless debugging.")
                .font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center).frame(maxWidth: 460)
        }
    }
}

final class MirrorState: ObservableObject, MirrorSink, @unchecked Sendable {
    @Published var status = "Starting…"
    /// View rotation in degrees (0, 90, 180, 270) — camera mode.
    @Published var rotation = 0
    @Published var recording = false
    private var writer: AVAssetWriter?
    private var writerInput: AVAssetWriterInput?
    private var writerStarted = false
    private var recordURL: URL?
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

    func start(core: DroidDeck?, target: MirrorTarget, quality: MirrorQuality) {
        guard let core, session == nil else { return }
        let serial = target.serial
        if serial.hasPrefix("link:") { status = "Approve the screen-capture prompt on the phone…" } else { status = "Starting…" }
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                let s: MirrorSession
                switch target.mode {
                case .screen:
                    s = try core.startMirror(serial: serial, options: mirrorPreset(quality: quality), sink: self)
                case .app(let package, _):
                    s = try core.openApp(serial: serial, package: package, quality: quality, sink: self)
                case .camera(let facing):
                    s = try core.startCamera(serial: serial, facing: facing, sink: self)
                }
                DispatchQueue.main.async { self.session = s }
            } catch {
                DispatchQueue.main.async { self.status = AppModel.describe(error) }
            }
        }
    }

    /// Restart with another quality preset.
    func restart(core: DroidDeck?, target: MirrorTarget, quality: MirrorQuality) {
        stop()
        queue.sync {
            format = nil
            layer.sampleBufferRenderer.flush(removingDisplayedImage: true, completionHandler: nil)
        }
        start(core: core, target: target, quality: quality)
    }

    func stop() {
        if recording { toggleRecording() }
        session?.stop()
        session = nil
    }

    // MARK: camera tools

    func rotate() {
        rotation = (rotation + 90) % 360
    }

    private func outputFolder(_ dir: FileManager.SearchPathDirectory) -> URL {
        let base = FileManager.default.urls(for: dir, in: .userDomainMask).first!.appendingPathComponent("DroidDeck")
        try? FileManager.default.createDirectory(at: base, withIntermediateDirectories: true)
        return base
    }

    private func stamp() -> String {
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd 'at' HH.mm.ss"
        return f.string(from: Date())
    }

    /// Save the frame on screen (rotated as shown) as a JPEG.
    func takePhoto() {
        guard let pb = layer.sampleBufferRenderer.displayedPixelBuffer() else {
            status = "No frame yet"
            return
        }
        let orientation: CGImagePropertyOrientation = [0: .up, 90: .right, 180: .down, 270: .left][rotation] ?? .up
        let image = CIImage(cvPixelBuffer: pb).oriented(orientation)
        let url = outputFolder(.picturesDirectory).appendingPathComponent("Phone camera \(stamp()).jpg")
        do {
            let ctx = CIContext()
            try ctx.writeJPEGRepresentation(of: image, to: url, colorSpace: CGColorSpace(name: CGColorSpace.sRGB)!, options: [:])
            status = "Saved \(url.lastPathComponent)"
            NSWorkspace.shared.activateFileViewerSelecting([url])
        } catch {
            status = "Photo failed: \(error.localizedDescription)"
        }
    }

    /// Record the H.264 stream to a .mov without re-encoding (rotation stored as metadata).
    func toggleRecording() {
        if recording {
            recording = false
            queue.async {
                guard let w = self.writer, let input = self.writerInput else { return }
                self.writer = nil
                self.writerInput = nil
                if !self.writerStarted {
                    w.cancelWriting()
                    return
                }
                self.writerStarted = false
                input.markAsFinished()
                let url = self.recordURL
                w.finishWriting {
                    DispatchQueue.main.async {
                        if let url, w.status == .completed {
                            self.status = "Saved \(url.lastPathComponent)"
                            NSWorkspace.shared.activateFileViewerSelecting([url])
                        } else {
                            self.status = "Recording failed: \(w.error?.localizedDescription ?? "unknown")"
                        }
                    }
                }
            }
            return
        }
        let url = outputFolder(.moviesDirectory).appendingPathComponent("Phone camera \(stamp()).mov")
        let rot = rotation
        queue.async {
            guard let format = self.format, let w = try? AVAssetWriter(outputURL: url, fileType: .mov) else {
                DispatchQueue.main.async { self.status = "Recording needs a running camera" }
                return
            }
            let input = AVAssetWriterInput(mediaType: .video, outputSettings: nil, sourceFormatHint: format)
            input.expectsMediaDataInRealTime = true
            input.transform = CGAffineTransform(rotationAngle: CGFloat(rot) * .pi / 180)
            guard w.canAdd(input) else { return }
            w.add(input)
            self.writer = w
            self.writerInput = input
            self.writerStarted = false
            self.recordURL = url
            DispatchQueue.main.async {
                self.recording = true
                self.status = "Recording…"
            }
        }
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
            if let w = writer, let input = writerInput {
                // Start on a keyframe so the file plays from the first frame.
                if !writerStarted && keyFrame {
                    w.startWriting()
                    w.startSession(atSourceTime: CMTime(value: CMTimeValue(ptsUs), timescale: 1_000_000))
                    writerStarted = true
                }
                if writerStarted && input.isReadyForMoreMediaData {
                    input.append(sb)
                }
            }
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
        _ = state.rotation // re-layout when the rotation changes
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
        if let s = state {
            let r = s.rotation
            let quarter = r == 90 || r == 270
            s.layer.setAffineTransform(.identity)
            s.layer.bounds = CGRect(x: 0, y: 0, width: quarter ? bounds.height : bounds.width, height: quarter ? bounds.width : bounds.height)
            s.layer.position = CGPoint(x: bounds.midX, y: bounds.midY)
            s.layer.setAffineTransform(CGAffineTransform(rotationAngle: -CGFloat(r) * .pi / 180))
        }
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

/// Phone apps: open one app in its own desktop window (separate virtual display).
struct PhoneAppsView: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.openWindow) var openWindow
    @State private var apps: [AppInfo] = []
    @State private var query = ""
    @State private var loading = false
    @State private var error: String?

    var shown: [AppInfo] {
        query.isEmpty ? apps : apps.filter { $0.label.localizedCaseInsensitiveContains(query) || $0.package.localizedCaseInsensitiveContains(query) }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                TextField("label.search", text: $query).textFieldStyle(.roundedBorder).frame(width: 260)
                Spacer()
                Button("action.refresh") { load() }
            }
            .padding(8)
            Text("Click an app to open it in its own window. Only that app is shown and controlled; your phone screen stays as it is. Needs adb (USB or wireless debugging).")
                .font(.caption).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 10)
            if let error { Text(error).foregroundStyle(.red).padding() }
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 96), spacing: 12)], spacing: 16) {
                    ForEach(shown) { a in
                        Button {
                            guard let s = model.selectedDevice?.serial else { return }
                            openWindow(id: "mirror", value: MirrorTarget(serial: s, mode: .app(a.package, a.label.isEmpty ? a.package : a.label)))
                        } label: {
                            VStack(spacing: 6) {
                                if !a.iconPng.isEmpty, let img = NSImage(data: a.iconPng) {
                                    Image(nsImage: img).resizable().frame(width: 48, height: 48)
                                } else {
                                    Image(systemName: "app.fill").font(.system(size: 40)).foregroundStyle(.secondary).frame(width: 48, height: 48)
                                }
                                Text(a.label.isEmpty ? a.package : a.label).font(.caption).lineLimit(2).multilineTextAlignment(.center)
                            }
                            .frame(width: 96)
                        }
                        .buttonStyle(.plain)
                        .help(a.package)
                    }
                }
                .padding(12)
            }
            .overlay { if loading { ProgressView() } }
        }
        .task(id: model.selectedDevice?.serial) { load() }
    }

    func load() {
        guard let s = model.selectedDevice?.serial else { apps = []; return }
        loading = true
        model.run("Phone apps", { try $0.launchableApps(serial: s) }) { list in
            apps = list
            error = nil
            loading = false
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 30) { loading = false }
    }
}

/// Webcam: phone camera in a window. macOS can't offer it as a system camera
/// with the free Apple ID, but OBS Studio's Virtual Camera can pick it up.
struct WebcamView: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.openWindow) var openWindow
    @State private var facing = "back"

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Phone camera").font(.title2.bold())
            Picker("Camera", selection: $facing) {
                Text("Back camera").tag("back")
                Text("Front camera").tag("front")
            }
            .pickerStyle(.segmented)
            .frame(width: 300)
            Button("Open camera window") {
                if let s = model.selectedDevice?.serial { openWindow(id: "mirror", value: MirrorTarget(serial: s, mode: .camera(facing))) }
            }
            .buttonStyle(.borderedProminent)
            .disabled(model.selectedDevice == nil)
            Text("Needs adb (USB or wireless debugging) and Android 12 or newer.").font(.callout).foregroundStyle(.secondary)
            GroupBox("Use it as a webcam in Zoom, Meet or FaceTime") {
                VStack(alignment: .leading, spacing: 6) {
                    Text("macOS only accepts new system cameras from apps signed with a paid Apple developer account, so DroidDeck can't add one itself. OBS Studio (free) can:")
                    Text("1. Open the camera window here.")
                    Text("2. In OBS, add a source › macOS Screen Capture › Window, and pick the DroidDeck camera window.")
                    Text("3. Click Start Virtual Camera in OBS, then choose \"OBS Virtual Camera\" in your video app.")
                }
                .font(.callout)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxWidth: 560)
            Spacer()
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
