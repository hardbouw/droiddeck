using System.ComponentModel;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using uniffi.droiddeck_core;
using DroidDeckApp.Views;
using Forms = System.Windows.Forms;
using static DroidDeckApp.Text;

namespace DroidDeckApp;

sealed class MainWindow : Window
{
    public readonly AppModel Model;
    readonly ListBox nav = new() { BorderThickness = new Thickness(0), Background = null };
    readonly ContentControl page = new() { Focusable = false };
    readonly TextBlock title = Ui.Label("", 28, true), subtitle = Ui.Label("", 14, brush: Ui.Secondary);
    readonly ComboBox phones = new() { MinWidth = 220 };
    readonly TextBlock foot = Ui.Small("");
    readonly TextBlock toastText = Ui.Label("");
    readonly Border toast;
    readonly StackPanel actions;
    readonly Forms.NotifyIcon tray;
    readonly Dictionary<Page, UIElement> pages = [];
    Window? pairing;
    bool filling, quitting, toldAboutTray;
    string? notifyFile;
    int toastNumber;

    static readonly (string Group, Page[] Pages)[] Groups =
    [
        ("nav.workspace", [Page.Devices, Page.Files, Page.Photos, Page.Clipboard]),
        ("nav.phone", [Page.Contacts, Page.Apps]),
        ("nav.tools", [Page.Mirror, Page.Transfers, Page.Sync, Page.SpeedTest]),
        ("nav.preferences", [Page.Settings]),
    ];

    static (string Title, string Sub, string Glyph) Info(Page p) => p switch
    {
        Page.Devices => ("tab.devices", "sub.devices", "\uE8EA"),
        Page.Files => ("tab.files", "sub.files", "\uE8B7"),
        Page.Photos => ("tab.photos", "sub.photos", "\uE91B"),
        Page.Clipboard => ("tab.clipboard", "sub.clipboard", "\uE77F"),
        Page.Contacts => ("tab.contacts", "sub.contacts", "\uE77B"),
        Page.Apps => ("tab.apps", "sub.apps", "\uE71D"),
        Page.Mirror => ("action.mirror", "sub.mirror", "\uE7F4"),
        Page.Transfers => ("tab.transfers", "sub.transfers", "\uE8AB"),
        Page.Sync => ("tab.sync", "sub.sync", "\uE895"),
        Page.SpeedTest => ("tab.speed_test", "sub.speed_test", "\uE9D9"),
        _ => ("tab.settings", "sub.settings", "\uE713"),
    };

    public MainWindow(AppModel model)
    {
        Model = model;
        Title = "DroidDeck";
        Width = 1180; Height = 800; MinWidth = 940; MinHeight = 620;
        WindowStartupLocation = WindowStartupLocation.CenterScreen;
        Icon = BitmapFrame.Create(new Uri("pack://application:,,,/DroidDeck.ico"));

        var item = (Style)System.Windows.Markup.XamlReader.Parse("""
            <Style TargetType="ListBoxItem" xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml">
              <Setter Property="FocusVisualStyle" Value="{DynamicResource {x:Static SystemParameters.FocusVisualStyleKey}}"/>
              <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="ListBoxItem">
                <Border x:Name="B" CornerRadius="6" Padding="10,7" Margin="0,1" Background="Transparent"><Grid>
                  <Border x:Name="A" Width="3" Height="16" CornerRadius="2" Margin="-10,0,0,0" HorizontalAlignment="Left" Background="{DynamicResource AccentFillColorDefaultBrush}" Visibility="Hidden"/>
                  <ContentPresenter/></Grid></Border>
                <ControlTemplate.Triggers>
                  <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="B" Property="Background" Value="{DynamicResource SubtleFillColorSecondaryBrush}"/></Trigger>
                  <Trigger Property="IsSelected" Value="True"><Setter TargetName="B" Property="Background" Value="{DynamicResource ControlFillColorDefaultBrush}"/><Setter TargetName="A" Property="Visibility" Value="Visible"/></Trigger>
                </ControlTemplate.Triggers></ControlTemplate></Setter.Value></Setter>
            </Style>
            """);
        nav.ItemContainerStyle = item;
        ScrollViewer.SetHorizontalScrollBarVisibility(nav, ScrollBarVisibility.Disabled);
        foreach (var (group, list) in Groups)
        {
            nav.Items.Add(new ListBoxItem { Content = Ui.Small(L(group)), IsEnabled = false, Focusable = false, Margin = new Thickness(0, 4, 0, 0) });
            foreach (var p in list)
            {
                var i = new ListBoxItem { Content = Ui.Row(12, Ui.Icon(Info(p).Glyph), Ui.Label(L(Info(p).Title))), Tag = p };
                AutomationProperties.SetName(i, L(Info(p).Title));
                nav.Items.Add(i);
            }
        }
        nav.SelectionChanged += (_, _) => { if (nav.SelectedItem is ListBoxItem { Tag: Page p } && p != Model.Page) Model.Go(p); };

        AutomationProperties.SetName(phones, L("label.phone_picker"));
        phones.SelectionChanged += (_, _) => { if (!filling && phones.SelectedItem is ComboBoxItem { Tag: string s }) Model.Select(s); };
        actions = Ui.Row(6,
            Ui.IconButton("\uE724", L("action.send_file"), () => Model.SendFilesToPhone()),
            Ui.IconButton("\uE898", L("action.clip_push"), Model.PushClipboard),
            Ui.IconButton("\uE896", L("action.clip_pull"), Model.PullClipboard),
            Ui.IconButton("\uE8DA", L("action.open_files"), Model.OpenInExplorer));

        var side = Ui.Layout(
            (Ui.Row(12, new Image { Source = Icon, Width = 32, Height = 32 }, Ui.Column(0, Ui.Label("DroidDeck", 16, true), Ui.Small(L("app.tagline")))).Margin(20, 20, 12, 8), false),
            (nav.Margin(8, 0, 4), true),
            (foot.Margin(20, 8, 12, 16), false));
        var head = Ui.Bar(Ui.Column(2, title, subtitle), Ui.Row(12, phones, actions).Do(r => r.VerticalAlignment = VerticalAlignment.Center)).Margin(28, 22, 28, 16);
        var main = Ui.Layout((head, false), (page.Margin(28, 0, 14, 20), true));
        toast = new Border
        {
            Child = toastText, CornerRadius = new CornerRadius(8), Padding = new Thickness(16, 10, 16, 10), BorderThickness = new Thickness(1), MaxWidth = 640,
            HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(20, 0, 20, 24), Opacity = 0, IsHitTestVisible = false,
        }.Colour(Border.BackgroundProperty, "SolidBackgroundFillColorQuarternaryBrush").Colour(Border.BorderBrushProperty, "SurfaceStrokeColorDefaultBrush");
        AutomationProperties.SetLiveSetting(toastText, AutomationLiveSetting.Polite);

        var g = new Grid { ColumnDefinitions = { new ColumnDefinition { Width = new GridLength(232) }, new ColumnDefinition() } };
        Grid.SetColumn(main, 1);
        Grid.SetColumnSpan(toast, 2);
        g.Children.Add(side);
        g.Children.Add(main);
        g.Children.Add(toast);
        Content = g;

        AllowDrop = true;
        DragOver += (_, e) => { e.Effects = e.Data.GetDataPresent(DataFormats.FileDrop) && !e.Data.GetDataPresent(FilesView.FromPhone) ? DragDropEffects.Copy : DragDropEffects.None; e.Handled = true; };
        Drop += (_, e) =>
        {
            if (e.Data.GetDataPresent(FilesView.FromPhone) || e.Data.GetData(DataFormats.FileDrop) is not string[] files) return;
            Dispatcher.BeginInvoke(() => Model.TakeFiles(files)); // after the drop, so Explorer isn't kept waiting
        };

        tray = new Forms.NotifyIcon { Text = "DroidDeck", Icon = new System.Drawing.Icon(Application.GetResourceStream(new Uri("pack://application:,,,/DroidDeck.ico")).Stream, Forms.SystemInformation.SmallIconSize), Visible = true };
        tray.MouseClick += (_, e) => { if (e.Button == Forms.MouseButtons.Left) Open(); };
        tray.BalloonTipClicked += (_, _) => { if (notifyFile is { } f) Native.ShowInExplorer(f); else Open(); };
        tray.ContextMenuStrip = new Forms.ContextMenuStrip();
        tray.ContextMenuStrip.Opening += (_, e) => { FillTray(tray.ContextMenuStrip.Items); e.Cancel = false; };
        FillTray(tray.ContextMenuStrip.Items);

        Model.Changed += OnChanged;
        Model.Toast += ShowToast;
        Model.Notify += (t, text, file) => { notifyFile = file; tray.ShowBalloonTip(5000, t, text == "" ? " " : text, Forms.ToolTipIcon.None); };
        Model.Pairing += ShowPairing;
        Closing += OnClosing;
        PreviewKeyDown += (_, e) => { if (e.Key == Key.Q && Keyboard.Modifiers == ModifierKeys.Control) Quit(); };
        OnChanged("devices");
        OnChanged("page");
    }

    // ---------------- window and tray ----------------

    public void Open()
    {
        Show();
        if (WindowState == WindowState.Minimized) WindowState = WindowState.Normal;
        Activate();
    }

    void OnClosing(object? s, CancelEventArgs e)
    {
        if (quitting) return;
        // Clipboard sync and the phone link keep working from the icon near the clock.
        e.Cancel = true;
        Hide();
        if (toldAboutTray) return;
        toldAboutTray = true;
        notifyFile = null;
        tray.ShowBalloonTip(5000, L("msg.bg_title"), L("msg.bg_body"), Forms.ToolTipIcon.None);
    }

    public void Quit()
    {
        quitting = true;
        tray.Visible = false;
        tray.Dispose();
        foreach (var w in Application.Current.Windows.OfType<Window>().ToArray()) w.Close();
        Application.Current.Shutdown();
    }

    void FillTray(Forms.ToolStripItemCollection items)
    {
        items.Clear();
        void Add(string text, Action f, bool on = true) => items.Add(new Forms.ToolStripMenuItem(text, null, (_, _) => Dispatcher.BeginInvoke(f)) { Enabled = on });
        if (Model.Devices.Length == 0) Add(L("hint.no_devices"), () => { }, false);
        foreach (var d in Model.Devices)
        {
            if (d.state == DeviceState.Device)
                items.Add(new Forms.ToolStripMenuItem($"{d.name} — {DevicesView.Battery(d)} · {DevicesView.Route(d.transport)}", null, (_, _) => Dispatcher.BeginInvoke(() => Model.Select(d.serial))) { Checked = Model.Selected?.serial == d.serial });
            else Add($"{d.name} — {DevicesView.State(d.state)}", () => { }, false);
        }
        items.Add(new Forms.ToolStripSeparator());
        bool ready = Model.Selected != null;
        Add(L("action.send_file"), () => Model.SendFilesToPhone(), ready);
        Add(L("action.clip_push"), Model.PushClipboard, ready);
        Add(L("action.clip_pull"), Model.PullClipboard, ready);
        Add(L("action.open_files"), Model.OpenInExplorer, ready);
        Add(L("action.mirror"), () => MirrorWindow.Open(Model), ready);
        items.Add(new Forms.ToolStripSeparator());
        Add(L("action.open_droiddeck"), Open);
        Add(L("action.quit"), Quit);
    }

    // ---------------- content ----------------

    void OnChanged(string what)
    {
        if (what == "devices")
        {
            filling = true;
            phones.Items.Clear();
            foreach (var d in Model.Ready)
            {
                phones.Items.Add(new ComboBoxItem { Content = d.name + (d.batteryPercent is { } b ? $" · {b}%" : ""), Tag = d.serial });
                if (Model.Selected?.serial == d.serial) phones.SelectedIndex = phones.Items.Count - 1;
            }
            if (phones.Items.Count == 0) { phones.Items.Add(new ComboBoxItem { Content = L("label.ready_to_connect") }); phones.SelectedIndex = 0; }
            phones.IsEnabled = actions.IsEnabled = Model.Ready.Length > 0;
            filling = false;
            foot.Text = Model.Selected?.name ?? L("label.ready_to_connect");
            tray.Text = Model.Selected is { } s ? Shorten($"DroidDeck — {s.name} {DevicesView.Battery(s)}") : "DroidDeck";
            ShowPage();
        }
        if (what == "page")
        {
            foreach (ListBoxItem i in nav.Items) if (i.Tag is Page p && p == Model.Page) i.IsSelected = true;
            title.Text = L(Info(Model.Page).Title);
            subtitle.Text = L(Info(Model.Page).Sub);
            ShowPage();
        }
    }

    // The tray allows 127 characters.
    static string Shorten(string s) => s.Length > 120 ? s[..120] : s;

    void ShowPage()
    {
        if (Model.StartError is { } err) { page.Content = Ui.Label(L("msg.core_failed", err), brush: Ui.Bad); return; }
        var p = Model.Page;
        bool needsPhone = p is Page.Files or Page.Photos or Page.Apps or Page.Contacts or Page.Mirror;
        if (needsPhone && Model.Ready.Length == 0)
        {
            var box = Ui.Column(12, Ui.Icon(Info(p).Glyph, 44, Ui.Secondary), Ui.Label(L("label.connect_phone"), 18, true), Ui.Label(L("hint.connect_workspace"), brush: Ui.Secondary),
                Ui.Button(L("action.view_devices"), () => Model.Go(Page.Devices), accent: true));
            foreach (FrameworkElement c in box.Children) c.HorizontalAlignment = HorizontalAlignment.Center;
            box.HorizontalAlignment = HorizontalAlignment.Center;
            box.VerticalAlignment = VerticalAlignment.Center;
            page.Content = box;
            return;
        }
        // Each screen is made once and kept, so going back finds it as it was.
        if (!pages.TryGetValue(p, out var view))
            pages[p] = view = p switch
            {
                Page.Devices => new DevicesView(Model),
                Page.Files => new FilesView(Model),
                Page.Photos => new PhotosView(Model),
                Page.Clipboard => new ClipboardView(Model),
                Page.Contacts => new ContactsView(Model),
                Page.Apps => new AppsView(Model),
                Page.Mirror => new MirrorPage(Model),
                Page.Transfers => new TransfersView(Model),
                Page.Sync => new SyncView(Model),
                Page.SpeedTest => new SpeedTestView(Model),
                _ => new SettingsView(Model),
            };
        if (!ReferenceEquals(page.Content, view)) page.Content = view;
    }

    void ShowToast(string text)
    {
        toastText.Text = text;
        toast.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(150)));
        int n = ++toastNumber;
        Model.After(4, () => { if (n == toastNumber) toast.BeginAnimation(OpacityProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(250))); });
    }

    void ShowPairing(PairingTicket? t)
    {
        var old = pairing;
        pairing = null;
        old?.Close();
        if (t == null) return;
        if (!IsVisible) Open();
        var w = Dialogs.Window(L("action.pair"), Ui.Column(12,
            Ui.Label(L("label.scan_qr"), brush: Ui.Secondary),
            new Image { Source = Ui.Picture(t.qrPngPath), Width = 300, Height = 300 },
            Ui.Small(L("label.desktop_cert", t.fingerprint)),
            Ui.Button(L("action.cancel"), () => pairing?.Close())), 400);
        foreach (FrameworkElement c in ((StackPanel)((Border)w.Content).Child).Children) c.HorizontalAlignment = HorizontalAlignment.Center;
        pairing = w;
        w.Closed += (_, _) =>
        {
            if (pairing != w) return; // paired, or a newer code took its place
            pairing = null;
            Model.Run(L("action.pair"), c => c.StopPairing());
        };
        w.Show();
    }
}
