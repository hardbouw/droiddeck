import ServiceManagement
import SwiftUI

struct SettingsView: View {
    @AppStorage("downloadFolder") private var downloadFolder = ""
    @EnvironmentObject var model: AppModel
    @State private var language = "system"
    @State private var pairings: [LinkStatus] = []
    @State private var wifiHost = ""
    @State private var wifiCode = ""
    @State private var mtpFound: [DeviceInfo] = []

    var body: some View {
        Form {
            Section("General") {
                Picker("label.language", selection: $language) {
                    Text("System").tag("system")
                    Text("English").tag("en")
                    Text("Afrikaans").tag("af")
                }
                .onChange(of: language) { _, v in
                    try? model.core?.setSetting(key: "language", value: v == "system" ? "" : v)
                    if v == "system" {
                        UserDefaults.standard.removeObject(forKey: "AppleLanguages")
                    } else {
                        UserDefaults.standard.set([v], forKey: "AppleLanguages")
                    }
                    model.flash("Restart DroidDeck to apply the language")
                }
                // FT9: where "Copy to computer" saves; empty = ask every time.
                HStack {
                    Text("label.download_folder")
                    Spacer()
                    Text(downloadFolder.isEmpty ? String(localized: "label.ask_every_time") : (downloadFolder as NSString).abbreviatingWithTildeInPath)
                        .foregroundStyle(.secondary).lineLimit(1).truncationMode(.head)
                    Button("action.choose_folder") {
                        let p = NSOpenPanel()
                        p.canChooseDirectories = true
                        p.canChooseFiles = false
                        p.canCreateDirectories = true
                        if p.runModal() == .OK, let d = p.url?.path { downloadFolder = d }
                    }
                    if !downloadFolder.isEmpty { Button("label.ask_every_time") { downloadFolder = "" } }
                }
                Toggle("label.clip_auto", isOn: Binding(get: { model.clipAuto }, set: { model.setClipAuto($0) }))
                // DV19: clipboard sync and Open With only work while DroidDeck runs.
                Toggle("Start DroidDeck at login", isOn: Binding(
                    get: { SMAppService.mainApp.status == .enabled },
                    set: { on in
                        do {
                            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
                        } catch {
                            model.flash("Start at login: \(error.localizedDescription)")
                        }
                        model.objectWillChange.send()
                    }))
            }

            Section("label.link") {
                HStack {
                    Button("action.pair") { model.startPairing() }
                    if let d = model.selectedDevice, d.transport == .usb {
                        Button("Pair \(d.name) over USB") { model.startPairing(usbSerial: d.serial) }
                    }
                    Spacer()
                    Text("This Mac: \(model.core?.desktopFingerprint() ?? "")").font(.caption.monospaced()).foregroundStyle(.secondary)
                }
                ForEach(pairings, id: \.deviceId) { p in
                    HStack {
                        Circle().fill(p.connected ? .green : .gray).frame(width: 8)
                        VStack(alignment: .leading) {
                            Text(p.name)
                            Text("\(p.connected ? p.route : (p.lastError.isEmpty ? "not connected" : p.lastError)) · cert \(p.fingerprint)\(p.appVersion.isEmpty ? "" : " · app \(p.appVersion)")")
                                .font(.caption).foregroundStyle(.secondary)
                            if !p.permissions.isEmpty {
                                Text("Phone allows: \(p.permissions.joined(separator: ", "))").font(.caption2).foregroundStyle(.secondary)
                            }
                        }
                        Spacer()
                        Button("Unpair", role: .destructive) { try? model.core?.unpair(deviceId: p.deviceId); reload() }
                    }
                }
                Button("action.refresh") { reload() }
            }

            Section("Wireless adb") {
                Toggle("Switch to Wi-Fi automatically when USB is unplugged", isOn: Binding(
                    get: { model.core?.getSetting(key: "wifi_fallback") != "0" },
                    set: { try? model.core?.setSetting(key: "wifi_fallback", value: $0 ? "1" : "0") }))
                Text("While the phone is on USB, DroidDeck turns on adb over Wi-Fi (port 5555) and remembers its Wi-Fi and Tailscale addresses. Unplugging then continues over Wi-Fi; plugging back in switches to USB. This lasts until the phone restarts; plug it in once after a restart. Turning this off disconnects those Wi-Fi routes, but the phone keeps port 5555 open until it restarts.")
                    .font(.caption).foregroundStyle(.secondary)
                HStack {
                    TextField("host:port", text: $wifiHost)
                    TextField("pairing code", text: $wifiCode).frame(width: 120)
                    Button("Pair") {
                        let h = wifiHost, c = wifiCode
                        model.run("Wireless pair", { try $0.wirelessPair(hostPort: h, code: c) }) { model.flash($0) }
                    }
                    Button("Connect") {
                        let h = wifiHost
                        model.run("Wireless connect", { try $0.wirelessConnect(hostPort: h) }) { model.flash($0) }
                    }
                }
                Text("On the phone: Developer options › Wireless debugging › Pair device with pairing code. DroidDeck reconnects automatically after sleep.")
                    .font(.caption).foregroundStyle(.secondary)
                Button("Reconnect now") {
                    model.run("Wireless", { $0.wirelessReconnect() }) { r in model.flash(r.isEmpty ? "No wireless phones found" : r.joined(separator: "\n")) }
                }
            }

            Section("MTP devices") {
                HStack {
                    Text(model.core?.mtpAvailable() == true ? "libmtp found" : "libmtp not installed (brew install libmtp)").foregroundStyle(.secondary)
                    Spacer()
                    Button("Scan USB for MTP devices") {
                        model.run("MTP", { try $0.mtpScan() }) { mtpFound = $0; model.flash("\($0.count) MTP device(s)") }
                    }
                    .disabled(model.core?.mtpAvailable() != true)
                }
                Text("Android phones should stay in USB debugging (adb) mode; ADB and MTP can't share the USB connection.").font(.caption).foregroundStyle(.secondary)
            }

            Section("Diagnostics") {
                HStack {
                    Button("action.diagnostics") {
                        let p = NSSavePanel()
                        p.nameFieldStringValue = "DroidDeck-diagnostics.txt"
                        if p.runModal() == .OK, let u = p.url {
                            model.run("Diagnostics", { try $0.exportDiagnostics(path: u.path) }) { path in
                                NSWorkspace.shared.selectFile(path, inFileViewerRootedAtPath: "")
                            }
                        }
                    }
                    Button("Open data folder") { if let d = model.core?.dataDir() { NSWorkspace.shared.open(URL(fileURLWithPath: d)) } }
                }
            }

            Section("About") {
                HStack(spacing: 16) {
                    Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 64, height: 64)
                    VStack(alignment: .leading, spacing: 4) {
                        Text("DroidDeck").font(.title2.bold())
                        Text("Version \(appVersion)").font(.headline)
                        Text("Your Android phone on this Mac: files, clipboard, photos, apps, mirroring and webcam. Everything stays on your network.")
                            .font(.callout).foregroundStyle(.secondary)
                    }
                }
                LabeledContent("App version", value: appVersion)
                LabeledContent("Core version", value: model.core?.version() ?? "?")
                LabeledContent("Phone link", value: "TLS 1.3 · protocol 1")
                LabeledContent("adb") { Text(model.core?.adbPath() ?? "?").font(.caption.monospaced()).textSelection(.enabled) }
                Text("Personal use. Bundles Android SDK Platform-Tools and scrcpy-server (Apache 2.0); MTP via libmtp (LGPL 2.1, loaded dynamically).")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        .onAppear {
            let l = model.core?.getSetting(key: "language") ?? ""
            language = l.isEmpty ? "system" : l
            reload()
        }
    }

    var appVersion: String {
        let info = Bundle.main.infoDictionary
        let v = info?["CFBundleShortVersionString"] as? String ?? "?"
        let b = info?["CFBundleVersion"] as? String ?? "?"
        return "\(v) (\(b))"
    }

    func reload() {
        let core = model.core
        DispatchQueue.global().async {
            let s = core?.linkStatus() ?? []
            DispatchQueue.main.async { pairings = s }
        }
    }
}
