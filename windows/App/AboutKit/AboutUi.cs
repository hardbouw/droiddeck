using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace HBit.AboutKit;

/// <summary>The small building blocks AboutPage uses: cards, chips, text, click handling.</summary>
internal sealed class AboutUi
{
    internal static readonly FontFamily Mono = new("Cascadia Mono, Consolas, Courier New");

    public AboutColors C { get; }

    public AboutUi(AboutColors colors) => C = colors;

    public static SolidColorBrush Brush(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    public static SolidColorBrush Brush(Color c, double alpha) => Brush(AboutColors.WithAlpha(c, alpha));

    /// <summary>A TextBlock. <paramref name="lineHeight"/> 0 keeps the font's own.</summary>
    public static TextBlock Text(string text, double size, Color color, FontWeight? weight = null,
        double lineHeight = 0, bool mono = false, bool wrap = true, TextAlignment align = TextAlignment.Left)
    {
        var t = new TextBlock
        {
            Text = text,
            FontSize = size,
            Foreground = Brush(color),
            TextAlignment = align,
            TextWrapping = wrap ? TextWrapping.Wrap : TextWrapping.NoWrap,
        };
        if (weight is { } w) t.FontWeight = w;
        if (mono) t.FontFamily = Mono;
        if (lineHeight > 0)
        {
            t.LineHeight = lineHeight;
            t.LineStackingStrategy = LineStackingStrategy.BlockLineHeight;
        }
        if (!wrap) t.TextTrimming = TextTrimming.CharacterEllipsis;
        return t;
    }

    /// <summary>Makes <paramref name="el"/> act like a button: mouse click, Enter or Space.</summary>
    public static T Clickable<T>(T el, Action onClick, string? toolTip = null) where T : FrameworkElement
    {
        el.Cursor = Cursors.Hand;
        el.Focusable = true;
        if (toolTip != null) el.ToolTip = toolTip;
        // Without a background, the empty parts of a Border or Panel don't take clicks.
        if (el is Border { Background: null } border) border.Background = Brushes.Transparent;
        if (el is Panel { Background: null } panel) panel.Background = Brushes.Transparent;
        bool pressed = false;
        el.MouseLeftButtonDown += (_, e) =>
        {
            pressed = true;
            el.CaptureMouse();
            e.Handled = true;
        };
        el.MouseLeftButtonUp += (_, e) =>
        {
            if (!pressed) return;
            pressed = false;
            el.ReleaseMouseCapture();
            e.Handled = true;
            var p = e.GetPosition(el);
            if (p.X >= 0 && p.Y >= 0 && p.X <= el.ActualWidth && p.Y <= el.ActualHeight) onClick();
        };
        el.KeyDown += (_, e) =>
        {
            if (e.Key is Key.Enter or Key.Space)
            {
                e.Handled = true;
                onClick();
            }
        };
        el.MouseEnter += (_, _) => el.Opacity = 0.82;
        el.MouseLeave += (_, _) => el.Opacity = 1;
        return el;
    }

    /// <summary>A full-width panel: 13 corners, 1 border. Every section sits in one.</summary>
    public Border Card(UIElement child) => new()
    {
        CornerRadius = new CornerRadius(13),
        Background = Brush(C.Panel),
        BorderBrush = Brush(C.PanelBorder),
        BorderThickness = new Thickness(1),
        Child = child,
        Margin = new Thickness(0, 0, 0, 12),
    };

    /// <summary>Small upper-case monospace heading in the accent colour.</summary>
    public TextBlock Eyebrow(string text) => Text(text.ToUpperInvariant(), 10, C.Accent, mono: true, wrap: false);

    /// <summary>A 1-high line across a card, inset 18.</summary>
    public Border Divider(double top = 0, double bottom = 14) => new()
    {
        Height = 1,
        Background = Brush(C.Line),
        Margin = new Thickness(18, top, 18, bottom),
    };

    /// <summary>A pill-shaped link button.</summary>
    public Border Chip(string text, Action onClick, bool highlight = false) => Clickable(new Border
    {
        CornerRadius = new CornerRadius(16),
        Background = highlight ? Brush(C.Accent, 0.14) : Brush(C.Control),
        BorderBrush = highlight ? Brush(C.Accent, 0.5) : Brush(C.ControlBorder),
        BorderThickness = new Thickness(1),
        Padding = new Thickness(12, 7, 12, 7),
        Margin = new Thickness(0, 0, 6, 6),
        HorizontalAlignment = HorizontalAlignment.Left,
        Child = Text(text, 12, highlight ? C.Accent : C.TextSoft, wrap: false),
    }, onClick);

    /// <summary>Chips side by side, wrapping onto a new line when they don't fit.</summary>
    public WrapPanel ChipRow(params Border[] chips)
    {
        var row = new WrapPanel { Orientation = Orientation.Horizontal };
        foreach (var c in chips) row.Children.Add(c);
        return row;
    }

    /// <summary>A 40-high accent-tinted button with a glyph, used for "Request bank details".</summary>
    public Border ActionButton(string text, string glyph, Action onClick)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
        var g = Text(glyph, 12, C.Accent, wrap: false);
        g.VerticalAlignment = VerticalAlignment.Center;
        g.Margin = new Thickness(0, 0, 8, 0);
        var t = Text(text, 13, C.Accent, FontWeights.SemiBold, wrap: false);
        t.VerticalAlignment = VerticalAlignment.Center;
        row.Children.Add(g);
        row.Children.Add(t);
        return Clickable(new Border
        {
            Height = 40,
            CornerRadius = new CornerRadius(8),
            Background = Brush(C.Accent, 0.1),
            BorderBrush = Brush(C.Accent, 0.38),
            BorderThickness = new Thickness(1),
            Padding = new Thickness(14, 0, 14, 0),
            Child = row,
        }, onClick);
    }

    /// <summary>A flat text button for dialogs ("Close", "Open").</summary>
    public Border TextButton(string text, Color color, Action onClick) => Clickable(new Border
    {
        CornerRadius = new CornerRadius(18),
        Padding = new Thickness(14, 8, 14, 8),
        Margin = new Thickness(4, 0, 0, 0),
        Child = Text(text, 14, color, FontWeights.SemiBold, wrap: false),
    }, onClick);

    /// <summary>A picture with rounded corners, <paramref name="width"/> wide (height from its shape unless given).</summary>
    public static FrameworkElement RoundedImage(ImageSource source, double width, double radius, double? height = null)
    {
        double h = height ?? (source.Width > 0 ? width * source.Height / source.Width : width);
        var img = new Image
        {
            Source = source,
            Width = width,
            Height = h,
            Stretch = Stretch.Uniform,
            Clip = new RectangleGeometry(new Rect(0, 0, width, h), radius, radius),
        };
        RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
        return img;
    }

    /// <summary>A tinted rounded tile with a glyph (apps without an icon, section fallbacks).</summary>
    public static Border GlyphTile(string glyph, Color color, double size, double radius, double fontSize,
        double fill = 0.18, double border = 0.5, FontWeight? weight = null)
    {
        var t = Text(glyph, fontSize, color, weight, wrap: false, align: TextAlignment.Center);
        t.HorizontalAlignment = HorizontalAlignment.Center;
        t.VerticalAlignment = VerticalAlignment.Center;
        t.TextTrimming = TextTrimming.None;
        return new Border
        {
            Width = size,
            Height = size,
            CornerRadius = new CornerRadius(radius),
            Background = Brush(color, fill),
            BorderBrush = Brush(color, border),
            BorderThickness = new Thickness(1),
            Child = t,
        };
    }
}
