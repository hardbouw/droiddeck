import AVFoundation
import CoreMedia
import SwiftUI
import VideoToolbox

/// What a mirror window shows.
enum MirrorMode: Hashable, Codable {
    /// The whole phone screen.
    case screen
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
        case .fast: return L("mirror.fast")
        case .balanced: return L("mirror.balanced")
        case .sharp: return L("mirror.sharp")
        }
    }
}

/// Screen mirroring, view only (no remote control; Hardus's decision D4).
/// Decoding happens in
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

    var title: String {
        switch target.mode {
        case .screen: return L("mirror.title", model.name(for: target.serial))
        case .camera(let facing): return L(facing == "front" ? "mirror.title_front" : "mirror.title_back", model.name(for: target.serial))
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                if isCamera {
                    Button { state.rotate() } label: { Image(systemName: "rotate.right") }.help(Text("mirror.rotate"))
                }
                // MI4: screenshot and recording work for the screen as well as the camera.
                Button { state.takePhoto() } label: { Image(systemName: "camera") }.help(Text(LocalizedStringKey(isCamera ? "mirror.photo_help" : "mirror.screenshot_help")))
                    Button { state.toggleRecording() } label: {
                        Label(LocalizedStringKey(state.recording ? "mirror.stop" : "mirror.record"), systemImage: state.recording ? "stop.circle.fill" : "record.circle")
                            .foregroundStyle(state.recording ? .red : .primary)
                    }
                    .help(Text("mirror.record_help"))
                if !isCamera {
                    // MI2: the camera ignores quality, so the picker is only shown for the screen.
                    Divider().frame(height: 16)
                    Picker("", selection: $quality) {
                        ForEach([MirrorQuality.fast, .balanced, .sharp], id: \.self) { Text($0.label).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .frame(width: 210)
                    .help(Text("mirror.quality_help"))
                }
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
        // Only a real change restarts: setting the default on appear is not one (M12).
        .onChange(of: quality) { _, q in
            guard q != state.quality else { return }
            state.restart(core: model.core, target: current(), quality: q)
        }
        .onAppear {
            route = model.core?.bestRoute(serial: target.serial) ?? target.serial
            phoneId = model.devices.first(where: { $0.serial == route || $0.otherRoutes.contains(target.serial) })?.phoneId ?? ""
            // USB starts Sharp; slow links (Wi-Fi adb, Tailscale, companion link) start Fast.
            let q = defaultQuality(for: route)
            state.start(core: model.core, target: current(), quality: q)
            quality = q
        }
        .onChange(of: model.devices) { _, devices in
            // Follow the phone when it switches between USB and Wi-Fi.
            guard let d = devices.first(where: { (!phoneId.isEmpty && $0.phoneId == phoneId) || $0.serial == route || $0.otherRoutes.contains(route) }),
                  d.state == .device, d.serial != route else { return }
            route = d.serial
            if phoneId.isEmpty { phoneId = d.phoneId }
            let q = d.transport == .usb ? MirrorQuality.sharp : .fast
            state.status = L(d.transport == .usb ? "mirror.switched_usb" : "mirror.switched_wifi")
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
            Text("mirror.launcher")
            Button("action.mirror") {
                if let d = model.selectedDevice { openWindow(id: "mirror", value: MirrorTarget(serial: d.serial, mode: .screen)) }
            }
            .buttonStyle(.borderedProminent)
            .disabled(model.selectedDevice == nil || model.selectedDevice?.transport == .mtp)
            Text("mirror.launcher_info")
                .font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center).frame(maxWidth: 460)
        }
    }
}

final class MirrorState: ObservableObject, MirrorSink, @unchecked Sendable {
    @Published var status = L("mirror.starting")
    /// Quality of the session running or starting (main thread).
    private(set) var quality: MirrorQuality?
    /// Bumped by every stop: a start that finishes after it is stale and its
    /// session is stopped at once (window closed or restarted while
    /// connecting; M12, M13).
    private var generation = 0
    private var starting = false
    /// A start asked for while another is still connecting runs after it.
    private var pendingStart: (() -> Void)?
    /// View rotation in degrees (0, 90, 180, 270) — camera mode.
    @Published var rotation = 0
    @Published var recording = false
    private var writer: AVAssetWriter?
    private var writerInput: AVAssetWriterInput?
    private var writerStarted = false
    private var recordURL: URL?
    @Published var videoSize = CGSize(width: 1080, height: 2340)
    var session: MirrorSession?
    let layer = AVSampleBufferDisplayLayer()
    private var filePrefix = "Phone camera"
    private var format: CMVideoFormatDescription?
    private let queue = DispatchQueue(label: "dd.mirror.decode")

    init() {
        layer.videoGravity = .resizeAspect
        layer.backgroundColor = NSColor.black.cgColor
    }

    func start(core: DroidDeck?, target: MirrorTarget, quality: MirrorQuality) {
        guard let core else { return }
        self.quality = quality
        if starting {
            // Never two sessions at once: start this one when the other is in.
            pendingStart = { [weak self] in self?.start(core: core, target: target, quality: quality) }
            return
        }
        guard session == nil else { return }
        starting = true
        let gen = generation
        if case .camera = target.mode { filePrefix = "Phone camera" } else { filePrefix = "Phone screen" }
        let serial = target.serial
        status = L(serial.hasPrefix("link:") ? "mirror.approve_on_phone" : "mirror.starting")
        DispatchQueue.global(qos: .userInitiated).async {
            let r = Result { () throws -> MirrorSession in
                switch target.mode {
                case .screen:
                    return try core.startMirror(serial: serial, options: mirrorPreset(quality: quality), sink: self)
                case .camera(let facing):
                    return try core.startCamera(serial: serial, facing: facing, sink: self)
                }
            }
            DispatchQueue.main.async {
                self.starting = false
                switch r {
                case .success(let s):
                    if gen == self.generation { self.session = s } else { s.stop() }
                case .failure(let e):
                    if gen == self.generation { self.status = AppModel.describe(e) }
                }
                if let next = self.pendingStart {
                    self.pendingStart = nil
                    next()
                }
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
        generation += 1
        pendingStart = nil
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
            status = L("mirror.no_frame")
            return
        }
        let orientation: CGImagePropertyOrientation = [0: .up, 90: .right, 180: .down, 270: .left][rotation] ?? .up
        let image = CIImage(cvPixelBuffer: pb).oriented(orientation)
        let url = outputFolder(.picturesDirectory).appendingPathComponent("\(filePrefix) \(stamp()).jpg")
        do {
            let ctx = CIContext()
            try ctx.writeJPEGRepresentation(of: image, to: url, colorSpace: CGColorSpace(name: CGColorSpace.sRGB)!, options: [:])
            status = L("mirror.saved", url.lastPathComponent)
            NSWorkspace.shared.activateFileViewerSelecting([url])
        } catch {
            status = L("mirror.photo_failed", error.localizedDescription)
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
                            self.status = L("mirror.saved", url.lastPathComponent)
                            NSWorkspace.shared.activateFileViewerSelecting([url])
                        } else {
                            self.status = L("mirror.record_failed", w.error?.localizedDescription ?? L("state.unknown"))
                        }
                    }
                }
            }
            return
        }
        let url = outputFolder(.moviesDirectory).appendingPathComponent("\(filePrefix) \(stamp()).mov")
        let rot = rotation
        queue.async {
            guard let format = self.format, let w = try? AVAssetWriter(outputURL: url, fileType: .mov) else {
                DispatchQueue.main.async { self.status = L("mirror.record_needs_camera") }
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
                self.status = L("mirror.recording")
            }
        }
    }

    // MARK: MirrorSink (background thread)

    func onStarted(deviceName: String, codecId: UInt32) {
        DispatchQueue.main.async { self.status = L("mirror.connected_to", deviceName) }
    }

    func onSession(width: UInt32, height: UInt32) {
        DispatchQueue.main.async {
            // A new size (the phone turned) can't continue the same recording.
            if self.recording { self.toggleRecording() }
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
        DispatchQueue.main.async { self.status = L("mirror.stopped", reason) }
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

}

/// Webcam: phone camera in a window. macOS can't offer it as a system camera
/// with the free Apple ID, but OBS Studio's Virtual Camera can pick it up.
struct WebcamView: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.openWindow) var openWindow
    @State private var facing = "back"

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("webcam.title").font(.title2.bold())
            Picker("webcam.camera", selection: $facing) {
                Text("webcam.back").tag("back")
                Text("webcam.front").tag("front")
            }
            .pickerStyle(.segmented)
            .frame(width: 300)
            Button("webcam.open") {
                if let s = model.selectedDevice?.serial { openWindow(id: "mirror", value: MirrorTarget(serial: s, mode: .camera(facing))) }
            }
            .buttonStyle(.borderedProminent)
            .disabled(model.selectedDevice == nil)
            Text("webcam.needs").font(.callout).foregroundStyle(.secondary)
            GroupBox("webcam.obs_title") {
                VStack(alignment: .leading, spacing: 6) {
                    Text("webcam.obs_info")
                    Text("webcam.obs_1")
                    Text("webcam.obs_2")
                    Text("webcam.obs_3")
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
