import SwiftUI
import UniformTypeIdentifiers

struct FilesView: View {
    @EnvironmentObject var model: AppModel
    @State private var volumes: [StorageVolume] = []
    @State private var path: String = "/storage/emulated/0"
    @State private var entries: [FileEntry] = []
    @State private var selection = Set<String>()
    @State private var loading = false
    @State private var error: String?
    @State private var renaming: FileEntry?
    @State private var newName = ""
    @State private var confirmDelete = false
    @State private var dropTargeted = false
    @State private var loadedSerial: String?

    var serial: String? { model.selectedDevice?.serial }

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            Divider()
            if let error {
                Text(error).foregroundStyle(.red).padding(8)
            }
            Table(of: FileEntry.self, selection: $selection) {
                TableColumn("col.name") { e in
                    Label(e.name, systemImage: e.isDir ? "folder.fill" : icon(for: e.name))
                        .foregroundStyle(e.isDir ? Color.accentColor : .primary)
                }
                TableColumn("col.size") { e in Text(e.isDir ? "—" : formatBytes(e.size)).monospacedDigit() }
                    .width(90)
                TableColumn("col.modified") { e in Text(formatDate(e.mtime)) }
                    .width(160)
            } rows: {
                ForEach(entries) { e in
                    // Drag a row to Finder or the desktop: the file is pulled from the phone on drop.
                    TableRow(e).itemProvider { dragProvider(e) }
                }
            }
            .contextMenu(forSelectionType: String.self) { ids in
                contextMenu(ids)
            } primaryAction: { ids in
                open(ids)
            }
            .overlay { if loading { ProgressView() } }
            .overlay {
                if dropTargeted {
                    RoundedRectangle(cornerRadius: 8).stroke(Color.accentColor, lineWidth: 2).padding(4).allowsHitTesting(false)
                }
            }
            .onDrop(of: [.fileURL], isTargeted: $dropTargeted) { providers in
                upload(providers)
                return true
            }
        }
        .task(id: model.selectedDevice?.serial) { await reloadVolumes() }
        .sheet(item: $renaming) { e in
            VStack(alignment: .leading) {
                Text("action.rename").font(.headline)
                TextField("col.name", text: $newName).frame(width: 320)
                HStack {
                    Spacer()
                    Button("action.cancel") { renaming = nil }
                    Button("OK") {
                        let to = (e.path as NSString).deletingLastPathComponent + "/" + newName
                        act("Rename") { try $0.rename(serial: $1, from: e.path, to: to) }
                        renaming = nil
                    }.keyboardShortcut(.defaultAction)
                }
            }.padding()
        }
        .confirmationDialog("msg.confirm_delete", isPresented: $confirmDelete) {
            Button("action.delete", role: .destructive) {
                let paths = Array(selection)
                act("Delete") { core, s in for p in paths { try core.delete(serial: s, path: p) } }
            }
        } message: {
            Text("\(selection.count) item(s)")
        }
    }

    var toolbar: some View {
        HStack(spacing: 8) {
            Picker("", selection: Binding(get: { volumes.first(where: { path.hasPrefix($0.path) })?.path ?? path }, set: { path = $0; reload() })) {
                ForEach(volumes, id: \.path) { v in Text(v.label).tag(v.path) }
            }
            .frame(width: 200)
            Button { goUp() } label: { Image(systemName: "chevron.up") }.disabled(isRoot)
            Text(displayPath).font(.callout.monospaced()).lineLimit(1).truncationMode(.head)
            Spacer()
            Button { reload() } label: { Image(systemName: "arrow.clockwise") }.help(Text("action.refresh"))
            Button { newFolder() } label: { Image(systemName: "folder.badge.plus") }.help(Text("action.new_folder"))
            Button { pickUpload() } label: { Image(systemName: "square.and.arrow.up") }.help(Text("action.upload"))
            Button { download(Array(selection)) } label: { Image(systemName: "square.and.arrow.down") }
                .help(Text("action.download")).disabled(selection.isEmpty)
            Button { model.openInFinder() } label: { Image(systemName: "externaldrive.connected.to.line.below") }.help(Text("action.open_files"))
        }
        .buttonStyle(.borderless)
        .padding(8)
    }

    var isRoot: Bool { volumes.contains { $0.path == path } || path == "/" }

    var displayPath: String {
        if let v = volumes.first(where: { path.hasPrefix($0.path) }) {
            return v.label + String(path.dropFirst(v.path.count))
        }
        return path
    }

    func icon(for name: String) -> String {
        let ext = (name as NSString).pathExtension.lowercased()
        switch ext {
        case "jpg", "jpeg", "png", "heic", "webp", "gif": return "photo"
        case "mp4", "mov", "mkv": return "film"
        case "mp3", "m4a", "flac", "wav", "ogg": return "music.note"
        case "pdf": return "doc.richtext"
        case "apk": return "shippingbox"
        case "zip", "7z", "rar": return "doc.zipper"
        default: return "doc"
        }
    }

    func reloadVolumes() async {
        guard let core = model.core, let s = serial else { entries = []; volumes = []; return }
        let vols = await Task.detached { core.volumes(serial: s) }.value
        volumes = vols
        if loadedSerial != s || !vols.contains(where: { path.hasPrefix($0.path) }) {
            path = vols.first?.path ?? "/"
            loadedSerial = s
        }
        reload()
    }

    func reload() {
        guard let core = model.core, let s = serial else { return }
        loading = true
        let p = path
        DispatchQueue.global(qos: .userInitiated).async {
            let r = Result { try core.listDir(serial: s, path: p) }
            DispatchQueue.main.async {
                loading = false
                switch r {
                case .success(let list):
                    entries = list.filter { !$0.name.hasPrefix(".") || UserDefaults.standard.bool(forKey: "showHidden") }
                    error = nil
                case .failure(let e):
                    error = AppModel.describe(e)
                }
                selection.removeAll()
            }
        }
    }

    func goUp() {
        path = (path as NSString).deletingLastPathComponent
        reload()
    }

    func act(_ what: String, _ f: @escaping @Sendable (DroidDeck, String) throws -> Void) {
        guard let s = serial else { return }
        model.run(what, { try f($0, s) }) { _ in reload() }
    }

    func open(_ ids: Set<String>) {
        guard let id = ids.first, let e = entries.first(where: { $0.path == id }) else { return }
        if e.isDir {
            path = e.path
            reload()
        } else {
            edit(e)
        }
    }

    /// Edit in place: pull to a temp copy, open it, push back on every save.
    func edit(_ e: FileEntry) {
        guard let s = serial else { return }
        model.run("Edit", { try $0.editInPlace(serial: s, remotePath: e.path) }) { local in
            NSWorkspace.shared.open(URL(fileURLWithPath: local))
            model.flash("Editing \(e.name) — saves go back to the phone")
        }
    }

    @ViewBuilder func contextMenu(_ ids: Set<String>) -> some View {
        if ids.count == 1, let e = entries.first(where: { ids.contains($0.path) }) {
            Button("action.open") { open(ids) }
            if !e.isDir { Button("action.edit") { edit(e) } }
            Button("action.rename") { newName = e.name; renaming = e }
            Button("action.duplicate") { act("Duplicate") { _ = try $0.duplicate(serial: $1, path: e.path) } }
            if e.name.lowercased().hasSuffix(".apk") {
                Button("action.install_apk") {
                    guard let s = serial else { return }
                    let tmp = FileManager.default.temporaryDirectory.path
                    model.run("Install", { core in
                        let id = try core.pull(serial: s, remotePath: e.path, localDir: tmp)
                        while let t = core.transfers().first(where: { $0.id == id }), t.state == .queued || t.state == .running { Thread.sleep(forTimeInterval: 0.2) }
                        return try core.installApk(serial: s, apkPath: tmp + "/" + e.name)
                    }) { _ in model.flash(String(localized: "msg.installed")) }
                }
            }
        }
        if !ids.isEmpty {
            Button("action.download") { download(Array(ids)) }
            Divider()
            Button("action.delete", role: .destructive) { selection = ids; confirmDelete = true }
        }
    }

    func newFolder() {
        var name = "New folder"
        var i = 2
        while entries.contains(where: { $0.name == name }) { name = "New folder \(i)"; i += 1 }
        let p = path + "/" + name
        act("New folder") { try $0.mkdir(serial: $1, path: p) }
    }

    func download(_ paths: [String]) {
        guard let s = serial, !paths.isEmpty else { return }
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.prompt = String(localized: "action.download")
        panel.directoryURL = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
        guard panel.runModal() == .OK, let dir = panel.url?.path else { return }
        model.run("Copy", { core in for p in paths { _ = try core.pull(serial: s, remotePath: p, localDir: dir) } }) { _ in
            model.section = .transfers
        }
    }

    /// Lazy file promise for drag-out. Finder asks for the file when it is dropped;
    /// we pull it (or the whole folder) into a temp folder and hand that over.
    func dragProvider(_ e: FileEntry) -> NSItemProvider? {
        guard let core = model.core, let s = serial else { return nil }
        let p = NSItemProvider()
        p.suggestedName = e.name
        let type: UTType = e.isDir ? .folder : (UTType(filenameExtension: (e.name as NSString).pathExtension) ?? .data)
        let path = e.path, name = e.name, size = Int64(max(e.size, 1))
        p.registerFileRepresentation(forTypeIdentifier: type.identifier, fileOptions: [], visibility: .all) { completion in
            let progress = Progress(totalUnitCount: size)
            let dir = FileManager.default.temporaryDirectory.appendingPathComponent("DroidDeckDrag/\(UUID().uuidString)")
            DispatchQueue.global(qos: .userInitiated).async {
                do {
                    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                    let id = try core.pull(serial: s, remotePath: path, localDir: dir.path)
                    while true {
                        guard let t = core.transfers().first(where: { $0.id == id }) else { break }
                        progress.completedUnitCount = Int64(t.doneBytes)
                        if t.state == .done { break }
                        if t.state == .failed || t.state == .cancelled {
                            throw CoreError.Device(msg: t.error.isEmpty ? "copy failed" : t.error)
                        }
                        Thread.sleep(forTimeInterval: 0.1)
                    }
                    completion(dir.appendingPathComponent(name), false, nil)
                } catch {
                    completion(nil, false, error)
                }
            }
            return progress
        }
        return p
    }

    func pickUpload() {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = true
        guard panel.runModal() == .OK else { return }
        pushURLs(panel.urls)
    }

    func upload(_ providers: [NSItemProvider]) {
        for p in providers {
            _ = p.loadObject(ofClass: URL.self) { url, _ in
                if let url { DispatchQueue.main.async { pushURLs([url]) } }
            }
        }
    }

    func pushURLs(_ urls: [URL]) {
        guard let s = serial else { return }
        let dir = path
        model.run("Copy", { core in for u in urls { _ = try core.push(serial: s, localPath: u.path, remoteDir: dir) } }) { _ in
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { reload() }
        }
    }
}
