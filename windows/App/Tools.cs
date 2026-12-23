using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;

namespace DroidDeckApp;

/// The core, adb and scrcpy-server travel inside DroidDeck.exe and are unpacked once
/// per version into %LOCALAPPDATA%\DroidDeck\tools.
static class Tools
{
    public static readonly string Home = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "DroidDeck");
    public static string DataDir => Environment.GetEnvironmentVariable("DROIDDECK_DATA") is { Length: > 0 } d ? d : Path.Combine(Home, "data");

    public static void Unpack()
    {
        var asm = Assembly.GetExecutingAssembly();
        var files = asm.GetManifestResourceNames().Where(n => n.StartsWith("Tools/")).ToDictionary(n => n["Tools/".Length..], n =>
        {
            using var s = asm.GetManifestResourceStream(n)!;
            var b = new byte[s.Length];
            s.ReadExactly(b);
            return b;
        });
        using var sha = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        foreach (var f in files.OrderBy(f => f.Key, StringComparer.Ordinal)) sha.AppendData(f.Value);
        var root = Path.Combine(Home, "tools");
        var dir = Path.Combine(root, Convert.ToHexString(sha.GetHashAndReset())[..12].ToLowerInvariant());
        Directory.CreateDirectory(dir);
        foreach (var (name, bytes) in files)
        {
            var path = Path.Combine(dir, name);
            // Compared by content: a half-written or changed file is replaced.
            if (File.Exists(path) && new FileInfo(path).Length == bytes.Length && File.ReadAllBytes(path).AsSpan().SequenceEqual(bytes)) continue;
            File.WriteAllBytes(path + ".new", bytes);
            File.Move(path + ".new", path, true);
        }
        // Tools of older versions; one still in use stays until next time.
        foreach (var old in Directory.GetDirectories(root))
            if (old != dir)
                try { Directory.Delete(old, true); } catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }

        Environment.SetEnvironmentVariable("DROIDDECK_ADB", Path.Combine(dir, "adb.exe"));
        Environment.SetEnvironmentVariable("DROIDDECK_SCRCPY_SERVER", Path.Combine(dir, "scrcpy-server"));
        var core = Path.Combine(dir, "droiddeck_core.dll");
        NativeLibrary.SetDllImportResolver(asm, (name, _, _) => name == "droiddeck_core" ? NativeLibrary.Load(core) : 0);
    }
}
