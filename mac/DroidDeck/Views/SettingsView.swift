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
    /// Pairing waiting for the Unpair confirmation (M8).
    @State private var unpairing: LinkStatus?

    /// Only a choice made here saves the language and asks for a restart;
    /// opening Settings just loads it (M25).
    var languageBinding: Binding<String> {
        Binding(get: { language }, set: { v in
            guard v != language else { return }
            language = v
            try? model.core?.setSetting(key: "language", value: v == "system" ? "" : v)
            if v == "system" {
                UserDefaults.standard.removeObject(forKey: "AppleLanguages")
            } else {
                UserDefaults.standard.set([v], forKey: "AppleLanguages")
            }
            model.flash(L("msg.restart_language"))
        })
    }

    var body: some View {
        Form {
            Section("settings.general") {
                Picker("label.language", selection: languageBinding) {
                    Text("label.system_language").tag("system")
                    Text(verbatim: "English").tag("en")
                    Text(verbatim: "Afrikaans").tag("af")
                }
                // FT9: where "Copy to computer" saves; empty = ask every time.
                HStack {
                    Text("label.download_folder")
                    Spacer()
                    Text(downloadFolder.isEmpty ? L("label.ask_every_time") : (downloadFolder as NSString).abbreviatingWithTildeInPath)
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
                Toggle("label.start_at_login", isOn: Binding(
                    get: { SMAppService.mainApp.status == .enabled },
                    set: { on in
                        do {
                            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
                        } catch {
                            model.flash(L("label.start_at_login") + ": \(error.localizedDescription)")
                        }
                        model.objectWillChange.send()
                    }))
            }

            Section("label.link") {
                HStack {
                    Button("action.pair") { model.startPairing() }
                    if let d = model.selectedDevice, d.transport == .usb {
                        Button(L("action.pair_usb", d.name)) { model.startPairing(usbSerial: d.serial) }
                    }
                    Spacer()
                    Text(L("label.this_mac", model.core?.desktopFingerprint() ?? "")).font(.caption.monospaced()).foregroundStyle(.secondary)
                }
                ForEach(pairings, id: \.deviceId) { p in
                    HStack {
                        Circle().fill(p.connected ? .green : .gray).frame(width: 8)
                        VStack(alignment: .leading) {
                            Text(p.name)
                            Text("\(p.connected ? p.route : (p.lastError.isEmpty ? L("label.disconnected") : p.lastError)) · \(L("label.cert", p.fingerprint))\(p.appVersion.isEmpty ? "" : " · app \(p.appVersion)")")
                                .font(.caption).foregroundStyle(p.connected || p.lastError.isEmpty ? Color.secondary : Color.orange)
                            if !p.permissions.isEmpty {
                                Text(L("label.phone_allows", p.permissions.joined(separator: ", "))).font(.caption2).foregroundStyle(.secondary)
                            }
                        }
                        Spacer()
                        if !p.connected && !p.lastError.isEmpty {
                            Button("action.pair_again") {
                                if let d = model.devices.first(where: { model.linkStatus(for: $0)?.deviceId == p.deviceId }) {
                                    model.pairAgain(d)
                                } else {
                                    model.startPairing()
                                }
                            }
                        }
                        Button("action.unpair", role: .destructive) { unpairing = p }
                    }
                }
                Button("action.refresh") { reload() }
            }

            Section("label.wireless_adb") {
                Toggle("settings.wifi_fallback", isOn: Binding(
                    get: { model.core?.getSetting(key: "wifi_fallback") != "0" },
                    set: { try? model.core?.setSetting(key: "wifi_fallback", value: $0 ? "1" : "0") }))
                Text("settings.wifi_fallback_info")
                    .font(.caption).foregroundStyle(.secondary)
                HStack {
                    TextField("host:port", text: $wifiHost)
                    TextField("label.pairing_code", text: $wifiCode).frame(width: 120)
                    Button("action.pair_short") {
                        let h = wifiHost, c = wifiCode
                        model.run(L("label.wireless_adb"), { try $0.wirelessPair(hostPort: h, code: c) }) { model.flash($0) }
                    }
                    Button("action.connect") {
                        let h = wifiHost
                        model.run(L("label.wireless_adb"), { try $0.wirelessConnect(hostPort: h) }) { model.flash($0) }
                    }
                }
                Text("settings.wireless_info")
                    .font(.caption).foregroundStyle(.secondary)
                Button("action.reconnect_now") {
                    model.run(L("label.wireless_adb"), { $0.wirelessReconnect() }) { r in model.flash(r.isEmpty ? L("msg.no_wireless") : r.joined(separator: "\n")) }
                }
            }

            Section("settings.mtp") {
                HStack {
                    Text(LocalizedStringKey(model.core?.mtpAvailable() == true ? "settings.libmtp_found" : "settings.libmtp_missing")).foregroundStyle(.secondary)
                    Spacer()
                    Button("action.mtp_scan") {
                        model.run("MTP", { try $0.mtpScan() }) { mtpFound = $0; model.flash(L("msg.mtp_found", "\($0.count)")) }
                    }
                    .disabled(model.core?.mtpAvailable() != true)
                }
                Text("settings.mtp_info").font(.caption).foregroundStyle(.secondary)
            }

            Section("settings.diagnostics") {
                HStack {
                    Button("action.diagnostics") {
                        let p = NSSavePanel()
                        p.nameFieldStringValue = "DroidDeck-diagnostics.txt"
                        if p.runModal() == .OK, let u = p.url {
                            model.run(L("settings.diagnostics"), { try $0.exportDiagnostics(path: u.path) }) { path in
                                NSWorkspace.shared.selectFile(path, inFileViewerRootedAtPath: "")
                            }
                        }
                    }
                    Button("action.open_data_folder") { if let d = model.core?.dataDir() { NSWorkspace.shared.open(URL(fileURLWithPath: d)) } }
                }
            }

            Section("label.about") {
                HStack(spacing: 16) {
                    Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 64, height: 64)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(verbatim: "DroidDeck").font(.title2.bold())
                        Text(L("label.version_x", appVersion)).font(.headline)
                        Text("settings.about_blurb")
                            .font(.callout).foregroundStyle(.secondary)
                    }
                }
                LabeledContent(L("label.app_version"), value: appVersion)
                LabeledContent(L("label.core_version"), value: model.core?.version() ?? "?")
                LabeledContent(L("label.phone_link"), value: "TLS 1.3")
                LabeledContent("adb") { Text(model.core?.adbPath() ?? "?").font(.caption.monospaced()).textSelection(.enabled) }
                Text("settings.licenses")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        .onAppear {
            // Load without saving: the picker's binding only saves user changes (M25).
            let l = model.core?.getSetting(key: "language") ?? ""
            language = l.isEmpty ? "system" : l
            reload()
        }
        .confirmationDialog(L("msg.unpair_q", unpairing?.name ?? ""), isPresented: Binding(get: { unpairing != nil }, set: { if !$0 { unpairing = nil } })) {
            Button("action.unpair", role: .destructive) {
                guard let p = unpairing else { return }
                let id = p.deviceId
                // Errors are shown, not swallowed (M8).
                model.run(L("action.unpair"), { try $0.unpair(deviceId: id) }) { _ in
                    reload()
                    model.refreshLinks()
                }
            }
        } message: {
            Text("msg.unpair_info")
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
