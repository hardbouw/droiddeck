import SwiftUI

struct ClipboardView: View {
    @EnvironmentObject var model: AppModel
    @State private var query = ""
    @State private var auto = true

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                TextField("label.search", text: $query)
                    .textFieldStyle(.roundedBorder)
                    .frame(maxWidth: 300)
                    .onChange(of: query) { _, q in model.reloadClips(query: q) }
                Toggle("label.clip_auto", isOn: $auto)
                    .onChange(of: auto) { _, v in model.core?.setClipAutoSync(on: v) }
                Spacer()
                Button("action.clip_push") { model.pushClipboard() }
                Button("action.clip_pull") { model.pullClipboard() }
                Button("action.clear") { try? model.core?.clipClear(); model.reloadClips() }
            }
            .padding(8)
            Text("Hotkeys: ⌃⌥⌘C push · ⌃⌥⌘V pull · ⌃⌥⌘S send file").font(.caption).foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 10).padding(.bottom, 6)
            Divider()
            List(model.clips) { c in
                HStack(alignment: .top, spacing: 10) {
                    Image(systemName: c.source == "phone" ? "iphone.gen3" : "laptopcomputer")
                        .foregroundStyle(.secondary)
                        .frame(width: 18)
                    VStack(alignment: .leading, spacing: 3) {
                        if c.kind == "image", let img = NSImage(contentsOfFile: c.imagePath) {
                            Image(nsImage: img).resizable().scaledToFit().frame(maxHeight: 120)
                        } else {
                            Text(c.text).lineLimit(4).textSelection(.enabled)
                        }
                        Text("\(c.device.isEmpty ? c.source : c.device) · \(formatDate(c.ts))").font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    if c.pinned { Image(systemName: "pin.fill").foregroundStyle(.orange) }
                }
                .padding(.vertical, 3)
                .contextMenu {
                    Button("action.copy") { copy(c) }
                    if c.kind == "text" {
                        Button("action.resend") {
                            let s = model.selectedDevice?.serial ?? ""
                            model.run("Send", { try $0.resendClip(id: c.id, serial: s) }) { _ in model.flash(String(localized: "msg.sent")) }
                        }
                    }
                    Button(c.pinned ? "action.unpin" : "action.pin") { try? model.core?.clipSetPinned(id: c.id, pinned: !c.pinned); model.reloadClips(query: query) }
                    Button("action.delete", role: .destructive) { try? model.core?.clipDelete(id: c.id); model.reloadClips(query: query) }
                }
                .onTapGesture(count: 2) { copy(c) }
            }
        }
        .onAppear {
            auto = model.core?.clipAutoSync() ?? true
            model.reloadClips(query: query)
        }
    }

    func copy(_ c: ClipEntry) {
        let pb = NSPasteboard.general
        pb.clearContents()
        if c.kind == "image", let img = NSImage(contentsOfFile: c.imagePath) {
            pb.writeObjects([img])
        } else {
            pb.setString(c.text, forType: .string)
        }
        model.flash(String(localized: "msg.copied"))
    }
}
