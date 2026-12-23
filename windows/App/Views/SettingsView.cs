using System.IO;
using System.Reflection;
using System.Windows;
using System.Windows.Controls;
using uniffi.droiddeck_core;
using static DroidDeckApp.Text;

namespace DroidDeckApp.Views;

sealed class SettingsView : ContentControl
{
    readonly AppModel model;
    readonly StackPanel pairings = new();
    readonly TextBlock fingerprint = Ui.Small("");

    /// "0.1.0"
    public static string Version => Assembly.GetExecutingAssembly().GetName().Version!.ToString(3);

    public SettingsView(AppModel model)
    {
        this.model = model;
        Focusable = false;
        var core = model.Core!;

        // General
        string[] codes = ["", "en", "af"];
        var language = new ComboBox { Width = 200, ItemsSource = new[] { L("label.system_language"), "English", "Afrikaans" }, SelectedIndex = Math.Max(0, Array.IndexOf(codes, core.GetSetting("language") ?? "")) }.Tip(L("label.language"));
        language.SelectionChanged += (_, _) => { core.SetSetting("language", codes[language.SelectedIndex]); model.Flash(L("msg.restart_language")); };
        var folder = Ui.Small("");
        Button? ask = null;
        void ShowFolder()
        {
            var d = core.GetSetting("win.downloadFolder");
            folder.Text = string.IsNullOrEmpty(d) ? L("label.ask_every_time") : d;
            ask!.Visibility = string.IsNullOrEmpty(d) ? Visibility.Collapsed : Visibility.Visible;
        }
        ask = Ui.Button(L("label.ask_every_time"), () => { core.SetSetting("win.downloadFolder", ""); ShowFolder(); });
        ShowFolder();
        var auto = Ui.Check(L("label.clip_auto"), model.ClipAuto, model.SetClipAuto);
        model.Changed += w =>
        {
            if (w == "clipAuto") auto.IsChecked = model.ClipAuto;
            if (w == "links") ShowPairings();
        };
        var general = Ui.Column(12,
            Ui.Bar(Ui.Label(L("label.language")), language),
            Ui.Bar(Ui.Column(2, Ui.Label(L("label.download_folder")), folder), Ui.Row(8, Ui.Button(L("action.choose_folder"), () => { if (Dialogs.PickFolder() is { } d) { core.SetSetting("win.downloadFolder", d); ShowFolder(); } }), ask)),
            auto,
            Ui.Check(L("label.start_at_login"), Native.StartsAtLogin, v => Native.StartsAtLogin = v));

        // Companion link
        var link = Ui.Column(12,
            Ui.Bar(Ui.Row(8, Ui.Button(L("action.pair"), () => model.StartPairing(model.Selected is { transport: Transport.Usb } d ? d.serial : null))), fingerprint), pairings);

        // Wireless adb
        var host = Ui.Input("192.168.1.20:5555", 220);
        var code = Ui.Input(L("label.pairing_code"), 150);
        var wireless = Ui.Column(12,
            Ui.Check(L("settings.wifi_fallback"), core.GetSetting("wifi_fallback") != "0", v => core.SetSetting("wifi_fallback", v ? "1" : "0")),
            Ui.Small(L("settings.wifi_fallback_info")),
            Ui.Row(8, Ui.WithHint(host), Ui.WithHint(code),
                Ui.Button(L("action.pair_short"), () => { var (h, c) = (host.Text.Trim(), code.Text.Trim()); model.Run(L("label.wireless_adb"), x => x.WirelessPair(h, c), model.Flash); }),
                Ui.Button(L("action.connect"), () => { var h = host.Text.Trim(); model.Run(L("label.wireless_adb"), x => x.WirelessConnect(h), model.Flash); }),
                Ui.Button(L("action.reconnect_now"), () => model.Run(L("label.wireless_adb"), x => x.WirelessReconnect(), r => model.Flash(r.Length == 0 ? L("msg.no_wireless") : string.Join("\n", r))))),
            Ui.Small(L("settings.wireless_info")));

        var diagnostics = Ui.Row(8,
            Ui.Button(L("action.diagnostics"), () => { if (Dialogs.SaveAs("DroidDeck-diagnostics.txt") is { } f) model.Run(L("settings.diagnostics"), c => c.ExportDiagnostics(f), Native.ShowInExplorer); }),
            Ui.Button(L("action.open_data_folder"), () => Native.Open(core.DataDir())));

        var about = Ui.Bar(Ui.Column(2, Ui.Label($"DroidDeck {Version}", bold: true), Ui.Small($"{L("label.core_version")} {core.Version()} · TLS 1.3"), Ui.Small("adb: " + core.AdbPath())),
            Ui.Button(L("label.about_app") + "…", () => HBit.AboutKit.AboutWindow.Show(Window.GetWindow(this), Version)));

        Border Section(string title, UIElement body) => Ui.Card(Ui.Column(14, Ui.Label(L(title), 16, true), body), 20);
        Content = Ui.Scroll(Ui.Column(14, Section("settings.general", general), Section("label.link", link), Section("label.wireless_adb", wireless),
            Section("settings.diagnostics", diagnostics), Section("label.about", about)));
        IsVisibleChanged += (_, _) => { if (IsVisible) model.RefreshLinks(); };
        ShowPairings();
        ShowFingerprint();
    }

    async void ShowFingerprint() => fingerprint.Text = L("label.this_mac", await Task.Run(() => model.Core!.DesktopFingerprint()));

    void ShowPairings()
    {
        pairings.Children.Clear();
        foreach (var p in model.Links)
        {
            bool bad = !p.connected && p.lastError != "";
            pairings.Children.Add(Ui.Bar(
                Ui.Column(2, Ui.Row(8, Ui.Icon("\uE915", 10, p.connected ? Ui.Good : Ui.Secondary), Ui.Label(p.name, bold: true)),
                    Ui.Small($"{(p.connected ? p.route : bad ? p.lastError : L("label.disconnected"))} · {L("label.cert", p.fingerprint)}{(p.appVersion == "" ? "" : " · app " + p.appVersion)}", bad ? Ui.Warn : Ui.Secondary),
                    p.permissions.Length == 0 ? null : Ui.Small(L("label.phone_allows", string.Join(", ", p.permissions)))),
                Ui.Row(8, bad ? Ui.Button(L("action.pair_again"), () => model.PairAgain(model.Devices.FirstOrDefault(d => model.LinkOf(d)?.deviceId == p.deviceId))) : null,
                    Ui.Button(L("action.unpair"), () =>
                    {
                        if (Dialogs.Ask(L("msg.unpair_q", p.name), L("msg.unpair_info"), L("action.unpair"), L("action.cancel")) == 0) model.Run(L("action.unpair"), c => c.Unpair(p.deviceId), model.RefreshLinks);
                    }))).Margin(0, 0, 0, 8));
        }
    }
}

sealed record SpeedRow(SpeedResult R)
{
    public string Time => Date(R.ts);
    public string Connection => R.routeKind;
    public string Label => R.note == "" ? R.routeDetail : R.note;
    public string Size => Bytes(R.sizeBytes);
    public string Upload => $"{R.uploadMbps:0.0} MB/s";
    public string Download => $"{R.downloadMbps:0.0} MB/s";
    public string Latency => $"{R.latencyMs:0} ms";
}

/// Compare USB cables and Wi-Fi networks by real copying speed.
sealed class SpeedTestView : ContentControl, SpeedTestListener
{
    readonly AppModel model;
    readonly ComboBox routeBox = new() { MinWidth = 320, HorizontalAlignment = HorizontalAlignment.Left }, sizeBox;
    readonly TextBox note = Ui.Input(L("speed.label"), 320);
    readonly ProgressBar bar = new() { Maximum = 1, Visibility = Visibility.Collapsed };
    readonly TextBlock progress = Ui.Small("");
    readonly ContentControl result = new() { Focusable = false };
    readonly DataGrid table;
    readonly Button run;
    static readonly uint[] Sizes = [10, 50, 200, 500];
    SpeedRoute[] routes = [];
    bool running;
    string phone = "";

    public SpeedTestView(AppModel model)
    {
        this.model = model;
        Focusable = false;
        routeBox.Tip(L("col.connection"));
        sizeBox = new ComboBox { ItemsSource = Sizes.Select(s => $"{s} MB").ToList(), SelectedIndex = 1, Width = 110 }.Tip(L("speed.size"));
        run = Ui.Button(L("speed.run"), Run, accent: true);
        table = Ui.Table(Ui.Col(L("col.time"), "Time", 150, "R.ts"), Ui.Col(L("col.connection"), "Connection", 120), Ui.Col(L("speed.label_col"), "Label"), Ui.Col(L("col.size"), "Size", 80, "R.sizeBytes", true),
            Ui.Col(L("speed.upload"), "Upload", 110, "R.uploadMbps", true), Ui.Col(L("speed.download"), "Download", 110, "R.downloadMbps", true), Ui.Col(L("speed.latency"), "Latency", 90, "R.latencyMs", true));
        table.Menu<SpeedRow>((m, rows) => { if (rows.Count > 0) m.Items.Add(Ui.Item(L("action.delete"), () => { foreach (var r in rows) model.Core?.DeleteSpeedResult(r.R.id); History(); }, "\uE74D")); });
        note.HorizontalAlignment = HorizontalAlignment.Left;
        Content = Ui.Layout(
            (Ui.Card(Ui.Column(10, Ui.Row(8, routeBox, sizeBox, Ui.IconButton("\uE72C", L("action.refresh"), Routes)),
                Ui.Row(8, Ui.WithHint(note), run), Ui.Small(L("speed.info")), bar, progress)), false),
            (result.Margin(0, 12), false),
            (Ui.Bar(Ui.Label(L("speed.history"), 16, true), Ui.Small(L("speed.history_hint"))).Margin(0, 12, 0, 8), false), (table, true));
        model.Changed += w => { if (w == "devices" && IsVisible && model.Selected?.serial != phone) Routes(); };
        IsVisibleChanged += (_, _) => { if (IsVisible) { Routes(); History(); } };
    }

    void History() => table.ItemsSource = (model.Core?.SpeedHistory(200) ?? []).Select(r => new SpeedRow(r)).ToList();

    void Routes()
    {
        phone = model.Selected?.serial ?? "";
        if (running) return;
        if (phone == "") { Fill([]); return; }
        var s = phone;
        model.Run(L("tab.speed_test"), c => c.SpeedRoutes(s), Fill);
    }

    void Fill(SpeedRoute[] r)
    {
        var before = routeBox.SelectedIndex >= 0 && routeBox.SelectedIndex < routes.Length ? routes[routeBox.SelectedIndex].id : null;
        routes = r;
        routeBox.ItemsSource = r.Length == 0 ? [L("speed.no_phone")] : r.Select(x => $"{x.kind} — {x.detail}").ToList();
        routeBox.SelectedIndex = Math.Max(0, Array.FindIndex(r, x => x.id == before));
        run.IsEnabled = r.Length > 0;
    }

    void Run()
    {
        if (running || model.Selected is not { } d || routeBox.SelectedIndex < 0 || routeBox.SelectedIndex >= routes.Length) return;
        var (route, size, text) = (routes[routeBox.SelectedIndex], Sizes[sizeBox.SelectedIndex], note.Text.Trim());
        running = true;
        run.IsEnabled = false;
        run.Content = L("speed.testing");
        bar.Value = 0;
        bar.Visibility = Visibility.Visible;
        void Stop()
        {
            running = false;
            run.IsEnabled = true;
            run.Content = L("speed.run");
            bar.Visibility = Visibility.Collapsed;
            progress.Text = "";
        }
        model.Run(L("tab.speed_test"), c => c.RunSpeedTest(d.serial, route.id, size, text, this), r =>
        {
            Stop();
            StackPanel Stat(string name, string value) => Ui.Column(0, Ui.Small(L(name)), Ui.Label(value, 24, true));
            result.Content = Ui.Card(Ui.Bar(Ui.Row(32, Stat("speed.upload", $"{r.uploadMbps:0.0} MB/s"), Stat("speed.download", $"{r.downloadMbps:0.0} MB/s"), Stat("speed.latency", $"{r.latencyMs:0} ms")),
                Ui.Column(0, Ui.Label(r.routeKind, bold: true), Ui.Small(r.routeDetail))));
            History();
        }, Stop);
    }

    // From the core's thread.
    public void OnProgress(string phase, ulong done, ulong total, double mbPerS) => Dispatcher.BeginInvoke(() =>
    {
        if (!running) return;
        bar.Value = total > 0 ? (double)done / total : 0;
        var name = phase is "latency" or "upload" or "download" ? L("speed." + phase) : phase;
        progress.Text = $"{name} {bar.Value:0%} · {mbPerS:0.0} MB/s";
    });
}
