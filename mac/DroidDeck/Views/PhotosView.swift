import SwiftUI

struct PhotosView: View {
    @EnvironmentObject var model: AppModel
    @State private var items: [PhotoItem] = []
    @State private var selection = Set<String>()
    @State private var album = "All"
    @State private var loading = false
    @State private var error: String?

    var albums: [String] { ["All"] + Array(Set(items.map(\.album))).sorted() }
    var shown: [PhotoItem] { album == "All" ? items : items.filter { $0.album == album } }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Picker("", selection: $album) { ForEach(albums, id: \.self) { Text($0) } }.frame(width: 200)
                Text("\(shown.count) items · \(selection.count) selected").foregroundStyle(.secondary)
                Spacer()
                Button("action.refresh") { Task { await load() } }
                Button("action.import") { importItems(shown.filter { selection.contains($0.path) }) }.disabled(selection.isEmpty)
                Button("action.import_all") { importItems(shown) }.disabled(shown.isEmpty)
            }
            .padding(8)
            Text("Import copies to your Mac and skips files already there. Nothing is deleted from the phone.")
                .font(.caption).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 10)
            Divider()
            if let error { Text(error).foregroundStyle(.red).padding() }
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 130), spacing: 8)], spacing: 8) {
                    ForEach(shown) { item in
                        Thumb(item: item, selected: selection.contains(item.path))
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
    }

    func load() async {
        guard let core = model.core, let s = model.selectedDevice?.serial else { items = []; return }
        loading = true
        defer { loading = false }
        do {
            items = try await Task.detached { try core.photos(serial: s) }.value
            error = nil
        } catch {
            self.error = AppModel.describe(error)
        }
    }

    func importItems(_ list: [PhotoItem]) {
        guard let s = model.selectedDevice?.serial, !list.isEmpty else { return }
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.directoryURL = FileManager.default.urls(for: .picturesDirectory, in: .userDomainMask).first
        panel.prompt = String(localized: "action.import")
        guard panel.runModal() == .OK, let dir = panel.url?.path else { return }
        let paths = list.map(\.path)
        model.run("Import", { try $0.importPhotos(serial: s, remotePaths: paths, destDir: dir) }) { ids in
            model.flash("Importing \(ids.count) item(s)…")
            model.section = .transfers
        }
    }
}

struct Thumb: View {
    @EnvironmentObject var model: AppModel
    let item: PhotoItem
    let selected: Bool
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
        .task {
            guard let core = model.core, let s = model.selectedDevice?.serial, !item.isVideo else { return }
            let it = item
            if let p = try? await Task.detached(priority: .utility, operation: { try core.photoThumbnail(serial: s, item: it) }).value {
                image = NSImage(contentsOfFile: p)
            }
        }
    }
}
