using System.Globalization;
using System.Text.RegularExpressions;
using DroidDeckApp;
using Xunit;

public class TextTests
{
    public TextTests() => CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;

    [Fact]
    public void FillsPlacesInOrder()
    {
        Assert.Equal("a 1 b 2", Text.Fill("a %@ b %@", 1, "2"));
        Assert.Equal("100% x", Text.Fill("100% %@", "x"));
        Assert.Equal("1 of ", Text.Fill("%@ of %@", 1));
    }

    [Theory]
    [InlineData(0, "0 B"), InlineData(999, "999 B"), InlineData(1000, "1 kB"), InlineData(1_500_000, "1.5 MB"), InlineData(48_200_000, "48 MB"),
     InlineData(999_999, "1.0 MB"), InlineData(12_300_000_000, "12 GB")]
    public void Sizes(ulong n, string s) => Assert.Equal(s, Text.Bytes(n));

    [Fact]
    public void Paths()
    {
        Assert.Equal("/sdcard/DCIM", Text.Parent("/sdcard/DCIM/Camera/"));
        Assert.Equal("/", Text.Parent("/sdcard"));
        Assert.Equal("Camera", Text.Name("/sdcard/DCIM/Camera/"));
        Assert.True(Text.Inside("/sdcard/a", "/sdcard"));
        Assert.False(Text.Inside("/sdcard2/a", "/sdcard"));
        Assert.True(Text.Inside("/x", "/"));
        Assert.Equal("", Text.Extension(".nomedia"));
        Assert.Equal("gz", Text.Extension("a.tar.GZ"));
    }

    [Theory]
    [InlineData("setup.exe", true), InlineData("Invoice.PDF.exe", true), InlineData("x.ps1", true), InlineData("a.lnk", true), InlineData("page.html", true),
     InlineData("trick.exe. .", true), InlineData("photo.jpg", false), InlineData("exe", false), InlineData("notes.txt", false), InlineData("report.docx", false)]
    public void FilesThatRunCode(string name, bool risky) => Assert.Equal(risky, Text.RunsCode(name));

    static string App([System.Runtime.CompilerServices.CallerFilePath] string me = "") => Path.Combine(Path.GetDirectoryName(me)!, "../App");

    /// Every text the app asks for exists, and none still talks about a Mac.
    [Fact]
    public void TextsExistAndAreForWindows()
    {
        var used = new HashSet<string>();
        foreach (var f in Directory.GetFiles(App(), "*.cs", SearchOption.AllDirectories).Where(f => !f.Contains("Generated") && !f.Contains("AboutKit") && !f.Contains("obj")))
            foreach (Match m in Regex.Matches(File.ReadAllText(f), "\"([a-z]+\\.[a-z_0-9]+)\"")) used.Add(m.Groups[1].Value);
        used.ExceptWith(["mfplat.dll", "mfreadwrite.dll", "user32.dll", "shlwapi.dll", "ole32.dll", "adb.exe", "explorer.exe", "errors.txt", "za.co", "droiddeck_core.dll"]);
        Assert.True(used.Count > 200, $"only {used.Count} found");
        Assert.Empty(used.Where(k => !Strings.All.ContainsKey(k)));
        Assert.Empty(used.Where(k => Regex.IsMatch(Strings.All[k].En + Strings.All[k].Af, "\\bMac\\b|macOS|Finder|⌘|GNOME|dnf")));
        // Both languages have the same number of blanks to fill.
        Assert.Empty(Strings.All.Where(s => s.Value.En.Split("%@").Length != s.Value.Af.Split("%@").Length).Select(s => s.Key));
    }

    [Fact]
    public unsafe void Colours()
    {
        // 4 × 2 picture in rows of 6 bytes and 4 rows of luma: only the picture is converted.
        const int stride = 6, plane = 4;
        var src = new byte[stride * plane * 3 / 2];
        void Fill(byte y, byte u, byte v)
        {
            Array.Fill(src, y, 0, stride * plane);
            for (int i = stride * plane; i < src.Length; i += 2) (src[i], src[i + 1]) = (u, v);
        }
        byte[] Convert(bool bt601, bool full)
        {
            var d = new byte[4 * 2 * 4];
            fixed (byte* s = src) Yuv.ToBgr(s, stride, plane, 4, 2, bt601, full, d);
            for (int i = 4; i < d.Length; i++) Assert.Equal(d[i % 4], d[i]);
            return d[..4];
        }
        void Near(int[] want, byte[] got) { for (int i = 0; i < 4; i++) Assert.InRange((int)got[i], want[i] - 2, want[i] + 2); }
        Fill(16, 128, 128); Near([0, 0, 0, 255], Convert(false, false));
        Fill(235, 128, 128); Near([255, 255, 255, 255], Convert(false, false));
        Fill(63, 102, 240); Near([0, 0, 255, 255], Convert(false, false)); // red, BT.709
        Fill(81, 90, 240); Near([0, 0, 255, 255], Convert(true, false));   // red, BT.601
        Fill(128, 128, 128); Near([128, 128, 128, 255], Convert(false, true));
    }
}
