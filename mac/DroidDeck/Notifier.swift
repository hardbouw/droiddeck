import AppKit
import UserNotifications

/// DroidDeck's own pop-ups (a file arrived from the phone, errors from hotkeys and
/// the menu bar). Phone notifications, call alerts and now playing were removed
/// on 2026-12-04 at Hardus's request.
final class Notifier: NSObject, UNUserNotificationCenterDelegate, @unchecked Sendable {
    private var center: UNUserNotificationCenter { UNUserNotificationCenter.current() }

    @MainActor func setUp() {
        center.delegate = self
        center.requestAuthorization(options: [.alert, .sound]) { _, _ in }
        // Leftovers from the removed phone-notification mirroring.
        center.removeAllDeliveredNotifications()
        center.setNotificationCategories([])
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
        [.banner, .list]
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        guard let path = response.notification.request.content.userInfo["path"] as? String else { return }
        await MainActor.run { _ = NSWorkspace.shared.selectFile(path, inFileViewerRootedAtPath: "") }
    }
}
