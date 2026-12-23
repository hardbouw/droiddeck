using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using Microsoft.Win32;

namespace DroidDeckApp;

/// Windows features WPF has no API for.
static partial class Native
{
    [LibraryImport("user32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool AddClipboardFormatListener(nint h);
    [LibraryImport("user32.dll")] private static partial uint GetClipboardSequenceNumber();
    [LibraryImport("user32.dll", SetLastError = true)] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool RegisterHotKey(nint h, int id, uint mods, uint vk);
    [LibraryImport("user32.dll")] private static partial short GetAsyncKeyState(int vk);
    [LibraryImport("shlwapi.dll", StringMarshalling = StringMarshalling.Utf16)] private static partial int StrCmpLogicalW(string a, string b);
    [LibraryImport("shlwapi.dll", StringMarshalling = StringMarshalling.Utf16)] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool AssocIsDangerous(string ext);

    /// "file 2" before "file 10", like Explorer.
    public static readonly IComparer<string> Natural = Comparer<string>.Create(StrCmpLogicalW);

    public static bool MouseDown => GetAsyncKeyState(1) < 0 || GetAsyncKeyState(2) < 0;

    public static bool RunsCode(string path)
    {
        var name = Path.GetFileName(path);
        if (Text.RunsCode(name)) return true;
        var ext = Path.GetExtension(name);
        return ext.Length > 1 && AssocIsDangerous(ext);
    }

    // ---------------- clipboard and hotkeys ----------------

    static HwndSource? messages;
    static uint clipboardSeen;

    /// Listens on a window of its own, so it works while the main window is hidden.
    /// Returns the shortcuts another app already holds.
    public static List<string> Listen(Action<string> copied, Action<int> hotKey)
    {
        messages = new HwndSource(new HwndSourceParameters("DroidDeck messages") { ParentWindow = -3 /* message-only */, WindowStyle = 0 });
        clipboardSeen = GetClipboardSequenceNumber();
        messages.AddHook((nint h, int msg, nint w, nint l, ref bool handled) =>
        {
            if (msg == 0x031D && GetClipboardSequenceNumber() != clipboardSeen)
            {
                clipboardSeen = GetClipboardSequenceNumber();
                if (ReadClipboard(true) is { Length: > 0 } s) copied(s);
            }
            if (msg == 0x0312) hotKey((int)w);
            return 0;
        });
        AddClipboardFormatListener(messages.Handle);
        var taken = new List<string>();
        foreach (var (id, key) in new[] { (1, 'C'), (2, 'V'), (3, 'S') })
            if (!RegisterHotKey(messages.Handle, id, 0x1 | 0x2 | 0x4 | 0x4000 /* Alt Ctrl Shift, no repeat */, key)) taken.Add("Ctrl+Alt+Shift+" + key);
        return taken;
    }

    /// The clipboard's text. `watching`: leave out what must stay on this PC: passwords
    /// from password managers, and files copied in Explorer.
    public static string? ReadClipboard(bool watching)
    {
        for (int i = 0; i < 5; i++)
        {
            try
            {
                var d = Clipboard.GetDataObject();
                if (d == null) return null;
                if (watching && !MaySync(d.GetFormats(false), f => d.GetData(f, false))) return null;
                return d.GetData(DataFormats.UnicodeText) as string;
            }
            catch (COMException) { Thread.Sleep(40); } // another program has it open
        }
        return null;
    }

    public static bool MaySync(IEnumerable<string> formats, Func<string, object?> data)
    {
        foreach (var f in formats)
        {
            if (f is "ExcludeClipboardContentFromMonitorProcessing" or "Clipboard Viewer Ignore" or "FileDrop" or "FileNameW") return false;
            // Password managers set these to 0; a program may also set them to 1.
            if (f is "CanIncludeInClipboardHistory" or "CanUploadToCloudClipboard"
                && data(f) is MemoryStream m && m.Length >= 4 && BitConverter.ToInt32(m.ToArray(), 0) == 0) return false;
        }
        return true;
    }

    /// Put text on the clipboard without sending it back to the phone.
    public static void WriteClipboard(string text)
    {
        for (int i = 0; ; i++)
        {
            try { Clipboard.SetDataObject(new DataObject(DataFormats.UnicodeText, text), true); break; }
            catch (COMException) when (i < 5) { Thread.Sleep(40); }
        }
        clipboardSeen = GetClipboardSequenceNumber();
    }

    // ---------------- files ----------------

    /// Mark files that came from the phone like a download ("Mark of the Web"), so Windows
    /// checks them before they run. Folders: every file inside.
    public static void MarkAsDownload(string path)
    {
        try
        {
            if (Directory.Exists(path))
            {
                foreach (var f in Directory.EnumerateFiles(path, "*", new EnumerationOptions { RecurseSubdirectories = true, IgnoreInaccessible = true })) MarkFile(f);
            }
            else if (File.Exists(path)) MarkFile(path);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }

    static void MarkFile(string path)
    {
        try
        {
            var date = File.GetLastWriteTimeUtc(path);
            File.WriteAllText(path + ":Zone.Identifier", "[ZoneTransfer]\r\nZoneId=3\r\n");
            File.SetLastWriteTimeUtc(path, date); // writing the mark changed it
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or NotSupportedException or ArgumentException) { } // FAT and network disks have no marks
    }

    public static void Open(string pathOrUrl) => Process.Start(new ProcessStartInfo(pathOrUrl) { UseShellExecute = true })?.Dispose();

    public static void ShowInExplorer(string path)
    {
        if (File.Exists(path) || Directory.Exists(path)) Process.Start("explorer.exe", $"/select,\"{path}\"")?.Dispose();
    }

    // ---------------- start with Windows ----------------

    const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";

    public static bool StartsAtLogin
    {
        get { using var k = Registry.CurrentUser.OpenSubKey(RunKey); return k?.GetValue("DroidDeck") is string; }
        set
        {
            using var k = Registry.CurrentUser.CreateSubKey(RunKey);
            if (value) k.SetValue("DroidDeck", $"\"{Environment.ProcessPath}\" --background");
            else k.DeleteValue("DroidDeck", false);
        }
    }
}
