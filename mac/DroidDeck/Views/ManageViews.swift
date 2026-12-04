import SwiftUI
import UniformTypeIdentifiers

// MARK: - Apps

struct AppsView: View {
    @EnvironmentObject var model: AppModel
    @State private var apps: [AppInfo] = []
    @State private var system = false
    @State private var query = ""
    @State private var confirm: AppInfo?

    var filtered: [AppInfo] {
        query.isEmpty ? apps : apps.filter { $0.package.localizedCaseInsensitiveContains(query) || $0.label.localizedCaseInsensitiveContains(query) }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                TextField("label.search", text: $query).textFieldStyle(.roundedBorder).frame(width: 260)
                Toggle("System apps", isOn: $system).onChange(of: system) { _, _ in load() }
                Spacer()
                Button("action.install_apk") {
                    let p = NSOpenPanel()
                    p.allowedContentTypes = [UTType(filenameExtension: "apk") ?? .data]
                    // A folder of split APKs (as Backup saves them) installs together (AP4).
                    p.canChooseDirectories = true
                    p.message = String(localized: "label.apk_or_folder")
                    if p.runModal() == .OK, let u = p.url { model.installApk(u) }
                }
                Button("action.refresh") { load() }
            }
            .padding(8)
            Text("label.drop_apk").font(.caption).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 10)
            Table(filtered) {
                TableColumn("App") { a in
                    HStack(spacing: 8) {
                        if !a.iconPng.isEmpty, let img = NSImage(data: a.iconPng) {
                            Image(nsImage: img).resizable().frame(width: 24, height: 24)
                        } else {
                            Image(systemName: "app").frame(width: 24, height: 24)
                        }
                        VStack(alignment: .leading, spacing: 1) {
                            Text(a.label.isEmpty ? a.package : a.label)
                            if !a.label.isEmpty { Text(a.package).font(.caption).foregroundStyle(.secondary).textSelection(.enabled) }
                        }
                    }
                }
                TableColumn("Version") { a in Text(a.versionName.isEmpty ? a.versionCode : "\(a.versionName) (\(a.versionCode))") }.width(120)
                TableColumn("") { a in
                    HStack {
                        Button("action.open") { run { try $0.launchApp(serial: $1, package: a.package) } }
                        Button("action.backup") { backup(a) }
                        // DroidDeck itself can't be removed from here: that would wipe every pairing.
                        if !a.system && a.package != "za.co.hbit.droiddeck" { Button("action.uninstall", role: .destructive) { confirm = a } }
                    }
                    .buttonStyle(.borderless)
                }
                .width(260)
            }
        }
        .task(id: model.selectedDevice?.serial) { load() }
        .confirmationDialog("Uninstall \(confirm.map { $0.label.isEmpty ? $0.package : $0.label } ?? "")?", isPresented: Binding(get: { confirm != nil }, set: { if !$0 { confirm = nil } })) {
            Button("action.uninstall", role: .destructive) {
                if let a = confirm { run({ try $0.uninstallApp(serial: $1, package: a.package) }) { load() } }
            }
        } message: {
            Text("\(confirm?.package ?? "") is removed for the phone's main user only, together with its data.")
        }
    }

    func run(_ f: @escaping @Sendable (DroidDeck, String) throws -> Void, done: (@MainActor () -> Void)? = nil) {
        guard let s = model.selectedDevice?.serial else { return }
        model.run("Apps", { try f($0, s) }) { _ in done?() }
    }

    func load() {
        guard let s = model.selectedDevice?.serial else { apps = []; return }
        let sys = system
        model.run("Apps", { try $0.listApps(serial: s, includeSystem: sys) }) { apps = $0 }
    }

    func backup(_ a: AppInfo) {
        guard let s = model.selectedDevice?.serial else { return }
        let p = NSOpenPanel()
        p.canChooseDirectories = true
        p.canChooseFiles = false
        p.canCreateDirectories = true
        guard p.runModal() == .OK, let dir = p.url?.path else { return }
        model.run("Backup", { try $0.backupApp(serial: s, package: a.package, destDir: dir) }) { path in
            NSWorkspace.shared.selectFile(path, inFileViewerRootedAtPath: "")
        }
    }
}

// MARK: - Transfers

struct TransfersView: View {
    @EnvironmentObject var model: AppModel
    @State private var log: [TransferLogEntry] = []
    @State private var logQuery = ""

    var shownLog: [TransferLogEntry] {
        let q = logQuery.trimmingCharacters(in: .whitespaces).lowercased()
        if q.isEmpty { return log }
        return log.filter { "\($0.localPath) \($0.remotePath) \($0.status) \($0.error) \($0.device)".lowercased().contains(q) }
    }

    var active: [TransferInfo] { model.transfers.values.sorted { $0.id > $1.id } }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Queue").font(.headline)
                Spacer()
                Button("action.clear") {
                    model.core?.clearFinishedTransfers()
                    model.transfers = model.transfers.filter { $0.value.state == .queued || $0.value.state == .running }
                }
            }
            .padding(8)
            List(active) { t in
                HStack {
                    Image(systemName: t.direction == .push ? "arrow.up.circle" : "arrow.down.circle")
                    VStack(alignment: .leading) {
                        Text(t.name).lineLimit(1)
                        if t.state == .running || t.state == .queued {
                            ProgressView(value: t.totalBytes > 0 ? Double(t.doneBytes) / Double(t.totalBytes) : 0)
                        }
                        Text(status(t)).font(.caption).foregroundStyle(t.state == .failed ? .red : .secondary)
                    }
                    Spacer()
                    if t.state == .running || t.state == .queued {
                        Button("action.cancel") { model.core?.cancelTransfer(id: t.id) }
                    }
                    if t.state == .failed || t.state == .cancelled {
                        Button("action.retry") { _ = model.core?.retryTransfer(id: t.id) }
                    }
                    if t.direction == .pull && (t.state == .done || t.filesDone > 0) {
                        Button { NSWorkspace.shared.selectFile(t.localPath, inFileViewerRootedAtPath: "") } label: { Image(systemName: "magnifyingglass") }
                            .help(Text("action.show_in_folder"))
                    }
                }
            }
            .frame(minHeight: 160)
            Divider()
            HStack {
                Text("Activity log").font(.headline)
                Spacer()
                TextField("label.search_log", text: $logQuery).textFieldStyle(.roundedBorder).frame(width: 200)
                Button("action.refresh") { log = model.core?.transferLog(limit: 500) ?? [] }
                Button("action.clear_log") { model.core?.clearTransferLog(); log = [] }
            }.padding(8)
            Table(shownLog) {
                TableColumn("Time") { e in Text(formatDate(e.ts)) }.width(140)
                TableColumn("") { e in Text(e.direction) }.width(60)
                TableColumn("Local") { e in Text(e.localPath).lineLimit(1).truncationMode(.head) }
                TableColumn("Phone") { e in Text(e.remotePath).lineLimit(1).truncationMode(.head) }
                TableColumn("col.size") { e in Text(formatBytes(e.bytes)) }.width(80)
                TableColumn("Status") { e in Text(e.error.isEmpty ? e.status : "\(e.status): \(e.error)").foregroundStyle(e.status == "failed" ? .red : .primary) }
            }
        }
        .onAppear { log = model.core?.transferLog(limit: 500) ?? [] }
    }

    func status(_ t: TransferInfo) -> String {
        let files = t.filesTotal > 1 ? " · \(t.filesDone)/\(t.filesTotal) files" : ""
        let skipped = t.filesSkipped > 0 ? " · \(t.filesSkipped) \(String(localized: "label.skipped"))" : ""
        switch t.state {
        case .queued: return "Queued"
        case .running:
            let eta = t.etaSecs > 0 ? " · \(formatDuration(t.etaSecs)) \(String(localized: "label.left"))" : ""
            let cur = t.currentFile.isEmpty || t.filesTotal <= 1 ? "" : " · \(t.currentFile)"
            return "\(formatBytes(t.doneBytes)) of \(formatBytes(t.totalBytes)) · \(formatBytes(t.bytesPerSec))/s\(eta)\(files)\(cur)"
        case .done:
            // PH5: nothing copied because everything was already there.
            if t.filesDone == 0 && t.filesSkipped > 0 { return "Already there · \(t.filesSkipped) \(String(localized: "label.skipped"))" }
            return "Done · \(formatBytes(t.doneBytes))\(files)\(skipped)"
        case .failed: return "Failed: \(t.error)"
        case .cancelled: return "Cancelled"
        }
    }
}

extension TransferLogEntry: Identifiable {}

func formatDuration(_ secs: UInt64) -> String {
    if secs < 60 { return "\(secs) s" }
    if secs < 3600 { return "\(secs / 60) min" }
    return "\(secs / 3600) h \((secs % 3600) / 60) min"
}

// MARK: - Folder sync

extension SyncDirection {
    var label: String {
        switch self {
        case .phoneToDesktop: return "Phone → Mac (import)"
        case .desktopToPhone: return "Mac → Phone"
        case .twoWay: return "Two-way"
        }
    }
}

extension SyncActionKind {
    var label: String {
        switch self {
        case .copyToPhone: return "Copy to phone"
        case .copyToDesktop: return "Copy to Mac"
        case .deleteOnPhone: return "Delete on phone"
        case .deleteOnDesktop: return "Delete on Mac"
        case .conflict: return "Conflict (keep both)"
        }
    }
}

struct SyncView: View {
    @EnvironmentObject var model: AppModel
    @State private var pairs: [SyncPairInfo] = []
    @State private var adding = false
    @State private var newLocal = ""
    @State private var newRemote = "/storage/emulated/0/DCIM/Camera"
    @State private var newDir: SyncDirection = .phoneToDesktop
    @State private var newAuto = true
    @State private var review: (Int64, [SyncAction])? = nil
    @State private var approved = Set<String>()
    @State private var applying = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("tab.sync").font(.headline)
                Spacer()
                Button("Add…") { adding = true }
            }.padding(8)
            List(pairs) { p in
                HStack {
                    VStack(alignment: .leading) {
                        Text("\(p.localDir)  ⇄  \(p.remoteDir)").lineLimit(1).truncationMode(.middle)
                        Text("\(model.name(for: p.device)) · \(p.direction.label)\(p.autoRun ? " · auto every 5 min" : "")").font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("action.plan") { plan(p) }
                    Button { try? model.core?.removeSyncPair(id: p.id); reload() } label: { Image(systemName: "trash") }.buttonStyle(.borderless)
                }
            }
            if let (id, actions) = review {
                Divider()
                VStack(alignment: .leading) {
                    HStack {
                        Text("\(actions.count) change(s)").font(.headline)
                        Text("label.review_deletes").font(.caption).foregroundStyle(.orange)
                        Spacer()
                        Button("action.select_all") { approved = Set(actions.map(\.relPath)) }
                        Button("action.select_none") { approved = [] }
                        Button("action.cancel") { review = nil }
                        if applying { ProgressView().controlSize(.small) }
                        Button("action.apply") { apply(id, actions) }.buttonStyle(.borderedProminent).disabled(applying)
                    }
                    List(actions, id: \.relPath) { a in
                        Toggle(isOn: Binding(get: { approved.contains(a.relPath) }, set: { v in if v { approved.insert(a.relPath) } else { approved.remove(a.relPath) } })) {
                            HStack {
                                Text(a.kind.label).foregroundStyle(a.needsReview ? .orange : .primary).frame(width: 150, alignment: .leading)
                                Text(a.relPath).lineLimit(1).truncationMode(.middle)
                                Spacer()
                                if a.size > 0 { Text(formatBytes(a.size)).foregroundStyle(.secondary) }
                            }
                        }
                    }
                    .frame(minHeight: 200)
                }
                .padding(8)
            }
        }
        .onAppear { reload() }
        .sheet(isPresented: $adding) { addSheet }
    }

    var addSheet: some View {
        Form {
            HStack {
                TextField("Mac folder", text: $newLocal)
                Button("Choose…") {
                    let p = NSOpenPanel()
                    p.canChooseDirectories = true
                    p.canChooseFiles = false
                    p.canCreateDirectories = true
                    if p.runModal() == .OK { newLocal = p.url?.path ?? "" }
                }
            }
            TextField("Phone folder", text: $newRemote)
            Picker("Direction", selection: $newDir) {
                ForEach([SyncDirection.phoneToDesktop, .desktopToPhone, .twoWay], id: \.self) { Text($0.label).tag($0) }
            }
            Toggle("Run automatically (no deletes without review)", isOn: $newAuto)
            HStack {
                Spacer()
                Button("action.cancel") { adding = false }
                Button("OK") {
                    guard let s = model.selectedDevice?.serial, !newLocal.isEmpty else { return }
                    _ = try? model.core?.addSyncPair(serial: s, localDir: newLocal, remoteDir: newRemote, direction: newDir, autoRun: newAuto)
                    adding = false
                    reload()
                }.keyboardShortcut(.defaultAction)
            }
        }
        .padding()
        .frame(width: 520)
    }

    func reload() { pairs = model.core?.syncPairs() ?? [] }

    func plan(_ p: SyncPairInfo) {
        model.run("Sync", { try $0.planSync(id: p.id) }) { actions in
            review = (p.id, actions)
            approved = Set(actions.filter { !$0.needsReview }.map(\.relPath))
            if actions.isEmpty { model.flash("Already in sync") }
        }
    }

    func apply(_ id: Int64, _ actions: [SyncAction]) {
        let chosen = actions.filter { approved.contains($0.relPath) }
        applying = true
        model.run("Sync", { core in Result { try core.applySync(id: id, actions: chosen) } }) { r in
            applying = false
            switch r {
            case .success(let errors):
                review = nil
                model.flash(errors.isEmpty ? "Sync done (\(chosen.count) changes)" : "Sync finished with \(errors.count) error(s): \(errors.first ?? "")")
            case .failure(let e):
                model.flash("Sync: \(AppModel.describe(e))")
            }
        }
    }
}

// MARK: - Contacts

struct ContactsView: View {
    @EnvironmentObject var model: AppModel
    @State private var contacts: [ContactInfo] = []
    @State private var query = ""
    @State private var loading = false

    var filtered: [ContactInfo] {
        query.isEmpty ? contacts : contacts.filter { $0.name.localizedCaseInsensitiveContains(query) || $0.phones.joined().contains(query) }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                TextField("label.search", text: $query).textFieldStyle(.roundedBorder).frame(width: 260)
                Spacer()
                Button("Load from phone") { load() }
                Button("action.export") { export() }
            }.padding(8)
            Table(filtered) {
                TableColumn("col.name") { c in Text(c.name) }
                TableColumn("Phone") { c in Text(c.phones.joined(separator: ", ")).textSelection(.enabled) }
                TableColumn("Email") { c in Text(c.emails.joined(separator: ", ")).textSelection(.enabled) }
                TableColumn("Organisation") { c in Text(c.organization) }
            }
            .overlay {
                if loading { ProgressView() }
                else if contacts.isEmpty { Text("Contacts come from the companion app (Contacts permission).").foregroundStyle(.secondary) }
            }
        }
    }

    func load() {
        guard let s = model.selectedDevice?.serial else { return }
        loading = true
        model.run("Contacts", { try $0.contacts(serial: s) }) { c in
            contacts = c.sorted { $0.name < $1.name }
            loading = false
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 60) { loading = false }
    }

    func export() {
        guard let s = model.selectedDevice?.serial else { return }
        let p = NSSavePanel()
        p.nameFieldStringValue = "Contacts.vcf"
        p.allowedContentTypes = [UTType(filenameExtension: "vcf") ?? .data]
        guard p.runModal() == .OK, let url = p.url else { return }
        model.run("Export", { try $0.exportContacts(serial: s, destPath: url.path) }) { n in model.flash("Exported \(n) contacts") }
    }
}
