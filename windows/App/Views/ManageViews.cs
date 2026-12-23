using System.IO;
using System.Windows;
using System.Windows.Controls;
using uniffi.droiddeck_core;
using static DroidDeckApp.Text;

namespace DroidDeckApp.Views;

sealed record AppRow(AppInfo App)
{
    public string Title => App.label == "" ? App.package : App.label;
    public string Version => App.versionName == "" ? App.versionCode : $"{App.versionName} ({App.versionCode})";
}

sealed class AppsView : ContentControl
{
    readonly AppModel model;
    readonly DataGrid table;
    readonly TextBox search = Ui.Input(L("label.search"), 260);
    readonly ProgressBar busy = new() { IsIndeterminate = true, Visibility = Visibility.Collapsed };
    AppInfo[] apps = [];
    bool system;
    string phone = "";

    public AppsView(AppModel model)
    {
        this.model = model;
        Focusable = false;
        table = Ui.Table(
            Ui.Custom<AppRow>(L("apps.app"), r => Ui.Row(10,
                r.App.iconPng.Length > 0 && Ui.Picture(new MemoryStream(r.App.iconPng), 48) is { } i ? new Image { Source = i, Width = 28, Height = 28 } : Ui.Icon("\uE71D", 24, Ui.Secondary),
                Ui.Column(0, Ui.Label(r.Title, wrap: false), r.App.label == "" ? null : Ui.Small(r.App.package))).Margin(8, 4, 8, 4), sort: "Title"),
            Ui.Col(L("label.version"), "Version", 170),
            Ui.Custom<AppRow>("", r => Ui.Row(6,
                Ui.Button(L("action.open"), () => Run(L("action.open"), (c, s) => c.LaunchApp(s, r.App.package))),
                Ui.Button(L("action.backup"), () => Backup(r.App)),
                // DroidDeck itself can't be removed from here: that would wipe every pairing.
                r.App.system || r.App.package == "za.co.hbit.droiddeck" ? null : Ui.Button(L("action.uninstall"), () => Uninstall(r.App))), 330));
        search.TextChanged += (_, _) => Fill();
        Content = Ui.Layout(
            (Ui.Bar(Ui.Row(12, Ui.WithHint(search), Ui.Check(L("apps.system"), false, v => { system = v; Load(); })),
                Ui.Row(8, Ui.Button(L("action.install_apk"), () => { foreach (var f in Dialogs.PickFiles("APK|*.apk")) model.InstallApk(f, true); }),
                    // A folder of split APKs, as Back up APK saves them, installs together.
                    Ui.Button(L("action.install_apk_folder"), () => { if (Dialogs.PickFolder() is { } d) model.InstallApk(d, true); }),
                    Ui.IconButton("\uE72C", L("action.refresh"), Load))), false),
            (Ui.Small(L("label.drop_apk")).Margin(0, 8, 0, 8), false), (busy, false), (table, true));
        model.Changed += w => { if (w == "devices" && IsVisible && model.SelectedPhone != phone) Load(); };
        IsVisibleChanged += (_, _) => { if (IsVisible && model.SelectedPhone != phone) Load(); };
    }

    void Run(string what, Action<DroidDeck, string> f, Action? done = null) { if (model.Selected is { } d) model.Run(what, c => f(c, d.serial), done); }

    void Load()
    {
        if (model.Selected is not { } d) return;
        phone = model.SelectedPhone!;
        bool sys = system;
        busy.Visibility = Visibility.Visible;
        void Stop() => busy.Visibility = Visibility.Collapsed;
        model.Run(L("tab.apps"), c => c.ListApps(d.serial, sys), a => { Stop(); if (sys == system) { apps = a; Fill(); } }, Stop);
    }

    void Fill()
    {
        var q = search.Text.Trim();
        table.ItemsSource = apps.Where(a => q == "" || a.package.Contains(q, StringComparison.OrdinalIgnoreCase) || a.label.Contains(q, StringComparison.CurrentCultureIgnoreCase)).Select(a => new AppRow(a)).ToList();
    }

    void Uninstall(AppInfo a)
    {
        if (Dialogs.Ask(L("apps.uninstall_q", a.label == "" ? a.package : a.label), L("apps.uninstall_info", a.package), L("action.uninstall"), L("action.cancel")) == 0)
            Run(L("action.uninstall"), (c, s) => c.UninstallApp(s, a.package), Load);
    }

    void Backup(AppInfo a)
    {
        if (model.Selected is not { } d || Dialogs.PickFolder() is not { } dir) return;
        model.Run(L("action.backup"), c => { var p = c.BackupApp(d.serial, a.package, dir); Native.MarkAsDownload(p); return p; }, Native.ShowInExplorer);
    }
}

sealed record LogRow(TransferLogEntry E)
{
    public string Time => Date(E.ts);
    public string Direction => E.direction;
    public string Local => E.localPath;
    public string Phone => E.remotePath;
    public string Size => Bytes(E.bytes);
    public string Status => E.error == "" ? E.status : $"{E.status}: {E.error}";
    public long Ts => E.ts;
    public ulong RawSize => E.bytes;
}

sealed class TransfersView : ContentControl
{
    readonly AppModel model;
    readonly StackPanel queue = new();
    readonly Dictionary<ulong, (ProgressBar Bar, TextBlock Text, StackPanel Buttons, TransferState State)> rows = [];
    readonly DataGrid table;
    readonly TextBox search = Ui.Input(L("label.search_log"), 200);
    TransferLogEntry[] log = [];

    public TransfersView(AppModel model)
    {
        this.model = model;
        Focusable = false;
        table = Ui.Table(Ui.Col(L("col.time"), "Time", 150, "Ts"), Ui.Col("", "Direction", 70), Ui.Col(L("col.local"), "Local"), Ui.Col(L("col.phone"), "Phone"),
            Ui.Col(L("col.size"), "Size", 90, "RawSize", true), Ui.Col(L("col.status"), "Status", 200));
        search.TextChanged += (_, _) => FillLog();
        Content = Ui.Layout(
            (Ui.Bar(Ui.Label(L("transfers.queue"), 16, true), Ui.Button(L("action.clear"), Clear)), false),
            (Ui.Scroll(queue).Margin(0, 8), true),
            (Ui.Bar(Ui.Label(L("transfers.log"), 16, true), Ui.Row(8, Ui.WithHint(search), Ui.Button(L("action.refresh"), LoadLog),
                Ui.Button(L("action.clear_log"), () => { model.Core?.ClearTransferLog(); LoadLog(); }))).Margin(0, 14, 0, 8), false),
            (table, true));
        model.TransferChanged += (t, was) => { Show(t); if (IsVisible && was != t.state && t.state is not (TransferState.Running or TransferState.Queued)) LoadLog(); };
        IsVisibleChanged += (_, _) => { if (IsVisible) LoadLog(); };
        foreach (var t in model.Transfers.Values.OrderBy(t => t.id)) Show(t);
    }

    void LoadLog() { log = model.Core?.TransferLog(500) ?? []; FillLog(); }

    void FillLog()
    {
        var q = search.Text.Trim();
        table.ItemsSource = log.Where(e => $"{e.localPath} {e.remotePath} {e.status} {e.error} {e.device}".Contains(q, StringComparison.CurrentCultureIgnoreCase)).Select(e => new LogRow(e)).ToList();
    }

    void Clear()
    {
        model.Core?.ClearFinishedTransfers();
        foreach (var id in model.Transfers.Values.Where(t => t.state is not (TransferState.Queued or TransferState.Running)).Select(t => t.id).ToList()) model.Transfers.Remove(id);
        rows.Clear();
        queue.Children.Clear();
        foreach (var t in model.Transfers.Values.OrderBy(t => t.id)) Show(t);
    }

    /// Changes a row in place: progress arrives several times a second.
    void Show(TransferInfo t)
    {
        bool fresh = !rows.TryGetValue(t.id, out var r);
        if (fresh)
        {
            r = (new ProgressBar { Height = 4, Maximum = 1 }, Ui.Small(""), new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center }, t.state);
            queue.Children.Insert(0, Ui.Card(Ui.Bar(Ui.Column(5,
                Ui.Row(8, Ui.Icon(t.direction == TransferDirection.Push ? "\uE898" : "\uE896", 14, Ui.Accent), Ui.Label(t.name, wrap: false)), r.Bar, r.Text), r.Buttons.Margin(14)), 12).Margin(0, 0, 0, 8));
        }
        bool active = t.state is TransferState.Queued or TransferState.Running;
        r.Bar.Visibility = active ? Visibility.Visible : Visibility.Collapsed;
        r.Bar.Value = t.totalBytes > 0 ? (double)t.doneBytes / t.totalBytes : 0;
        r.Text.Text = Status(t);
        r.Text.Colour(TextBlock.ForegroundProperty, t.state == TransferState.Failed ? Ui.Bad : Ui.Secondary);
        if (fresh || r.State != t.state)
        {
            r.Buttons.Children.Clear();
            if (active) r.Buttons.Children.Add(Ui.Button(L("action.cancel"), () => model.Core?.CancelTransfer(t.id)));
            if (t.state is TransferState.Failed or TransferState.Cancelled) r.Buttons.Children.Add(Ui.Button(L("action.retry"), () => model.Core?.RetryTransfer(t.id)));
            if (t.direction == TransferDirection.Pull && (t.state == TransferState.Done || t.filesDone > 0))
                r.Buttons.Children.Add(Ui.IconButton("\uE8B7", L("action.show_in_folder"), () => Native.ShowInExplorer(model.Transfers.GetValueOrDefault(t.id, t).localPath)).Margin(6));
        }
        rows[t.id] = r with { State = t.state };
    }

    static string Status(TransferInfo t)
    {
        var files = t.filesTotal > 1 ? " · " + L("transfers.files", t.filesDone, t.filesTotal) : "";
        var skipped = t.filesSkipped > 0 ? $" · {t.filesSkipped} {L("label.skipped")}" : "";
        return t.state switch
        {
            TransferState.Queued => L("transfers.queued"),
            TransferState.Running => L("transfers.of", Bytes(t.doneBytes), Bytes(t.totalBytes)) + $" · {Bytes(t.bytesPerSec)}/s" + (t.etaSecs > 0 ? $" · {Duration(t.etaSecs)} {L("label.left")}" : "")
                + files + (t.currentFile == "" || t.filesTotal <= 1 ? "" : " · " + t.currentFile),
            TransferState.Done when t.filesDone == 0 && t.filesSkipped > 0 => L("transfers.already_there") + skipped,
            TransferState.Done => L("transfers.done") + " · " + Bytes(t.doneBytes) + files + skipped,
            TransferState.Failed => L("transfers.failed", t.error),
            _ => L("transfers.cancelled"),
        };
    }
}

sealed class SyncView : ContentControl
{
    readonly AppModel model;
    readonly StackPanel pairs = new(), review = new();

    static string Word(SyncDirection d) => L(d switch { SyncDirection.PhoneToDesktop => "sync.phone_to_mac", SyncDirection.DesktopToPhone => "sync.mac_to_phone", _ => "sync.two_way" });
    static string Word(SyncActionKind k) => L(k switch
    {
        SyncActionKind.CopyToPhone => "sync.copy_to_phone",
        SyncActionKind.CopyToDesktop => "sync.copy_to_mac",
        SyncActionKind.DeleteOnPhone => "sync.delete_on_phone",
        SyncActionKind.DeleteOnDesktop => "sync.delete_on_mac",
        _ => "sync.conflict",
    });

    public SyncView(AppModel model)
    {
        this.model = model;
        Focusable = false;
        var add = Ui.Button(L("action.add"), Add, "\uE710");
        add.HorizontalAlignment = HorizontalAlignment.Left;
        Content = Ui.Scroll(Ui.Column(14, add, pairs, review));
        IsVisibleChanged += (_, _) => { if (IsVisible) Load(); };
    }

    void Load()
    {
        pairs.Children.Clear();
        foreach (var p in model.Core?.SyncPairs() ?? [])
            pairs.Children.Add(Ui.Card(Ui.Bar(Ui.Column(3,
                Ui.Label($"{p.localDir}  ⇄  {p.remoteDir}"),
                Ui.Small($"{model.NameOf(p.device)} · {Word(p.direction)}{(p.autoRun ? " · " + L("sync.auto_5min") : "")}"),
                p.lastRun > 0 ? Ui.Small(L("sync.last_run", Date(p.lastRun), p.lastResult), p.lastResult.Contains("error") ? Ui.Warn : Ui.Secondary) : null),
                Ui.Row(6, Ui.Button(L("action.plan"), () => Plan(p)), Ui.IconButton("\uE74D", L("action.delete"), () => { model.Core?.RemoveSyncPair(p.id); review.Children.Clear(); Load(); })))).Margin(0, 0, 0, 8));
    }

    void Plan(SyncPairInfo p) => model.Run(L("tab.sync"), c => c.PlanSync(p.id), actions =>
    {
        review.Children.Clear();
        if (actions.Length == 0) { model.Flash(L("sync.in_sync")); return; }
        var approved = actions.Where(a => !a.needsReview).Select(a => a.relPath).ToHashSet();
        var list = new ListBox { MaxHeight = 380, BorderThickness = new Thickness(0), Background = null };
        void Fill()
        {
            list.Items.Clear();
            foreach (var a in actions)
                list.Items.Add(Ui.Check($"{Word(a.kind)}: {a.relPath}{(a.size > 0 ? $" ({Bytes(a.size)})" : "")}", approved.Contains(a.relPath), v => { if (v) approved.Add(a.relPath); else approved.Remove(a.relPath); })
                    .Do(c => { if (a.needsReview) c.Colour(ForegroundProperty, Ui.Warn); }));
        }
        Fill();
        Button? apply = null;
        apply = Ui.Button(L("action.apply"), () =>
        {
            var chosen = actions.Where(a => approved.Contains(a.relPath)).ToArray();
            apply!.IsEnabled = false;
            model.Run(L("tab.sync"), c => c.ApplySync(p.id, chosen), errors =>
            {
                review.Children.Clear();
                Load();
                model.Flash(errors.Length == 0 ? L("sync.done", chosen.Length) : L("sync.done_errors", errors.Length, errors[0]));
            }, () => apply.IsEnabled = true);
        }, accent: true);
        review.Children.Add(Ui.Card(Ui.Column(8,
            Ui.Bar(Ui.Column(2, Ui.Label(L("sync.changes", actions.Length), 16, true), Ui.Small(L("label.review_deletes"), Ui.Warn)),
                Ui.Row(6, Ui.Button(L("action.select_all"), () => { approved = actions.Select(a => a.relPath).ToHashSet(); Fill(); }), Ui.Button(L("action.select_none"), () => { approved.Clear(); Fill(); }),
                    Ui.Button(L("action.cancel"), review.Children.Clear), apply)), list)));
    });

    void Add()
    {
        if (model.Selected is not { } d) { model.Flash(L("hint.no_devices")); return; }
        var local = Ui.Input(L("sync.mac_folder"));
        var remote = Ui.Input(L("sync.phone_folder"));
        remote.Text = "/storage/emulated/0/DCIM/Camera";
        SyncDirection[] ways = [SyncDirection.PhoneToDesktop, SyncDirection.DesktopToPhone, SyncDirection.TwoWay];
        var way = new ComboBox { ItemsSource = ways.Select(Word).ToList(), SelectedIndex = 0 }.Tip(L("sync.direction"));
        var auto = Ui.Check(L("sync.auto_run"), true, _ => { });
        var err = Ui.Small("", Ui.Bad);
        Window? w = null;
        var ok = Ui.Button("OK", () =>
        {
            var (l, r) = (local.Text.Trim(), remote.Text.Trim());
            if (!Path.IsPathFullyQualified(l) || !Directory.Exists(l)) { err.Text = L("sync.bad_local"); return; }
            if (!r.StartsWith('/')) { err.Text = L("sync.bad_remote"); return; }
            try { model.Core!.AddSyncPair(d.serial, l, r, ways[way.SelectedIndex], auto.IsChecked == true); }
            catch (CoreException e) { err.Text = AppModel.Describe(e); return; }
            w!.Close();
            Load();
        }, accent: true);
        var row = Ui.Row(8, ok, Ui.Button(L("action.cancel"), () => w!.Close()));
        row.HorizontalAlignment = HorizontalAlignment.Right;
        w = Dialogs.Window(L("tab.sync"), Ui.Column(8,
            Ui.Label(L("sync.mac_folder")), Ui.Bar(Ui.WithHint(local), Ui.Button(L("action.choose"), () => { if (Dialogs.PickFolder() is { } f) local.Text = f; }).Margin(8)),
            Ui.Label(L("sync.phone_folder")), Ui.WithHint(remote), Ui.Label(L("sync.direction")), way, auto, err, row), 540);
        w.ShowDialog();
    }
}

sealed record ContactRow(ContactInfo C)
{
    public string Name => C.name;
    public string Phone => string.Join(", ", C.phones);
    public string Email => string.Join(", ", C.emails);
    public string Organisation => C.organization;
}

sealed class ContactsView : ContentControl
{
    public ContactsView(AppModel model)
    {
        Focusable = false;
        ContactInfo[] all = [];
        var search = Ui.Input(L("label.search"), 260);
        var busy = new ProgressBar { IsIndeterminate = true, Visibility = Visibility.Collapsed };
        var empty = Ui.Label(L("contacts.empty"), brush: Ui.Secondary).Margin(0, 12);
        var table = Ui.Table(Ui.Col(L("col.name"), "Name"), Ui.Col(L("col.phone"), "Phone"), Ui.Col(L("col.email"), "Email"), Ui.Col(L("col.organisation"), "Organisation"));
        void Fill()
        {
            var q = search.Text.Trim();
            table.ItemsSource = all.Where(c => q == "" || c.name.Contains(q, StringComparison.CurrentCultureIgnoreCase) || c.phones.Any(p => p.Contains(q))).Select(c => new ContactRow(c)).ToList();
            empty.Visibility = all.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
        }
        search.TextChanged += (_, _) => Fill();
        table.Menu<ContactRow>((m, rows) => { foreach (var p in rows.SelectMany(r => r.C.phones).Take(6)) m.Items.Add(Ui.Item($"{L("action.copy")}: {p}", () => { Native.WriteClipboard(p); model.Flash(L("msg.copied")); }, "\uE8C8")); });
        Content = Ui.Layout(
            (Ui.Bar(Ui.Row(12, Ui.WithHint(search)), Ui.Row(8,
                Ui.Button(L("contacts.load"), () =>
                {
                    if (model.Selected is not { } d) return;
                    busy.Visibility = Visibility.Visible;
                    void Stop() => busy.Visibility = Visibility.Collapsed;
                    model.Run(L("tab.contacts"), c => c.Contacts(d.serial), c => { Stop(); all = [.. c.OrderBy(x => x.name, StringComparer.CurrentCultureIgnoreCase)]; Fill(); }, Stop);
                }),
                Ui.Button(L("action.export"), () =>
                {
                    if (model.Selected is { } d && Dialogs.SaveAs("Contacts.vcf") is { } to) model.Run(L("action.export"), c => c.ExportContacts(d.serial, to), n => model.Flash(L("contacts.exported", n)));
                }))), false),
            (busy.Margin(0, 8), false), (empty, false), (table.Margin(0, 8), true));
        Fill();
    }
}
