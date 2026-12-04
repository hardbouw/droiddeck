import AppKit
import Combine
import SwiftUI
import UniformTypeIdentifiers
import UserNotifications

/// A UI string from Localizable.strings (generated from core/src/i18n.rs),
/// with `%@` placeholders filled from `args` (M21).
func L(_ key: String, _ args: CVarArg...) -> String {
    let f = Bundle.main.localizedString(forKey: key, value: nil, table: nil)
    return args.isEmpty ? f : String(format: f, arguments: args)
}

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
    /// The chosen phone: its phone id when known, else its serial, so a USB ↔
    /// Wi-Fi switch keeps the same phone selected (M14).
    @Published var selectedKey: String? = nil
    /// Companion-link state per pairing, for the device cards (M5).
    @Published var linkStatuses: [LinkStatus] = []
    /// Edit-in-place sessions; a failed save shows a message (M18).
    @Published var editSessions: [EditSession] = []
    /// Serials mounted in Finder (M11).
    @Published var mountedSerials = Set<String>()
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
    /// A manual pull is waiting for the phone's clip (M1: confirm it).
    private var pullPending = false
    private var editErrors: [String: String] = [:]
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
                DispatchQueue.main.async { self?.flash(L("msg.adb_failed", "\(error)")) }
            }
        }
        clips = core.clipboardHistory(query: "", limit: 300)
        clipAuto = core.clipAutoSync()
        startPasteboardWatcher()
        startEditWatcher()
        notifier.setUp()
        let failed = HotKeys.shared.register(model: self)
        if !failed.isEmpty {
            // M23: another app holds these shortcuts.
            DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self] in
                self?.flash(L("msg.hotkeys_taken", failed.joined(separator: ", ")))
            }
        }
        refreshLinks()
        // After wake the network is often still down: adb connect and mdns can
        // block for a long time, so never on the main thread (M2).
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { _ in
            DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 4) {
                core.reconnect()
                _ = core.wirelessReconnect()
            }
        }
    }

    func shutdown() {
        timers.forEach { $0.invalidate() }
        core?.shutdown()
    }

    // MARK: - helpers

    /// The device row for a serial, a phone id, or another route of the phone.
    func device(matching key: String) -> DeviceInfo? {
        devices.first { $0.serial == key }
            ?? devices.first { !$0.phoneId.isEmpty && $0.phoneId == key }
            ?? devices.first { $0.otherRoutes.contains(key) }
    }

    /// Serial of the selected phone's current route; setting it selects that
    /// phone by its phone id (M14).
    var selectedSerial: String? {
        get { selectedDevice?.serial }
        set {
            selectedKey = newValue.map { s in
                guard let d = device(matching: s), !d.phoneId.isEmpty else { return s }
                return d.phoneId
            }
        }
    }

    var selectedDevice: DeviceInfo? {
        if let k = selectedKey, let d = device(matching: k) { return d }
        return readyDevices.first
    }

    var readyDevices: [DeviceInfo] { devices.filter { $0.state == .device } }

    /// Run blocking core work off the main thread; report errors as a toast
    /// (or a notification when the window is hidden). `onError` lets a view
    /// stop its spinner at once (M24).
    func run<T>(_ what: String, _ work: @escaping @Sendable (DroidDeck) throws -> T, done: (@MainActor (T) -> Void)? = nil, onError: (@MainActor () -> Void)? = nil) {
        guard let core else { onError?(); return }
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                let r = try work(core)
                DispatchQueue.main.async { done?(r) }
            } catch {
                let msg = AppModel.describe(error)
                DispatchQueue.main.async {
                    onError?()
                    AppModel.shared.flash("\(what): \(msg)")
                }
            }
        }
    }

    nonisolated static func describe(_ error: Error) -> String {
        if let e = error as? CoreError {
            switch e {
            case .AdbMissing(let m), .Adb(let m), .Device(let m), .Io(let m), .Parse(let m), .Link(let m), .Unsupported(let m), .Db(let m):
                return m
            case .Cancelled:
                return L("msg.cancelled")
            }
        }
        return "\(error)"
    }

    /// Show a message: a toast in the main window, or a notification when no
    /// main window is on screen (hotkey, menu bar, Services; M1).
    func flash(_ msg: String) {
        toast = msg
        appendLog(msg)
        if !mainWindowOnScreen {
            notifier.showText(title: "DroidDeck", body: msg)
        }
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
        device(matching: serial)?.name ?? serial
    }

    /// The main window is open, not minimised, at least partly visible, and
    /// DroidDeck is the active app (so a toast would be seen).
    var mainWindowOnScreen: Bool {
        NSApp.isActive && NSApp.windows.contains { w in
            w.identifier?.rawValue.contains("main") == true && w.isVisible && !w.isMiniaturized && w.occlusionState.contains(.visible)
        }
    }

    // MARK: - events

    func setDevices(_ list: [DeviceInfo]) {
        devices = list.sorted { ($0.state == .device ? 0 : 1, $0.name) < ($1.state == .device ? 0 : 1, $1.name) }
        if let k = selectedKey {
            if let d = device(matching: k) {
                // Upgrade a serial to the phone id once it is known (M14).
                if !d.phoneId.isEmpty && d.phoneId != k { selectedKey = d.phoneId }
            } else {
                selectedKey = nil
            }
        }
        refreshLinks()
    }

    func updateTransfer(_ t: TransferInfo) {
        let was = transfers[t.id]?.state
        transfers[t.id] = t
        if t.state == .failed && was != .failed { flash(L("msg.transfer_failed", t.name, t.error)) }
        // Files from the phone get the quarantine flag, like downloads (M10).
        if t.direction == .pull, t.state == .done || t.state == .failed, was != t.state {
            let p = t.localPath
            DispatchQueue.global(qos: .utility).async { AppModel.quarantine(p) }
        }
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
        if pullPending {
            pullPending = false
            flash(L("msg.clip_pulled")) // M1: confirm a pull, also from the hotkey
        }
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
        run(L("label.clip_auto"), { $0.setClipAutoSync(on: on) })
    }

    /// Copy a history entry to the Mac clipboard: it moves to the top instead
    /// of being added again, and isn't re-sent (CB8).
    func copyClip(_ c: ClipEntry) {
        guard c.kind == "text" else { flash(L("msg.text_only")); return }
        _ = core?.clipCopiedFromHistory(id: c.id)
        setPasteboard(c.text)
        reloadClips()
        flash(String(localized: "msg.copied"))
    }

    func linkChanged(device: String, connected: Bool, detail: String) {
        appendLog("link \(name(for: device)): \(connected ? "connected via \(detail)" : "down (\(detail))")")
        refreshLinks()
    }

    /// Reload the companion-link state shown on the device cards (M5).
    func refreshLinks() {
        guard let core else { return }
        DispatchQueue.global(qos: .utility).async {
            let s = core.linkStatus()
            DispatchQueue.main.async { AppModel.shared.linkStatuses = s }
        }
    }

    /// The pairing that belongs to a device row, if any.
    func linkStatus(for d: DeviceInfo) -> LinkStatus? {
        let routes = [d.serial] + d.otherRoutes
        return linkStatuses.first { ls in
            routes.contains("link:" + ls.deviceId)
                || (!ls.adbSerial.isEmpty && (routes.contains(ls.adbSerial) || ls.adbSerial == d.phoneId))
        }
    }

    /// Pair again: over USB when the phone is plugged in, else with a QR code (M5).
    func pairAgain(_ d: DeviceInfo) {
        startPairing(usbSerial: d.transport == .usb ? d.serial : nil)
    }

    func didPair(_ p: Pairing) {
        pairingTicket = nil
        flash(L("msg.paired") + ": \(p.name)")
        refreshLinks()
    }

    func fileReceived(path: String, from: String) {
        DispatchQueue.global(qos: .utility).async { AppModel.quarantine(path) }
        let name = (path as NSString).lastPathComponent
        toast = L("msg.received_from", name, from)
        appendLog(toast ?? "")
        notifier.showText(title: L("msg.received_title", from), body: name, path: path)
    }

    // MARK: - files from the phone (M10)

    /// Mark files that came from the phone like a download, so Gatekeeper
    /// checks them before they run. Folders: every file inside.
    nonisolated static func quarantine(_ path: String) {
        let fm = FileManager.default
        var isDir: ObjCBool = false
        guard !path.isEmpty, fm.fileExists(atPath: path, isDirectory: &isDir) else { return }
        var urls = [URL(fileURLWithPath: path)]
        if isDir.boolValue, let e = fm.enumerator(at: urls[0], includingPropertiesForKeys: nil) {
            for case let u as URL in e { urls.append(u) }
        }
        let props: [String: Any] = [
            kLSQuarantineAgentNameKey as String: "DroidDeck",
            kLSQuarantineTypeKey as String: kLSQuarantineTypeOtherDownload as String,
            kLSQuarantineTimeStampKey as String: Date(),
        ]
        for var u in urls {
            if (try? u.resourceValues(forKeys: [.quarantinePropertiesKey]))?.quarantineProperties != nil { continue }
            var v = URLResourceValues()
            v.quarantineProperties = props
            try? u.setResourceValues(v)
        }
    }

    /// Apps, installers, scripts and other files that run code when opened.
    nonisolated static func runsCode(_ url: URL) -> Bool {
        let ext = url.pathExtension.lowercased()
        let risky: Set<String> = ["app", "command", "sh", "bash", "zsh", "csh", "ksh", "tool", "pkg", "mpkg", "dmg", "jar",
                                  "terminal", "workflow", "action", "scpt", "scptd", "applescript", "py", "pl", "rb", "js",
                                  "prefpane", "kext", "plugin", "bundle", "dylib", "so", "osax", "fileloc", "inetloc",
                                  "webloc", "url", "shortcut", "exe", "msi", "bat", "cmd", "html", "htm", "svg"]
        if risky.contains(ext) { return true }
        if let t = UTType(filenameExtension: ext),
           t.conforms(to: .executable) || t.conforms(to: .script) || t.conforms(to: .application) || t.conforms(to: .bundle) {
            return true
        }
        var isDir: ObjCBool = false
        return FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir) && !isDir.boolValue
            && FileManager.default.isExecutableFile(atPath: url.path)
    }

    /// Open a file that came from the phone; ask first when it would run code (M10).
    func openLocal(_ url: URL) {
        AppModel.quarantine(url.path)
        if AppModel.runsCode(url) {
            let a = NSAlert()
            a.alertStyle = .warning
            a.messageText = L("msg.open_risky", url.lastPathComponent)
            a.informativeText = L("msg.open_risky_info")
            a.addButton(withTitle: L("action.show_in_finder"))
            a.addButton(withTitle: L("action.open"))
            a.addButton(withTitle: L("action.cancel"))
            NSApp.activate(ignoringOtherApps: true)
            switch a.runModal() {
            case .alertFirstButtonReturn: NSWorkspace.shared.activateFileViewerSelecting([url]); return
            case .alertSecondButtonReturn: break
            default: return
            }
        }
        NSWorkspace.shared.open(url)
    }

    // MARK: - edit in place (M18)

    private func startEditWatcher() {
        let t = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { _ in
            Task { @MainActor in AppModel.shared.pollEdits() }
        }
        timers.append(t)
    }

    private func pollEdits() {
        guard let core else { return }
        DispatchQueue.global(qos: .utility).async {
            let list = core.editSessions()
            DispatchQueue.main.async { AppModel.shared.editsChanged(list) }
        }
    }

    private func editsChanged(_ list: [EditSession]) {
        let key: (EditSession) -> String = { "\($0.localPath)|\($0.uploads)|\($0.lastError)" }
        if list.map(key) != editSessions.map(key) { editSessions = list }
        var now: [String: String] = [:]
        for e in list {
            now[e.localPath] = e.lastError
            if !e.lastError.isEmpty && editErrors[e.localPath] != e.lastError {
                let name = (e.remotePath as NSString).lastPathComponent
                flash(L("msg.edit_save_failed", name, e.lastError))
                if mainWindowOnScreen { notifier.showText(title: L("msg.edit_save_failed_title"), body: "\(name): \(e.lastError)") }
            }
        }
        editErrors = now
    }

    func stopEdit(_ e: EditSession) {
        let p = e.localPath
        run(L("action.stop_editing"), { $0.stopEdit(localPath: p) }) { _ in self.pollEdits() }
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
        guard let s = NSPasteboard.general.string(forType: .string), !s.isEmpty else { flash(L("msg.clipboard_no_text")); return }
        let serial = selectedDevice?.serial ?? ""
        run(L("action.clip_push"), { try $0.pushClipboard(serial: serial, text: s) }) { _ in
            self.flash(String(localized: "msg.sent"))
            self.reloadClips()
        }
    }

    func pullClipboard() {
        let serial = selectedDevice?.serial ?? ""
        pullPending = true
        run(L("action.clip_pull"), { try $0.pullClipboard(serial: serial) }, done: { _ in
            // Over the companion link the phone asks first; say so if nothing came yet.
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
                if self.pullPending { self.flash(L("msg.clip_asked")) }
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 30) { self.pullPending = false }
        }, onError: { self.pullPending = false })
    }

    // MARK: - quick actions

    /// Run `then` with a phone's serial. Right after DroidDeck starts (Open
    /// With, Services) phones take a moment to appear, so wait for one (DV4).
    func withPhone(_ what: String, _ then: @escaping (String) -> Void) {
        if let d = selectedDevice { then(d.serial); return }
        run(what, { $0.waitForPhone(seconds: 8) }) { s in
            guard let s else {
                self.flash("\(what): " + L("hint.no_devices"))
                return
            }
            then(s)
        }
    }

    func sendFilesToPhone(_ urls: [URL]? = nil) {
        let go: ([URL]) -> Void = { urls in
            let paths = urls.map(\.path)
            self.withPhone(L("action.resend")) { serial in
                self.run(L("action.resend"), { try $0.sendToPhone(serial: serial, paths: paths) }) { _ in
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

    /// Mount the phone and open it in Finder. After an eject in Finder the
    /// core still remembers the mount, so check it is live and mount again (M11).
    func openInFinder() {
        guard let d = selectedDevice else { flash(L("hint.no_devices")); return }
        let serial = d.serial
        run(L("action.open_files"), { core -> MountInfo in
            if let m = core.mounts().first(where: { $0.device == serial }), !m.mountPoint.isEmpty, !AppModel.isMounted(m.mountPoint) {
                core.unmount(serial: serial)
            }
            return try core.mount(serial: serial)
        }) { info in
            self.mountedSerials.insert(serial)
            NSWorkspace.shared.open(URL(fileURLWithPath: info.mountPoint))
        }
    }

    func unmount(_ serial: String) {
        run(L("action.unmount"), { $0.unmount(serial: serial) }) { _ in
            self.mountedSerials.remove(serial)
            self.flash(L("msg.unmounted"))
        }
    }

    /// Which phones are mounted in Finder right now (not ejected).
    func refreshMounts() {
        guard let core else { return }
        DispatchQueue.global(qos: .utility).async {
            let live = Set(core.mounts().filter { !$0.mountPoint.isEmpty && AppModel.isMounted($0.mountPoint) }.map(\.device))
            DispatchQueue.main.async { AppModel.shared.mountedSerials = live }
        }
    }

    /// True when `path` is the root of a mounted file system.
    nonisolated static func isMounted(_ path: String) -> Bool {
        var st = statfs()
        guard statfs(path, &st) == 0 else { return false }
        let on = withUnsafeBytes(of: &st.f_mntonname) { raw in
            String(cString: raw.bindMemory(to: CChar.self).baseAddress!)
        }
        let want = URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL.path
        return on == path || on == want
    }

    /// Install an APK on the phone. Dropped and opened APKs ask first, with the
    /// file and phone names (M28).
    func installApk(_ url: URL, confirm: Bool = true) {
        withPhone(L("action.install_apk")) { serial in
            if confirm {
                let a = NSAlert()
                a.messageText = L("msg.install_apk_q", url.lastPathComponent, self.name(for: serial))
                a.informativeText = L("msg.install_apk_info")
                a.addButton(withTitle: L("action.install"))
                a.addButton(withTitle: L("action.cancel"))
                NSApp.activate(ignoringOtherApps: true)
                guard a.runModal() == .alertFirstButtonReturn else { return }
            }
            self.flash(L("msg.installing", url.lastPathComponent))
            self.run(L("action.install_apk"), { try $0.installApk(serial: serial, apkPath: url.path) }) { _ in
                self.flash(L("msg.installed") + ": \(url.lastPathComponent)")
            }
        }
    }

    func startPairing(usbSerial: String? = nil) {
        if let s = usbSerial {
            run(L("action.pair"), { try $0.pairOverUsb(serial: s) }) { self.pairingTicket = $0 }
        } else {
            run(L("action.pair"), { try $0.startPairing() }) { self.pairingTicket = $0 }
        }
    }

    /// Bring the single main window forward, opening it if it was closed (M27).
    func openMainWindow() {
        NSApp.activate(ignoringOtherApps: true)
        if let w = NSApp.windows.first(where: { $0.identifier?.rawValue.contains("main") == true }) {
            if w.isMiniaturized { w.deminiaturize(nil) }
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
