using System;
using System.Windows;
using System.Windows.Media;
using Microsoft.Win32;

namespace HBit.AboutKit;

/// <summary>
/// The three colours the page is made from, like the app's MaterialTheme on Android: background,
/// text (onBackground) and accent (primary). Everything else is mixed from them by
/// <see cref="AboutColors.FromTheme"/>.
/// </summary>
public sealed record AboutTheme(Color Background, Color Text, Color Accent)
{
    /// <summary>A light page (the Windows 11 light window colours) in <paramref name="accent"/>.</summary>
    public static AboutTheme Light(Color accent) =>
        new(Color.FromRgb(0xF3, 0xF3, 0xF3), Color.FromRgb(0x1B, 0x1B, 0x1B), accent);

    /// <summary>A dark page (the Windows 11 dark window colours) in <paramref name="accent"/>.</summary>
    public static AboutTheme Dark(Color accent) =>
        new(Color.FromRgb(0x20, 0x20, 0x20), Color.FromRgb(0xFF, 0xFF, 0xFF), accent);

    /// <summary>
    /// Windows' own light or dark app mode, in the app's accent: an application resource
    /// "AboutKitAccent" (a Color or SolidColorBrush) if the app defines one, else the Windows
    /// accent colour.
    /// </summary>
    public static AboutTheme FromSystem()
    {
        bool dark = SystemIsDark();
        var accent = AppAccent() ?? Readable(SystemAccent(dark), dark);
        return dark ? Dark(accent) : Light(accent);
    }

    /// <summary>True when Windows' "app mode" is dark (AppsUseLightTheme = 0).</summary>
    public static bool SystemIsDark()
    {
        try
        {
            using var k = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
            return k?.GetValue("AppsUseLightTheme") is int v && v == 0;
        }
        catch (Exception)
        {
            return false;
        }
    }

    private static Color? AppAccent()
    {
        var res = Application.Current?.TryFindResource("AboutKitAccent");
        return res switch
        {
            Color c => c,
            SolidColorBrush b => b.Color,
            _ => null,
        };
    }

    /// <summary>The Windows accent colour, in the shade the Fluent theme uses for text on this mode.</summary>
    private static Color SystemAccent(bool dark)
    {
        // The Fluent theme (Application.ThemeMode) has the accent shades as resources.
        if (Application.Current?.TryFindResource(dark ? "SystemAccentColorLight2" : "SystemAccentColorDark1") is Color fluent)
            return Opaque(fluent);
        try
        {
            using var k = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\DWM");
            if (k?.GetValue("AccentColor") is int abgr)
            {
                uint v = unchecked((uint)abgr);
                return Color.FromRgb((byte)(v & 0xFF), (byte)((v >> 8) & 0xFF), (byte)((v >> 16) & 0xFF));
            }
        }
        catch (Exception)
        {
            // fall through
        }
        return Opaque(SystemParameters.WindowGlassColor);
    }

    private static Color Opaque(Color c) => Color.FromRgb(c.R, c.G, c.B);

    /// <summary>Lightens a too-dark accent on a dark page, darkens a too-light one on a light page.</summary>
    private static Color Readable(Color accent, bool dark)
    {
        double lum = AboutColors.Luminance(accent);
        if (dark && lum < 0.2) return AboutColors.Lerp(accent, Colors.White, 0.4);
        if (!dark && lum > 0.45) return AboutColors.Lerp(accent, Colors.Black, 0.35);
        return accent;
    }
}

/// <summary>
/// The page's colours, mixed from an <see cref="AboutTheme"/> exactly like
/// AboutColors.fromTheme() in the Android version (Compose's lerp works in Oklab, so this does too).
/// </summary>
public sealed class AboutColors
{
    public Color Background { get; init; } = Color.FromRgb(0x10, 0x13, 0x11);
    public Color Panel { get; init; } = Color.FromRgb(0x17, 0x1B, 0x18);
    public Color PanelBorder { get; init; } = Color.FromRgb(0x30, 0x38, 0x32);
    public Color Line { get; init; } = Color.FromRgb(0x2A, 0x31, 0x2C);
    public Color Control { get; init; } = Color.FromRgb(0x20, 0x26, 0x21);
    public Color ControlBorder { get; init; } = Color.FromRgb(0x35, 0x3D, 0x37);
    public Color Text { get; init; } = Color.FromRgb(0xF1, 0xF3, 0xED);
    public Color TextSoft { get; init; } = Color.FromRgb(0xE0, 0xE5, 0xDE);
    public Color Muted { get; init; } = Color.FromRgb(0x8D, 0x95, 0x8D);
    public Color Dim { get; init; } = Color.FromRgb(0x6F, 0x7A, 0x70);
    /// <summary>Chips, links, version pill, bullets: the app's brand colour.</summary>
    public Color Accent { get; init; } = Color.FromRgb(0xC5, 0xF3, 0x6D);

    /// <summary>True on a light page: the fixed colours (love pink, donate gold, sponsor tiers) switch to darker shades.</summary>
    public bool IsLight => Luminance(Background) > 0.5;

    internal Color Love => IsLight ? Color.FromRgb(0xD8, 0x1B, 0x60) : Color.FromRgb(0xFF, 0x6B, 0x81);
    internal double LoveFill => IsLight ? 0.12 : 0.08;
    internal Color LoveText => IsLight ? Color.FromRgb(0xAD, 0x14, 0x57) : Color.FromRgb(0xFF, 0xB3, 0xC0);
    internal Color Gold => IsLight ? Color.FromRgb(0x9A, 0x62, 0x00) : Color.FromRgb(0xFF, 0xC9, 0x4D);
    internal Color Tier(Color color) => IsLight ? Lerp(color, Colors.Black, 0.5) : color;
    /// <summary>The rand notes' drop shadow: softer on a light page.</summary>
    internal Color NoteShadow => WithAlpha(Colors.Black, IsLight ? 0.16 : 0.35);

    /// <summary>The page's colours from the app's three theme colours; panels and greys are mixed from them.</summary>
    public static AboutColors FromTheme(AboutTheme theme)
    {
        var bg = Opaque(theme.Background);
        var fg = Opaque(theme.Text);
        Color Mix(double amount) => Lerp(bg, fg, amount);
        return new AboutColors
        {
            Background = bg,
            // Light pages get white cards; grey ones looked faded.
            Panel = Luminance(bg) > 0.5 ? Lerp(bg, Colors.White, 0.85) : Mix(0.045),
            PanelBorder = Mix(0.14),
            Line = Mix(0.11),
            Control = Mix(0.08),
            ControlBorder = Mix(0.17),
            Text = fg,
            TextSoft = Lerp(fg, bg, 0.08),
            Muted = Lerp(fg, bg, 0.42),
            Dim = Lerp(fg, bg, 0.55),
            Accent = Opaque(theme.Accent),
        };
    }

    private static Color Opaque(Color c) => Color.FromRgb(c.R, c.G, c.B);

    /// <summary><paramref name="c"/> with an alpha of 0..1.</summary>
    public static Color WithAlpha(Color c, double alpha) =>
        Color.FromArgb((byte)Math.Round(Math.Clamp(alpha, 0, 1) * 255), c.R, c.G, c.B);

    /// <summary>Relative luminance (0 black .. 1 white), as Compose's Color.luminance().</summary>
    public static double Luminance(Color c) =>
        0.2126 * ToLinear(c.R) + 0.7152 * ToLinear(c.G) + 0.0722 * ToLinear(c.B);

    /// <summary>Mixes two colours in the Oklab colour space, as Compose's lerp(Color, Color, Float).</summary>
    public static Color Lerp(Color a, Color b, double t)
    {
        t = Math.Clamp(t, 0, 1);
        var (l1, a1, b1) = ToOklab(a);
        var (l2, a2, b2) = ToOklab(b);
        var (r, g, bl) = FromOklab(l1 + (l2 - l1) * t, a1 + (a2 - a1) * t, b1 + (b2 - b1) * t);
        double alpha = a.A + (b.A - a.A) * t;
        return Color.FromArgb(ToByte(alpha / 255.0), ToByte(FromLinear(r)), ToByte(FromLinear(g)), ToByte(FromLinear(bl)));
    }

    private static byte ToByte(double v) => (byte)Math.Round(Math.Clamp(v, 0, 1) * 255);

    private static double ToLinear(byte channel)
    {
        double c = channel / 255.0;
        return c <= 0.04045 ? c / 12.92 : Math.Pow((c + 0.055) / 1.055, 2.4);
    }

    private static double FromLinear(double c)
    {
        c = Math.Clamp(c, 0, 1);
        return c <= 0.0031308 ? c * 12.92 : 1.055 * Math.Pow(c, 1 / 2.4) - 0.055;
    }

    private static (double L, double A, double B) ToOklab(Color c)
    {
        double r = ToLinear(c.R), g = ToLinear(c.G), b = ToLinear(c.B);
        double l = Math.Cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
        double m = Math.Cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
        double s = Math.Cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
        return (
            0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
            0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s);
    }

    private static (double R, double G, double B) FromOklab(double L, double a, double b)
    {
        double l = L + 0.3963377774 * a + 0.2158037573 * b;
        double m = L - 0.1055613458 * a - 0.0638541728 * b;
        double s = L - 0.0894841775 * a - 1.2914855480 * b;
        l = l * l * l;
        m = m * m * m;
        s = s * s * s;
        return (
            4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
            -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
            -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s);
    }
}
