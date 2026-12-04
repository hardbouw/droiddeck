import AVKit
import SwiftUI

struct PhotosView: View {
    @EnvironmentObject var model: AppModel
    @State private var items: [PhotoItem] = []
    @State private var selection = Set<String>()
    @State private var album = "All"
    @State private var loading = false
    @State private var error: String?
    /// Index into `shown` of the photo open in the gallery viewer.
    @State private var galleryIndex: Int?
    /// Items already in this phone's import folder (PH9).
    @State private var imported = Set<String>()
    @State private var importFolder: String?

    /// Selected items in the album shown (PH4).
    var selectedShown: [PhotoItem] { shown.filter { selection.contains($0.path) } }

    var albums: [String] { ["All"] + Array(Set(items.map(\.album))).sorted() }
    var shown: [PhotoItem] { album == "All" ? items : items.filter { $0.album == album } }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Picker("", selection: $album) { ForEach(albums, id: \.self) { Text($0 == "All" ? L("photos.all") : $0).tag($0) } }.frame(width: 200)
                Text(L("photos.counts", "\(shown.count)", "\(selectedShown.count)", "\(shown.filter { imported.contains($0.path) }.count)")).foregroundStyle(.secondary)
                Spacer()
                Button("action.refresh") { Task { await load() } }
                Button("action.import") { importItems(selectedShown) }.disabled(selectedShown.isEmpty)
                // Only what isn't on the Mac yet, into the remembered folder (PH9).
                Button("action.import_new") { importItems(shown.filter { !imported.contains($0.path) }, ask: importFolder == nil) }
                    .disabled(shown.isEmpty)
                    .help(importFolder.map { L("photos.into", ($0 as NSString).abbreviatingWithTildeInPath) } ?? "")
                Button("action.import_all") { importItems(shown) }.disabled(shown.isEmpty)
            }
            .padding(8)
            Text("photos.import_info")
                .font(.caption).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 10)
            Divider()
            if let error { Text(error).foregroundStyle(.red).padding() }
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 130), spacing: 8)], spacing: 8) {
                    ForEach(shown) { item in
                        Thumb(item: item, selected: selection.contains(item.path), imported: imported.contains(item.path))
                            .onTapGesture(count: 2) {
                                galleryIndex = shown.firstIndex(where: { $0.path == item.path })
                            }
                            .onTapGesture {
                                if selection.contains(item.path) { selection.remove(item.path) } else { selection.insert(item.path) }
                            }
                    }
                }
                .padding(8)
            }
            .overlay { if loading { ProgressView() } }
        }
        .task(id: model.selectedDevice?.serial) { await load() }
        .overlay {
            if let i = galleryIndex, let serial = model.selectedDevice?.serial, !shown.isEmpty {
                GalleryView(serial: serial, items: shown, index: Binding(get: { min(i, shown.count - 1) }, set: { galleryIndex = $0 }), onClose: { galleryIndex = nil })
                    .transition(.opacity)
            }
        }
        .animation(.easeInOut(duration: 0.15), value: galleryIndex == nil)
    }

    func load() async {
        guard let core = model.core, let s = model.selectedDevice?.serial else { items = []; return }
        loading = true
        defer { loading = false }
        do {
            items = try await Task.detached { try core.photos(serial: s) }.value
            error = nil
            refreshImported()
        } catch {
            self.error = AppModel.describe(error)
        }
    }

    func refreshImported() {
        guard let core = model.core, let s = model.selectedDevice?.serial else { return }
        let list = items
        Task {
            let (flags, folder) = await Task.detached { (core.importedFlags(serial: s, items: list), core.importFolder(serial: s)) }.value
            imported = Set(zip(list, flags).filter(\.1).map(\.0.path))
            importFolder = folder
        }
    }

    /// Import into the remembered folder; `ask` (or none yet) shows the folder picker.
    func importItems(_ list: [PhotoItem], ask: Bool = true) {
        guard let s = model.selectedDevice?.serial, !list.isEmpty else {
            if !list.isEmpty || !ask { model.flash(L("photos.all_here")) }
            return
        }
        var dir = importFolder
        if ask || dir == nil {
            let panel = NSOpenPanel()
            panel.canChooseDirectories = true
            panel.canChooseFiles = false
            panel.canCreateDirectories = true
            panel.directoryURL = importFolder.map { URL(fileURLWithPath: $0) } ?? FileManager.default.urls(for: .picturesDirectory, in: .userDomainMask).first
            panel.prompt = String(localized: "action.import")
            guard panel.runModal() == .OK, let d = panel.url?.path else { return }
            dir = d
        }
        guard let dir else { return }
        let paths = list.map(\.path)
        model.run(L("action.import"), { try $0.importPhotos(serial: s, remotePaths: paths, destDir: dir) }) { ids in
            importFolder = dir
            model.flash(L("photos.importing", "\(ids.count)"))
            model.section = .transfers
        }
    }
}

struct Thumb: View {
    @EnvironmentObject var model: AppModel
    let item: PhotoItem
    let selected: Bool
    var imported = false
    @State private var image: NSImage?

    var body: some View {
        ZStack(alignment: .bottomLeading) {
            Rectangle().fill(.quaternary)
            if let image {
                Image(nsImage: image).resizable().scaledToFill()
            } else {
                Image(systemName: item.isVideo ? "film" : "photo").font(.largeTitle).foregroundStyle(.secondary)
            }
            Text(item.name).font(.caption2).lineLimit(1).padding(3).background(.black.opacity(0.5)).foregroundStyle(.white)
        }
        .frame(width: 130, height: 130)
        .clipped()
        .overlay(RoundedRectangle(cornerRadius: 4).stroke(selected ? Color.accentColor : .clear, lineWidth: 3))
        .overlay(alignment: .topTrailing) {
            if selected { Image(systemName: "checkmark.circle.fill").foregroundStyle(.white, Color.accentColor).padding(4) }
        }
        .overlay(alignment: .bottomTrailing) {
            if imported { Image(systemName: "externaldrive.fill.badge.checkmark").foregroundStyle(.white).shadow(radius: 2).padding(4).help(Text("photos.on_mac")) }
        }
        .task {
            guard let core = model.core, let s = model.selectedDevice?.serial, !item.isVideo else { return }
            if let p = await ThumbQueue.shared.thumbnail(core: core, serial: s, item: item) {
                image = NSImage(contentsOfFile: p)
            }
        }
    }
}

/// Thumbnails load a few at a time on their own queue, so a big album can't
/// tie up Swift's shared threads; ones scrolled away before their turn are
/// skipped (M16).
final class ThumbQueue: @unchecked Sendable {
    static let shared = ThumbQueue()
    private let queue: OperationQueue = {
        let q = OperationQueue()
        q.name = "dd.thumbs"
        q.maxConcurrentOperationCount = 3
        q.qualityOfService = .utility
        return q
    }()

    private final class Flag: @unchecked Sendable {
        private let lock = NSLock()
        private var value = false
        func set() { lock.lock(); value = true; lock.unlock() }
        var isSet: Bool { lock.lock(); defer { lock.unlock() }; return value }
    }

    func thumbnail(core: DroidDeck, serial: String, item: PhotoItem) async -> String? {
        let cancelled = Flag()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { (c: CheckedContinuation<String?, Never>) in
                queue.addOperation {
                    if cancelled.isSet { c.resume(returning: nil); return }
                    c.resume(returning: (try? core.photoThumbnail(serial: serial, item: item)) ?? nil)
                }
            }
        } onCancel: {
            cancelled.set()
        }
    }
}


/// Full-screen-in-window gallery: ← → (or swipe / arrows) to move, Esc to close.
struct GalleryView: View {
    @EnvironmentObject var model: AppModel
    let serial: String
    let items: [PhotoItem]
    @Binding var index: Int
    let onClose: () -> Void
    @State private var paths: [String: String] = [:]
    @State private var loading = false
    @State private var error: String?
    @State private var player: AVPlayer?
    @FocusState private var focused: Bool

    var item: PhotoItem { items[index] }

    var body: some View {
        ZStack {
            Color.black.opacity(0.94).ignoresSafeArea()
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .padding(.vertical, 48)
                .gesture(DragGesture(minimumDistance: 40).onEnded { v in
                    if v.translation.width < -60 { move(1) } else if v.translation.width > 60 { move(-1) }
                })
            HStack {
                navButton("chevron.left", disabled: index == 0) { move(-1) }
                Spacer()
                navButton("chevron.right", disabled: index >= items.count - 1) { move(1) }
            }
            .padding(.horizontal, 12)
            VStack {
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(item.name).font(.headline)
                        Text("\(item.album) · \(formatDate(item.mtime)) · \(formatBytes(item.size)) · " + L("photos.n_of", "\(index + 1)", "\(items.count)"))
                            .font(.caption).foregroundStyle(.white.opacity(0.7))
                    }
                    Spacer()
                    if let p = paths[item.path] {
                        Button { saveCopy(p) } label: { Label("photos.save", systemImage: "square.and.arrow.down") }
                        Button { model.openLocal(URL(fileURLWithPath: p)) } label: { Label("action.open", systemImage: "arrow.up.forward.app") }
                    }
                    Button { onClose() } label: { Image(systemName: "xmark.circle.fill").font(.title2) }
                        .keyboardShortcut(.cancelAction)
                        .help(Text("photos.close"))
                }
                .buttonStyle(.borderless)
                .foregroundStyle(.white)
                .padding(12)
                .background(LinearGradient(colors: [.black.opacity(0.6), .clear], startPoint: .top, endPoint: .bottom))
                Spacer()
            }
        }
        .focusable()
        .focused($focused)
        .focusEffectDisabled()
        .onKeyPress(.leftArrow) { move(-1); return .handled }
        .onKeyPress(.rightArrow) { move(1); return .handled }
        .onKeyPress(.space) { move(1); return .handled }
        .onKeyPress(.escape) { onClose(); return .handled }
        .onAppear { focused = true; load() }
        .onChange(of: index) { _, _ in load() }
        .onDisappear { player?.pause() }
    }

    @ViewBuilder var content: some View {
        if let p = paths[item.path] {
            if item.isVideo {
                VideoPlayer(player: player)
                    .onAppear { startVideo(p) }
                    .id(p)
            } else if let img = NSImage(contentsOfFile: p) {
                Image(nsImage: img).resizable().scaledToFit()
            } else {
                Text("photos.cant_show").foregroundStyle(.white)
            }
        } else if let error {
            Text(error).foregroundStyle(.red)
        } else {
            ProgressView().controlSize(.large).tint(.white)
        }
    }

    func navButton(_ icon: String, disabled: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon).font(.system(size: 28, weight: .semibold)).frame(width: 44, height: 64)
                .background(.white.opacity(0.12), in: RoundedRectangle(cornerRadius: 10))
        }
        .buttonStyle(.plain)
        .foregroundStyle(.white)
        .opacity(disabled ? 0.25 : 1)
        .disabled(disabled)
    }

    func move(_ d: Int) {
        let n = index + d
        guard n >= 0, n < items.count else { return }
        player?.pause()
        player = nil
        index = n
    }

    func load() {
        error = nil
        fetch(index)
        // Prefetch neighbouring photos so moving through the gallery is quick;
        // never videos, which can be gigabytes (PH1).
        for n in [index + 1, index - 1] where n >= 0 && n < items.count && !items[n].isVideo { fetch(n) }
    }

    func fetch(_ i: Int) {
        guard i >= 0, i < items.count, paths[items[i].path] == nil, let core = model.core else { return }
        let it = items[i]
        let s = serial
        let isCurrent = (i == index)
        DispatchQueue.global(qos: isCurrent ? .userInitiated : .utility).async {
            do {
                let p = try core.photoOriginal(serial: s, item: it)
                DispatchQueue.main.async { paths[it.path] = p }
            } catch {
                if isCurrent { DispatchQueue.main.async { self.error = AppModel.describe(error) } }
            }
        }
    }

    func startVideo(_ p: String) {
        let pl = AVPlayer(url: URL(fileURLWithPath: p))
        player = pl
        pl.play()
    }

    func saveCopy(_ p: String) {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = item.name
        guard panel.runModal() == .OK, let url = panel.url else { return }
        try? FileManager.default.removeItem(at: url)
        do {
            try FileManager.default.copyItem(at: URL(fileURLWithPath: p), to: url)
            AppModel.quarantine(url.path)
        } catch { model.flash(L("photos.save") + ": \(error.localizedDescription)") }
    }
}
