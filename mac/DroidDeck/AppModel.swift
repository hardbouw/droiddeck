import AppKit
import Combine
import SwiftUI
import UserNotifications

/// Bridges core events (background threads) to the main actor.
final class CoreListener: EventListener, @unchecked Sendable {
    weak var model: AppModel?

    private func main(_ f: @escaping @MainActor (AppModel) -> Void) {
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated {
                if let m = self?.model { f(m) }
            }
        }
    }

    func devicesChanged(devices: [DeviceInfo]) { main { $0.setDevices(devices) } }
    func transferUpdated(transfer: TransferInfo) { main { $0.updateTransfer(transfer) } }
    func clipboardReceived(entry: ClipEntry, apply: Bool) { main { $0.receivedClip(entry, apply: apply) } }
    func linkChanged(device: String, connected: Bool, detail: String) {
        main { $0.linkChanged(device: device, connected: connected, detail: detail) }
    }
    func paired(pairing: Pairing) { main { $0.didPair(pairing) } }
    func fileReceived(path: String, fromDevice: String) { main { $0.fileReceived(path: path, from: fromDevice) } }
    func log(level: String, message: String) { main { $0.appendLog("\(level): \(message)") } }
}

enum NavSection: String, CaseIterable, Identifiable {
    case devices, files, clipboard, photos, apps, transfers, sync, contacts, mirror, webcam, speedTest, settings
    var id: String { rawValue }
    var titleKey: LocalizedStringKey {
        switch self {
        case .devices: return "tab.devices"
        case .files: return "tab.files"
        case .clipboard: return "tab.clipboard"
        case .photos: return "tab.photos"
        case .apps: return "tab.apps"
        case .transfers: return "tab.transfers"
        case .sync: return "tab.sync"
        case .contacts: return "tab.contacts"
        case .mirror: return "action.mirror"
        case .webcam: return "tab.webcam"
        case .speedTest: return "tab.speed_test"
        case .settings: return "tab.settings"
        }
    }
    var icon: String {
        switch self {
        case .devices: return "iphone.gen3"
        case .files: return "folder"
        case .clipboard: return "doc.on.clipboard"
        case .photos: return "photo.on.rectangle"
        case .apps: return "square.grid.2x2"
        case .transfers: return "arrow.up.arrow.down"
        case .sync: return "arrow.triangle.2.circlepath"
        case .contacts: return "person.crop.circle"
        case .mirror: return "rectangle.on.rectangle"
        case .webcam: return "web.camera"
        case .speedTest: return "gauge.with.dots.needle.67percent"
        case .settings: return "gearshape"
        }
    }
}

@MainActor
final class AppModel: ObservableObject {
    static let shared = AppModel()

    let core: DroidDeck?
    let startError: String?
    private let listener = CoreListener()

    @Published var devices: [DeviceInfo] = []
    @Published var selectedSerial: String? = nil
    @Published var transfers: [UInt64: TransferInfo] = [:]
    @Published var clips: [ClipEntry] = []
    /// Clipboard history search; kept here so new clips don't wipe it (CB4).
    @Published var clipQuery = ""
    @Published var clipAuto = true
    @Published var log: [String] = []
    @Published var toast: String? = nil
    @Published var section: NavSection = .devices
    @Published var pairingTicket: PairingTicket? = nil
    @Published var mirrorSerial: String? = nil

    private var pasteboardCount = NSPasteboard.general.changeCount
    private var timers: [Timer] = []
    let notifier = Notifier()

    private init() {
        do {
            let c = try DroidDeck(dataDir: nil, listener: listener)
            core = c
            startError = nil
        } catch {
            core = nil
            startError = "\(error)"
        }
        listener.model = self
        guard let core else { return }
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            do {
                try core.start()
            } catch {
                DispatchQueue.main.async { self?.flash("DroidDeck could not start adb: \(error)") }
            }
        }
        clips = core.clipboardHistory(query: "", limit: 300)
        clipAuto = core.clipAutoSync()
        startPasteboardWatcher()
        notifier.setUp()
        HotKeys.shared.register(model: self)
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { [weak self] _ in
            Task { @MainActor in
                self?.core?.reconnect()
                _ = self?.core?.wirelessReconnect()
            }
        }
    }

    func shutdown() {
        timers.forEach { $0.invalidate() }
        core?.shutdown()
    }

    // MARK: - helpers

    var selectedDevice: DeviceInfo? {
        if let s = selectedSerial, let d = devices.first(where: { $0.serial == s }) { return d }
        return readyDevices.first
    }

    var readyDevices: [DeviceInfo] { devices.filter { $0.state == .device } }

    /// Run blocking core work off the main thread; report errors as a toast.
    func run<T>(_ what: String, _ work: @escaping @Sendable (DroidDeck) throws -> T, done: (@MainActor (T) -> Void)? = nil) {
        guard let core else { return }
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                let r = try work(core)
                DispatchQueue.main.async { done?(r) }
            } catch {
                let msg = AppModel.describe(error)
                DispatchQueue.main.async { AppModel.shared.flash("\(what): \(msg)") }
            }
        }
    }

    nonisolated static func describe(_ error: Error) -> String {
        if let e = error as? CoreError {
            switch e {
            case .AdbMissing(let m), .Adb(let m), .Device(let m), .Io(let m), .Parse(let m), .Link(let m), .Unsupported(let m), .Db(let m):
                return m
            case .Cancelled:
                return "cancelled"
            }
        }
        return "\(error)"
    }

    func flash(_ msg: String) {
        toast = msg
        appendLog(msg)
        let current = msg
        DispatchQueue.main.asyncAfter(deadline: .now() + 4) { [weak self] in
            if self?.toast == current { self?.toast = nil }
        }
    }

    func appendLog(_ s: String) {
        log.append(s)
        if log.count > 300 { log.removeFirst(log.count - 300) }
    }

    func name(for serial: String) -> String {
        devices.first(where: { $0.serial == serial })?.name ?? serial
    }

    // MARK: - events

    func setDevices(_ list: [DeviceInfo]) {
        devices = list.sorted { ($0.state == .device ? 0 : 1, $0.name) < ($1.state == .device ? 0 : 1, $1.name) }
        if let s = selectedSerial, !list.contains(where: { $0.serial == s }) { selectedSerial = nil }
    }

    func updateTransfer(_ t: TransferInfo) {
        transfers[t.id] = t
        if t.state == .failed { flash("Transfer failed: \(t.name) — \(t.error)") }
    }

    /// A clip from the phone. `apply`: auto-sync is on, or the user pulled or
    /// sent it, so it goes on the Mac clipboard (M3).
    func receivedClip(_ e: ClipEntry, apply: Bool) {
        clips.removeAll { $0.id == e.id }
        if clipQuery.isEmpty || e.text.localizedCaseInsensitiveContains(clipQuery) {
            clips.insert(e, at: 0)
        }
        guard apply, e.kind == "text" else { return }
        setPasteboard(e.text)
    }

    /// Put text on the Mac clipboard without syncing it back (the change count
    /// is taken over, so the watcher never sees it; no flag that could swallow
    /// the next real copy, M4).
    func setPasteboard(_ text: String) {
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(text, forType: .string)
        pasteboardCount = pb.changeCount
    }

    func setClipAuto(_ on: Bool) {
        clipAuto = on
        run("Clipboard sync", { $0.setClipAutoSync(on: on) })
    }

    /// Copy a history entry to the Mac clipboard: it moves to the top instead
    /// of being added again, and isn't re-sent (CB8).
    func copyClip(_ c: ClipEntry) {
        guard c.kind == "text" else { flash("DroidDeck syncs text only"); return }
        _ = core?.clipCopiedFromHistory(id: c.id)
        setPasteboard(c.text)
        reloadClips()
        flash(String(localized: "msg.copied"))
    }

    func linkChanged(device: String, connected: Bool, detail: String) {
        appendLog("link \(name(for: device)): \(connected ? "connected via \(detail)" : "down (\(detail))")")
    }

    func didPair(_ p: Pairing) {
        pairingTicket = nil
        flash(String(localized: "msg.paired") + ": \(p.name)")
    }

    func fileReceived(path: String, from: String) {
        flash("Received \((path as NSString).lastPathComponent) from \(from)")
        notifier.showText(title: "Received from \(from)", body: (path as NSString).lastPathComponent, path: path)
    }

    // MARK: - clipboard

    private func startPasteboardWatcher() {
        let t = Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.checkPasteboard() }
        }
        timers.append(t)
    }

    private func checkPasteboard() {
        let pb = NSPasteboard.general
        guard pb.changeCount != pasteboardCount else { return }
        pasteboardCount = pb.changeCount
        // Passwords from password managers (M9) and files copied in Finder,
        // which put their names on the pasteboard as text (CB9), stay on the Mac.
        let types = pb.types ?? []
        let skip: [NSPasteboard.PasteboardType] = [.fileURL, .init("org.nspasteboard.ConcealedType"), .init("org.nspasteboard.TransientType"), .init("org.nspasteboard.AutoGeneratedType"), .init("com.agilebits.onepassword")]
        if types.contains(where: skip.contains) { return }
        guard let s = pb.string(forType: .string), !s.isEmpty, let core else { return }
        DispatchQueue.global(qos: .utility).async { core.desktopClipboardChanged(text: s) }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) { [weak self] in self?.reloadClips() }
    }

    func reloadClips() {
        clips = core?.clipboardHistory(query: clipQuery, limit: 300) ?? []
    }

    func pushClipboard() {
        guard let s = NSPasteboard.general.string(forType: .string), !s.isEmpty else { flash("Clipboard has no text"); return }
        let serial = selectedDevice?.serial ?? ""
        run("Push clipboard", { try $0.pushClipboard(serial: serial, text: s) }) { _ in
            self.flash(String(localized: "msg.sent"))
            self.reloadClips()
        }
    }

    func pullClipboard() {
        let serial = selectedDevice?.serial ?? ""
        run("Pull clipboard", { try $0.pullClipboard(serial: serial) }) { _ in self.flash("Asked the phone for its clipboard") }
    }

    // MARK: - quick actions

    /// Run `then` with a phone's serial. Right after DroidDeck starts (Open
    /// With, Services) phones take a moment to appear, so wait for one (DV4).
    func withPhone(_ what: String, _ then: @escaping (String) -> Void) {
        if let d = selectedDevice { then(d.serial); return }
        run(what, { $0.waitForPhone(seconds: 8) }) { s in
            guard let s else {
                self.flash(String(localized: "hint.no_devices"))
                self.notifier.showText(title: what, body: String(localized: "hint.no_devices"))
                return
            }
            then(s)
        }
    }

    func sendFilesToPhone(_ urls: [URL]? = nil) {
        let go: ([URL]) -> Void = { urls in
            let paths = urls.map(\.path)
            self.withPhone("Send to phone") { serial in
                self.run("Send to phone", { try $0.sendToPhone(serial: serial, paths: paths) }) { _ in
                    self.flash(String(localized: "msg.sent"))
                }
            }
        }
        if let urls { go(urls); return }
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = true
        NSApp.activate(ignoringOtherApps: true)
        if panel.runModal() == .OK { go(panel.urls) }
    }

    func openInFinder() {
        guard let d = selectedDevice else { flash(String(localized: "hint.no_devices")); return }
        run("Mount", { try $0.mount(serial: d.serial) }) { info in
            NSWorkspace.shared.open(URL(fileURLWithPath: info.mountPoint))
        }
    }

    func installApk(_ url: URL) {
        withPhone("Install") { serial in
            self.flash("Installing \(url.lastPathComponent)…")
            self.run("Install", { try $0.installApk(serial: serial, apkPath: url.path) }) { _ in
                self.flash(String(localized: "msg.installed") + ": \(url.lastPathComponent)")
            }
        }
    }

    func startPairing(usbSerial: String? = nil) {
        if let s = usbSerial {
            run("Pair over USB", { try $0.pairOverUsb(serial: s) }) { self.pairingTicket = $0 }
        } else {
            run("Pairing", { try $0.startPairing() }) { self.pairingTicket = $0 }
        }
    }

    func openMainWindow() {
        NSApp.activate(ignoringOtherApps: true)
        if let w = NSApp.windows.first(where: { $0.identifier?.rawValue.contains("main") == true || $0.title == "DroidDeck" }) {
            w.makeKeyAndOrderFront(nil)
        } else {
            OpenWindowBridge.shared.open?("main")
        }
    }
}

/// Lets non-view code open SwiftUI windows.
final class OpenWindowBridge {
    static let shared = OpenWindowBridge()
    var open: ((String) -> Void)?
}

func formatBytes(_ n: UInt64) -> String {
    ByteCountFormatter.string(fromByteCount: Int64(n), countStyle: .file)
}

func formatDate(_ secs: Int64) -> String {
    let d = Date(timeIntervalSince1970: TimeInterval(secs))
    let f = DateFormatter()
    f.dateStyle = .medium
    f.timeStyle = .short
    return f.string(from: d)
}

extension DeviceInfo: Identifiable {
    public var id: String { serial }
}

extension FileEntry: Identifiable {
    public var id: String { path }
    /// File type for sorting: the extension, or "" for folders.
    var kind: String { isDir ? "" : (name as NSString).pathExtension.lowercased() }
    var folder: String { (path as NSString).deletingLastPathComponent }
}

extension TransferInfo: Identifiable {}
extension ClipEntry: Identifiable {}
extension AppInfo: Identifiable {
    public var id: String { package }
}
extension PhotoItem: Identifiable {
    public var id: String { path }
}
extension SyncPairInfo: Identifiable {}
extension Pairing: Identifiable {
    public var id: String { deviceId }
}
extension ContactInfo: Identifiable {
    public var id: String { name + phones.joined() }
}
