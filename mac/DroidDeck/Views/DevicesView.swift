import SwiftUI

extension DeviceState {
    var label: String {
        switch self {
        case .device: return String(localized: "label.connected")
        case .unauthorized: return L("state.unauthorized")
        case .offline: return L("state.offline")
        case .authorizing: return L("state.authorizing")
        case .noPermissions: return L("state.no_permissions")
        case .other: return L("state.unknown")
        }
    }
}

extension Transport {
    var label: String {
        switch self {
        case .usb: return "USB"
        case .wifi: return "Wi-Fi"
        case .link: return L("transport.link")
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
    @State private var detail: DeviceInfo?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 24) {
                HStack(spacing: 20) {
                    Image(systemName: "iphone.and.arrow.forward")
                        .font(.system(size: 44, weight: .light)).foregroundStyle(Color.accentColor)
                        .frame(width: 88, height: 100)
                        .background(Color.accentColor.opacity(0.09), in: RoundedRectangle(cornerRadius: 22))
                    VStack(alignment: .leading, spacing: 8) {
                        Text(LocalizedStringKey(model.readyDevices.isEmpty ? "devices.hero_empty" : "devices.hero_ok"))
                            .font(.system(size: 24, weight: .semibold, design: .rounded))
                        Text(LocalizedStringKey(model.readyDevices.isEmpty ? "devices.hero_empty_body" : "devices.hero_ok_body"))
                            .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        if let d = model.selectedDevice {
                            Label("\(d.name) · \(d.transport.label)", systemImage: "checkmark.circle.fill")
                                .font(.caption.weight(.medium)).foregroundStyle(.green)
                        }
                    }
                    Spacer(minLength: 0)
                }
                .padding(24)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.accentColor.opacity(0.04), in: RoundedRectangle(cornerRadius: 18))

                HStack {
                    Text("devices.yours").font(.headline)
                    Spacer()
                    Text(L("devices.discovered", "\(model.devices.count)")).font(.caption).foregroundStyle(.secondary)
                }
                if model.devices.isEmpty {
                    VStack(alignment: .leading, spacing: 14) {
                        Label("devices.usb_title", systemImage: "cable.connector").font(.headline)
                        Text("devices.usb_body")
                            .foregroundStyle(.secondary)
                        Divider()
                        Label("devices.wifi_title", systemImage: "wifi").font(.headline)
                        Text("devices.wifi_body")
                            .foregroundStyle(.secondary)
                    }
                    .padding(22).frame(maxWidth: .infinity, alignment: .leading)
                    .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 16))
                }
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 280), spacing: 16)], spacing: 16) {
                    ForEach(model.devices) { d in
                        Button {
                            if d.state == .device { model.selectedSerial = d.serial }
                            detail = d
                        } label: {
                            VStack(alignment: .leading, spacing: 18) {
                                HStack {
                                    Image(systemName: d.transport == .mtp ? "externaldrive.fill" : "iphone.gen3")
                                        .font(.title).foregroundStyle(Color.accentColor)
                                    Spacer()
                                    Label(d.state.label, systemImage: d.state == .device ? "checkmark.circle.fill" : "exclamationmark.circle")
                                        .font(.caption).foregroundStyle(d.state == .device ? Color.green : Color.orange)
                                }
                                VStack(alignment: .leading, spacing: 4) {
                                    Text(d.name).font(.title3.weight(.semibold)).lineLimit(1)
                                    Text(d.model + (d.androidVersion.isEmpty ? "" : " · Android \(d.androidVersion)"))
                                        .font(.caption).foregroundStyle(.secondary)
                                }
                                if !d.hint.isEmpty {
                                    Text(d.state == .unauthorized ? L("hint.unauthorized") : d.hint)
                                        .font(.caption).foregroundStyle(.orange)
                                }
                                // Companion-link state and why it is down (M5).
                                if let ls = model.linkStatus(for: d) {
                                    Label(ls.connected ? L("label.link_up") : (ls.lastError.isEmpty ? L("label.link_down") : ls.lastError),
                                          systemImage: ls.connected ? "link" : "link.badge.plus")
                                        .font(.caption).lineLimit(2)
                                        .foregroundStyle(ls.connected ? Color.secondary : Color.orange)
                                }
                                Divider()
                                HStack {
                                    Label(d.transport.label, systemImage: d.transport == .usb ? "cable.connector" : "wifi")
                                    Spacer()
                                    Label(d.batteryText, systemImage: d.charging ? "battery.100percent.bolt" : "battery.100percent")
                                }.font(.caption).foregroundStyle(.secondary)
                                HStack {
                                    Text("devices.details").font(.caption.weight(.medium))
                                    Spacer()
                                    Image(systemName: "arrow.up.right").font(.caption)
                                }.foregroundStyle(Color.accentColor)
                            }
                            .padding(20).frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 16))
                            .overlay(RoundedRectangle(cornerRadius: 16).stroke(model.selectedDevice?.serial == d.serial ? Color.accentColor.opacity(0.5) : Color.primary.opacity(0.1)))
                            .contentShape(RoundedRectangle(cornerRadius: 16))
                        }.buttonStyle(.plain)
                    }
                }
                if !model.readyDevices.isEmpty {
                    Text("devices.quick").font(.headline)
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 160))], spacing: 12) {
                        quickAction("action.send_file", "square.and.arrow.up") { model.sendFilesToPhone() }
                        quickAction("tab.files", "folder") { model.section = .files }
                        quickAction("tab.clipboard", "doc.on.clipboard") { model.section = .clipboard }
                        quickAction("action.mirror", "rectangle.on.rectangle") { model.section = .mirror }
                    }
                }
            }.padding(24)
        }
        .sheet(item: $detail) { d in DeviceDetailSheet(serial: d.serial) }
        .onAppear { model.refreshLinks() }
    }

    private func quickAction(_ title: LocalizedStringKey, _ icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: icon).frame(maxWidth: .infinity, alignment: .leading).padding(14)
        }.buttonStyle(.bordered)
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
                    Label(d.state == .unauthorized ? L("hint.unauthorized") : d.hint, systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(.orange)
                }
                // Link down with a reason: offer to pair again (M5).
                if let ls = model.linkStatus(for: d), !ls.connected, !ls.lastError.isEmpty {
                    HStack {
                        Label(ls.lastError, systemImage: "link.badge.plus").foregroundStyle(.orange).lineLimit(3)
                        Spacer()
                        Button("action.pair_again") { model.pairAgain(d) }
                    }
                }
                Grid(alignment: .leading, horizontalSpacing: 18, verticalSpacing: 6) {
                    row(L("label.serial"), d.serial)
                    row(String(localized: "col.state"), d.state.label)
                    row(String(localized: "col.connection"), d.transport.label + (d.usbPath.map { " (\($0))" } ?? ""))
                    row("Android", d.androidVersion.isEmpty ? "—" : "\(d.androidVersion) (SDK \(d.sdk))")
                    row(String(localized: "label.battery"), d.batteryText + (d.batteryStatus.isEmpty ? "" : " · \(d.batteryStatus)") + (d.batteryTempC.map { String(format: " · %.1f °C", $0) } ?? ""))
                    row(L("label.link"), linkText(d))
                    if d.transport != .mtp, let c = model.core?.clipboardStatus(serial: d.serial), !c.text.isEmpty {
                        row(String(localized: "tab.clipboard"), c.text)
                    }
                    if let p = d.product { row(L("label.product"), p) }
                    ForEach(volumes, id: \.path) { v in
                        row(v.label, v.totalBytes > 0 ? L("label.free_of", formatBytes(v.freeBytes), formatBytes(v.totalBytes)) : v.path)
                    }
                    if volume.count == 2 { row(String(localized: "label.volume"), "\(volume[0]) / \(volume[1])") }
                }
                .font(.callout)
                if d.state == .device {
                    Divider()
                    HStack {
                        Button("action.open_files") { model.selectedSerial = serial; model.openInFinder() }
                        // Take the phone out of Finder (M11).
                        if model.mountedSerials.contains(serial) {
                            Button("action.unmount") { model.unmount(serial) }
                        }
                        Button("action.mirror") { openWindow(id: "mirror", value: MirrorTarget(serial: serial, mode: .screen)) }
                            .disabled(d.transport == .mtp)
                        Button("action.screenshot") {
                            let dest = FileManager.default.urls(for: .desktopDirectory, in: .userDomainMask).first!.path
                            model.run(L("action.screenshot"), { core -> String in
                                let p = try core.screenshot(serial: serial, destDir: dest)
                                AppModel.quarantine(p)
                                return p
                            }) { p in
                                NSWorkspace.shared.selectFile(p, inFileViewerRootedAtPath: "")
                            }
                        }
                        .disabled(d.transport == .link || d.transport == .mtp)
                        if d.transport == .usb {
                            Button("label.wireless_adb") {
                                model.run(L("label.wireless_adb"), { try $0.enableWireless(serial: serial) }) { a in model.flash(L("msg.wireless_on", a)) }
                            }
                            Button("action.pair") { model.startPairing(usbSerial: serial) }
                        }
                    }
                }
            } else {
                Text("msg.device_disconnected").foregroundStyle(.secondary)
            }
            HStack {
                Spacer()
                Button("OK") { dismiss() }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(22)
        .frame(width: 520)
        .task {
            model.refreshMounts()
            model.refreshLinks()
            guard let core = model.core, d?.state == .device else { return }
            let s = serial
            let vols = await Task.detached { core.volumes(serial: s) }.value
            volumes = vols
            // adb work stays off the main thread (M15).
            await Task.detached { core.refreshBattery(serial: s) }.value
            if let v = try? await Task.detached(operation: { try core.volume(serial: s) }).value { volume = v }
        }
    }

    func linkText(_ d: DeviceInfo) -> String {
        guard let ls = model.linkStatus(for: d) else {
            return d.linkConnected ? L("label.connected") : L("label.disconnected")
        }
        if ls.connected { return L("label.connected") + " · " + (ls.viaUsb ? "USB" : "Wi-Fi") + " · " + ls.address }
        return L("label.disconnected")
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
                Text("\(d.name) — \(d.state == .unauthorized ? L("hint.unauthorized") : d.state.label)")
            }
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
            openWindow(id: "main") // a Window scene: brings the one main window forward (M27)
        }
        Button("action.quit") { NSApp.terminate(nil) }.keyboardShortcut("q")
    }
}
