using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Text.Json;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace HBit.AboutKit;

// The data bundle written by AboutKit/tools/aboutkit.py: about.json plus icons/, images/ and
// licences/. The classes below mirror about.json's keys (camelCase in the file).

/// <summary>Everything in about.json.</summary>
public sealed class AboutData
{
    public SharedInfo Shared { get; set; } = new();
    /// <summary>This app's own part of the page.</summary>
    public PageInfo Page { get; set; } = new();
    /// <summary>Every app, already sorted (order, then name).</summary>
    public List<AppInfo> Apps { get; set; } = new();
    /// <summary>Picture name (e.g. "section_free") → path in the bundle.</summary>
    public Dictionary<string, string> Images { get; set; } = new();
}

/// <summary>The same in every app: contact details, texts, sponsors.</summary>
public sealed class SharedInfo
{
    public string Name { get; set; } = "";
    public string FirstName { get; set; } = "";
    public string Email { get; set; } = "";
    public string Website { get; set; } = "";
    /// <summary>International number, digits only. Empty hides WhatsApp.</summary>
    public string Whatsapp { get; set; } = "";
    public string PayshapId { get; set; } = "";
    public string OpenSourceUrl { get; set; } = "";
    public string SponsorUrl { get; set; } = "";
    public string CustomAppUrl { get; set; } = "";
    public SharedTexts Text { get; set; } = new();
    public List<SponsorInfo> Sponsors { get; set; } = new();
}

public sealed class SharedTexts
{
    public string Welcome { get; set; } = "";
    public string WelcomeBusiness { get; set; } = "";
    public string MadeWithAi { get; set; } = "";
    public string OpenSource { get; set; } = "";
    public string OpenSourceBusiness { get; set; } = "";
    public string BugLine { get; set; } = "";
    public string LicenceFootnote { get; set; } = "";
    public string SponsorsEmpty { get; set; } = "";
    public string ContactLine { get; set; } = "";
    public string PaidIntro { get; set; } = "";
    public string DonateIntro { get; set; } = "";
}

public sealed class SponsorInfo
{
    /// <summary>diamond, platinum, gold, silver or bronze.</summary>
    public string Tier { get; set; } = "";
    public string Name { get; set; } = "";
    public string Line { get; set; } = "";
    public string Url { get; set; } = "";
    /// <summary>A picture in the bundle (e.g. "images/sponsor_joe.png"), or empty.</summary>
    public string Icon { get; set; } = "";
}

/// <summary>This app's own values (from its about-page.json).</summary>
public sealed class PageInfo
{
    public string Name { get; set; } = "";
    public string Glyph { get; set; } = "";
    public string SupportLine { get; set; } = "";
    /// <summary>A paid app for a business: no Donate, Sponsors or free apps.</summary>
    public bool Business { get; set; }
    public string PriceLabel { get; set; } = "free";
    public string CopyrightYear { get; set; } = "";
    /// <summary>Optional: replaces shared.text.licenceFootnote when set.</summary>
    public string? LicenceFootnote { get; set; }
    /// <summary>The newest release first.</summary>
    public List<ReleaseInfo> Changelog { get; set; } = new();
    public LicencesInfo Licences { get; set; } = new();
}

public sealed class ReleaseInfo
{
    public string Version { get; set; } = "";
    public string Date { get; set; } = "";
    public string Credit { get; set; } = "";
    public List<string> Items { get; set; } = new();
}

public sealed class LicencesInfo
{
    public string Summary { get; set; } = "";
    public List<LicenceGroupInfo> Groups { get; set; } = new();
}

public sealed class LicenceGroupInfo
{
    public string Intro { get; set; } = "";
    public List<LibraryInfo> Libraries { get; set; } = new();
    public List<LicenceLinkInfo> Links { get; set; } = new();
}

public sealed class LibraryInfo
{
    public string Name { get; set; } = "";
    public string By { get; set; } = "";
    public string Version { get; set; } = "";
}

/// <summary>A chip under a licence group: shows <see cref="Text"/> (a file in the bundle) or opens <see cref="Url"/>.</summary>
public sealed class LicenceLinkInfo
{
    public string Label { get; set; } = "";
    public string Title { get; set; } = "";
    /// <summary>e.g. "licences/apache-2.0.txt".</summary>
    public string? Text { get; set; }
    public string? Url { get; set; }
}

public sealed class AppInfo
{
    public string Slug { get; set; } = "";
    public string Name { get; set; } = "";
    public string Line { get; set; } = "";
    public string Platforms { get; set; } = "";
    public string About { get; set; } = "";
    public bool Paid { get; set; }
    public int Order { get; set; } = 1000;
    public string Url { get; set; } = "";
    public string Glyph { get; set; } = "";
    /// <summary>"#RRGGBB" for a glyph tile, or empty for the accent.</summary>
    public string Color { get; set; } = "";
    /// <summary>"icons/slug.png", or empty.</summary>
    public string Icon { get; set; } = "";
}

/// <summary>
/// The data bundle: about.json and its pictures and licence texts. Normally embedded in the app
/// (AboutKit.props embeds bundle/** under the names "AboutKit/..."), so nothing is installed.
/// </summary>
public sealed class AboutBundle
{
    /// <summary>The start of every embedded bundle file's resource name.</summary>
    public const string ResourcePrefix = "AboutKit/";

    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        PropertyNameCaseInsensitive = true,
        ReadCommentHandling = JsonCommentHandling.Skip,
        AllowTrailingCommas = true,
    };

    private static AboutBundle? _default;

    private readonly Func<string, Stream?> _open;
    private readonly Dictionary<string, ImageSource?> _images = new(StringComparer.OrdinalIgnoreCase);

    public AboutData Data { get; }

    private AboutBundle(AboutData data, Func<string, Stream?> open)
    {
        Data = data;
        _open = open;
    }

    /// <summary>The bundle embedded in this assembly (loaded once).</summary>
    public static AboutBundle Default => _default ??= FromResources();

    /// <summary>The bundle embedded in <paramref name="assembly"/> (default: the one AboutKit is compiled into).</summary>
    public static AboutBundle FromResources(Assembly? assembly = null)
    {
        var asm = assembly ?? typeof(AboutBundle).Assembly;
        // MSBuild may write the folder part of a resource name with backslashes: compare with '/'.
        var names = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var n in asm.GetManifestResourceNames())
            names.TryAdd(n.Replace('\\', '/'), n);
        Stream? Open(string path) =>
            names.TryGetValue(ResourcePrefix + Normalize(path), out var name) ? asm.GetManifestResourceStream(name) : null;
        using var json = Open("about.json") ?? throw new InvalidOperationException(
            "AboutKit: the data bundle is not embedded. Import AboutKit.props in the app's .csproj and run aboutkit.py sync.");
        return new AboutBundle(Parse(json), Open);
    }

    /// <summary>A bundle folder on disk (about.json, icons/, images/, licences/).</summary>
    public static AboutBundle FromDirectory(string directory)
    {
        var root = System.IO.Path.GetFullPath(directory);
        Stream? Open(string path)
        {
            var file = System.IO.Path.Combine(root, Normalize(path).Replace('/', System.IO.Path.DirectorySeparatorChar));
            return File.Exists(file) ? File.OpenRead(file) : null;
        }
        using var json = Open("about.json") ?? throw new FileNotFoundException("AboutKit: no about.json in " + root);
        return new AboutBundle(Parse(json), Open);
    }

    public static AboutData Parse(Stream json) =>
        JsonSerializer.Deserialize<AboutData>(json, JsonOptions) ?? new AboutData();

    private static string Normalize(string path) => path.Replace('\\', '/').TrimStart('/');

    /// <summary>A picture from the bundle, e.g. "icons/codedeck.png"; null when missing or unreadable.</summary>
    public ImageSource? Image(string? path)
    {
        if (string.IsNullOrEmpty(path)) return null;
        if (_images.TryGetValue(path, out var cached)) return cached;
        ImageSource? result = null;
        try
        {
            using var s = _open(path);
            if (s != null)
            {
                var bmp = new BitmapImage();
                bmp.BeginInit();
                bmp.CacheOption = BitmapCacheOption.OnLoad;
                bmp.StreamSource = s;
                bmp.EndInit();
                bmp.Freeze();
                result = bmp;
            }
        }
        catch (Exception)
        {
            result = null;
        }
        _images[path] = result;
        return result;
    }

    /// <summary>A picture by its name in about.json's "images" (e.g. "payshap_logo").</summary>
    public ImageSource? NamedImage(string name) =>
        Data.Images.TryGetValue(name, out var path) ? Image(path) : null;

    /// <summary>A text file from the bundle, e.g. "licences/apache-2.0.txt"; null when missing.</summary>
    public string? Text(string? path)
    {
        if (string.IsNullOrEmpty(path)) return null;
        try
        {
            using var s = _open(path);
            if (s == null) return null;
            using var reader = new StreamReader(s);
            return reader.ReadToEnd();
        }
        catch (Exception)
        {
            return null;
        }
    }

    internal IEnumerable<AppInfo> FreeApps => Data.Apps.Where(a => !a.Paid);
    internal IEnumerable<AppInfo> PaidApps => Data.Apps.Where(a => a.Paid);
}
