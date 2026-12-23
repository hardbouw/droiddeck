using System.Globalization;

namespace DroidDeckApp;

/// Texts and number formats. Pure functions, covered by windows/Tests.
static class Text
{
    public static bool Afrikaans { get; set; }

    /// A UI text, with each %@ filled from `args` in order.
    public static string L(string key, params object?[] args)
    {
        var s = Strings.All.TryGetValue(key, out var t) ? (Afrikaans ? t.Af : t.En) : key;
        return args.Length == 0 ? s : Fill(s, args);
    }

    public static string Fill(string format, params object?[] args)
    {
        var parts = format.Split("%@");
        var sb = new System.Text.StringBuilder(parts[0]);
        for (int i = 1; i < parts.Length; i++) sb.Append(i <= args.Length ? args[i - 1] : "").Append(parts[i]);
        return sb.ToString();
    }

    public static string Bytes(ulong n)
    {
        if (n < 1000) return $"{n} B";
        string[] units = ["kB", "MB", "GB", "TB"];
        double v = n;
        int u = -1;
        do { v /= 1000; u++; } while (v >= 999.5 && u < units.Length - 1);
        return (v < 9.95 && u > 0 ? v.ToString("0.0", CultureInfo.CurrentCulture) : v.ToString("0", CultureInfo.CurrentCulture)) + " " + units[u];
    }

    public static string Date(long secs) =>
        secs <= 0 ? "—" : DateTimeOffset.FromUnixTimeSeconds(secs).LocalDateTime.ToString("d MMM yyyy HH:mm", CultureInfo.CurrentCulture);

    public static string Duration(ulong secs) =>
        secs < 60 ? $"{secs} s" : secs < 3600 ? $"{secs / 60} min" : $"{secs / 3600} h {secs % 3600 / 60} min";

    public static string Parent(string path)
    {
        var p = path.Length > 1 ? path.TrimEnd('/') : path;
        int i = p.LastIndexOf('/');
        return i <= 0 ? "/" : p[..i];
    }

    public static string Name(string path) => path.TrimEnd('/').Split('/')[^1];

    public static string Extension(string name)
    {
        int i = name.LastIndexOf('.');
        return i <= 0 ? "" : name[(i + 1)..].ToLowerInvariant();
    }

    /// True when `path` is the folder `root` or inside it.
    public static bool Inside(string path, string root) => path == root || path.StartsWith(root.TrimEnd('/') + "/", StringComparison.Ordinal);

    static readonly HashSet<string> Risky = new(
        ("exe com scr pif cpl msc msi msp mst msix msixbundle appx appxbundle appinstaller application bat cmd ps1 psm1 psd1 ps1xml psc1 " +
         "vb vbs vbe js jse ws wsf wsh wsc sct hta jar py pyw pyz pl rb sh bash reg inf lnk url website scf library-ms search-ms " +
         "settingcontent-ms gadget chm hlp ade adp mde mdb accde dll ocx sys drv iso img vhd vhdx html htm mht mhtml xhtml svg " +
         "docm dotm xlsm xltm xlam pptm potm ppam ppsm sldm xll one diagcab theme themepack desktopthemepackfile rdp").Split(' '));

    /// Programs, installers, scripts and other files that can run code when opened.
    public static bool RunsCode(string fileName)
    {
        // Windows ignores dots and spaces at the end of a name.
        return Risky.Contains(Extension(fileName.TrimEnd('.', ' ')));
    }
}
