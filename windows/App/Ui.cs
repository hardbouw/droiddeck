using System.Collections;
using System.Globalization;
using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Data;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using static DroidDeckApp.Text;

namespace DroidDeckApp;

/// Small builders for the controls the screens are made of. Colours come from the
/// Windows theme, so light, dark and the accent colour work by themselves.
static class Ui
{
    public const string Primary = "TextFillColorPrimaryBrush", Secondary = "TextFillColorSecondaryBrush", Accent = "AccentTextFillColorPrimaryBrush",
        Good = "SystemFillColorSuccessBrush", Warn = "SystemFillColorCautionBrush", Bad = "SystemFillColorCriticalBrush",
        CardFill = "CardBackgroundFillColorDefaultBrush", CardLine = "CardStrokeColorDefaultBrush";
    // Windows 11's icon font, or Windows 10's.
    public static readonly FontFamily Icons = new("Segoe Fluent Icons, Segoe MDL2 Assets");

    public static T Colour<T>(this T e, DependencyProperty p, string brush) where T : FrameworkElement { e.SetResourceReference(p, brush); return e; }
    public static T Margin<T>(this T e, double l, double t = 0, double r = 0, double b = 0) where T : FrameworkElement { e.Margin = new Thickness(l, t, r, b); return e; }
    public static T Tip<T>(this T e, string text) where T : FrameworkElement { e.ToolTip = text; AutomationProperties.SetName(e, text); return e; }
    public static T Do<T>(this T e, Action<T> f) { f(e); return e; }

    public static TextBlock Label(string text, double size = 14, bool bold = false, string brush = Primary, bool wrap = true) => new TextBlock
    {
        Text = text, FontSize = size, FontWeight = bold ? FontWeights.SemiBold : FontWeights.Normal, VerticalAlignment = VerticalAlignment.Center,
        TextWrapping = wrap ? TextWrapping.Wrap : TextWrapping.NoWrap, TextTrimming = wrap ? TextTrimming.None : TextTrimming.CharacterEllipsis,
    }.Colour(TextBlock.ForegroundProperty, brush);

    public static TextBlock Small(string text, string brush = Secondary) => Label(text, 12, brush: brush);

    public static TextBlock Icon(string glyph, double size = 16, string brush = Primary) => new TextBlock
    {
        Text = glyph, FontFamily = Icons, FontSize = size, VerticalAlignment = VerticalAlignment.Center,
    }.Colour(TextBlock.ForegroundProperty, brush);

    public static Button Button(string text, Action click, string? glyph = null, bool accent = false)
    {
        var b = new Button { Content = glyph == null ? text : Row(8, Icon(glyph).Do(i => i.ClearValue(TextBlock.ForegroundProperty)), new TextBlock { Text = text }) };
        AutomationProperties.SetName(b, text);
        if (accent) b.SetResourceReference(FrameworkElement.StyleProperty, "AccentButtonStyle");
        b.Click += (_, _) => click();
        return b;
    }

    /// A button with only an icon; `text` is its tooltip and what a screen reader says.
    public static Button IconButton(string glyph, string text, Action click)
    {
        var b = new Button { Content = new TextBlock { Text = glyph, FontFamily = Icons, FontSize = 16 }, Padding = new Thickness(8, 7, 8, 7) }.Tip(text);
        b.Click += (_, _) => click();
        return b;
    }

    public static CheckBox Check(string text, bool on, Action<bool> changed)
    {
        var c = new CheckBox { Content = text, IsChecked = on, VerticalAlignment = VerticalAlignment.Center };
        c.Click += (_, _) => changed(c.IsChecked == true);
        return c;
    }

    public static TextBox Input(string hint, double width = double.NaN)
    {
        var t = new TextBox { Width = width, VerticalContentAlignment = VerticalAlignment.Center };
        AutomationProperties.SetName(t, hint);
        var h = new TextBlock { Text = hint, IsHitTestVisible = false, Margin = new Thickness(11, 0, 4, 0), VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis }
            .Colour(TextBlock.ForegroundProperty, "TextFillColorTertiaryBrush");
        t.Tag = h;
        t.TextChanged += (_, _) => h.Visibility = t.Text == "" ? Visibility.Visible : Visibility.Collapsed;
        return t;
    }

    /// The box with its hint text on top; put this in the window, keep the TextBox.
    public static Grid WithHint(TextBox t) => new() { Children = { t, (TextBlock)t.Tag }, VerticalAlignment = VerticalAlignment.Center, Width = t.Width };

    static StackPanel Stack(Orientation o, double gap, UIElement?[] items)
    {
        var p = new StackPanel { Orientation = o };
        foreach (var i in items)
        {
            if (i == null) continue;
            if (p.Children.Count > 0 && i is FrameworkElement f)
                f.Margin = o == Orientation.Horizontal
                    ? new Thickness(f.Margin.Left + gap, f.Margin.Top, f.Margin.Right, f.Margin.Bottom)
                    : new Thickness(f.Margin.Left, f.Margin.Top + gap, f.Margin.Right, f.Margin.Bottom);
            p.Children.Add(i);
        }
        return p;
    }

    public static StackPanel Row(double gap, params UIElement?[] items) => Stack(Orientation.Horizontal, gap, items);
    public static StackPanel Column(double gap, params UIElement?[] items) => Stack(Orientation.Vertical, gap, items);

    /// `right` keeps its size at the right-hand side; `left` gets the rest.
    public static DockPanel Bar(UIElement left, UIElement? right = null)
    {
        var d = new DockPanel();
        if (right != null) { DockPanel.SetDock(right, Dock.Right); d.Children.Add(right); }
        d.Children.Add(left);
        return d;
    }

    public static Border Card(UIElement child, double padding = 16) => new Border { Child = child, Padding = new Thickness(padding), CornerRadius = new CornerRadius(8), BorderThickness = new Thickness(1) }
        .Colour(Border.BackgroundProperty, CardFill).Colour(Border.BorderBrushProperty, CardLine);

    /// Rows above each other; the row marked true takes the space that is left.
    public static Grid Layout(params (UIElement Item, bool Fill)[] rows)
    {
        var g = new Grid();
        foreach (var (item, fill) in rows)
        {
            Grid.SetRow(item, g.RowDefinitions.Count);
            g.RowDefinitions.Add(new RowDefinition { Height = fill ? new GridLength(1, GridUnitType.Star) : GridLength.Auto });
            g.Children.Add(item);
        }
        return g;
    }

    public static ScrollViewer Scroll(UIElement child) => new() { Content = child, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Padding = new Thickness(0, 0, 14, 0) };

    public static MenuItem Item(string text, Action click, string? glyph = null)
    {
        var m = new MenuItem { Header = text };
        if (glyph != null) m.Icon = new TextBlock { Text = glyph, FontFamily = Icons, FontSize = 14 };
        m.Click += (_, _) => click();
        return m;
    }

    // ---------------- tables ----------------

    public static DataGrid Table(params DataGridColumn[] columns)
    {
        var g = new DataGrid
        {
            AutoGenerateColumns = false, IsReadOnly = true, CanUserAddRows = false, CanUserDeleteRows = false, CanUserReorderColumns = false, CanUserResizeRows = false,
            HeadersVisibility = DataGridHeadersVisibility.Column, GridLinesVisibility = DataGridGridLinesVisibility.None, SelectionUnit = DataGridSelectionUnit.FullRow,
            SelectionMode = DataGridSelectionMode.Extended, EnableRowVirtualization = true, BorderThickness = new Thickness(0),
            ClipboardCopyMode = DataGridClipboardCopyMode.ExcludeHeader,
        };
        foreach (var c in columns) g.Columns.Add(c);
        return g;
    }

    public static DataGridTextColumn Col(string header, string path, double width = 0, string? sort = null, bool right = false)
    {
        var cell = new Style(typeof(TextBlock));
        cell.Setters.Add(new Setter(TextBlock.TextTrimmingProperty, TextTrimming.CharacterEllipsis));
        cell.Setters.Add(new Setter(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center));
        cell.Setters.Add(new Setter(FrameworkElement.MarginProperty, new Thickness(10, 0, 10, 0)));
        cell.Setters.Add(new Setter(FrameworkElement.ToolTipProperty, new Binding(path)));
        if (right) cell.Setters.Add(new Setter(FrameworkElement.HorizontalAlignmentProperty, HorizontalAlignment.Right));
        return new DataGridTextColumn
        {
            Header = header, Binding = new Binding(path) { Mode = BindingMode.OneWay }, ElementStyle = cell, SortMemberPath = sort ?? path,
            Width = width > 0 ? new DataGridLength(width) : new DataGridLength(1, DataGridLengthUnitType.Star),
        };
    }

    /// A column whose cell is built by `make` for each row object.
    public static DataGridTemplateColumn Custom<T>(string header, Func<T, UIElement> make, double width = 0, string? sort = null) where T : class
    {
        var f = new FrameworkElementFactory(typeof(ContentControl));
        f.SetValue(UIElement.FocusableProperty, false);
        f.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);
        f.SetBinding(ContentControl.ContentProperty, new Binding { Converter = new Make<T>(make), Mode = BindingMode.OneWay });
        return new DataGridTemplateColumn
        {
            Header = header, CellTemplate = new DataTemplate { VisualTree = f }, SortMemberPath = sort ?? "", CanUserSort = sort != null,
            Width = width > 0 ? new DataGridLength(width) : new DataGridLength(1, DataGridLengthUnitType.Star),
        };
    }

    sealed class Make<T>(Func<T, UIElement> f) : IValueConverter where T : class
    {
        public object? Convert(object v, Type t, object p, CultureInfo c) => v is T x ? f(x) : null;
        public object ConvertBack(object v, Type t, object p, CultureInfo c) => throw new NotSupportedException();
    }

    /// Right-click menu made fresh for the rows selected at that moment.
    public static void Menu<T>(this DataGrid g, Action<ContextMenu, List<T>> fill)
    {
        g.ContextMenu = new ContextMenu();
        // A right click on a row outside the selection selects that row first, like Explorer.
        g.PreviewMouseRightButtonDown += (_, e) =>
        {
            if (RowAt(e.OriginalSource) is { IsSelected: false } r) { g.SelectedItems.Clear(); r.IsSelected = true; }
        };
        g.ContextMenuOpening += (_, e) =>
        {
            g.ContextMenu.Items.Clear();
            fill(g.ContextMenu, g.SelectedItems.Cast<T>().ToList());
            if (g.ContextMenu.Items.Count == 0) e.Handled = true;
        };
    }

    public static DataGridRow? RowAt(object source)
    {
        var d = source as DependencyObject;
        while (d != null && d is not DataGridRow) d = d is Visual ? VisualTreeHelper.GetParent(d) : LogicalTreeHelper.GetParent(d);
        return d as DataGridRow;
    }

    // ---------------- pictures ----------------

    /// The file isn't kept open. Null when Windows can't show the format.
    public static BitmapSource? Picture(string path, int width = 0)
    {
        try
        {
            using var s = File.OpenRead(path);
            return Picture(s, width);
        }
        catch (IOException) { return null; }
    }

    public static BitmapSource? Picture(Stream s, int width = 0)
    {
        try
        {
            // EXIF rotation: BitmapImage ignores it.
            var frame = BitmapFrame.Create(s, BitmapCreateOptions.DelayCreation | BitmapCreateOptions.IgnoreColorProfile, BitmapCacheOption.None);
            ushort o = 1;
            try { if (frame.Metadata is BitmapMetadata m && m.GetQuery("System.Photo.Orientation") is ushort v) o = v; }
            catch (Exception e) when (e is NotSupportedException or ArgumentException or InvalidOperationException) { }
            s.Position = 0;
            var b = new BitmapImage();
            b.BeginInit();
            b.CacheOption = BitmapCacheOption.OnLoad;
            b.CreateOptions = BitmapCreateOptions.IgnoreColorProfile;
            if (width > 0) b.DecodePixelWidth = width;
            b.Rotation = o switch { 3 => Rotation.Rotate180, 6 => Rotation.Rotate90, 8 => Rotation.Rotate270, _ => Rotation.Rotate0 };
            b.StreamSource = s;
            b.EndInit();
            b.Freeze();
            return b;
        }
        catch (Exception e) when (e is NotSupportedException or FileFormatException or IOException or ArgumentException or OverflowException or System.Runtime.InteropServices.COMException) { return null; }
    }
}

static class Dialogs
{
    static Window? Owner => Application.Current.Windows.OfType<Window>().FirstOrDefault(w => w.IsActive) ?? (Application.Current.MainWindow is { IsVisible: true } m ? m : null);

    public static Window Window(string title, UIElement content, double width)
    {
        var w = new Window
        {
            Title = title, Width = width, SizeToContent = SizeToContent.Height, ResizeMode = ResizeMode.NoResize, ShowInTaskbar = false, Owner = Owner,
            MaxHeight = SystemParameters.WorkArea.Height, Content = new Border { Padding = new Thickness(22), Child = content },
            Icon = Application.Current.MainWindow?.Icon,
        };
        w.WindowStartupLocation = w.Owner == null ? WindowStartupLocation.CenterScreen : WindowStartupLocation.CenterOwner;
        w.PreviewKeyDown += (_, e) => { if (e.Key == Key.Escape) w.Close(); };
        return w;
    }

    /// A question; returns the number of the button pressed, or the last one's when closed.
    public static int Ask(string title, string text, params string[] buttons)
    {
        int answer = buttons.Length - 1;
        Window? w = null;
        var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
        for (int i = 0; i < buttons.Length; i++)
        {
            int n = i;
            var b = Ui.Button(buttons[i], () => { answer = n; w!.Close(); }, accent: i == 0);
            b.MinWidth = 88;
            b.IsDefault = i == 0;
            row.Children.Add(b.Margin(i == 0 ? 0 : 8));
        }
        w = Window("DroidDeck", Ui.Column(12, Ui.Label(title, 16, true), text == "" ? null : Ui.Label(text), row.Margin(0, 8)), 480);
        w.Topmost = w.Owner == null;
        w.ShowDialog();
        return answer;
    }

    public static string? AskText(string title, string value)
    {
        string? answer = null;
        Window? w = null;
        var box = new TextBox { Text = value };
        AutomationProperties.SetName(box, title);
        var ok = Ui.Button("OK", () => { answer = box.Text.Trim(); w!.Close(); }, accent: true);
        ok.IsDefault = true;
        var row = Ui.Row(8, ok, Ui.Button(L("action.cancel"), () => w!.Close()));
        row.HorizontalAlignment = HorizontalAlignment.Right;
        w = Window("DroidDeck", Ui.Column(12, Ui.Label(title, 16, true), box, row), 420);
        w.Loaded += (_, _) =>
        {
            box.Focus();
            // The name without its extension, like Explorer.
            int dot = value.LastIndexOf('.');
            box.Select(0, dot > 0 ? dot : value.Length);
        };
        w.ShowDialog();
        return answer is { Length: > 0 } ? answer : null;
    }

    /// Items that are already there: 0 names means nothing to ask. Null = cancel.
    public static uniffi.droiddeck_core.ConflictPolicy? Conflict(string[] names)
    {
        if (names.Length == 0) return uniffi.droiddeck_core.ConflictPolicy.Replace;
        var list = string.Join("\n", names.Take(8)) + (names.Length > 8 ? $"\n… +{names.Length - 8}" : "");
        return Ask(L("msg.conflict"), list, L("action.keep_both"), L("action.replace"), L("action.skip"), L("action.cancel")) switch
        {
            0 => uniffi.droiddeck_core.ConflictPolicy.KeepBoth,
            1 => uniffi.droiddeck_core.ConflictPolicy.Replace,
            2 => uniffi.droiddeck_core.ConflictPolicy.Skip,
            _ => null,
        };
    }

    public static string[] PickFiles(string? filter = null)
    {
        var d = new Microsoft.Win32.OpenFileDialog { Multiselect = true, Filter = filter ?? "" };
        return d.ShowDialog() == true ? d.FileNames : [];
    }

    public static string? PickFolder(string? start = null)
    {
        var d = new Microsoft.Win32.OpenFolderDialog { InitialDirectory = start ?? "" };
        return d.ShowDialog() == true ? d.FolderName : null;
    }

    public static string? SaveAs(string name)
    {
        var d = new Microsoft.Win32.SaveFileDialog { FileName = name, Filter = $"*{Path.GetExtension(name)}|*{Path.GetExtension(name)}" };
        return d.ShowDialog() == true ? d.FileName : null;
    }
}
