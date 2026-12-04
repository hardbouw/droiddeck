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

        MenuBarExtra {
            MenuBarContent().environmentObject(model)
        } label: {
            MenuBarLabel().environmentObject(model)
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
