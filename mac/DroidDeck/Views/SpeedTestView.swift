import SwiftUI

/// Progress bridge (core calls back on a background thread).
final class SpeedProgress: ObservableObject, SpeedTestListener, @unchecked Sendable {
    @Published var phase = ""
    @Published var fraction = 0.0
    @Published var mbps = 0.0

    func onProgress(phase: String, done: UInt64, total: UInt64, mbPerS: Double) {
        DispatchQueue.main.async {
            self.phase = phase
            self.fraction = total > 0 ? Double(done) / Double(total) : 0
            self.mbps = mbPerS
        }
    }
}

extension SpeedResult: Identifiable {}

/// Speed Test: compare USB cables and Wi-Fi networks by real transfer speed.
struct SpeedTestView: View {
    @EnvironmentObject var model: AppModel
    @StateObject private var progress = SpeedProgress()
    @State private var routes: [SpeedRoute] = []
    @State private var routeId = ""
    @State private var sizeMb: UInt32 = 50
    @State private var note = ""
    @State private var running = false
    @State private var last: SpeedResult?
    @State private var history: [SpeedResult] = []

    var route: SpeedRoute? { routes.first { $0.id == routeId } }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                Section {
                    Picker("col.connection", selection: $routeId) {
                        if routes.isEmpty { Text("speed.no_phone").tag("") }
                        ForEach(routes, id: \.id) { r in Text("\(r.kind) — \(r.detail)").tag(r.id) }
                    }
                    .onChange(of: routeId) { _, _ in note = "" }
                    Picker("speed.size", selection: $sizeMb) {
                        Text("10 MB").tag(UInt32(10))
                        Text("50 MB").tag(UInt32(50))
                        Text("200 MB").tag(UInt32(200))
                        Text("500 MB").tag(UInt32(500))
                    }
                    .pickerStyle(.segmented)
                    TextField("speed.label", text: $note, prompt: Text(route?.detail ?? L("speed.label_example")))
                    HStack {
                        Button(LocalizedStringKey(running ? "speed.testing" : "speed.run")) { run() }
                            .buttonStyle(.borderedProminent)
                            .disabled(running || route == nil)
                        Button("action.refresh") { loadRoutes() }.disabled(running)
                        Spacer()
                        Text("speed.info")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                    if running {
                        VStack(alignment: .leading, spacing: 4) {
                            ProgressView(value: progress.fraction)
                            Text("\(phaseLabel(progress.phase)) \(Int(progress.fraction * 100))%  ·  \(String(format: "%.1f", progress.mbps)) MB/s")
                                .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                        }
                    }
                }
                if let r = last {
                    Section("speed.result") {
                        HStack(spacing: 28) {
                            stat(L("speed.upload"), String(format: "%.1f", r.uploadMbps), "MB/s")
                            stat(L("speed.download"), String(format: "%.1f", r.downloadMbps), "MB/s")
                            stat(L("speed.latency"), String(format: "%.0f", r.latencyMs), "ms")
                            Spacer()
                            VStack(alignment: .trailing) {
                                Text(r.routeKind).bold()
                                Text(r.routeDetail).font(.caption).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }
            .formStyle(.grouped)
            .frame(maxHeight: last == nil ? 300 : 420)

            HStack {
                Text("speed.history").font(.headline)
                Spacer()
                Text("speed.history_hint").font(.caption).foregroundStyle(.secondary)
            }
            .padding(.horizontal, 12).padding(.top, 4)
            Table(history) {
                TableColumn("col.time") { r in Text(formatDate(r.ts)) }.width(140)
                TableColumn("col.connection") { r in Text(r.routeKind) }.width(110)
                TableColumn("speed.label_col") { r in Text(r.note.isEmpty ? r.routeDetail : r.note).help(r.routeDetail) }
                TableColumn("col.size") { r in Text(formatBytes(r.sizeBytes)) }.width(70)
                TableColumn("speed.upload") { r in Text(String(format: "%.1f MB/s", r.uploadMbps)).monospacedDigit() }.width(90)
                TableColumn("speed.download") { r in Text(String(format: "%.1f MB/s", r.downloadMbps)).monospacedDigit() }.width(90)
                TableColumn("speed.latency") { r in Text(String(format: "%.0f ms", r.latencyMs)).monospacedDigit() }.width(70)
            }
            .contextMenu(forSelectionType: Int64.self) { ids in
                Button("action.delete", role: .destructive) {
                    ids.forEach { try? model.core?.deleteSpeedResult(id: $0) }
                    loadHistory()
                }
            }
        }
        .task(id: model.selectedDevice?.serial) { loadRoutes(); loadHistory() }
    }

    func phaseLabel(_ phase: String) -> String {
        switch phase {
        case "latency": return L("speed.latency")
        case "upload": return L("speed.upload")
        case "download": return L("speed.download")
        default: return phase.capitalized
        }
    }

    func stat(_ title: String, _ value: String, _ unit: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.caption).foregroundStyle(.secondary)
            HStack(alignment: .firstTextBaseline, spacing: 3) {
                Text(value).font(.system(size: 30, weight: .semibold, design: .rounded)).monospacedDigit()
                Text(unit).foregroundStyle(.secondary)
            }
        }
    }

    func loadRoutes() {
        guard let s = model.selectedDevice?.serial else { routes = []; routeId = ""; return }
        model.run(L("tab.speed_test"), { $0.speedRoutes(serial: s) }) { r in
            routes = r
            if !r.contains(where: { $0.id == routeId }) { routeId = r.first?.id ?? "" }
        }
    }

    func loadHistory() {
        history = model.core?.speedHistory(limit: 200) ?? []
    }

    func run() {
        guard let core = model.core, let s = model.selectedDevice?.serial, let r = route else { return }
        running = true
        progress.fraction = 0
        progress.phase = "latency"
        let label = note, size = sizeMb, p = progress, rid = r.id
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                let result = try core.runSpeedTest(serial: s, routeId: rid, sizeMb: size, note: label, listener: p)
                DispatchQueue.main.async {
                    last = result
                    running = false
                    loadHistory()
                }
            } catch {
                let msg = AppModel.describe(error)
                DispatchQueue.main.async {
                    running = false
                    model.flash(L("tab.speed_test") + ": \(msg)")
                }
            }
        }
    }
}
