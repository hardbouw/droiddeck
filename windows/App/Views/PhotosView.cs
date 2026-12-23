using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using uniffi.droiddeck_core;
using static DroidDeckApp.Text;

namespace DroidDeckApp.Views;

sealed class PhotosView : ContentControl
{
    const int Tile = 136;
    readonly AppModel model;
    readonly ComboBox albums = new() { Width = 200 };
    readonly TextBlock counts = Ui.Small(""), error = Ui.Label("", brush: Ui.Bad);
    readonly ListBox grid = new() { SelectionMode = SelectionMode.Extended, BorderThickness = new Thickness(0), Background = null, HorizontalContentAlignment = HorizontalAlignment.Stretch };
    readonly ProgressBar busy = new() { IsIndeterminate = true, Visibility = Visibility.Collapsed };
    readonly Button importPicked, importNew, importAll;
    readonly HashSet<string> picked = [];
    readonly SemaphoreSlim slots = new(3); // thumbnails at a time
    PhotoItem[] items = [];
    HashSet<string> imported = [];
    string? folder;
    string phone = "", all = L("photos.all");
    int perRow, generation, last = -1;

    List<PhotoItem> Shown => albums.SelectedItem is string a && a != all ? items.Where(i => i.album == a).ToList() : [.. items];

    public PhotosView(AppModel model)
    {
        this.model = model;
        Focusable = false;
        importPicked = Ui.Button(L("action.import"), () => Import(Shown.Where(i => picked.Contains(i.path)), true));
        importNew = Ui.Button(L("action.import_new"), () => Import(Shown.Where(i => !imported.Contains(i.path)), folder == null));
        importAll = Ui.Button(L("action.import_all"), () => Import(Shown, true));
        albums.SelectionChanged += (_, _) => Fill();
        // Rows of tiles, so only the rows on screen exist (albums can hold thousands of photos).
        grid.SetValue(VirtualizingPanel.ScrollUnitProperty, ScrollUnit.Pixel);
        VirtualizingPanel.SetVirtualizationMode(grid, VirtualizationMode.Standard);
        ScrollViewer.SetHorizontalScrollBarVisibility(grid, ScrollBarVisibility.Disabled);
        var row = new FrameworkElementFactory(typeof(ContentControl));
        row.SetValue(FocusableProperty, false);
        row.SetBinding(ContentProperty, new System.Windows.Data.Binding { Converter = new RowMaker(this) });
        grid.ItemTemplate = new DataTemplate { VisualTree = row };
        var plain = new Style(typeof(ListBoxItem));
        plain.Setters.Add(new Setter(TemplateProperty, new ControlTemplate(typeof(ListBoxItem)) { VisualTree = new FrameworkElementFactory(typeof(ContentPresenter)) }));
        plain.Setters.Add(new Setter(FocusableProperty, false));
        grid.ItemContainerStyle = plain;
        grid.SizeChanged += (_, _) => { if (PerRow != perRow) Fill(); };
        Content = Ui.Layout(
            (Ui.Bar(Ui.Row(12, albums, counts), Ui.Row(8, Ui.IconButton("\uE72C", L("action.refresh"), Load), importPicked, importNew, importAll)), false),
            (Ui.Small(L("photos.import_info")).Margin(0, 8, 0, 8), false), (busy, false), (error, false), (grid, true));
        model.Changed += w => { if (w == "devices" && model.SelectedPhone != phone && IsVisible) Load(); };
        IsVisibleChanged += (_, _) => { if (IsVisible && model.SelectedPhone != phone) Load(); };
    }

    int PerRow => Math.Max(1, (int)((grid.ActualWidth - 24) / (Tile + 8)));

    async void Load()
    {
        if (model.Core == null || model.Selected is not { } d) return;
        phone = model.SelectedPhone!;
        int mine = ++generation;
        busy.Visibility = Visibility.Visible;
        PhotoItem[] list = [];
        string err = "";
        try { list = await Task.Run(() => model.Core.Photos(d.serial)); }
        catch (Exception e) { err = AppModel.Describe(e); }
        if (mine != generation) return;
        busy.Visibility = Visibility.Collapsed;
        error.Text = err;
        items = list;
        picked.Clear();
        var before = albums.SelectedItem;
        albums.ItemsSource = new[] { all }.Concat(items.Select(i => i.album).Distinct().Order()).ToList();
        albums.SelectedItem = before != null && albums.Items.Contains(before) ? before : all;
        Fill();
        await MarkImported(d.serial);
    }

    async Task MarkImported(string serial)
    {
        var list = items;
        var (flags, dir) = await Task.Run(() => (model.Core!.ImportedFlags(serial, list), model.Core.ImportFolder(serial)));
        if (!ReferenceEquals(list, items)) return;
        imported = list.Where((_, i) => flags[i]).Select(i => i.path).ToHashSet();
        folder = dir;
        importNew.ToolTip = dir == null ? null : L("photos.into", dir);
        Fill();
    }

    sealed record Line(List<PhotoItem> Items, int First);

    void Fill()
    {
        perRow = PerRow;
        var s = Shown;
        grid.ItemsSource = s.Chunk(perRow).Select((c, i) => new Line([.. c], i * perRow)).ToList();
        ShowCounts();
    }

    void ShowCounts()
    {
        var s = Shown;
        int n = s.Count(i => picked.Contains(i.path));
        counts.Text = L("photos.counts", s.Count, n, s.Count(i => imported.Contains(i.path)));
        importPicked.IsEnabled = n > 0;
        importNew.IsEnabled = importAll.IsEnabled = s.Count > 0;
    }

    sealed class RowMaker(PhotosView v) : System.Windows.Data.IValueConverter
    {
        public object? Convert(object value, Type t, object p, System.Globalization.CultureInfo c)
        {
            if (value is not Line l) return null;
            var row = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 0, 8) };
            for (int i = 0; i < l.Items.Count; i++) row.Children.Add(v.MakeTile(l.Items[i], l.First + i));
            return row;
        }
        public object ConvertBack(object v2, Type t, object p, System.Globalization.CultureInfo c) => throw new NotSupportedException();
    }

    UIElement MakeTile(PhotoItem item, int index)
    {
        var img = new Image { Stretch = Stretch.UniformToFill };
        var check = Ui.Icon("\uE73D", 18, Ui.Accent).Margin(0, 4, 6);
        check.HorizontalAlignment = HorizontalAlignment.Right;
        check.VerticalAlignment = VerticalAlignment.Top;
        var name = new Border { Background = new SolidColorBrush(Color.FromArgb(140, 0, 0, 0)), VerticalAlignment = VerticalAlignment.Bottom, Padding = new Thickness(5, 2, 5, 2),
            Child = new TextBlock { Text = (imported.Contains(item.path) ? "✓ " : "") + item.name, Foreground = Brushes.White, FontSize = 11, TextTrimming = TextTrimming.CharacterEllipsis } };
        var g = new Grid { Width = Tile - 6, Height = Tile - 6, ClipToBounds = true, Children = { Ui.Icon(item.isVideo ? "\uE8B2" : "\uEB9F", 32, Ui.Secondary).Do(i => i.HorizontalAlignment = HorizontalAlignment.Center), img, name, check } };
        var b = new ToggleButtonTile { Content = g, Width = Tile, Height = Tile, Margin = new Thickness(0, 0, 8, 0), BorderThickness = new Thickness(3), Padding = new Thickness(0) };
        b.Tip(item.name + (imported.Contains(item.path) ? " · " + L("photos.on_mac") : ""));
        void Look()
        {
            bool on = picked.Contains(item.path);
            check.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
            if (on) b.Colour(BorderBrushProperty, "AccentFillColorDefaultBrush"); else b.BorderBrush = Brushes.Transparent;
            AutomationProperties.SetItemStatus(b, on ? L("label.selected") : "");
        }
        Look();
        b.Click += (_, _) =>
        {
            if (Keyboard.Modifiers == ModifierKeys.Shift && last >= 0)
            {
                var s = Shown;
                for (int i = Math.Min(last, index); i <= Math.Max(last, index) && i < s.Count; i++) picked.Add(s[i].path);
                Fill();
                return;
            }
            last = index;
            if (!picked.Remove(item.path)) picked.Add(item.path);
            Look();
            ShowCounts();
        };
        b.MouseDoubleClick += (_, e) => { e.Handled = true; if (model.Selected is { } d) new GalleryWindow(model, d.serial, Shown, index).Show(); };
        b.KeyDown += (_, e) => { if (e.Key == Key.Enter && model.Selected is { } d) { e.Handled = true; new GalleryWindow(model, d.serial, Shown, index).Show(); } };
        if (!item.isVideo) b.Loaded += (_, _) => Thumbnail(item, img, b);
        return b;
    }

    sealed class ToggleButtonTile : Button;

    async void Thumbnail(PhotoItem item, Image img, FrameworkElement tile)
    {
        if (img.Source != null || model.Core == null || model.Selected is not { } d) return;
        await slots.WaitAsync();
        try
        {
            if (!tile.IsLoaded) return; // scrolled away before its turn
            img.Source = await Task.Run(() => model.Core.PhotoThumbnail(d.serial, item) is { } p ? Ui.Picture(p) : null);
        }
        catch (CoreException) { }
        finally { slots.Release(); }
    }

    void Import(IEnumerable<PhotoItem> which, bool ask)
    {
        if (model.Core == null || model.Selected is not { } d) return;
        var paths = which.Select(i => i.path).ToArray();
        if (paths.Length == 0) { model.Flash(L("photos.all_here")); return; }
        var dir = ask || folder == null ? Dialogs.PickFolder(folder ?? Environment.GetFolderPath(Environment.SpecialFolder.MyPictures)) : folder;
        if (dir == null) return;
        model.Run(L("action.import"), c => c.ImportPhotos(d.serial, paths, dir), ids =>
        {
            phone = ""; // look again at what is here on the next visit
            model.Flash(L("photos.importing", ids.Length));
            model.Go(Page.Transfers);
        });
    }
}

/// One photo or video at full size; the arrow keys move, Esc closes.
sealed class GalleryWindow : Window
{
    readonly AppModel model;
    readonly string serial;
    readonly List<PhotoItem> items;
    readonly ContentControl stage = new() { Focusable = false };
    readonly TextBlock name = new() { FontWeight = FontWeights.SemiBold, Foreground = Brushes.White }, info = new() { FontSize = 12, Foreground = Brushes.LightGray };
    readonly Button previous, next, save, open;
    readonly Dictionary<string, Task<string>> files = [];
    int index;

    public GalleryWindow(AppModel model, string serial, List<PhotoItem> items, int index)
    {
        (this.model, this.serial, this.items, this.index) = (model, serial, items, index);
        Owner = Application.Current.MainWindow;
        Icon = Owner.Icon;
        Width = 1100; Height = 780; MinWidth = 480; MinHeight = 360;
        WindowStartupLocation = WindowStartupLocation.CenterOwner;
        ThemeMode = ThemeMode.Dark;
        Background = Brushes.Black;
        previous = Ui.IconButton("\uE76B", L("action.back"), () => Move(-1));
        next = Ui.IconButton("\uE76C", L("action.forward"), () => Move(1));
        save = Ui.Button(L("photos.save"), Save, "\uE74E");
        open = Ui.Button(L("action.open"), () => { if (Current is { IsCompletedSuccessfully: true } t) model.OpenLocal(t.Result); }, "\uE8E5");
        var g = new Grid { ColumnDefinitions = { new ColumnDefinition { Width = GridLength.Auto }, new ColumnDefinition(), new ColumnDefinition { Width = GridLength.Auto } } };
        Grid.SetColumn(stage, 1);
        Grid.SetColumn(next, 2);
        g.Children.Add(previous.Margin(12, 0, 12));
        g.Children.Add(stage);
        g.Children.Add(next.Margin(12, 0, 12));
        Content = Ui.Layout((Ui.Bar(Ui.Column(2, name, info), Ui.Row(8, save, open)).Margin(16, 12, 16, 12), false), (g, true));
        PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Left) Move(-1);
            else if (e.Key is Key.Right) Move(1);
            else if (e.Key == Key.Escape) Close();
            else return;
            e.Handled = true;
        };
        Closed += (_, _) => stage.Content = null; // stops a video
        Show(index);
    }

    Task<string>? Current => files.GetValueOrDefault(items[index].path);

    void Move(int d) { if (index + d >= 0 && index + d < items.Count) Show(index + d); }

    Task<string> Get(int i)
    {
        var item = items[i];
        if (!files.TryGetValue(item.path, out var t) || t.IsFaulted) files[item.path] = t = Task.Run(() => model.Core!.PhotoOriginal(serial, item));
        return t;
    }

    async void Show(int i)
    {
        index = i;
        var item = items[i];
        Title = name.Text = item.name;
        info.Text = $"{item.album} · {Date(item.mtime)} · {Bytes(item.size)} · {L("photos.n_of", i + 1, items.Count)}";
        previous.IsEnabled = i > 0;
        next.IsEnabled = i < items.Count - 1;
        save.IsEnabled = open.IsEnabled = false;
        stage.Content = new ProgressBar { IsIndeterminate = true, Width = 220 };
        try
        {
            var path = await Get(i);
            var picture = item.isVideo ? null : await Task.Run(() => Ui.Picture(path));
            if (index != i || !IsLoaded && !IsVisible) return;
            save.IsEnabled = open.IsEnabled = true;
            stage.Content = item.isVideo ? new VideoPlayer(path)
                : picture != null ? new Image { Source = picture, StretchDirection = StretchDirection.DownOnly }
                : Message(L("photos.cant_show"));
            // The neighbours, so moving on is quick; never videos, which can be gigabytes.
            foreach (var n in new[] { i + 1, i - 1 }) if (n >= 0 && n < items.Count && !items[n].isVideo) _ = Get(n).ContinueWith(t => t.Exception);
        }
        catch (Exception e) { if (index == i) stage.Content = Message(AppModel.Describe(e)); }
    }

    static TextBlock Message(string s) => new() { Text = s, Foreground = Brushes.White, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, TextWrapping = TextWrapping.Wrap };

    void Save()
    {
        if (Current is not { IsCompletedSuccessfully: true } t || Dialogs.SaveAs(items[index].name) is not { } to) return;
        try { File.Copy(t.Result, to, true); Native.MarkAsDownload(to); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { model.Flash(L("photos.save") + ": " + e.Message); }
    }
}

/// Windows' own player with a pause button and a time bar.
sealed class VideoPlayer : ContentControl
{
    public VideoPlayer(string path)
    {
        Focusable = false;
        var m = new MediaElement { Source = new Uri(path), LoadedBehavior = MediaState.Manual, UnloadedBehavior = MediaState.Close };
        var bar = new Slider { VerticalAlignment = VerticalAlignment.Center }.Tip(L("col.time"));
        bool playing = true, moving = false;
        Button? pause = null;
        void Play(bool on) { playing = on; if (on) m.Play(); else m.Pause(); ((TextBlock)pause!.Content).Text = on ? "\uE769" : "\uE768"; }
        pause = Ui.IconButton("\uE769", L("action.open"), () => Play(!playing));
        var timer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
        timer.Tick += (_, _) => { moving = true; bar.Value = m.Position.TotalSeconds; moving = false; };
        bar.ValueChanged += (_, _) => { if (!moving) m.Position = TimeSpan.FromSeconds(bar.Value); };
        m.MediaOpened += (_, _) => { if (m.NaturalDuration.HasTimeSpan) bar.Maximum = m.NaturalDuration.TimeSpan.TotalSeconds; };
        m.MediaEnded += (_, _) => { m.Position = TimeSpan.Zero; Play(false); };
        m.MediaFailed += (_, _) => { timer.Stop(); Content = new TextBlock { Text = L("photos.cant_show"), Foreground = Brushes.White, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center }; };
        Loaded += (_, _) => { Play(true); timer.Start(); };
        Unloaded += (_, _) => { timer.Stop(); m.Close(); };
        var row = Ui.Bar(bar);
        DockPanel.SetDock(pause, Dock.Left);
        row.Children.Insert(0, pause.Margin(0, 0, 10));
        Content = Ui.Layout((m, true), (row.Margin(8, 8, 8, 12), false));
    }
}

/// A quick look at a file without opening its app: pictures, video, sound and text.
sealed class PreviewWindow : Window
{
    static readonly HashSet<string> Texts = new("txt md log csv json xml yaml yml ini conf cfg srt vtt vcf ics toml properties".Split(' '));
    static readonly HashSet<string> Media = new("mp4 mov mkv webm 3gp avi mp3 m4a wav flac wma aac".Split(' '));
    static readonly HashSet<string> Pictures = new("jpg jpeg png gif bmp webp heic heif tif tiff ico".Split(' '));

    public static bool CanShow(string path) => Extension(Path.GetFileName(path)) is var e && (Texts.Contains(e) || Media.Contains(e) || (Pictures.Contains(e) && Ui.Picture(path, 64) != null));

    public PreviewWindow(AppModel model, string path)
    {
        var ext = Extension(Path.GetFileName(path));
        Title = Path.GetFileName(path);
        Owner = Application.Current.MainWindow;
        Icon = Owner.Icon;
        Width = 900; Height = 680;
        WindowStartupLocation = WindowStartupLocation.CenterOwner;
        UIElement body;
        if (Texts.Contains(ext))
        {
            using var r = new StreamReader(path, true);
            var part = new char[200_000];
            int n = r.ReadBlock(part);
            body = new TextBox { Text = new string(part, 0, n) + (r.EndOfStream ? "" : "\n…"), IsReadOnly = true, FontFamily = new FontFamily("Cascadia Mono, Consolas"), TextWrapping = TextWrapping.Wrap, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, AcceptsReturn = true };
        }
        else if (Media.Contains(ext)) body = new VideoPlayer(path);
        else body = new Image { Source = Ui.Picture(path), StretchDirection = StretchDirection.DownOnly };
        Content = Ui.Layout((body, true), (Ui.Button(L("action.open"), () => { Close(); model.OpenLocal(path); }, "\uE8E5").Margin(12, 12, 12, 12).Do(b => b.HorizontalAlignment = HorizontalAlignment.Right), false));
        PreviewKeyDown += (_, e) => { if (e.Key is Key.Escape or Key.Space) { e.Handled = true; Close(); } };
    }
}
