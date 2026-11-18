import SwiftUI

extension DeviceState {
    var label: String {
        switch self {
        case .device: return String(localized: "label.connected")
        case .unauthorized: return "unauthorized"
        case .offline: return "offline"
        case .authorizing: return "authorizing"
        case .noPermissions: return "no permissions"
        case .other: return "unknown"
        }
    }
}

extension Transport {
    var label: String {
        switch self {
        case .usb: return "USB"
        case .wifi: return "Wi-Fi"
        case .link: return "Link (Wi-Fi)"
        case .mtp: return "MTP"
        case .unknown: return "?"
        }
    }
}

extension DeviceInfo {
    var batteryText: String {
        guard let b = batteryPercent else { return "—" }
        return "\(b)%\(charging ? " ⚡︎" : "")"
    }
}

struct DevicesView: View {
    @EnvironmentObject var model: AppModel
    @State private var selection: String? = nil
    @State private var detail: DeviceInfo? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if model.devices.isEmpty {
                ContentUnavailableView {
                    Label("hint.no_devices", systemImage: "cable.connector")
                } description: {
                    Text("DroidDeck runs its own adb server on port 5038.")
                }
            } else {
                Table(model.devices, selection: $selection) {
                    TableColumn("col.name") { d in
                        HStack {
                            Image(systemName: d.transport == .mtp ? "externaldrive" : "iphone.gen3")
                            Text(d.name)
                            if d.linkConnected { Image(systemName: "link").foregroundStyle(.blue).help("Companion link connected") }
                        }
                    }
                    TableColumn("col.model") { d in Text(d.model) }
                    TableColumn("col.android") { d in Text(d.androidVersion.isEmpty ? "—" : d.androidVersion) }
                        .width(70)
                    TableColumn("col.battery") { d in Text(d.batteryText) }
                        .width(80)
                    TableColumn("col.connection") { d in
                        Text(d.otherRoutes.isEmpty ? d.transport.label : "\(d.transport.label) · Wi-Fi ready")
                            .help(d.otherRoutes.isEmpty ? "" : "Also connected via \(d.otherRoutes.joined(separator: ", ")); DroidDeck switches automatically when you unplug")
                    }
                        .width(100)
                    TableColumn("col.state") { d in
                        if d.hint.isEmpty {
                            Text(d.state.label).foregroundStyle(d.state == .device ? .green : .secondary)
                        } else {
                            Label(d.state == .unauthorized ? String(localized: "hint.unauthorized") : d.hint, systemImage: "exclamationmark.triangle.fill")
                                .foregroundStyle(.orange)
                        }
                    }
                }
                .onChange(of: selection) { _, new in
                    guard let new, let d = model.devices.first(where: { $0.serial == new }) else { return }
                    if d.state == .device { model.selectedSerial = new }
                    detail = d
                    selection = nil
                }
            }
        }
        .sheet(item: $detail) { d in DeviceDetailSheet(serial: d.serial) }
    }
}

/// Popup modal with full device details and per-device actions.
struct DeviceDetailSheet: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) var dismiss
    @Environment(\.openWindow) var openWindow
    let serial: String
    @State private var volumes: [StorageVolume] = []
    @State private var volume: [Int32] = []

    var d: DeviceInfo? { model.devices.first { $0.serial == serial } }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if let d {
                HStack {
                    Image(systemName: "iphone.gen3").font(.system(size: 34))
                    VStack(alignment: .leading) {
                        Text(d.name).font(.title2.bold())
                        Text("\(d.manufacturer.capitalized) \(d.model)").foregroundStyle(.secondary)
                    }
                }
                if !d.hint.isEmpty {
                    Label(d.state == .unauthorized ? String(localized: "hint.unauthorized") : d.hint, systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(.orange)
                }
                Grid(alignment: .leading, horizontalSpacing: 18, verticalSpacing: 6) {
                    row("Serial", d.serial)
                    row(String(localized: "col.state"), d.state.label)
                    row(String(localized: "col.connection"), d.transport.label + (d.usbPath.map { " (\($0))" } ?? ""))
                    row("Android", d.androidVersion.isEmpty ? "—" : "\(d.androidVersion) (SDK \(d.sdk))")
                    row(String(localized: "label.battery"), d.batteryText + (d.batteryStatus.isEmpty ? "" : " · \(d.batteryStatus)") + (d.batteryTempC.map { String(format: " · %.1f °C", $0) } ?? ""))
                    row(String(localized: "label.link"), d.linkConnected ? String(localized: "label.connected") : String(localized: "label.disconnected"))
                    if let p = d.product { row("Product", p) }
                    ForEach(volumes, id: \.path) { v in
                        row(v.label, v.totalBytes > 0 ? "\(formatBytes(v.freeBytes)) free of \(formatBytes(v.totalBytes))" : v.path)
                    }
                    if volume.count == 2 { row(String(localized: "label.volume"), "\(volume[0]) / \(volume[1])") }
                }
                .font(.callout)
                if d.state == .device {
                    Divider()
                    HStack {
                        Button("action.open_files") { model.selectedSerial = serial; model.openInFinder() }
                        Button("action.mirror") { openWindow(id: "mirror", value: MirrorTarget(serial: serial, mode: .screen)) }
                            .disabled(d.transport == .mtp)
                        Button("Screenshot") {
                            let dest = FileManager.default.urls(for: .desktopDirectory, in: .userDomainMask).first!.path
                            model.run("Screenshot", { try $0.screenshot(serial: serial, destDir: dest) }) { p in
                                NSWorkspace.shared.selectFile(p, inFileViewerRootedAtPath: "")
                            }
                        }
                        .disabled(d.transport == .link || d.transport == .mtp)
                        if d.transport == .usb {
                            Button("Wireless adb") {
                                model.run("Wireless", { try $0.enableWireless(serial: serial) }) { a in model.flash("Wireless adb on \(a)") }
                            }
                            Button("action.pair") { model.startPairing(usbSerial: serial) }
                        }
                    }
                }
            } else {
                Text("Device disconnected").foregroundStyle(.secondary)
            }
            HStack {
                Spacer()
                Button("OK") { dismiss() }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(22)
        .frame(width: 520)
        .task {
            guard let core = model.core, d?.state == .device else { return }
            let s = serial
            let vols = await Task.detached { core.volumes(serial: s) }.value
            volumes = vols
            core.refreshBattery(serial: s)
            if let v = try? await Task.detached(operation: { try core.volume(serial: s) }).value { volume = v }
        }
    }

    @ViewBuilder func row(_ k: String, _ v: String) -> some View {
        GridRow {
            Text(k).foregroundStyle(.secondary)
            Text(v).textSelection(.enabled)
        }
    }
}

struct MenuBarLabel: View {
    @EnvironmentObject var model: AppModel
    var body: some View {
        if let d = model.selectedDevice, let b = d.batteryPercent {
            Label("\(b)%", systemImage: "iphone.gen3").labelStyle(.titleAndIcon)
        } else {
            Image(systemName: "iphone.gen3")
        }
    }
}

struct MenuBarContent: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.openWindow) var openWindow

    var body: some View {
        if model.devices.isEmpty {
            Text("hint.no_devices")
        }
        ForEach(model.devices) { d in
            if d.state == .device {
                Button {
                    model.selectedSerial = d.serial
                } label: {
                    Text("\(model.selectedDevice?.serial == d.serial ? "✓ " : "")\(d.name) — \(d.batteryText) · \(d.transport.label)")
                }
            } else {
                Text("\(d.name) — \(d.state == .unauthorized ? String(localized: "hint.unauthorized") : d.state.label)")
            }
        }
        if let m = model.media.values.first, !m.title.isEmpty {
            Divider()
            Text("\(m.playing ? "▶︎" : "❚❚") \(m.title) — \(m.artist)")
            Button(m.playing ? "Pause" : "Play") { model.run("Media", { try $0.mediaKey(serial: m.device, key: .playPause) }) }
            Button("Next") { model.run("Media", { try $0.mediaKey(serial: m.device, key: .next) }) }
        }
        Divider()
        Button("action.send_file") { model.sendFilesToPhone() }
        Button("action.clip_push") { model.pushClipboard() }
        Button("action.clip_pull") { model.pullClipboard() }
        Button("action.open_files") { model.openInFinder() }
        if let d = model.selectedDevice, d.transport != .mtp {
            Button("action.mirror") { openWindow(id: "mirror", value: MirrorTarget(serial: d.serial, mode: .screen)); NSApp.activate(ignoringOtherApps: true) }
        }
        Divider()
        Button("action.open_droiddeck") {
            NSApp.activate(ignoringOtherApps: true)
            openWindow(id: "main")
        }
        Button("action.quit") { NSApp.terminate(nil) }.keyboardShortcut("q")
    }
}
