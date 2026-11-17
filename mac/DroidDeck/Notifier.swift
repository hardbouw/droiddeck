import AppKit
import UserNotifications

/// Mirrors phone notifications into macOS Notification Center with reply,
/// app actions and call answer/decline/silence.
final class Notifier: NSObject, UNUserNotificationCenterDelegate, @unchecked Sendable {
    private weak var model: AppModel?
    private var center: UNUserNotificationCenter { UNUserNotificationCenter.current() }
    private var registeredCategories: Set<String> = []
    private let lock = NSLock()

    static let replyAction = "dd.reply"
    static let dismissAction = "dd.dismiss"
    static let answer = "dd.call.answer"
    static let decline = "dd.call.decline"
    static let silence = "dd.call.silence"

    @MainActor func setUp(model: AppModel) {
        self.model = model
        center.delegate = self
        center.requestAuthorization(options: [.alert, .sound, .badge]) { _, _ in }
        let call = UNNotificationCategory(
            identifier: "dd.call",
            actions: [
                UNNotificationAction(identifier: Notifier.answer, title: String(localized: "action.answer")),
                UNNotificationAction(identifier: Notifier.decline, title: String(localized: "action.decline"), options: [.destructive]),
                UNNotificationAction(identifier: Notifier.silence, title: String(localized: "action.silence")),
            ],
            intentIdentifiers: []
        )
        center.setNotificationCategories([call])
        registeredCategories.insert("dd.call")
    }

    private func ident(_ device: String, _ key: String) -> String { "n|\(device)|\(key)" }

    /// One category per action layout (titles differ per app).
    private func category(for n: PhoneNotification) -> String {
        if n.actions.isEmpty { return "dd.plain" }
        let id = "dd.a." + n.actions.map { "\($0.index):\($0.title):\($0.isReply)" }.joined(separator: "|")
        lock.lock()
        let known = registeredCategories.contains(id)
        if !known { registeredCategories.insert(id) }
        lock.unlock()
        if !known {
            let actions: [UNNotificationAction] = n.actions.prefix(4).map { a in
                if a.isReply {
                    return UNTextInputNotificationAction(identifier: "\(Notifier.replyAction).\(a.index)", title: a.title, options: [], textInputButtonTitle: String(localized: "action.reply"), textInputPlaceholder: "")
                }
                return UNNotificationAction(identifier: "dd.act.\(a.index)", title: a.title)
            } + [UNNotificationAction(identifier: Notifier.dismissAction, title: String(localized: "action.dismiss"))]
            let cat = UNNotificationCategory(identifier: id, actions: actions, intentIdentifiers: [], options: [.customDismissAction])
            center.getNotificationCategories { cats in
                var all = cats
                all.insert(cat)
                self.center.setNotificationCategories(all)
            }
        }
        return id
    }

    func show(_ n: PhoneNotification) {
        let c = UNMutableNotificationContent()
        c.title = n.title.isEmpty ? n.appName : n.title
        c.subtitle = n.title.isEmpty ? "" : "\(n.appName) · \(n.deviceName)"
        c.body = n.text
        c.categoryIdentifier = category(for: n)
        c.userInfo = ["device": n.device, "key": n.key]
        c.threadIdentifier = n.package
        if !n.iconPng.isEmpty {
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("dd-icon-\(n.package).png")
            try? n.iconPng.write(to: url)
            if let att = try? UNNotificationAttachment(identifier: "icon", url: url) { c.attachments = [att] }
        }
        center.add(UNNotificationRequest(identifier: ident(n.device, n.key), content: c, trigger: nil))
    }

    func remove(device: String, key: String) {
        center.removeDeliveredNotifications(withIdentifiers: [ident(device, key)])
    }

    func showCall(_ call: CallInfo) {
        let c = UNMutableNotificationContent()
        c.title = call.caller.isEmpty ? "Incoming call" : call.caller
        c.body = call.number.isEmpty ? "Incoming call" : call.number
        c.categoryIdentifier = "dd.call"
        c.sound = .default
        c.interruptionLevel = .timeSensitive
        c.userInfo = ["device": call.device, "key": call.key]
        center.add(UNNotificationRequest(identifier: "call|\(call.device)", content: c, trigger: nil))
    }

    func removeCall(_ call: CallInfo) {
        center.removeDeliveredNotifications(withIdentifiers: ["call|\(call.device)"])
    }

    func showText(title: String, body: String, path: String? = nil) {
        let c = UNMutableNotificationContent()
        c.title = title
        c.body = body
        if let path { c.userInfo = ["path": path] }
        center.add(UNNotificationRequest(identifier: UUID().uuidString, content: c, trigger: nil))
    }

    // MARK: delegate

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
        [.banner, .list, .sound]
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let info = response.notification.request.content.userInfo
        if let path = info["path"] as? String {
            await MainActor.run { _ = NSWorkspace.shared.selectFile(path, inFileViewerRootedAtPath: "") }
            return
        }
        guard let device = info["device"] as? String, let key = info["key"] as? String else { return }
        let id = response.actionIdentifier
        await MainActor.run {
            guard let model = self.model else { return }
            switch id {
            case Notifier.answer:
                model.run("Answer", { try $0.callAction(device: device, key: key, kind: .answer) })
            case Notifier.decline:
                model.run("Decline", { try $0.callAction(device: device, key: key, kind: .decline) })
            case Notifier.silence:
                model.run("Silence", { try $0.callAction(device: device, key: key, kind: .silence) })
            case Notifier.dismissAction, UNNotificationDismissActionIdentifier:
                model.run("Dismiss", { try $0.notificationDismiss(device: device, key: key) })
            case UNNotificationDefaultActionIdentifier:
                model.section = .notifications
                model.openMainWindow()
            default:
                if id.hasPrefix(Notifier.replyAction + "."), let idx = Int32(id.split(separator: ".").last ?? ""),
                   let text = (response as? UNTextInputNotificationResponse)?.userText {
                    model.run("Reply", { try $0.notificationReply(device: device, key: key, actionIndex: idx, text: text) })
                } else if id.hasPrefix("dd.act."), let idx = Int32(id.dropFirst("dd.act.".count)) {
                    model.run("Action", { try $0.notificationAction(device: device, key: key, actionIndex: idx) })
                }
            }
        }
    }
}
