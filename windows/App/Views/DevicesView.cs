using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using uniffi.droiddeck_core;
using static DroidDeckApp.Text;

namespace DroidDeckApp.Views;

sealed class DevicesView : ContentControl
{
    readonly AppModel model;

    public static string State(DeviceState s) => s switch
    {
        DeviceState.Device => L("label.connected"),
        DeviceState.Unauthorized => L("state.unauthorized"),
        DeviceState.Offline => L("state.offline"),
        DeviceState.Authorizing => L("state.authorizing"),
        DeviceState.NoPermissions => L("state.no_permissions"),
        _ => L("state.unknown"),
    };

    public static string Route(Transport t) => t switch { Transport.Usb => "USB", Transport.Wifi => "Wi-Fi", Transport.Link => L("transport.link"), Transport.Mtp => "MTP", _ => "?" };
    public static string Battery(DeviceInfo d) => d.batteryPercent is { } b ? $"{b}%{(d.charging ? " ⚡" : "")}" : "—";
    static string Hint(DeviceInfo d) => d.state == DeviceState.Unauthorized ? L("hint.unauthorized") : d.hint;

    public DevicesView(AppModel model)
    {
        this.model = model;
        Focusable = false;
        model.Changed += w => { if (w is "devices" or "links") Build(); };
        Loaded += (_, _) => model.RefreshLinks();
        Build();
    }

    void Build()
    {
        bool ready = model.Ready.Length > 0;
        var hero = Ui.Card(Ui.Bar(Ui.Column(6,
            Ui.Label(L(ready ? "devices.hero_ok" : "devices.hero_empty"), 22, true),
            Ui.Label(L(ready ? "devices.hero_ok_body" : "devices.hero_empty_body"), brush: Ui.Secondary),
            model.Selected is { } s ? Ui.Row(6, Ui.Icon("\uE73E", 12, Ui.Good), Ui.Small($"{s.name} · {Route(s.transport)}", Ui.Good)) : null)), 22);

        var list = new WrapPanel();
        foreach (var d in model.Devices) list.Children.Add(DeviceCard(d));
        var quick = new WrapPanel();
        void Quick(string text, string glyph, Action f) => quick.Children.Add(Ui.Button(L(text), f, glyph).Margin(0, 0, 10, 10));
        Quick("action.send_file", "\uE724", () => model.SendFilesToPhone());
        Quick("tab.files", "\uE8B7", () => model.Go(Page.Files));
        Quick("tab.clipboard", "\uE77F", () => model.Go(Page.Clipboard));
        Quick("action.mirror", "\uE7F4", () => MirrorWindow.Open(model));

        Content = Ui.Scroll(Ui.Column(18, hero,
            Ui.Bar(Ui.Label(L("devices.yours"), 16, true), Ui.Small(L("devices.discovered", model.Devices.Length))),
            model.Devices.Length == 0
                ? Ui.Card(Ui.Column(10, Ui.Row(8, Ui.Icon("\uE88E"), Ui.Label(L("devices.usb_title"), bold: true)), Ui.Label(L("devices.usb_body"), brush: Ui.Secondary),
                    Ui.Row(8, Ui.Icon("\uE701"), Ui.Label(L("devices.wifi_title"), bold: true)).Margin(0, 8), Ui.Label(L("devices.wifi_body"), brush: Ui.Secondary)), 20)
                : list,
            ready ? Ui.Label(L("devices.quick"), 16, true) : null, ready ? quick : null));
    }

    UIElement DeviceCard(DeviceInfo d)
    {
        bool ok = d.state == DeviceState.Device;
        var link = model.LinkOf(d);
        var body = Ui.Column(10,
            Ui.Bar(Ui.Icon("\uE8EA", 26, Ui.Accent), Ui.Row(6, Ui.Icon(ok ? "\uE73E" : "\uE7BA", 12, ok ? Ui.Good : Ui.Warn), Ui.Small(State(d.state), ok ? Ui.Good : Ui.Warn))),
            Ui.Column(2, Ui.Label(d.name, 17, true, wrap: false), Ui.Small(d.model + (d.androidVersion == "" ? "" : " · Android " + d.androidVersion))),
            Hint(d) == "" ? null : Ui.Small(Hint(d), Ui.Warn),
            // The companion link's state and why it is down.
            link == null ? null : Ui.Small(link.connected ? L("label.link_up") : link.lastError == "" ? L("label.link_down") : link.lastError, link.connected ? Ui.Secondary : Ui.Warn),
            Ui.Bar(Ui.Small(Route(d.transport)), Ui.Small(L("label.battery") + ": " + Battery(d))),
            Ui.Small(L("devices.details") + " ›", Ui.Accent));
        var b = new Button { Content = body, Width = 300, Padding = new Thickness(18), HorizontalContentAlignment = HorizontalAlignment.Stretch, Margin = new Thickness(0, 0, 14, 14) };
        AutomationProperties.SetName(b, d.name);
        if (ok && model.Selected?.serial == d.serial) b.Colour(BorderBrushProperty, "AccentFillColorDefaultBrush");
        b.Click += (_, _) =>
        {
            if (ok) model.Select(d.serial);
            new DeviceDetails(model, d.serial).Open();
        };
        return b;
    }
}

/// Everything about one phone, with what can be done with it.
sealed class DeviceDetails(AppModel model, string serial)
{
    readonly ContentControl body = new() { Focusable = false };
    StorageVolume[] volumes = [];
    int[] volume = [];
    string clip = "";
    Window? window;

    public void Open()
    {
        Build();
        window = Dialogs.Window(model.NameOf(serial), body, 600);
        void Changed(string w) { if (w is "devices" or "links" or "mounts") Build(); }
        model.Changed += Changed;
        window.Closed += (_, _) => model.Changed -= Changed;
        model.RefreshMounts();
        model.RefreshLinks();
        if (model.Find(serial)?.state == DeviceState.Device) Load();
        window.ShowDialog();
    }

    async void Load()
    {
        var core = model.Core!;
        // One at a time: a phone that doesn't answer one question may answer the next.
        async Task Part(Action f) { try { await Task.Run(f); Build(); } catch (CoreException) { } }
        await Part(() => volumes = core.Volumes(serial));
        await Part(() => clip = core.ClipboardStatus(serial).text);
        await Part(() => core.RefreshBattery(serial));
        await Part(() => volume = core.Volume(serial));
    }

    void Build()
    {
        var close = Ui.Button("OK", () => window?.Close(), accent: true);
        close.IsDefault = true;
        close.HorizontalAlignment = HorizontalAlignment.Right;
        close.MinWidth = 88;
        if (model.Find(serial) is not { } d) { body.Content = Ui.Column(16, Ui.Label(L("msg.device_disconnected"), brush: Ui.Secondary), close); return; }

        var g = new Grid { ColumnDefinitions = { new ColumnDefinition { Width = GridLength.Auto }, new ColumnDefinition() } };
        void Line(string k, string v)
        {
            var a = Ui.Label(k, brush: Ui.Secondary).Margin(0, 3, 20, 3);
            var b = Ui.Label(v).Margin(0, 3, 0, 3);
            Grid.SetRow(a, g.RowDefinitions.Count);
            Grid.SetRow(b, g.RowDefinitions.Count);
            Grid.SetColumn(b, 1);
            g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            g.Children.Add(a);
            g.Children.Add(b);
        }
        var link = model.LinkOf(d);
        Line(L("label.serial"), d.serial);
        Line(L("col.state"), DevicesView.State(d.state));
        Line(L("col.connection"), DevicesView.Route(d.transport) + (d.usbPath is { Length: > 0 } u ? $" ({u})" : ""));
        Line("Android", d.androidVersion == "" ? "—" : $"{d.androidVersion} (SDK {d.sdk})");
        Line(L("label.battery"), DevicesView.Battery(d) + (d.batteryStatus == "" ? "" : " · " + d.batteryStatus) + (d.batteryTempC is { } t ? $" · {t:0.0} °C" : ""));
        Line(L("label.link"), link is { connected: true } ? $"{L("label.connected")} · {(link.viaUsb ? "USB" : "Wi-Fi")} · {link.address}" : L(link == null && d.linkConnected ? "label.connected" : "label.disconnected"));
        if (clip != "") Line(L("tab.clipboard"), clip);
        if (d.product is { Length: > 0 } p) Line(L("label.product"), p);
        foreach (var v in volumes) Line(v.label, v.totalBytes > 0 ? L("label.free_of", Bytes(v.freeBytes), Bytes(v.totalBytes)) : v.path);
        if (volume.Length == 2) Line(L("label.volume"), $"{volume[0]} / {volume[1]}");

        var act = new WrapPanel();
        void Act(string text, Action f, bool on = true) => act.Children.Add(Ui.Button(text, f).Margin(0, 0, 8, 8).Do(b => b.IsEnabled = on));
        if (d.state == DeviceState.Device)
        {
            Act(L("action.open_files"), () => { model.Select(serial); model.OpenInExplorer(); });
            if (model.Mounted.Contains(serial)) Act(L("action.unmount"), () => model.Unmount(serial));
            Act(L("action.mirror"), () => { window?.Close(); model.Select(serial); MirrorWindow.Open(model); });
            Act(L("action.screenshot"), () => model.Run(L("action.screenshot"), c => c.Screenshot(serial, Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory)), Native.ShowInExplorer),
                d.transport != Transport.Link);
            if (d.transport == Transport.Usb)
            {
                Act(L("label.wireless_adb"), () => model.Run(L("label.wireless_adb"), c => c.EnableWireless(serial), a => model.Flash(L("msg.wireless_on", a))));
                Act(L("action.pair"), () => { window?.Close(); model.StartPairing(serial); });
            }
        }
        body.Content = Ui.Column(14,
            Ui.Row(14, Ui.Icon("\uE8EA", 34, Ui.Accent), Ui.Column(0, Ui.Label(d.name, 20, true), Ui.Label($"{d.manufacturer} {d.model}".Trim(), brush: Ui.Secondary))),
            d.hint == "" ? null : Ui.Label(d.state == DeviceState.Unauthorized ? L("hint.unauthorized") : d.hint, brush: Ui.Warn),
            // Link down with a reason: offer to pair again.
            link is { connected: false, lastError.Length: > 0 } ? Ui.Bar(Ui.Label(link.lastError, brush: Ui.Warn), Ui.Button(L("action.pair_again"), () => { window?.Close(); model.PairAgain(d); })) : null,
            g, act.Children.Count > 0 ? act : null, close);
    }
}
