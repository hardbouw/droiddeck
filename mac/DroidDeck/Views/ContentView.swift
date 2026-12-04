import SwiftUI
import UniformTypeIdentifiers

struct ContentView: View {
    @EnvironmentObject var model: AppModel
    @State private var dropTargeted = false

    var body: some View {
        NavigationSplitView {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 10) {
                    Image(systemName: "square.stack.3d.up.fill")
                        .font(.title2).foregroundStyle(Color.accentColor)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("DroidDeck").font(.headline)
                        Text("app.tagline").font(.caption).foregroundStyle(.secondary)
                    }
                }
                .padding(20)
                List(selection: $model.section) {
                    navGroup("nav.workspace", [.devices, .files, .photos, .clipboard])
                    navGroup("nav.phone", [.contacts, .apps])
                    navGroup("nav.tools", [.mirror, .webcam, .transfers, .sync, .speedTest])
                    navGroup("nav.preferences", [.settings])
                }
                .listStyle(.sidebar)
                Divider().padding(.horizontal, 16)
                Label(model.selectedDevice?.name ?? L("label.ready_to_connect"),
                      systemImage: model.selectedDevice == nil ? "circle.dotted" : "checkmark.circle.fill")
                    .font(.caption).foregroundStyle(.secondary)
                    .lineLimit(1).padding(18)
            }
            .navigationSplitViewColumnWidth(min: 210, ideal: 225, max: 270)
        } detail: {
            VStack(spacing: 0) {
                if let err = model.startError {
                    Text(L("msg.core_failed", err)).foregroundStyle(.red).padding()
                }
                VStack(alignment: .leading, spacing: 6) {
                    Text(model.section.titleKey).font(.system(size: 28, weight: .bold, design: .rounded))
                    Text(model.section.subtitle).font(.callout).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 28).padding(.top, 24).padding(.bottom, 20)
                detail
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(.background, in: RoundedRectangle(cornerRadius: 16))
                    .overlay(RoundedRectangle(cornerRadius: 16).stroke(.primary.opacity(0.06)))
                    .padding(.horizontal, 24).padding(.bottom, 24)
            }
            .background(Color(nsColor: .windowBackgroundColor))
            .toolbar {
                ToolbarItem(placement: .navigation) { DevicePicker() }
                ToolbarItemGroup(placement: .primaryAction) {
                    Button { model.sendFilesToPhone() } label: { Label("action.send_file", systemImage: "square.and.arrow.up") }
                        .help(Text("action.send_file"))
                        .disabled(model.readyDevices.isEmpty)
                    Button { model.pushClipboard() } label: { Label("action.clip_push", systemImage: "clipboard.fill") }
                        .help(Text("action.clip_push"))
                        .disabled(model.readyDevices.isEmpty)
                    Button { model.pullClipboard() } label: { Label("action.clip_pull", systemImage: "clipboard") }
                        .help(Text("action.clip_pull"))
                        .disabled(model.readyDevices.isEmpty)
                    Button { model.openInFinder() } label: { Label("action.open_files", systemImage: "externaldrive.connected.to.line.below") }
                        .help(Text("action.open_files"))
                        .disabled(model.readyDevices.isEmpty)
                }
            }
        }
        .overlay(alignment: .bottom) {
            if let t = model.toast {
                Text(t)
                    .padding(.horizontal, 14).padding(.vertical, 8)
                    .background(.regularMaterial, in: Capsule())
                    .padding(.bottom, 16)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .overlay {
            if dropTargeted {
                RoundedRectangle(cornerRadius: 12).stroke(Color.accentColor, lineWidth: 3)
                    .overlay(Text("label.drop_apk").font(.title3).padding().background(.regularMaterial, in: RoundedRectangle(cornerRadius: 8)))
                    .padding(6)
                    .allowsHitTesting(false)
            }
        }
        .onDrop(of: [.fileURL], isTargeted: $dropTargeted) { providers in
            handleDrop(providers)
        }
        .sheet(item: $model.pairingTicket) { t in PairingSheet(ticket: t) }
        .animation(.default, value: model.toast)
    }

    @ViewBuilder private func navGroup(_ title: LocalizedStringKey, _ items: [NavSection]) -> some View {
        Section(title) {
            ForEach(items) { s in
                Label(s.titleKey, systemImage: s.icon).padding(.vertical, 4).tag(s)
            }
        }
    }

    @ViewBuilder var detail: some View {
        if model.readyDevices.isEmpty && [.files, .photos, .apps, .contacts, .mirror, .webcam].contains(model.section) {
            ContentUnavailableView {
                Label("label.connect_phone", systemImage: model.section.icon)
            } description: {
                Text("hint.connect_workspace")
            } actions: {
                Button("action.view_devices") { model.section = .devices }.buttonStyle(.borderedProminent)
            }
        } else {
            connectedDetail
        }
    }

    @ViewBuilder private var connectedDetail: some View {
        switch model.section {
        case .devices: DevicesView()
        case .files: FilesView()
        case .clipboard: ClipboardView()
        case .photos: PhotosView()
        case .apps: AppsView()
        case .transfers: TransfersView()
        case .sync: SyncView()
        case .contacts: ContactsView()
        case .mirror: MirrorLauncher()
        case .webcam: WebcamView()
        case .speedTest: SpeedTestView()
        case .settings: SettingsView()
        }
    }

    /// APKs dropped anywhere on the window are installed; other files go to the phone's Download/DroidDeck.
    private func handleDrop(_ providers: [NSItemProvider]) -> Bool {
        let group = DispatchGroup()
        var urls: [URL] = []
        let lock = NSLock()
        for p in providers {
            group.enter()
            _ = p.loadObject(ofClass: URL.self) { url, _ in
                if let url { lock.lock(); urls.append(url); lock.unlock() }
                group.leave()
            }
        }
        group.notify(queue: .main) {
            let apks = urls.filter { $0.pathExtension.lowercased() == "apk" }
            let other = urls.filter { $0.pathExtension.lowercased() != "apk" }
            apks.forEach { model.installApk($0) }
            if !other.isEmpty && model.section != .files { model.sendFilesToPhone(other) }
        }
        return true
    }
}

extension PairingTicket: Identifiable {
    public var id: String { uri }
}

struct DevicePicker: View {
    @EnvironmentObject var model: AppModel
    var body: some View {
        Picker(selection: Binding(get: { model.selectedDevice?.serial ?? "" }, set: { model.selectedSerial = $0 })) {
            if model.readyDevices.isEmpty { Text("hint.no_devices").tag("") }
            ForEach(model.readyDevices) { d in
                Text("\(d.name)\(d.batteryPercent.map { " · \($0)%" } ?? "")").tag(d.serial)
            }
        } label: { Image(systemName: "iphone.gen3") }
            .frame(minWidth: 200)
    }
}

struct PairingSheet: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) var dismiss
    let ticket: PairingTicket
    var body: some View {
        VStack(spacing: 14) {
            Text("action.pair").font(.title2.bold())
            Text("label.scan_qr").foregroundStyle(.secondary)
            if let img = NSImage(contentsOfFile: ticket.qrPngPath) {
                Image(nsImage: img).interpolation(.none).resizable().frame(width: 300, height: 300)
            }
            Text(L("label.desktop_cert", ticket.fingerprint)).font(.caption.monospaced())
            Text(ticket.uri).font(.caption2.monospaced()).textSelection(.enabled).lineLimit(3).foregroundStyle(.secondary)
            HStack {
                Button("action.cancel") {
                    model.core?.stopPairing()
                    dismiss()
                }
            }
        }
        .padding(24)
        .frame(width: 420)
    }
}

extension NavSection {
    var subtitle: String {
        switch self {
        case .devices: return L("sub.devices")
        case .files: return L("sub.files")
        case .photos: return L("sub.photos")
        case .clipboard: return L("sub.clipboard")
        case .contacts: return L("sub.contacts")
        case .apps: return L("sub.apps")
        case .mirror: return L("sub.mirror")
        case .webcam: return L("sub.webcam")
        case .transfers: return L("sub.transfers")
        case .sync: return L("sub.sync")
        case .speedTest: return L("sub.speed_test")
        case .settings: return L("sub.settings")
        }
    }
}
