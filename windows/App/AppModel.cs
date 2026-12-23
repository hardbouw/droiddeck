using System.IO;
using System.Windows;
using System.Windows.Threading;
using Microsoft.Win32;
using uniffi.droiddeck_core;
using static DroidDeckApp.Text;

namespace DroidDeckApp;

enum Page { Devices, Files, Photos, Clipboard, Contacts, Apps, Mirror, Transfers, Sync, SpeedTest, Settings }

/// Core events arrive on background threads; this hands them to the window's thread.
sealed class CoreEvents(AppModel model) : EventListener
{
    void Post(Action f) => model.Ui.BeginInvoke(f);
    public void DevicesChanged(DeviceInfo[] devices) => Post(() => model.SetDevices(devices));
    public void TransferUpdated(TransferInfo transfer) => Post(() => model.UpdateTransfer(transfer));
    public void ClipboardReceived(ClipEntry entry, bool apply) => Post(() => model.ReceivedClip(entry, apply));
    public void LinkChanged(string device, bool connected, string detail) => Post(model.RefreshLinks);
    public void Paired(Pairing pairing) => Post(() => model.DidPair(pairing));
    public void FileReceived(string path, string fromDevice) => Post(() => model.FileReceived(path, fromDevice));
    public void Log(string level, string message) { }
}

/// What the window shows and does; the same behaviour as mac/DroidDeck/AppModel.swift.
sealed class AppModel
{
    public static AppModel Shared { get; private set; } = null!;
    public readonly Dispatcher Ui = Dispatcher.CurrentDispatcher;
    public readonly DroidDeck? Core;
    public readonly string? StartError;

    public DeviceInfo[] Devices = [];
    /// The chosen phone: its phone id when known, else its serial, so moving between
    /// USB and Wi-Fi keeps the same phone.
    public string? SelectedKey;
    public LinkStatus[] Links = [];
    public EditSession[] Edits = [];
    public HashSet<string> Mounted = [];
    public readonly Dictionary<ulong, TransferInfo> Transfers = [];
    public ClipEntry[] Clips = [];
    public string ClipQuery = "";
    public bool ClipAuto = true;
    public List<string> HotKeysTaken = [];
    public Page Page { get; private set; } = Page.Devices;

    /// "devices", "links", "edits", "mounts", "clips", "clipAuto", "page"
    public event Action<string>? Changed;
    public event Action<TransferInfo, TransferState?>? TransferChanged;
    public event Action<string>? Toast;
    public event Action<PairingTicket?>? Pairing;
    /// title, text, file to show when it is clicked
    public event Action<string, string, string?>? Notify;

    bool pullPending;
    Dictionary<string, string> editErrors = [];
    readonly DispatcherTimer editTimer;

    public AppModel()
    {
        Shared = this;
        editTimer = new DispatcherTimer(TimeSpan.FromSeconds(2), DispatcherPriority.Background, (_, _) => PollEdits(), Ui);
        try { Core = new DroidDeck(Tools.DataDir, new CoreEvents(this)); }
        catch (Exception e) { StartError = Describe(e); return; }
        Text.Afrikaans = (Core.GetSetting("language") is { Length: > 0 } l ? l : System.Globalization.CultureInfo.CurrentUICulture.TwoLetterISOLanguageName) == "af";
        ClipAuto = Core.ClipAutoSync();
        ReloadClips();
        SystemEvents.PowerModeChanged += Woke;
    }

    /// Called once the message loop runs, so nothing the core reports is lost.
    public void Start()
    {
        if (Core == null) return;
        Task.Run(() =>
        {
            try { Core.Start(); }
            catch (Exception e) { Ui.BeginInvoke(() => Flash(L("msg.adb_failed", Describe(e)))); }
        });
        HotKeysTaken = Native.Listen(CopiedHere, id =>
        {
            if (id == 1) PushClipboard();
            if (id == 2) PullClipboard();
            if (id == 3) SendFilesToPhone();
        });
        if (HotKeysTaken.Count > 0) After(1, () => Flash(L("msg.hotkeys_taken", string.Join(", ", HotKeysTaken))));
        RefreshLinks();
    }

    // After sleep the network is often still down, so wait a moment, off the window's thread.
    void Woke(object? s, PowerModeChangedEventArgs e)
    {
        if (e.Mode != PowerModes.Resume) return;
        Task.Delay(4000).ContinueWith(_ => { try { Core!.Reconnect(); Core.WirelessReconnect(); } catch (Exception) { } });
    }

    public void Shutdown()
    {
        SystemEvents.PowerModeChanged -= Woke;
        editTimer.Stop();
        Core?.Shutdown();
    }

    // ---------------- helpers ----------------

    public void After(double seconds, Action f)
    {
        var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(seconds) };
        t.Tick += (_, _) => { t.Stop(); f(); };
        t.Start();
    }

    public void Go(Page p) { Page = p; Changed?.Invoke("page"); }
    public void Say(string what) => Changed?.Invoke(what);

    /// Core work that can block runs off the window's thread; errors become a message.
    public async void Run<T>(string what, Func<DroidDeck, T> work, Action<T>? done = null, Action? failed = null)
    {
        if (Core == null) { failed?.Invoke(); return; }
        T r;
        try { r = await Task.Run(() => work(Core)); }
        catch (Exception e)
        {
            failed?.Invoke();
            Flash($"{what}: {Describe(e)}");
            return;
        }
        done?.Invoke(r);
    }

    public void Run(string what, Action<DroidDeck> work, Action? done = null, Action? failed = null) =>
        Run(what, c => { work(c); return true; }, _ => done?.Invoke(), failed);

    public static string Describe(Exception e) => e switch
    {
        CoreException.AdbMissing x => x.msg,
        CoreException.Adb x => x.msg,
        CoreException.Device x => x.msg,
        CoreException.Io x => x.msg,
        CoreException.Parse x => x.msg,
        CoreException.Link x => x.msg,
        CoreException.Unsupported x => x.msg,
        CoreException.Db x => x.msg,
        CoreException.Cancelled => L("msg.cancelled"),
        _ => e.Message,
    };

    /// A message at the bottom of the window, or a notification when the window isn't in front.
    public void Flash(string msg)
    {
        Toast?.Invoke(msg);
        if (!WindowInFront) Notify?.Invoke("DroidDeck", msg, null);
    }

    static bool WindowInFront => Application.Current.Windows.OfType<Window>().Any(w => w.IsActive && w.WindowState != WindowState.Minimized);

    // ---------------- phones ----------------

    public DeviceInfo[] Ready => Devices.Where(d => d.state == DeviceState.Device).ToArray();

    public DeviceInfo? Find(string key) =>
        Devices.FirstOrDefault(d => d.serial == key)
        ?? Devices.FirstOrDefault(d => d.phoneId != "" && d.phoneId == key)
        ?? Devices.FirstOrDefault(d => d.otherRoutes.Contains(key));

    public DeviceInfo? Selected => (SelectedKey is { } k ? Find(k) : null) ?? Ready.FirstOrDefault();
    /// Stays the same when the phone moves between USB and Wi-Fi.
    public string? SelectedPhone => Selected is { } d ? (d.phoneId != "" ? d.phoneId : d.serial) : null;

    public void Select(string serial)
    {
        SelectedKey = Find(serial) is { phoneId.Length: > 0 } d ? d.phoneId : serial;
        Say("devices");
    }

    public string NameOf(string serial) => Find(serial)?.name ?? serial;

    public void SetDevices(DeviceInfo[] list)
    {
        Devices = list.OrderBy(d => d.state == DeviceState.Device ? 0 : 1).ThenBy(d => d.name).ToArray();
        if (SelectedKey is { } k)
        {
            var d = Find(k);
            if (d == null) SelectedKey = null;
            else if (d.phoneId != "") SelectedKey = d.phoneId;
        }
        Say("devices");
        RefreshLinks();
    }

    public async void RefreshLinks()
    {
        if (Core == null) return;
        Links = await Task.Run(Core.LinkStatus);
        Say("links");
    }

    public LinkStatus? LinkOf(DeviceInfo d)
    {
        string[] routes = [d.serial, .. d.otherRoutes];
        return Links.FirstOrDefault(l => routes.Contains("link:" + l.deviceId)
            || (l.adbSerial != "" && (routes.Contains(l.adbSerial) || l.adbSerial == d.phoneId)));
    }

    /// Over USB when the phone is plugged in, else with a QR code.
    public void PairAgain(DeviceInfo? d) => StartPairing(d?.transport == Transport.Usb ? d.serial : null);

    public void StartPairing(string? usbSerial = null) =>
        Run(L("action.pair"), c => usbSerial != null ? c.PairOverUsb(usbSerial) : c.StartPairing(), t => Pairing?.Invoke(t));

    public void DidPair(Pairing p)
    {
        Pairing?.Invoke(null);
        Flash(L("msg.paired") + ": " + p.name);
        RefreshLinks();
    }

    // ---------------- files ----------------

    public void UpdateTransfer(TransferInfo t)
    {
        TransferState? was = Transfers.TryGetValue(t.id, out var old) ? old.state : null;
        Transfers[t.id] = t;
        if (t.state == TransferState.Failed && was != t.state) Flash(L("msg.transfer_failed", t.name, t.error));
        if (t.direction == TransferDirection.Pull && t.state is TransferState.Done or TransferState.Failed && was != t.state)
            Task.Run(() => Native.MarkAsDownload(t.localPath));
        TransferChanged?.Invoke(t, was);
    }

    public void FileReceived(string path, string from)
    {
        Task.Run(() => Native.MarkAsDownload(path));
        var name = Path.GetFileName(path);
        Toast?.Invoke(L("msg.received_from", name, from));
        Notify?.Invoke(L("msg.received_title", from), name, path);
    }

    /// Open a file that came from the phone; ask first when it can run code.
    public void OpenLocal(string path)
    {
        Native.MarkAsDownload(path);
        if (Native.RunsCode(path))
        {
            var a = Dialogs.Ask(L("msg.open_risky", Path.GetFileName(path)), L("msg.open_risky_info"), L("action.show_in_finder"), L("action.open"), L("action.cancel"));
            if (a == 0) Native.ShowInExplorer(path);
            if (a != 1) return;
        }
        try { Native.Open(path); }
        catch (System.ComponentModel.Win32Exception e) when (e.NativeErrorCode == 1155) { Native.ShowInExplorer(path); } // no app opens this kind
        catch (System.ComponentModel.Win32Exception e) { Flash(L("action.open") + ": " + e.Message); }
    }

    async void PollEdits()
    {
        if (Core == null) return;
        var list = await Task.Run(Core.EditSessions);
        static string Key(EditSession e) => $"{e.localPath}|{e.uploads}|{e.lastError}";
        bool changed = !list.Select(Key).SequenceEqual(Edits.Select(Key));
        Edits = list;
        foreach (var e in list)
            if (e.lastError != "" && editErrors.GetValueOrDefault(e.localPath) != e.lastError)
                Flash(L("msg.edit_save_failed", Text.Name(e.remotePath), e.lastError));
        editErrors = list.ToDictionary(e => e.localPath, e => e.lastError);
        if (changed) Say("edits");
    }

    public void StopEdit(EditSession e) => Run(L("action.stop_editing"), c => c.StopEdit(e.localPath), PollEdits);

    /// Run `then` with a phone. Just after DroidDeck starts, phones take a moment to appear.
    public void WithPhone(string what, Action<string> then)
    {
        if (Selected is { } d) { then(d.serial); return; }
        Run(what, c => c.WaitForPhone(8), s =>
        {
            if (s == null) Flash($"{what}: {L("hint.no_devices")}"); else then(s);
        });
    }

    public void SendFilesToPhone(string[]? paths = null)
    {
        paths ??= Dialogs.PickFiles();
        if (paths.Length == 0) return;
        WithPhone(L("action.resend"), s => Run(L("action.resend"), c => c.SendToPhone(s, paths), _ => Flash(L("msg.sent"))));
    }

    /// Files dropped on the window or given on the command line: APKs are installed
    /// (after a question), everything else is sent to the phone.
    public void TakeFiles(string[] paths)
    {
        var apks = paths.Where(p => Path.GetExtension(p).Equals(".apk", StringComparison.OrdinalIgnoreCase)).ToArray();
        foreach (var a in apks) InstallApk(a, true);
        var rest = paths.Except(apks).ToArray();
        if (rest.Length > 0) SendFilesToPhone(rest);
    }

    public void InstallApk(string path, bool ask) => WithPhone(L("action.install_apk"), serial =>
    {
        var name = Path.GetFileName(path);
        if (ask && Dialogs.Ask(L("msg.install_apk_q", name, NameOf(serial)), L("msg.install_apk_info"), L("action.install"), L("action.cancel")) != 0) return;
        Flash(L("msg.installing", name));
        Run(L("action.install_apk"), c => c.InstallApk(serial, path), _ => Flash(L("msg.installed") + ": " + name));
    });

    /// The phone as a drive in Explorer.
    public void OpenInExplorer()
    {
        if (Selected is not { } d) { Flash(L("hint.no_devices")); return; }
        Run(L("action.open_files"), c =>
        {
            // The drive may have been disconnected in Explorer.
            if (c.Mounts().FirstOrDefault(m => m.device == d.serial) is { mountPoint.Length: > 0 } old && !Directory.Exists(old.mountPoint)) c.Unmount(d.serial);
            return c.Mount(d.serial);
        }, m =>
        {
            Mounted.Add(d.serial);
            Say("mounts");
            Native.Open(m.mountPoint);
            Flash(L("win.big_files"));
        });
    }

    public void Unmount(string serial) => Run(L("action.unmount"), c => c.Unmount(serial), () =>
    {
        Mounted.Remove(serial);
        Say("mounts");
        Flash(L("msg.unmounted"));
    });

    public async void RefreshMounts()
    {
        if (Core == null) return;
        Mounted = await Task.Run(() => Core.Mounts().Where(m => m.mountPoint != "" && Directory.Exists(m.mountPoint)).Select(m => m.device).ToHashSet());
        Say("mounts");
    }

    // ---------------- clipboard ----------------

    public void ReloadClips() { Clips = Core?.ClipboardHistory(ClipQuery, 300) ?? []; Say("clips"); }

    void CopiedHere(string text)
    {
        Task.Run(() => Core!.DesktopClipboardChanged(text));
        After(0.6, ReloadClips);
    }

    /// `apply`: automatic sync is on, or the user asked for this clip.
    public void ReceivedClip(ClipEntry e, bool apply)
    {
        ReloadClips();
        if (!apply || e.kind != "text") return;
        Native.WriteClipboard(e.text);
        if (!pullPending) return;
        pullPending = false;
        Flash(L("msg.clip_pulled"));
    }

    public void SetClipAuto(bool on)
    {
        ClipAuto = on;
        Run(L("label.clip_auto"), c => c.SetClipAutoSync(on));
        Say("clipAuto");
    }

    public void CopyClip(ClipEntry c)
    {
        if (c.kind != "text") { Flash(L("msg.text_only")); return; }
        Core?.ClipCopiedFromHistory(c.id);
        Native.WriteClipboard(c.text);
        ReloadClips();
        Flash(L("msg.copied"));
    }

    public void PushClipboard()
    {
        if (Native.ReadClipboard(false) is not { Length: > 0 } s) { Flash(L("msg.clipboard_no_text")); return; }
        var serial = Selected?.serial ?? "";
        Run(L("action.clip_push"), c => c.PushClipboard(serial, s), () => { Flash(L("msg.sent")); ReloadClips(); });
    }

    public void PullClipboard()
    {
        var serial = Selected?.serial ?? "";
        pullPending = true;
        Run(L("action.clip_pull"), c => c.PullClipboard(serial), () =>
        {
            // Over the companion link the phone asks first; say so if nothing came yet.
            After(1.5, () => { if (pullPending) Flash(L("msg.clip_asked")); });
            After(30, () => pullPending = false);
        }, () => pullPending = false);
    }
}
