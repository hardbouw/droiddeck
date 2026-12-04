import SwiftUI

struct ClipboardView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                TextField("label.search", text: $model.clipQuery)
                    .textFieldStyle(.roundedBorder)
                    .frame(maxWidth: 300)
                    .onChange(of: model.clipQuery) { _, _ in model.reloadClips() }
                // Bound straight to the model: opening the tab no longer rewrites the setting (CB7).
                Toggle("label.clip_auto", isOn: Binding(get: { model.clipAuto }, set: { model.setClipAuto($0) }))
                Spacer()
                Button("action.clip_push") { model.pushClipboard() }
                Button("action.clip_pull") { model.pullClipboard() }
                Button("action.clear") { try? model.core?.clipClear(); model.reloadClips() }
            }
            .padding(8)
            Text("clip.hotkeys").font(.caption).foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 10).padding(.bottom, 6)
            // A shortcut another app already holds does nothing here (M23).
            if !HotKeys.shared.failed.isEmpty {
                Label(L("msg.hotkeys_taken", HotKeys.shared.failed.joined(separator: ", ")), systemImage: "exclamationmark.triangle.fill")
                    .font(.caption).foregroundStyle(.orange)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 10).padding(.bottom, 6)
            }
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
                    Button("action.copy") { model.copyClip(c) }
                    if c.kind == "text" {
                        Button("action.resend") {
                            let s = model.selectedDevice?.serial ?? ""
                            model.run(L("action.resend"), { try $0.resendClip(id: c.id, serial: s) }) { _ in model.flash(L("msg.sent")) }
                        }
                    }
                    Button(c.pinned ? "action.unpin" : "action.pin") { try? model.core?.clipSetPinned(id: c.id, pinned: !c.pinned); model.reloadClips() }
                    Button("action.delete", role: .destructive) { try? model.core?.clipDelete(id: c.id); model.reloadClips() }
                }
                .onTapGesture(count: 2) { model.copyClip(c) }
            }
        }
        .onAppear { model.reloadClips() }
    }
}
