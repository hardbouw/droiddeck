import SwiftUI
import UniformTypeIdentifiers
import QuickLook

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
    /// Filter-as-you-type on the folder shown; Return searches the phone (FM2).
    @State private var filter = ""
    /// Phone search results (nil = browsing a folder).
    @State private var results: [FileEntry]?
    @State private var searching = false
    @State private var searchToken = 0
    @AppStorage("filesThorough") private var thorough = false
    @AppStorage("showHidden") private var showHidden = false
    @AppStorage("filesFoldersFirst") private var foldersFirst = true
    @AppStorage("filesSortKey") private var sortKey = "name"
    @AppStorage("filesSortAscending") private var sortAscending = true
    @State private var sortOrder: [KeyPathComparator<FileEntry>] = []
    /// Back / forward history (FM9).
    @State private var back: [String] = []
    @State private var forward: [String] = []
    /// Typing a path into the path bar (FM9).
    @State private var editingPath = false
    @State private var pathText = ""
    /// Cut or copied phone items, pasted into another phone folder (FM5).
    @State private var phoneClip: (paths: [String], cut: Bool)?
    /// Files being fetched to open, by transfer id (FM7).
    @State private var pendingOpen: [UInt64: String] = [:]
    /// Files being fetched for Quick Look, by transfer id.
    @State private var pendingLook: [UInt64: String] = [:]
    @State private var previewURL: URL?

    /// Rows shown: the folder (filtered, hidden files per the toggle) or the
    /// search results, in the chosen order (FM1).
    var shown: [FileEntry] {
        var v = results ?? entries
        if !showHidden { v = v.filter { !$0.name.hasPrefix(".") } }
        if results == nil, !filter.isEmpty { v = v.filter { $0.name.localizedCaseInsensitiveContains(filter) } }
        v.sort(using: sortOrder.isEmpty ? [comparator(for: "name", ascending: true)] : sortOrder)
        if foldersFirst {
            v = v.filter(\.isDir) + v.filter { !$0.isDir }
        }
        return v
    }

    func comparator(for key: String, ascending: Bool) -> KeyPathComparator<FileEntry> {
        let order: SortOrder = ascending ? .forward : .reverse
        switch key {
        case "size": return KeyPathComparator(\FileEntry.size, order: order)
        case "modified": return KeyPathComparator(\FileEntry.mtime, order: order)
        case "kind": return KeyPathComparator(\FileEntry.kind, comparator: .localizedStandard, order: order)
        case "folder": return KeyPathComparator(\FileEntry.folder, comparator: .localizedStandard, order: order)
        default: return KeyPathComparator(\FileEntry.name, comparator: .localizedStandard, order: order)
        }
    }

    func sortKeyName(_ c: KeyPathComparator<FileEntry>) -> String {
        switch c.keyPath {
        case \FileEntry.size: return "size"
        case \FileEntry.mtime: return "modified"
        case \FileEntry.kind: return "kind"
        case \FileEntry.folder: return "folder"
        default: return "name"
        }
    }

    var serial: String? { model.selectedDevice?.serial }

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            Divider()
            if let error {
                Text(error).foregroundStyle(.red).padding(8)
            }
            editBanner
            if results != nil {
                HStack {
                    Text(searching ? L("files.searching", filter) : "\(L("label.search_results")): " + L("files.results_for", "\(results?.count ?? 0)", filter, displayPath))
                        .font(.callout)
                    if searching { ProgressView().controlSize(.small) }
                    Spacer()
                    Button("action.cancel") { closeSearch() }.buttonStyle(.borderless)
                }
                .padding(.horizontal, 10).padding(.vertical, 4)
                .background(.quaternary.opacity(0.4))
            }
            table
            statusLine
        }
        .task(id: model.selectedDevice?.serial) { await reloadVolumes() }
        .onAppear {
            if sortOrder.isEmpty { sortOrder = [comparator(for: sortKey, ascending: sortAscending)] }
        }
        .onChange(of: model.transfers) { old, new in
            // Reload when a copy into this folder finishes (FM11).
            let finished = new.values.contains { t in
                t.state == .done && old[t.id]?.state != .done && t.direction == .push && FilesView.parent(t.remotePath) == path
            }
            if finished { reload() }
            // Open or Quick Look files whose copy just arrived (FM7).
            for (id, local) in pendingOpen {
                guard let t = new[id], t.state != .queued, t.state != .running else { continue }
                pendingOpen[id] = nil
                if t.state == .done { model.openLocal(URL(fileURLWithPath: local)) }
            }
            for (id, local) in pendingLook {
                guard let t = new[id], t.state != .queued, t.state != .running else { continue }
                pendingLook[id] = nil
                if t.state == .done { previewURL = URL(fileURLWithPath: local) }
            }
        }
        .onChange(of: sortOrder) { _, o in
            // Remember the order (FM1).
            if let c = o.first { sortKey = sortKeyName(c); sortAscending = c.order == .forward }
        }
        .sheet(item: $renaming) { e in
            VStack(alignment: .leading) {
                Text("action.rename").font(.headline)
                TextField("col.name", text: $newName).frame(width: 320)
                HStack {
                    Spacer()
                    Button("action.cancel") { renaming = nil }
                    Button("OK") {
                        let to = (e.path as NSString).deletingLastPathComponent + "/" + newName
                        act(L("action.rename")) { try $0.rename(serial: $1, from: e.path, to: to) }
                        renaming = nil
                    }.keyboardShortcut(.defaultAction)
                }
            }.padding()
        }
        .confirmationDialog("msg.confirm_delete", isPresented: $confirmDelete) {
            Button("action.delete", role: .destructive) {
                let paths = Array(selection)
                act(L("action.delete")) { core, s in for p in paths { try core.delete(serial: s, path: p) } }
            }
        } message: {
            Text(L("files.n_items", "\(selection.count)"))
        }
    }

    var table: some View {
    Table(of: FileEntry.self, selection: $selection, sortOrder: $sortOrder) {
        TableColumn("col.name", value: \FileEntry.name, comparator: .localizedStandard) { e in
            Label(e.name, systemImage: e.isDir ? "folder.fill" : icon(for: e.name))
                .foregroundStyle(e.isDir ? Color.accentColor : .primary)
        }
        TableColumn("col.size", value: \FileEntry.size) { e in Text(e.isDir ? "—" : formatBytes(e.size)).monospacedDigit() }
            .width(90)
        TableColumn("col.modified", value: \FileEntry.mtime) { e in Text(formatDate(e.mtime)) }
            .width(160)
        TableColumn("col.kind", value: \FileEntry.kind, comparator: .localizedStandard) { e in Text(e.isDir ? L("col.folder") : e.kind.uppercased()).foregroundStyle(.secondary) }
            .width(70)
        if results != nil {
            TableColumn("col.folder", value: \FileEntry.folder, comparator: .localizedStandard) { e in
                Text(relative(e.folder)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.head)
            }
            .width(min: 80, ideal: 220)
        }
    } rows: {
        ForEach(shown) { e in
            // Drag a row to Finder or the desktop: the file is pulled from the phone on drop.
            if e.isDir {
                // Drops on a folder row go into that folder (FM6).
                TableRow(e).itemProvider { dragProvider(e) }
                    .dropDestination(for: URL.self) { urls in dropOn(e.path, urls) }
            } else {
                TableRow(e).itemProvider { dragProvider(e) }
            }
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
    .onDeleteCommand { if !selection.isEmpty { confirmDelete = true } }
    .onKeyPress(.space) {
        // Quick Look the selected file (FM7).
        guard selection.count == 1, let e = shown.first(where: { selection.contains($0.path) }), !e.isDir else { return .ignored }
        quickLook(e)
        return .handled
    }
    .quickLookPreview($previewURL)
    }

    var toolbar: some View {
        HStack(spacing: 8) {
            Picker("", selection: Binding(get: { volumes.first(where: { path.hasPrefix($0.path) })?.path ?? path }, set: { path = $0; reload() })) {
                ForEach(volumes, id: \.path) { v in Text(v.label).tag(v.path) }
            }
            .frame(width: 200)
            Button { goBack() } label: { Image(systemName: "chevron.left") }
                .disabled(back.isEmpty).keyboardShortcut("[", modifiers: .command)
            Button { goForward() } label: { Image(systemName: "chevron.right") }
                .disabled(forward.isEmpty).keyboardShortcut("]", modifiers: .command)
            Button { goUp() } label: { Image(systemName: "chevron.up") }
                .disabled(isRoot).keyboardShortcut(.upArrow, modifiers: .command)
            pathBar
            Spacer()
            TextField("label.filter", text: $filter)
                .textFieldStyle(.roundedBorder)
                .frame(width: 200)
                .onSubmit { searchPhone() }
                .onChange(of: filter) { _, q in if q.isEmpty { closeSearch() } }
                .help(Text("files.filter_help"))
            Button { searchPhone() } label: { Image(systemName: "magnifyingglass") }
                .help(Text("action.search_phone")).disabled(filter.trimmingCharacters(in: .whitespaces).isEmpty)
            Menu {
                Toggle("label.thorough", isOn: $thorough)
                Toggle("label.show_hidden", isOn: $showHidden)
                Toggle("label.folders_first", isOn: $foldersFirst)
            } label: { Image(systemName: "line.3.horizontal.decrease.circle") }
                .menuStyle(.borderlessButton).frame(width: 34)
            Button { reload() } label: { Image(systemName: "arrow.clockwise") }.help(Text("action.refresh"))
            Button { newFolder() } label: { Image(systemName: "folder.badge.plus") }.help(Text("action.new_folder"))
                .keyboardShortcut("n", modifiers: [.command, .shift])
            if let clip = phoneClip {
                Button { paste(into: path) } label: { Image(systemName: "doc.on.clipboard") }
                    .help("\(String(localized: "action.paste")) (\(clip.paths.count))")
            }
            Button { pickUpload() } label: { Image(systemName: "square.and.arrow.up") }.help(Text("action.upload"))
            Button { download(Array(selection)) } label: { Image(systemName: "square.and.arrow.down") }
                .help(Text("action.download")).disabled(selection.isEmpty)
            Button { model.openInFinder() } label: { Image(systemName: "externaldrive.connected.to.line.below") }.help(Text("action.open_files"))
        }
        .buttonStyle(.borderless)
        .padding(8)
    }

    var isRoot: Bool { volumes.contains { $0.path == path } || path == "/" }

    /// A folder path as shown to the user ("Internal storage/DCIM/Camera").
    func relative(_ p: String) -> String {
        if let v = volumes.first(where: { p.hasPrefix($0.path) }) { return v.label + String(p.dropFirst(v.path.count)) }
        return p
    }

    /// Search this folder and everything below it on the phone.
    func searchPhone() {
        let q = filter.trimmingCharacters(in: .whitespaces)
        guard !q.isEmpty, let core = model.core, let s = serial else { return }
        searchToken += 1
        let token = searchToken, root = path, deep = thorough
        searching = true
        results = []
        selection.removeAll()
        DispatchQueue.global(qos: .userInitiated).async {
            let r = Result { try core.searchFiles(serial: s, root: root, query: q, limit: 2000, thorough: deep) }
            DispatchQueue.main.async {
                guard token == searchToken else { return } // a newer search or Cancel
                searching = false
                switch r {
                case .success(let list): results = list; error = nil
                case .failure(let e): results = nil; error = AppModel.describe(e)
                }
            }
        }
    }

    func closeSearch() {
        searchToken += 1
        searching = false
        results = nil
    }

    func showInFolder(_ e: FileEntry) {
        go(e.folder, select: e.path)
    }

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
        guard s == serial else { return } // another phone was chosen meanwhile
        volumes = vols
        // Keyed by phone, so a USB ↔ Wi-Fi switch keeps the folder (M14).
        let phone = model.selectedKey ?? s
        if loadedSerial != phone || !vols.contains(where: { path.hasPrefix($0.path) }) {
            path = vols.first?.path ?? "/"
            loadedSerial = phone
        }
        reload()
    }

    func reload(select: String? = nil) {
        guard let core = model.core, let s = serial else { return }
        loading = true
        let p = path
        DispatchQueue.global(qos: .userInitiated).async {
            let r = Result { try core.listDir(serial: s, path: p) }
            DispatchQueue.main.async {
                // A slower, older listing must not replace the folder shown now,
                // which New folder and Upload act on (M19).
                guard p == path, s == serial else { return }
                loading = false
                switch r {
                case .success(let list):
                    entries = list
                    error = nil
                case .failure(let e):
                    error = AppModel.describe(e)
                }
                // Keep the selection on a refresh (FM9); select what we came for.
                if let select { selection = [select] } else { selection = selection.filter { p in entries.contains { $0.path == p } } }
            }
        }
    }

    func goUp() {
        let from = path
        go((path as NSString).deletingLastPathComponent, select: from)
    }

    /// Go to a folder, remembering where we were (FM9).
    func go(_ to: String, select: String? = nil) {
        guard to != path else { return }
        back.append(path)
        forward.removeAll()
        closeSearch()
        filter = ""
        path = to
        reload(select: select)
    }

    func goBack() {
        guard let p = back.popLast() else { return }
        forward.append(path)
        let from = path
        path = p
        closeSearch()
        // Coming back up: select the folder we were in.
        let child = from.hasPrefix(p + "/") ? from.dropFirst(p.count + 1).split(separator: "/").first.map { p + "/" + $0 } : nil
        reload(select: child)
    }

    func goForward() {
        guard let p = forward.popLast() else { return }
        back.append(path)
        path = p
        closeSearch()
        reload()
    }

    /// Clickable path segments; click the empty space (or ⌘L) to type a path (FM9).
    @ViewBuilder var pathBar: some View {
        if editingPath {
            TextField("", text: $pathText)
                .textFieldStyle(.roundedBorder)
                .font(.callout.monospaced())
                .frame(minWidth: 220)
                .onSubmit {
                    editingPath = false
                    let t = pathText.trimmingCharacters(in: .whitespaces)
                    if t.hasPrefix("/") { go(t.count > 1 && t.hasSuffix("/") ? String(t.dropLast()) : t) }
                }
                .onExitCommand { editingPath = false }
        } else {
            HStack(spacing: 2) {
                ForEach(Array(crumbs.enumerated()), id: \.offset) { i, c in
                    if i > 0 { Image(systemName: "chevron.compact.right").foregroundStyle(.tertiary) }
                    Button(c.label) { go(c.path) }.buttonStyle(.borderless).lineLimit(1)
                }
                Button { pathText = path; editingPath = true } label: { Image(systemName: "pencil") }
                    .help(Text("files.type_path")).keyboardShortcut("l", modifiers: .command)
            }
            .font(.callout)
        }
    }

    /// (label, path) for each folder from the volume root to here.
    var crumbs: [(label: String, path: String)] {
        guard let v = volumes.first(where: { path == $0.path || path.hasPrefix($0.path + "/") }) else { return [(path, path)] }
        var out = [(v.label, v.path)]
        var cur = v.path
        for part in path.dropFirst(v.path.count).split(separator: "/") {
            cur += "/" + part
            out.append((String(part), cur))
        }
        return out
    }

    func setClip(_ ids: Set<String>, cut: Bool) {
        phoneClip = (Array(ids), cut)
    }

    /// Paste cut or copied phone items into `dir` (FM5).
    func paste(into dir: String) {
        guard let clip = phoneClip, let core = model.core, let s = serial else { return }
        let clashes = (try? core.phoneConflicts(serial: s, paths: clip.paths, destDir: dir)) ?? []
        guard let policy = FilesView.askConflict(clashes) else { return }
        let paths = clip.paths, cut = clip.cut
        model.run(L(cut ? "action.cut" : "action.copy"), { core in
            cut ? try core.moveItems(serial: s, paths: paths, destDir: dir, policy: policy)
                : try core.copyItems(serial: s, paths: paths, destDir: dir, policy: policy)
        }) { _ in
            if cut { phoneClip = nil }
            reload()
        }
    }

    /// Files dropped on a folder row: from Finder they are uploaded into it; rows
    /// dragged from this table are moved into it (FM6).
    func dropOn(_ dir: String, _ urls: [URL]) -> Bool {
        var phone: [String] = []
        var local: [URL] = []
        for u in urls {
            if let p = FilesView.dragged[u.deletingLastPathComponent().path] { phone.append(p) } else { local.append(u) }
        }
        if !phone.isEmpty {
            phoneClip = (phone, true)
            paste(into: dir)
        }
        if !local.isEmpty {
            let saved = path
            path = dir
            pushURLs(local)
            path = saved
        }
        return true
    }

    /// Temp folders of rows dragged out of the table → their phone paths.
    nonisolated(unsafe) static var dragged: [String: String] = [:]

    /// Open: fetch a read-only copy through the queue, then open it (FM7).
    func openFile(_ e: FileEntry) {
        guard let s = serial else { return }
        model.run(L("action.open"), { try $0.openCopy(serial: s, remotePath: e.path) }) { c in
            pendingOpen[c.transferId] = c.localPath
        }
    }

    func quickLook(_ e: FileEntry) {
        guard let s = serial else { return }
        model.run(L("action.quick_look"), { try $0.openCopy(serial: s, remotePath: e.path) }) { c in
            pendingLook[c.transferId] = c.localPath
        }
    }

    /// "N items · X selected (size) · Y free" (FM10).
    var statusLine: some View {
        let sel = shown.filter { selection.contains($0.path) }
        let selSize = sel.filter { !$0.isDir }.reduce(UInt64(0)) { $0 + $1.size }
        let vol = volumes.first { path == $0.path || path.hasPrefix($0.path + "/") }
        var parts = [L("files.n_items", "\(shown.count)")]
        if !sel.isEmpty { parts.append(L("files.n_selected", "\(sel.count)", formatBytes(selSize))) }
        if let vol, vol.totalBytes > 0 { parts.append(L("files.free", formatBytes(vol.freeBytes))) }
        return Text(parts.joined(separator: " · "))
            .font(.caption).foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10).padding(.vertical, 4)
    }

    func act(_ what: String, _ f: @escaping @Sendable (DroidDeck, String) throws -> Void) {
        guard let s = serial else { return }
        model.run(what, { try f($0, s) }) { _ in reload() }
    }

    func open(_ ids: Set<String>) {
        guard let id = ids.first, let e = shown.first(where: { $0.path == id }) else { return }
        if e.isDir {
            go(e.path)
        } else {
            openFile(e)
        }
    }

    /// Edit in place: pull to a temp copy, open it, push back on every save.
    func edit(_ e: FileEntry) {
        guard let s = serial else { return }
        model.run(L("action.edit"), { try $0.editInPlace(serial: s, remotePath: e.path) }) { local in
            model.openLocal(URL(fileURLWithPath: local))
            model.flash(L("files.editing_one", e.name))
        }
    }

    /// Files open for editing in place on this phone; a failed save shows up
    /// here and as a message (M18).
    @ViewBuilder var editBanner: some View {
        let mine = model.editSessions.filter { e in
            guard let d = model.selectedDevice else { return false }
            return e.device == d.serial || d.otherRoutes.contains(e.device) || (!d.phoneId.isEmpty && e.device == d.phoneId)
        }
        if !mine.isEmpty {
            HStack(spacing: 8) {
                Image(systemName: mine.contains { !$0.lastError.isEmpty } ? "exclamationmark.triangle.fill" : "pencil.circle")
                    .foregroundStyle(mine.contains { !$0.lastError.isEmpty } ? Color.orange : Color.accentColor)
                Text(L("files.editing", "\(mine.count)")).font(.callout)
                Menu {
                    ForEach(mine, id: \.localPath) { e in
                        Menu {
                            Text(L("files.saved_times", "\(e.uploads)"))
                            if !e.lastError.isEmpty { Text(e.lastError) }
                            Button("action.open") { NSWorkspace.shared.open(URL(fileURLWithPath: e.localPath)) }
                            Button("action.show_in_finder") { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: e.localPath)]) }
                            Button("action.stop_editing") { model.stopEdit(e) }
                        } label: {
                            Text((e.lastError.isEmpty ? "" : "⚠︎ ") + (e.remotePath as NSString).lastPathComponent)
                        }
                    }
                } label: { Text("files.edit_sessions") }
                    .menuStyle(.borderlessButton).fixedSize()
                Spacer()
            }
            .padding(.horizontal, 10).padding(.vertical, 4)
            .background(.quaternary.opacity(0.4))
        }
    }

    @ViewBuilder func contextMenu(_ ids: Set<String>) -> some View {
        if ids.count == 1, let e = shown.first(where: { ids.contains($0.path) }) {
            Button("action.open") { open(ids) }
            if results != nil { Button("action.show_in_folder") { showInFolder(e) } }
            if !e.isDir { Button("action.edit") { edit(e) } }
            if !e.isDir { Button("action.quick_look") { quickLook(e) } }
            if e.isDir, phoneClip != nil { Button("action.paste_into") { paste(into: e.path) } }
            Button("action.rename") { newName = e.name; renaming = e }
            Button("action.duplicate") { act(L("action.duplicate")) { _ = try $0.duplicate(serial: $1, path: e.path) } }
            if e.name.lowercased().hasSuffix(".apk") {
                Button("action.install_apk") {
                    guard let s = serial else { return }
                    let tmp = FileManager.default.temporaryDirectory.path
                    model.run(L("action.install_apk"), { core in
                        let id = try core.pullMany(serial: s, remotePaths: [e.path], localDir: tmp, policy: .replace)[0]
                        while let t = core.transfers().first(where: { $0.id == id }), t.state == .queued || t.state == .running { Thread.sleep(forTimeInterval: 0.2) }
                        return try core.installApk(serial: s, apkPath: tmp + "/" + e.name)
                    }) { _ in model.flash(String(localized: "msg.installed")) }
                }
            }
        }
        if !ids.isEmpty {
            Button("action.cut") { setClip(ids, cut: true) }
            Button("action.copy") { setClip(ids, cut: false) }
            if phoneClip != nil { Button("action.paste") { paste(into: path) } }
            Divider()
            Button("action.download") { download(Array(ids)) }
            Divider()
            Button("action.delete", role: .destructive) { selection = ids; confirmDelete = true }
        }
    }

    func newFolder() {
        let base = L("action.new_folder")
        var name = base
        var i = 2
        while entries.contains(where: { $0.name == name }) { name = "\(base) \(i)"; i += 1 }
        let p = path + "/" + name
        act(base) { try $0.mkdir(serial: $1, path: p) }
    }

    static func parent(_ p: String) -> String {
        let n = p.hasSuffix("/") ? String(p.dropLast()) : p
        guard let i = n.lastIndex(of: "/"), i != n.startIndex else { return "/" }
        return String(n[..<i])
    }

    /// Ask what to do with items that are already there (FT1). nil = cancel.
    static func askConflict(_ names: [String]) -> ConflictPolicy? {
        if names.isEmpty { return .replace }
        let a = NSAlert()
        a.messageText = String(localized: "msg.conflict")
        let shown = names.prefix(8).joined(separator: "\n")
        a.informativeText = names.count > 8 ? shown + "\n… +\(names.count - 8)" : shown
        a.addButton(withTitle: String(localized: "action.keep_both"))
        a.addButton(withTitle: String(localized: "action.replace"))
        a.addButton(withTitle: String(localized: "action.skip"))
        a.addButton(withTitle: String(localized: "action.cancel"))
        switch a.runModal() {
        case .alertFirstButtonReturn: return .keepBoth
        case .alertSecondButtonReturn: return .replace
        case .alertThirdButtonReturn: return .skip
        default: return nil
        }
    }

    func download(_ paths: [String]) {
        guard let s = serial, let core = model.core, !paths.isEmpty else { return }
        // A default folder from Settings, or ask every time (FT9).
        var dir = UserDefaults.standard.string(forKey: "downloadFolder") ?? ""
        if dir.isEmpty || !FileManager.default.fileExists(atPath: dir) {
            let panel = NSOpenPanel()
            panel.canChooseDirectories = true
            panel.canChooseFiles = false
            panel.canCreateDirectories = true
            panel.prompt = String(localized: "action.download")
            panel.directoryURL = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
            guard panel.runModal() == .OK, let d = panel.url?.path else { return }
            dir = d
        }
        guard let policy = FilesView.askConflict(core.pullConflicts(remotePaths: paths, localDir: dir)) else { return }
        model.run(L("action.download"), { core in try core.pullMany(serial: s, remotePaths: paths, localDir: dir, policy: policy) }) { _ in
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
            FilesView.dragged[dir.path] = path
            DispatchQueue.global(qos: .userInitiated).async {
                do {
                    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                    let id = try core.pull(serial: s, remotePath: path, localDir: dir.path)
                    while true {
                        guard let t = core.transfers().first(where: { $0.id == id }) else { break }
                        progress.completedUnitCount = Int64(t.doneBytes)
                        if t.state == .done { break }
                        if t.state == .failed || t.state == .cancelled {
                            throw CoreError.Device(msg: t.error.isEmpty ? L("msg.copy_failed") : t.error)
                        }
                        Thread.sleep(forTimeInterval: 0.1)
                    }
                    AppModel.quarantine(dir.appendingPathComponent(name).path) // before Finder copies it (M10)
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
        guard let s = serial, !urls.isEmpty else { return }
        let dir = path
        // Names already in this folder (the listing is loaded; shared storage ignores case).
        let here = Set(entries.map { $0.name.lowercased() })
        let clashes = urls.map(\.lastPathComponent).filter { here.contains($0.lowercased()) }
        guard let policy = FilesView.askConflict(clashes) else { return }
        model.run(L("action.upload"), { core in try core.pushMany(serial: s, localPaths: urls.map(\.path), remoteDir: dir, policy: policy) }) { _ in }
    }
}
