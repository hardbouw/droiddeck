import SwiftUI

struct NotificationsView: View {
    @EnvironmentObject var model: AppModel
    @State private var mode = 0
    @State private var history: [StoredNotification] = []
    @State private var filters: [NotifFilter] = []
    @State private var replyText: [String: String] = [:]

    var body: some View {
        VStack(spacing: 0) {
            if let m = model.media.values.first, !m.title.isEmpty { NowPlaying(media: m).padding(8) }
            Picker("", selection: $mode) {
                Text("Live").tag(0)
                Text("History").tag(1)
                Text("Filters").tag(2)
            }
            .pickerStyle(.segmented)
            .frame(width: 300)
            .padding(8)
            Divider()
            switch mode {
            case 0: live
            case 1: historyList
            default: filterList
            }
        }
        .onChange(of: mode) { _, _ in reload() }
        .onAppear { reload() }
    }

    func reload() {
        history = model.core?.notificationHistory(limit: 500) ?? []
        filters = model.core?.notificationFilters() ?? []
    }

    var live: some View {
        Group {
            if model.notifications.isEmpty {
                ContentUnavailableView("No notifications yet", systemImage: "bell.slash", description: Text("Notifications need the DroidDeck companion app with notification access."))
            } else {
                List(model.notifications) { n in
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(alignment: .top) {
                            if !n.iconPng.isEmpty, let img = NSImage(data: n.iconPng) {
                                Image(nsImage: img).resizable().frame(width: 22, height: 22)
                            } else {
                                Image(systemName: "app.badge").frame(width: 22)
                            }
                            VStack(alignment: .leading) {
                                Text(n.title.isEmpty ? n.appName : n.title).bold()
                                Text("\(n.appName) · \(n.deviceName) · \(formatDate(n.postedAt / 1000))").font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer()
                            Button { model.run("Dismiss", { try $0.notificationDismiss(device: n.device, key: n.key) }) } label: { Image(systemName: "xmark") }
                                .buttonStyle(.borderless).help(Text("action.dismiss"))
                        }
                        if !n.text.isEmpty { Text(n.text).textSelection(.enabled) }
                        HStack {
                            ForEach(n.actions, id: \.index) { a in
                                if a.isReply {
                                    TextField(a.title, text: Binding(get: { replyText[n.id] ?? "" }, set: { replyText[n.id] = $0 }))
                                        .textFieldStyle(.roundedBorder)
                                        .onSubmit { reply(n, a) }
                                    Button("action.reply") { reply(n, a) }
                                } else {
                                    Button(a.title) { model.run(a.title, { try $0.notificationAction(device: n.device, key: n.key, actionIndex: Int32(a.index)) }) }
                                }
                            }
                        }
                    }
                    .padding(.vertical, 4)
                }
            }
        }
    }

    func reply(_ n: PhoneNotification, _ a: NotificationActionInfo) {
        let text = replyText[n.id] ?? ""
        guard !text.isEmpty else { return }
        model.run("Reply", { try $0.notificationReply(device: n.device, key: n.key, actionIndex: Int32(a.index), text: text) }) { _ in
            replyText[n.id] = ""
            model.flash(String(localized: "msg.sent"))
        }
    }

    var historyList: some View {
        VStack {
            HStack {
                Spacer()
                Button("action.clear") { try? model.core?.clearNotificationHistory(); reload() }
            }.padding(.horizontal, 8)
            Table(history) {
                TableColumn("Time") { n in Text(formatDate(n.ts)) }.width(150)
                TableColumn("App") { n in Text(n.appName) }.width(120)
                TableColumn("Title") { n in Text(n.title) }
                TableColumn("Text") { n in Text(n.text) }
            }
        }
    }

    var filterList: some View {
        List(filters, id: \.package) { f in
            Toggle(isOn: Binding(get: { f.allowed }, set: { v in
                try? model.core?.setNotificationAllowed(package: f.package, allowed: v)
                reload()
            })) {
                VStack(alignment: .leading) {
                    Text(f.appName.isEmpty ? f.package : f.appName)
                    Text(f.package).font(.caption).foregroundStyle(.secondary)
                }
            }
        }
    }
}

struct NowPlaying: View {
    @EnvironmentObject var model: AppModel
    let media: MediaInfo
    @State private var volume: Double = 0

    var body: some View {
        HStack(spacing: 12) {
            if !media.artPng.isEmpty, let img = NSImage(data: media.artPng) {
                Image(nsImage: img).resizable().frame(width: 48, height: 48).clipShape(RoundedRectangle(cornerRadius: 6))
            } else {
                Image(systemName: "music.note").font(.title).frame(width: 48, height: 48)
            }
            VStack(alignment: .leading) {
                Text("label.now_playing").font(.caption).foregroundStyle(.secondary)
                Text(media.title).bold().lineLimit(1)
                Text("\(media.artist) · \(media.appName)").font(.caption).lineLimit(1)
            }
            Spacer()
            Button { key(.previous) } label: { Image(systemName: "backward.fill") }
            Button { key(.playPause) } label: { Image(systemName: media.playing ? "pause.fill" : "play.fill") }
            Button { key(.next) } label: { Image(systemName: "forward.fill") }
            if media.volumeMax > 0 {
                Slider(value: $volume, in: 0...Double(media.volumeMax), step: 1) { editing in
                    if !editing {
                        let v = Int32(volume)
                        model.run("Volume", { try $0.setVolume(serial: media.device, level: v) })
                    }
                }
                .frame(width: 140)
            }
        }
        .buttonStyle(.borderless)
        .padding(10)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
        .onAppear { volume = Double(media.volume) }
    }

    func key(_ k: MediaKey) {
        model.run("Media", { try $0.mediaKey(serial: media.device, key: k) })
    }
}
