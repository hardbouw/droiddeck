import AppKit
import SwiftUI

@main
struct DroidDeckApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var delegate
    @StateObject private var model = AppModel.shared

    var body: some Scene {
        // One main window: "Open DroidDeck" brings it forward instead of
        // opening another one (M27).
        Window("DroidDeck", id: "main") {
            ContentView()
                .environmentObject(model)
                .frame(minWidth: 980, minHeight: 660)
                .background(WindowOpenerInstaller())
        }
        .defaultSize(width: 1180, height: 800)
        .commands {
            // DroidDeck › About DroidDeck opens the shared About page (AboutKit, in About/).
            CommandGroup(replacing: .appInfo) { AboutMenuItem() }
            CommandGroup(after: .newItem) {
                Button(LocalizedStringKey("action.send_file")) { model.sendFilesToPhone() }
                    .keyboardShortcut("s", modifiers: [.command, .shift])
                Button(LocalizedStringKey("action.open_files")) { model.openInFinder() }
                    .keyboardShortcut("f", modifiers: [.command, .shift])
                Divider()
                Button(LocalizedStringKey("action.clip_push")) { model.pushClipboard() }
                Button(LocalizedStringKey("action.clip_pull")) { model.pullClipboard() }
            }
        }

        WindowGroup(LocalizedStringKey("action.mirror"), id: "mirror", for: MirrorTarget.self) { $target in
            if let target {
                MirrorView(target: target).environmentObject(model)
            }
        }

        // The shared About page (AboutKit): app menu › About DroidDeck, and Settings › About.
        Window(LocalizedStringKey("label.about_app"), id: "about") {
            AboutView(version: AboutMenuItem.appVersion)
                .frame(minWidth: 420, idealWidth: 460, minHeight: 560, idealHeight: 820)
        }
        .defaultSize(width: 460, height: 820)
        .windowResizability(.contentMinSize)

        MenuBarExtra {
            MenuBarContent().environmentObject(model)
        } label: {
            MenuBarLabel().environmentObject(model)
        }
    }
}

/// "About DroidDeck" in the app menu: opens the About window.
struct AboutMenuItem: View {
    @Environment(\.openWindow) private var openWindow

    /// "0.1.0 (78)": the marketing version and the build number (git commit count).
    static var appVersion: String {
        let info = Bundle.main.infoDictionary
        let v = info?["CFBundleShortVersionString"] as? String ?? "?"
        let b = info?["CFBundleVersion"] as? String ?? "?"
        return "\(v) (\(b))"
    }

    var body: some View {
        Button(LocalizedStringKey("label.about_app")) {
            openWindow(id: "about")
            NSApp.activate()
        }
    }
}

/// Captures SwiftUI's openWindow so AppKit code (menu bar, services) can use it.
struct WindowOpenerInstaller: View {
    @Environment(\.openWindow) private var openWindow
    var body: some View {
        Color.clear.frame(width: 0, height: 0).onAppear {
            OpenWindowBridge.shared.open = { id in openWindow(id: id) }
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.servicesProvider = ServiceProvider()
        NSUpdateDynamicServices()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false // keep running in the menu bar
    }

    func applicationWillTerminate(_ notification: Notification) {
        MainActor.assumeIsolated { AppModel.shared.shutdown() }
    }

    /// "Open With → DroidDeck" sends files to the phone; APKs get installed
    /// after a confirmation (M28).
    func application(_ application: NSApplication, open urls: [URL]) {
        MainActor.assumeIsolated {
            let apks = urls.filter { $0.pathExtension.lowercased() == "apk" }
            let others = urls.filter { $0.pathExtension.lowercased() != "apk" }
            apks.forEach { AppModel.shared.installApk($0) }
            if !others.isEmpty { AppModel.shared.sendFilesToPhone(others) }
        }
    }
}

/// Services menu: "Send to Phone (DroidDeck)" for files selected in Finder.
final class ServiceProvider: NSObject {
    @objc func sendToPhone(_ pboard: NSPasteboard, userData: String?, error: AutoreleasingUnsafeMutablePointer<NSString?>) {
        let urls = (pboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL]) ?? []
        guard !urls.isEmpty else { return }
        MainActor.assumeIsolated { AppModel.shared.sendFilesToPhone(urls) }
    }
}
