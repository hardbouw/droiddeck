using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Reflection;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using Microsoft.Win32;
using Shapes = System.Windows.Shapes;

namespace HBit.AboutKit;

/// <summary>
/// The About page shared by all of Hardus's apps, for WPF: the same sections, order, texts and
/// behaviour as the Android (Compose) AboutScreen. Top: the message and "I love this app". Middle:
/// support, sponsors, other apps, contact. Bottom, always visible: "Need help with a custom app?".
/// All content comes from the data bundle (<see cref="AboutBundle"/>); colours from an
/// <see cref="AboutTheme"/> (or Windows' light/dark mode and accent when none is given).
/// </summary>
public sealed class AboutPage : UserControl
{
    private AboutUi _ui = new(new AboutColors());
    private AboutColors C => _ui.C;
    private readonly Grid _overlay = new() { Visibility = Visibility.Collapsed };
    private readonly Border _toast = new() { Visibility = Visibility.Collapsed };
    private readonly DispatcherTimer _toastTimer = new() { Interval = TimeSpan.FromSeconds(2.2) };
    private readonly List<Fold> _folds = new();
    private string? _openSection;
    private bool _built;

    /// <summary>Shown as "Version x · free" and in the licences. Empty: the app's assembly version.</summary>
    public string Version { get; set; } = "";
    /// <summary>The page's colours. Null: Windows' light/dark mode and accent.</summary>
    public AboutTheme? Theme { get; set; }
    /// <summary>Where the content comes from. Null: the bundle embedded in the app.</summary>
    public AboutBundle? Bundle { get; set; }
    /// <summary>A folding section to open at the start: "free", "changelog" or "licences".</summary>
    public string? InitialSection { get; set; }

    /// <summary>The colours in use (after <see cref="Rebuild"/>).</summary>
    public AboutColors PageColors => C;

    private AboutBundle B => Bundle ??= AboutBundle.Default;
    private AboutData Data => B.Data;
    private SharedInfo S => Data.Shared;
    private PageInfo P => Data.Page;
    private bool Business => P.Business;

    /// <summary>For XAML: set the properties; the page is built when it is first shown.</summary>
    public AboutPage()
    {
        _toastTimer.Tick += (_, _) =>
        {
            _toastTimer.Stop();
            _toast.Visibility = Visibility.Collapsed;
        };
        Loaded += (_, _) =>
        {
            if (!_built) Rebuild();
        };
        PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Escape && CloseDialog()) e.Handled = true;
        };
    }

    public AboutPage(string version, AboutTheme? theme = null, AboutBundle? bundle = null, string? initialSection = null) : this()
    {
        Version = version;
        Theme = theme;
        Bundle = bundle;
        InitialSection = initialSection;
        Rebuild();
    }

    /// <summary>Builds (or builds again, e.g. after changing <see cref="Theme"/>) the whole page.</summary>
    public void Rebuild()
    {
        _built = true;
        // The overlay and toast are reused: take them out of the old page first.
        if (Content is Grid old) old.Children.Clear();
        _ui = new AboutUi(AboutColors.FromTheme(Theme ?? AboutTheme.FromSystem()));
        if (string.IsNullOrEmpty(Version))
            Version = Assembly.GetEntryAssembly()?.GetName().Version?.ToString(3) ?? "";
        _folds.Clear();
        _openSection = InitialSection;
        _overlay.Children.Clear();
        _overlay.Visibility = Visibility.Collapsed;
        _toast.Visibility = Visibility.Collapsed;

        FontFamily = new FontFamily("Segoe UI");
        Background = AboutUi.Brush(C.Background);
        Foreground = AboutUi.Brush(C.Text);

        var list = new StackPanel { Margin = new Thickness(12, 12, 12, 20), MaxWidth = 680 };
        list.Children.Add(Welcome());
        if (!Business)
        {
            // Short sections stay open; only the long ones fold up.
            list.Children.Add(PlainSection("Support my work", Support(), band: RandNotesFan.Notes.Select(n => n.Color).ToArray()));
            list.Children.Add(PlainSection("Sponsors", Sponsors()));
            var free = B.FreeApps.ToList();
            list.Children.Add(FoldSection("free", "▦", "My free apps", $"{free.Count} apps · tap one to read more",
                "section_free", "FREE", AppGrid(free, askTile: true)));
        }
        var paid = B.PaidApps.ToList();
        if (paid.Count > 0)
            list.Children.Add(PlainSection("Apps for your business", PaidApps(paid), icon: "section_paid", summary: "Paid apps for companies"));
        list.Children.Add(PlainSection("Get in touch", Contact()));
        list.Children.Add(PlainSection("How these apps are made", MadeWithAi()));
        var latest = P.Changelog.FirstOrDefault();
        list.Children.Add(FoldSection("changelog", "↻", "Changelog",
            latest != null ? $"Version {latest.Version} · what's new" : "What's new", "section_changelog", null, Changelog()));
        list.Children.Add(FoldSection("licences", "§", "Licences",
            string.IsNullOrEmpty(P.Licences.Summary) ? "Open-source libraries in this app" : P.Licences.Summary,
            "section_licences", null, Licences()));
        ApplyFolds();

        var scroll = new ScrollViewer
        {
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            Content = list,
            Focusable = false,
        };

        var root = new Grid();
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.Children.Add(scroll);
        var bar = CustomAppBar();
        Grid.SetRow(bar, 1);
        root.Children.Add(bar);

        // A short message over the page ("ShapID copied"), like a snackbar.
        _toast.CornerRadius = new CornerRadius(8);
        _toast.Background = AboutUi.Brush(C.IsLight ? Color.FromRgb(0x32, 0x32, 0x32) : Color.FromRgb(0xE8, 0xE8, 0xE8));
        _toast.Padding = new Thickness(16, 10, 16, 10);
        _toast.Margin = new Thickness(16, 0, 16, 64);
        _toast.HorizontalAlignment = HorizontalAlignment.Center;
        _toast.VerticalAlignment = VerticalAlignment.Bottom;
        _toast.IsHitTestVisible = false;
        Grid.SetRowSpan(_toast, 2);
        Grid.SetRowSpan(_overlay, 2);
        _overlay.Background = AboutUi.Brush(Color.FromArgb(0x73, 0, 0, 0));
        root.Children.Add(_overlay);
        root.Children.Add(_toast);
        Content = root;
    }

    // ─── Actions ────────────────────────────────────────────────────────────────────

    /// <summary>Shows a short message at the bottom of the page.</summary>
    public void ShowMessage(string text)
    {
        _toast.Child = AboutUi.Text(text, 13, C.IsLight ? Color.FromRgb(0xF2, 0xF2, 0xF2) : Color.FromRgb(0x1B, 0x1B, 0x1B));
        _toast.Visibility = Visibility.Visible;
        _toastTimer.Stop();
        _toastTimer.Start();
    }

    /// <summary>Opens a web page, mailto: or WhatsApp link in the default app. Empty: the website.</summary>
    private void Link(string? url)
    {
        var target = string.IsNullOrEmpty(url) ? S.Website : url;
        if (string.IsNullOrEmpty(target)) return;
        try
        {
            Process.Start(new ProcessStartInfo(target) { UseShellExecute = true })?.Dispose();
        }
        catch (Exception)
        {
            ShowMessage($"No app on this PC can open {target}");
        }
    }

    /// <summary>WhatsApp if there's a number, else e-mail, else the website.</summary>
    private string ContactUri(string subject)
    {
        if (!string.IsNullOrEmpty(S.Whatsapp)) return $"https://wa.me/{S.Whatsapp}?text={Uri.EscapeDataString(subject)}";
        if (!string.IsNullOrEmpty(S.Email)) return Mail(subject);
        return S.Website;
    }

    private string Mail(string subject) => $"mailto:{S.Email}?subject={Uri.EscapeDataString(subject)}";

    private void Copy(string text, string message)
    {
        try
        {
            Clipboard.SetText(text);
            ShowMessage(message);
        }
        catch (Exception)
        {
            ShowMessage("Couldn't copy: the clipboard is busy. Try again.");
        }
    }

    // ─── Section frames ────────────────────────────────────────────────────────────

    private sealed class Fold
    {
        public Fold(string id, UIElement body, RotateTransform turn, Shapes.Path chevron)
        {
            Id = id;
            Body = body;
            Turn = turn;
            Chevron = chevron;
        }
        public string Id { get; }
        public UIElement Body { get; }
        public RotateTransform Turn { get; }
        public Shapes.Path Chevron { get; }
    }

    /// <summary>Accordion: every section starts collapsed, and opening one closes the others.</summary>
    private void Toggle(string id)
    {
        _openSection = _openSection == id ? null : id;
        ApplyFolds();
    }

    private void ApplyFolds()
    {
        foreach (var f in _folds)
        {
            bool open = f.Id == _openSection;
            f.Body.Visibility = open ? Visibility.Visible : Visibility.Collapsed;
            f.Turn.Angle = open ? 180 : 0;
            f.Chevron.Stroke = AboutUi.Brush(open ? C.Accent : C.Muted);
        }
    }

    /// <summary>A section header picture, 44 square, with an optional word on its lower part.</summary>
    private FrameworkElement SectionIcon(string image, string glyph, string? badge)
    {
        var src = B.NamedImage(image);
        if (src == null) return AboutUi.GlyphTile(glyph, C.Accent, 40, 10, 19, fill: 0.14, border: 0.45);
        var g = new Grid { Width = 44, Height = 44 };
        g.Children.Add(new Image { Source = src, Width = 44, Height = 44, Stretch = Stretch.Uniform });
        if (badge != null)
        {
            var t = AboutUi.Text(badge, 8, Colors.Black, FontWeights.Black, wrap: false);
            t.TextTrimming = TextTrimming.None;
            t.HorizontalAlignment = HorizontalAlignment.Center;
            t.VerticalAlignment = VerticalAlignment.Top;
            t.Margin = new Thickness(0, 28.5, 0, 0);
            g.Children.Add(t);
        }
        return g;
    }

    /// <summary>Icon, title and one-line summary (and a chevron for the folding sections), 72 high.</summary>
    private Border HeaderRow(FrameworkElement icon, string title, string summary, FrameworkElement? trailing)
    {
        var grid = new Grid { MinHeight = 44 };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        icon.VerticalAlignment = VerticalAlignment.Center;
        grid.Children.Add(icon);
        var texts = new StackPanel { Margin = new Thickness(14, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
        texts.Children.Add(AboutUi.Text(title, 16, C.Text, FontWeights.SemiBold, wrap: false));
        if (summary.Length > 0)
        {
            var s = AboutUi.Text(summary, 12, C.Muted, wrap: false);
            s.Margin = new Thickness(0, 2, 0, 0);
            texts.Children.Add(s);
        }
        Grid.SetColumn(texts, 1);
        grid.Children.Add(texts);
        if (trailing != null)
        {
            trailing.Margin = new Thickness(8, 0, 0, 0);
            trailing.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(trailing, 2);
            grid.Children.Add(trailing);
        }
        return new Border { MinHeight = 72, Padding = new Thickness(16, 14, 16, 14), Child = grid };
    }

    /// <summary>
    /// An always-open card, for the short sections: a small heading, or with <paramref name="icon"/>
    /// the same header as the folding sections without the chevron.
    /// </summary>
    private Border PlainSection(string title, UIElement body, string? icon = null, string summary = "", Color[]? band = null)
    {
        var stack = new StackPanel();
        if (band is { Length: > 0 })
        {
            // A thin strip of these colours along the top of the card, inside its rounded corners.
            var brush = new LinearGradientBrush { StartPoint = new Point(0, 0.5), EndPoint = new Point(1, 0.5) };
            for (int i = 0; i < band.Length; i++)
            {
                brush.GradientStops.Add(new GradientStop(band[i], (double)i / band.Length));
                brush.GradientStops.Add(new GradientStop(band[i], (double)(i + 1) / band.Length));
            }
            brush.Freeze();
            stack.Children.Add(new Border { Height = 4, CornerRadius = new CornerRadius(12, 12, 0, 0), Background = brush });
        }
        if (icon == null)
        {
            var eyebrow = _ui.Eyebrow(title);
            eyebrow.Margin = new Thickness(18, band is { Length: > 0 } ? 14 : 18, 18, 10);
            stack.Children.Add(eyebrow);
        }
        else
        {
            stack.Children.Add(HeaderRow(SectionIcon(icon, "▦", null), title, summary, null));
            stack.Children.Add(_ui.Divider());
        }
        stack.Children.Add(body);
        return _ui.Card(stack);
    }

    /// <summary>A card that shows only its header (icon, title, one-line summary, chevron) until clicked.</summary>
    private Border FoldSection(string id, string glyph, string title, string summary, string image, string? badge, UIElement body)
    {
        var turn = new RotateTransform(0);
        var chevron = new Shapes.Path
        {
            Data = Geometry.Parse("M 1,1 L 7,7 L 13,1"),
            StrokeThickness = 2,
            StrokeStartLineCap = PenLineCap.Round,
            StrokeEndLineCap = PenLineCap.Round,
            StrokeLineJoin = PenLineJoin.Round,
            Width = 14,
            Height = 8,
            Stretch = Stretch.None,
            RenderTransformOrigin = new Point(0.5, 0.5),
            RenderTransform = turn,
            Margin = new Thickness(0, 0, 4, 0),
        };
        var header = AboutUi.Clickable(HeaderRow(SectionIcon(image, glyph, badge), title, summary, chevron), () => Toggle(id));
        var content = new StackPanel();
        content.Children.Add(_ui.Divider());
        content.Children.Add(body);
        _folds.Add(new Fold(id, content, turn, chevron));
        var stack = new StackPanel();
        stack.Children.Add(header);
        stack.Children.Add(content);
        return _ui.Card(stack);
    }

    /// <summary>The usual inner padding of a section's body.</summary>
    private static StackPanel Body() => new() { Margin = new Thickness(18, 0, 18, 18) };

    // ─── Sections ──────────────────────────────────────────────────────────────────

    private Border Welcome()
    {
        var stack = new StackPanel { Margin = new Thickness(18) };
        var head = new StackPanel { Orientation = Orientation.Horizontal };
        var glyph = AboutUi.Text(P.Glyph, 28, C.Accent, wrap: false);
        glyph.VerticalAlignment = VerticalAlignment.Center;
        glyph.Margin = new Thickness(0, 0, 10, 0);
        head.Children.Add(glyph);
        var names = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        names.Children.Add(AboutUi.Text(P.Name, 18, C.Text, FontWeights.SemiBold, wrap: false));
        string price = Business ? "" : P.PriceLabel;
        names.Children.Add(AboutUi.Text(price.Length > 0 ? $"Version {Version} · {price}" : $"Version {Version}", 10, C.Muted, mono: true, wrap: false));
        head.Children.Add(names);
        stack.Children.Add(head);

        var welcome = Business && S.Text.WelcomeBusiness.Length > 0 ? S.Text.WelcomeBusiness : S.Text.Welcome;
        var text = AboutUi.Text(welcome, 14, C.TextSoft, lineHeight: 20);
        text.Margin = new Thickness(0, 12, 0, 14);
        stack.Children.Add(text);
        stack.Children.Add(LoveButton());
        return _ui.Card(stack);
    }

    private Border LoveButton()
    {
        bool loved = Loved;
        var star = AboutUi.Text("", 20, C.LoveText, FontWeights.Bold, wrap: false);
        star.VerticalAlignment = VerticalAlignment.Center;
        star.Margin = new Thickness(0, 0, 8, 0);
        var label = AboutUi.Text("", 14, C.LoveText, FontWeights.SemiBold, wrap: false);
        label.VerticalAlignment = VerticalAlignment.Center;
        var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center };
        row.Children.Add(star);
        row.Children.Add(label);
        var button = new Border
        {
            CornerRadius = new CornerRadius(10),
            BorderBrush = AboutUi.Brush(C.Love, C.IsLight ? 0.6 : 0.45),
            BorderThickness = new Thickness(1),
            Padding = new Thickness(0, 12, 0, 12),
            Child = row,
        };
        void Show()
        {
            // A star, not a heart: the page has enough hearts.
            star.Text = loved ? "★" : "☆";
            label.Text = loved ? "Thanks, good to know!" : "I love this app";
            button.Background = AboutUi.Brush(C.Love, loved ? C.LoveFill * 2 : C.LoveFill);
        }
        Show();
        return AboutUi.Clickable(button, () =>
        {
            loved = true;
            Loved = true;
            Show();
            ShowMessage("Thanks, good to know!");
        });
    }

    /// <summary>"I love this app", remembered per app in HKCU\Software\HBit\AboutKit.</summary>
    private bool Loved
    {
        get
        {
            try
            {
                using var k = Registry.CurrentUser.OpenSubKey(@"Software\HBit\AboutKit");
                return k?.GetValue("Loved." + LoveKey) is int v && v != 0;
            }
            catch (Exception)
            {
                return false;
            }
        }
        set
        {
            try
            {
                using var k = Registry.CurrentUser.CreateSubKey(@"Software\HBit\AboutKit");
                k?.SetValue("Loved." + LoveKey, value ? 1 : 0, RegistryValueKind.DWord);
            }
            catch (Exception)
            {
                // Not remembered; the star still shows for now.
            }
        }
    }

    private string LoveKey => new string(P.Name.ToLowerInvariant().Where(char.IsLetterOrDigit).ToArray());

    private UIElement Support()
    {
        var grid = new Grid { Margin = new Thickness(18, 0, 18, 18) };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var line = AboutUi.Text(P.SupportLine, 13, C.Muted, lineHeight: 19);
        line.VerticalAlignment = VerticalAlignment.Top;
        grid.Children.Add(line);

        // The "Donate" logo: a hand of rand notes fanned out.
        var badge = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center };
        badge.Children.Add(new RandNotesFan { Width = 84, Height = 58, Shadow = C.NoteShadow });
        var word = AboutUi.Text("DONATE", 10, C.Gold, FontWeights.Bold, mono: true, wrap: false);
        word.HorizontalAlignment = HorizontalAlignment.Center;
        word.Margin = new Thickness(0, 6, 0, 0);
        badge.Children.Add(word);
        var button = AboutUi.Clickable(new Border
        {
            CornerRadius = new CornerRadius(12),
            Padding = new Thickness(4, 6, 4, 6),
            Margin = new Thickness(14, 0, 0, 0),
            Child = badge,
        }, DonateDialog, "Donate");
        Grid.SetColumn(button, 1);
        grid.Children.Add(button);
        return grid;
    }

    private UIElement Sponsors()
    {
        var body = Body();
        var sponsors = S.Sponsors.OrderBy(s => TierRank(s.Tier)).ToList();
        if (sponsors.Count == 0)
            body.Children.Add(AboutUi.Text(S.Text.SponsorsEmpty, 13, C.Muted, lineHeight: 19));
        foreach (var sponsor in sponsors)
        {
            var tier = C.Tier(TierColor(sponsor.Tier));
            var grid = new Grid { Margin = new Thickness(0, 6, 0, 6) };
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            var src = B.Image(sponsor.Icon);
            var icon = new Border
            {
                Width = 36,
                Height = 36,
                CornerRadius = new CornerRadius(8),
                BorderBrush = AboutUi.Brush(tier),
                BorderThickness = new Thickness(2),
                Background = src != null ? (Brush)new ImageBrush(src) { Stretch = Stretch.UniformToFill } : AboutUi.Brush(tier, 0.15),
            };
            grid.Children.Add(icon);
            var texts = new StackPanel { Margin = new Thickness(10, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
            texts.Children.Add(AboutUi.Text(sponsor.Name, 14, C.Text, wrap: false));
            texts.Children.Add(AboutUi.Text(sponsor.Line, 12, C.Muted, wrap: false));
            Grid.SetColumn(texts, 1);
            grid.Children.Add(texts);
            var label = AboutUi.Text(TierLabel(sponsor.Tier), 10, tier, mono: true, wrap: false);
            label.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(label, 2);
            grid.Children.Add(label);
            var url = sponsor.Url;
            body.Children.Add(AboutUi.Clickable(new Border { CornerRadius = new CornerRadius(8), Child = grid }, () => Link(url)));
        }
        var chip = _ui.Chip("Become a sponsor →", () =>
            Link(S.SponsorUrl.Length > 0 ? S.SponsorUrl : ContactUri("I'd like to sponsor your apps")));
        chip.Margin = new Thickness(0, 10, 0, 0);
        body.Children.Add(chip);
        return body;
    }

    private static readonly string[] Tiers = { "diamond", "platinum", "gold", "silver", "bronze" };

    private static int TierRank(string tier)
    {
        int i = Array.IndexOf(Tiers, tier.ToLowerInvariant());
        return i < 0 ? Tiers.Length : i;
    }

    private static string TierLabel(string tier) =>
        tier.Length == 0 ? "" : char.ToUpperInvariant(tier[0]) + tier.Substring(1).ToLowerInvariant();

    private static Color TierColor(string tier) => tier.ToLowerInvariant() switch
    {
        "diamond" => Color.FromRgb(0xB9, 0xF2, 0xFF),
        "platinum" => Color.FromRgb(0xE5, 0xE4, 0xE2),
        "gold" => Color.FromRgb(0xFF, 0xD3, 0x6B),
        "silver" => Color.FromRgb(0xC9, 0xCE, 0xD6),
        _ => Color.FromRgb(0xD9, 0xA0, 0x66),
    };

    private UIElement PaidApps(List<AppInfo> paid)
    {
        var body = Body();
        var intro = AboutUi.Text(S.Text.PaidIntro, 12, C.Muted, lineHeight: 17);
        intro.Margin = new Thickness(0, 0, 0, 12);
        body.Children.Add(intro);
        body.Children.Add(AppGrid(paid, askTile: false, padded: false));
        return body;
    }

    /// <summary>Small icons, four to a row; with <paramref name="askTile"/> a last "I need an app for…" tile.</summary>
    private UIElement AppGrid(List<AppInfo> apps, bool askTile, bool padded = true)
    {
        var grid = new UniformGrid { Columns = 4 };
        foreach (var app in apps)
        {
            var a = app;
            grid.Children.Add(AppTile(a.Name, AppIcon(a, 40), () => AppInfoDialog(a, paid: !askTile)));
        }
        if (askTile)
        {
            var plus = AboutUi.GlyphTile("+", C.Accent, 40, 10, 22, fill: 0.08, border: 0.5);
            grid.Children.Add(AppTile("I need an app for…", plus, () => Link(ContactUri("I need an app for…"))));
        }
        if (!padded) return grid;
        var body = Body();
        body.Children.Add(grid);
        return body;
    }

    private FrameworkElement AppIcon(AppInfo app, double size)
    {
        var src = B.Image(app.Icon);
        if (src != null) return AboutUi.RoundedImage(src, size, size / 4, size);
        var color = C.Accent;
        if (app.Color.Length > 0)
        {
            try
            {
                if (ColorConverter.ConvertFromString(app.Color) is Color c) color = c;
            }
            catch (FormatException)
            {
                // keep the accent
            }
        }
        double fontSize = size * (app.Glyph.Length == 1 ? 0.55 : 0.4);
        return AboutUi.GlyphTile(app.Glyph, color, size, size / 4, fontSize, weight: FontWeights.Bold);
    }

    private Border AppTile(string name, FrameworkElement icon, Action onClick)
    {
        var stack = new StackPanel();
        icon.HorizontalAlignment = HorizontalAlignment.Center;
        stack.Children.Add(icon);
        var label = AboutUi.Text(name, 10, C.TextSoft, lineHeight: 12, align: TextAlignment.Center);
        label.MaxHeight = 24;
        label.TextTrimming = TextTrimming.CharacterEllipsis;
        label.Margin = new Thickness(0, 5, 0, 0);
        stack.Children.Add(label);
        return AboutUi.Clickable(new Border
        {
            CornerRadius = new CornerRadius(8),
            Padding = new Thickness(0, 4, 0, 4),
            Margin = new Thickness(3, 0, 3, 12),
            Child = stack,
        }, onClick, name);
    }

    private UIElement Contact()
    {
        var body = Body();
        body.Children.Add(AboutUi.Text(S.Name, 15, C.Text, FontWeights.SemiBold));
        if (S.Email.Length > 0) body.Children.Add(AboutUi.Text(S.Email, 12, C.Accent, mono: true, wrap: false));
        var line = AboutUi.Text(S.Text.ContactLine, 13, C.Muted, lineHeight: 19);
        line.Margin = new Thickness(0, 8, 0, 12);
        body.Children.Add(line);
        var chips = new List<Border>();
        if (S.Whatsapp.Length > 0)
            chips.Add(_ui.Chip("WhatsApp", () => Link($"https://wa.me/{S.Whatsapp}?text={Uri.EscapeDataString($"Hi! About {P.Name}: ")}")));
        if (S.Email.Length > 0)
            chips.Add(_ui.Chip("E-mail", () => Link(Mail(P.Name))));
        chips.Add(_ui.Chip("Website", () => Link(S.Website)));
        body.Children.Add(_ui.ChipRow(chips.ToArray()));
        return body;
    }

    /// <summary>How the apps are made: with AI, but always by a person. Also open source and how to report a bug.</summary>
    private UIElement MadeWithAi()
    {
        // Claude's terracotta. A neutral spark, not Anthropic's logo.
        var claude = Color.FromRgb(0xD9, 0x77, 0x57);
        var body = Body();
        var head = new Grid();
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        head.Children.Add(AboutUi.GlyphTile("✳", claude, 46, 12, 26, fill: 0.15, border: 0.6));
        var texts = new StackPanel { Margin = new Thickness(14, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
        texts.Children.Add(AboutUi.Text("Built with Claude, by a person", 15, C.Text, FontWeights.SemiBold));
        texts.Children.Add(AboutUi.Text($"Designed, checked and tested by {S.Name}", 12, C.Muted, lineHeight: 17));
        Grid.SetColumn(texts, 1);
        head.Children.Add(texts);
        body.Children.Add(head);

        var made = AboutUi.Text(S.Text.MadeWithAi, 13, C.TextSoft, lineHeight: 19);
        made.Margin = new Thickness(0, 12, 0, 4);
        body.Children.Add(made);
        var openSource = Business ? S.Text.OpenSourceBusiness : S.Text.OpenSource;
        if (openSource.Length > 0) body.Children.Add(InfoPoint("{ }", "Open source", openSource));
        body.Children.Add(InfoPoint("⚑", "Found a bug?", S.Text.BugLine));

        var chips = new List<Border> { _ui.Chip("Report a bug →", () => Link(ContactUri($"Bug in {P.Name}: ")), highlight: true) };
        if (openSource.Length > 0 && S.OpenSourceUrl.Length > 0)
            chips.Add(_ui.Chip("See the code", () => Link(S.OpenSourceUrl)));
        var row = _ui.ChipRow(chips.ToArray());
        row.Margin = new Thickness(0, 12, 0, 0);
        body.Children.Add(row);
        return body;
    }

    /// <summary>A short point with a small accent glyph: a bold lead-in, then one sentence.</summary>
    private Grid InfoPoint(string glyph, string title, string text)
    {
        var grid = new Grid { Margin = new Thickness(0, 10, 0, 0) };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(26) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.Children.Add(AboutUi.Text(glyph, 13, C.Accent, FontWeights.Bold, wrap: false));
        var texts = new StackPanel();
        texts.Children.Add(AboutUi.Text(title, 13, C.Text, FontWeights.SemiBold));
        texts.Children.Add(AboutUi.Text(text, 13, C.Muted, lineHeight: 18));
        Grid.SetColumn(texts, 1);
        grid.Children.Add(texts);
        return grid;
    }

    private UIElement Changelog()
    {
        var list = new StackPanel();
        for (int i = 0; i < P.Changelog.Count; i++)
        {
            var release = P.Changelog[i];
            if (i > 0) list.Children.Add(new Border { Height = 1, Background = AboutUi.Brush(C.Line), Margin = new Thickness(0, 12, 0, 12) });
            var head = new Grid();
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            head.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            var pill = new Border
            {
                CornerRadius = new CornerRadius(6),
                Background = AboutUi.Brush(C.Accent, 0.12),
                BorderBrush = AboutUi.Brush(C.Accent, 0.4),
                BorderThickness = new Thickness(1),
                Padding = new Thickness(8, 3, 8, 3),
                VerticalAlignment = VerticalAlignment.Center,
                Child = AboutUi.Text($"v{release.Version}", 12, C.Accent, FontWeights.SemiBold, mono: true, wrap: false),
            };
            head.Children.Add(pill);
            var texts = new StackPanel { Margin = new Thickness(10, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
            texts.Children.Add(AboutUi.Text(release.Credit, 15, C.Text, FontWeights.SemiBold));
            texts.Children.Add(AboutUi.Text(release.Date, 10, C.Dim, mono: true, wrap: false));
            Grid.SetColumn(texts, 1);
            head.Children.Add(texts);
            list.Children.Add(head);
            var items = new StackPanel { Margin = new Thickness(0, 5, 0, 0) };
            foreach (var item in release.Items)
            {
                var row = new Grid { Margin = new Thickness(4, 3, 0, 0) };
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(14) });
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                row.Children.Add(AboutUi.Text("•", 13, C.Accent, wrap: false));
                var t = AboutUi.Text(item, 13, C.TextSoft, lineHeight: 18);
                Grid.SetColumn(t, 1);
                row.Children.Add(t);
                items.Children.Add(row);
            }
            list.Children.Add(items);
        }
        // Scrolls inside the card once the list outgrows it.
        var scroll = new ScrollViewer
        {
            MaxHeight = 340,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            Content = list,
            Focusable = false,
        };
        // At either end of its own list, the mouse wheel scrolls the page instead.
        scroll.PreviewMouseWheel += (_, e) =>
        {
            bool atEnd = e.Delta < 0 ? scroll.VerticalOffset >= scroll.ScrollableHeight : scroll.VerticalOffset <= 0;
            if (!atEnd) return;
            e.Handled = true;
            var parent = new MouseWheelEventArgs(e.MouseDevice, e.Timestamp, e.Delta) { RoutedEvent = MouseWheelEvent, Source = scroll };
            (VisualTreeHelper.GetParent(scroll) as UIElement)?.RaiseEvent(parent);
        };
        var body = Body();
        body.Children.Add(scroll);
        return body;
    }

    private UIElement LibraryRow(LibraryInfo library)
    {
        var grid = new Grid { Margin = new Thickness(0, 4, 0, 4) };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var texts = new StackPanel();
        texts.Children.Add(AboutUi.Text(library.Name, 13, C.TextSoft, lineHeight: 17));
        texts.Children.Add(AboutUi.Text(library.By, 11, C.Dim));
        grid.Children.Add(texts);
        if (library.Version.Length > 0)
        {
            var v = AboutUi.Text(library.Version, 10, C.Muted, mono: true, wrap: false);
            v.Margin = new Thickness(8, 0, 0, 0);
            Grid.SetColumn(v, 1);
            grid.Children.Add(v);
        }
        return grid;
    }

    private UIElement Licences()
    {
        var body = Body();
        var heading = $"{P.Name} {Version} © {P.CopyrightYear} {S.Name}." + (Business ? "" : " Free to use.");
        var groups = P.Licences.Groups;
        if (groups.Count == 0)
            body.Children.Add(AboutUi.Text(heading, 12, C.Muted, lineHeight: 17));
        for (int i = 0; i < groups.Count; i++)
        {
            var group = groups[i];
            var intro = AboutUi.Text(i == 0 ? $"{heading} {group.Intro}" : group.Intro, 12, C.Muted, lineHeight: 17);
            intro.Margin = new Thickness(0, i > 0 ? 14 : 0, 0, 10);
            body.Children.Add(intro);
            foreach (var library in group.Libraries) body.Children.Add(LibraryRow(library));
            for (int j = 0; j < group.Links.Count; j++)
            {
                var licence = group.Links[j];
                var chip = _ui.Chip(licence.Label, () =>
                {
                    if (!string.IsNullOrEmpty(licence.Text)) LicenceDialog(licence);
                    else Link(licence.Url);
                });
                chip.Margin = new Thickness(0, j == 0 ? 10 : 6, 0, 0);
                body.Children.Add(chip);
            }
        }
        var footnote = P.LicenceFootnote ?? S.Text.LicenceFootnote;
        if (footnote.Length > 0)
        {
            var f = AboutUi.Text(footnote, 11, C.Dim, lineHeight: 15);
            f.Margin = new Thickness(0, 10, 0, 0);
            body.Children.Add(f);
        }
        return body;
    }

    /// <summary>The last line of the page, pinned to the bottom so it's always in view.</summary>
    private Border CustomAppBar()
    {
        var dock = new DockPanel();
        var tap = AboutUi.Text("Tap here →", 13, C.Accent, FontWeights.SemiBold, wrap: false);
        DockPanel.SetDock(tap, Dock.Right);
        dock.Children.Add(tap);
        dock.Children.Add(AboutUi.Text("Need help with a custom app?", 13, C.TextSoft, wrap: false));
        return AboutUi.Clickable(new Border
        {
            Background = AboutUi.Brush(C.Panel),
            BorderBrush = AboutUi.Brush(C.PanelBorder),
            BorderThickness = new Thickness(0, 1, 0, 0),
            Padding = new Thickness(16, 12, 16, 12),
            Child = dock,
        }, () => Link(S.CustomAppUrl.Length > 0 ? S.CustomAppUrl : ContactUri("I need a custom app")));
    }

    // ─── Dialogs (drawn over the page, like Compose's AlertDialog) ─────────────────

    /// <summary>Closes the open dialog, if any. True when one was open.</summary>
    public bool CloseDialog()
    {
        if (_overlay.Visibility != Visibility.Visible) return false;
        _overlay.Children.Clear();
        _overlay.Visibility = Visibility.Collapsed;
        return true;
    }

    private void OpenDialog(UIElement? title, UIElement content, IEnumerable<Border> buttons, double maxWidth = 420)
    {
        var dock = new DockPanel();
        if (title != null)
        {
            DockPanel.SetDock(title, Dock.Top);
            dock.Children.Add(title);
        }
        var buttonRow = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 18, 0, 0) };
        foreach (var b in buttons) buttonRow.Children.Add(b);
        DockPanel.SetDock(buttonRow, Dock.Bottom);
        dock.Children.Add(buttonRow);
        // Scrolls: a small window has no room for all of it.
        dock.Children.Add(new ScrollViewer
        {
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            Content = content,
            Focusable = false,
        });
        var card = new Border
        {
            MaxWidth = maxWidth,
            Margin = new Thickness(24),
            CornerRadius = new CornerRadius(24),
            Background = AboutUi.Brush(C.IsLight ? C.Panel : AboutColors.Lerp(C.Background, C.Text, 0.09)),
            BorderBrush = AboutUi.Brush(C.PanelBorder),
            BorderThickness = new Thickness(1),
            Padding = new Thickness(24, 22, 16, 14),
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
            Child = dock,
        };
        // Clicks on the card stay on the card; a click on the dimmed page around it closes the dialog.
        card.MouseLeftButtonUp += (_, e) => e.Handled = true;
        _overlay.Children.Clear();
        _overlay.Children.Add(card);
        _overlay.Visibility = Visibility.Visible;
        _overlay.MouseLeftButtonUp -= OverlayClicked;
        _overlay.MouseLeftButtonUp += OverlayClicked;
        if (buttonRow.Children.Count > 0) buttonRow.Children[0].Focus();
    }

    private void OverlayClicked(object sender, MouseButtonEventArgs e)
    {
        if (ReferenceEquals(e.OriginalSource, _overlay)) CloseDialog();
    }

    private Border CloseButton() => _ui.TextButton("Close", C.Muted, () => CloseDialog());

    private TextBlock DialogTitle(string text, bool center)
    {
        var t = AboutUi.Text(text, 22, C.Text, align: center ? TextAlignment.Center : TextAlignment.Left);
        t.Margin = new Thickness(0, 0, 8, 16);
        return t;
    }

    /// <summary>How to donate: PayShap ID (click to copy) and a button to ask for bank details by e-mail.</summary>
    private void DonateDialog()
    {
        var stack = new StackPanel { Margin = new Thickness(0, 0, 8, 0) };
        var fan = new RandNotesFan { Width = 150, Height = 100, Shadow = C.NoteShadow, HorizontalAlignment = HorizontalAlignment.Center };
        stack.Children.Add(fan);
        var intro = AboutUi.Text(S.Text.DonateIntro, 14, C.TextSoft, lineHeight: 20, align: TextAlignment.Center);
        intro.Margin = new Thickness(0, 14, 0, 16);
        stack.Children.Add(intro);
        var logo = B.NamedImage("payshap_logo");
        if (logo != null)
        {
            var img = AboutUi.RoundedImage(logo, 200, 10);
            img.HorizontalAlignment = HorizontalAlignment.Center;
            img.ToolTip = "PayShap";
            stack.Children.Add(img);
        }
        var shapLabel = AboutUi.Text("ShapID", 10, C.Muted, mono: true, wrap: false);
        shapLabel.HorizontalAlignment = HorizontalAlignment.Center;
        shapLabel.Margin = new Thickness(0, 12, 0, 4);
        stack.Children.Add(shapLabel);

        var idRow = new StackPanel { Orientation = Orientation.Horizontal };
        var id = AboutUi.Text(S.PayshapId, 16, C.Text, FontWeights.SemiBold, mono: true, wrap: false);
        id.VerticalAlignment = VerticalAlignment.Center;
        idRow.Children.Add(id);
        var copy = AboutUi.Text("Copy", 12, C.Accent, wrap: false);
        copy.VerticalAlignment = VerticalAlignment.Center;
        copy.Margin = new Thickness(10, 0, 0, 0);
        idRow.Children.Add(copy);
        stack.Children.Add(AboutUi.Clickable(new Border
        {
            CornerRadius = new CornerRadius(10),
            Background = AboutUi.Brush(C.Control),
            BorderBrush = AboutUi.Brush(C.ControlBorder),
            BorderThickness = new Thickness(1),
            Padding = new Thickness(14, 10, 14, 10),
            HorizontalAlignment = HorizontalAlignment.Center,
            Child = idRow,
        }, () => Copy(S.PayshapId, "ShapID copied"), "Copy the ShapID"));

        var bank = _ui.ActionButton("Request bank details", "✉", () =>
        {
            CloseDialog();
            Link(Mail("Bank details for a donation"));
        });
        bank.Margin = new Thickness(0, 18, 0, 0);
        stack.Children.Add(bank);

        OpenDialog(DialogTitle("Donate", center: true), stack, new[] { CloseButton() });
    }

    /// <summary>The small popup when an app's icon is clicked: what it is, what it does, where it runs.</summary>
    private void AppInfoDialog(AppInfo app, bool paid)
    {
        bool isThisApp = app.Name == P.Name;
        var head = new StackPanel { Margin = new Thickness(0, 0, 8, 16) };
        var icon = AppIcon(app, 56);
        icon.HorizontalAlignment = HorizontalAlignment.Center;
        icon.Margin = new Thickness(0, 0, 0, 14);
        head.Children.Add(icon);
        head.Children.Add(AboutUi.Text(app.Name, 22, C.Text, align: TextAlignment.Center));
        head.Children.Add(AboutUi.Text(app.Line, 13, C.Accent, align: TextAlignment.Center));

        var body = new StackPanel { Margin = new Thickness(0, 0, 8, 0) };
        body.Children.Add(AboutUi.Text(app.About.Length > 0 ? app.About : app.Line, 14, C.TextSoft, lineHeight: 20));
        var tags = new List<string>();
        if (app.Platforms.Length > 0) tags.Add(app.Platforms);
        if (paid) tags.Add("Paid, for businesses");
        else if (!isThisApp) tags.Add("Free");
        if (app.Platforms.Length > 0 || paid)
        {
            var t = AboutUi.Text(string.Join(" · ", tags), 11, C.Muted, mono: true);
            t.Margin = new Thickness(0, 12, 0, 0);
            body.Children.Add(t);
        }

        var buttons = new List<Border> { CloseButton() };
        if (!isThisApp)
        {
            if (app.Url.Length > 0)
                buttons.Add(_ui.TextButton("Open", C.Accent, () => { CloseDialog(); Link(app.Url); }));
            else
                buttons.Add(_ui.TextButton(paid ? "Ask about it" : "Ask for it", C.Accent, () =>
                {
                    CloseDialog();
                    Link(ContactUri(paid ? $"I'd like to know more about {app.Name}" : $"I'd like to try {app.Name}"));
                }));
        }
        OpenDialog(head, body, buttons);
    }

    /// <summary>A licence text from the bundle, in a scrolling popup.</summary>
    private void LicenceDialog(LicenceLinkInfo licence)
    {
        var text = B.Text(licence.Text) ?? (string.IsNullOrEmpty(licence.Url) ? "https://www.apache.org/licenses/LICENSE-2.0" : licence.Url);
        var t = AboutUi.Text(text, 10, C.TextSoft, mono: true);
        t.Margin = new Thickness(0, 0, 8, 0);
        var title = licence.Title.Length > 0 ? licence.Title : licence.Label;
        OpenDialog(DialogTitle(title, center: false), t, new[] { _ui.TextButton("Close", C.Accent, () => CloseDialog()) }, maxWidth: 640);
    }
}
