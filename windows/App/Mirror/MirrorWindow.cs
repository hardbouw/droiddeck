using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using uniffi.droiddeck_core;
using static DroidDeckApp.Text;

namespace DroidDeckApp;

sealed class MirrorPage : ContentControl
{
    public MirrorPage(AppModel model)
    {
        Focusable = false;
        var p = Ui.Column(14, Ui.Icon("\uE7F4", 48, Ui.Secondary), Ui.Label(L("mirror.launcher")), Ui.Button(L("action.mirror"), () => MirrorWindow.Open(model), accent: true), Ui.Small(L("mirror.launcher_info")));
        foreach (FrameworkElement c in p.Children) { c.HorizontalAlignment = HorizontalAlignment.Center; if (c is TextBlock t) t.TextAlignment = TextAlignment.Center; }
        p.HorizontalAlignment = HorizontalAlignment.Center;
        p.VerticalAlignment = VerticalAlignment.Center;
        p.MaxWidth = 520;
        Content = p;
    }
}

/// The phone's screen, view only: DroidDeck never taps or types on the phone.
sealed class MirrorWindow : Window
{
    static readonly Dictionary<string, MirrorWindow> open = [];

    readonly AppModel model;
    readonly string phone;
    readonly Image picture = new() { Stretch = Stretch.Uniform };
    readonly TextBlock status = Ui.Small("");
    readonly ComboBox quality = new() { ItemsSource = new[] { L("mirror.fast"), L("mirror.balanced"), L("mirror.sharp") }, Width = 130 };
    readonly Button record;
    readonly string name;
    string route;
    bool settingQuality, sized;
    Stream? stream;

    /// One window per phone; asking again brings it forward.
    public static void Open(AppModel model)
    {
        if (model.Selected is not { } d) { model.Flash(L("hint.no_devices")); return; }
        var key = model.SelectedPhone!;
        if (open.TryGetValue(key, out var w)) { if (w.WindowState == WindowState.Minimized) w.WindowState = WindowState.Normal; w.Activate(); return; }
        open[key] = w = new MirrorWindow(model, d, key);
        w.Show();
    }

    MirrorWindow(AppModel model, DeviceInfo d, string key)
    {
        (this.model, phone, name, route) = (model, key, d.name, d.serial);
        Title = L("mirror.title", d.name);
        Icon = Application.Current.MainWindow.Icon;
        Width = 440; Height = 860; MinWidth = 320; MinHeight = 420;
        MaxHeight = SystemParameters.WorkArea.Height;
        WindowStartupLocation = WindowStartupLocation.CenterScreen;
        record = Ui.IconButton("\uE7C8", L("mirror.record_help"), Record);
        quality.Tip(L("mirror.quality_help"));
        quality.SelectionChanged += (_, _) => { if (!settingQuality) Restart(); };
        Content = Ui.Layout(
            (Ui.Bar(Ui.Row(6, Ui.IconButton("\uE722", L("mirror.screenshot_help"), Photo), record, quality)).Margin(8, 8, 8, 4), false),
            (status.Margin(12, 0, 12, 6), false), (new Border { Background = Brushes.Black, Child = picture }, true));
        model.Changed += OnChanged;
        Closed += (_, _) =>
        {
            model.Changed -= OnChanged;
            open.Remove(phone);
            StopStream();
        };
        SetQuality(d.transport);
        Restart();
    }

    void SetQuality(Transport t)
    {
        settingQuality = true;
        quality.SelectedIndex = t == Transport.Usb ? 2 : 0; // slow links start with Fast
        settingQuality = false;
    }

    /// Follow the phone when it moves between USB and Wi-Fi.
    void OnChanged(string what)
    {
        if (what != "devices" || model.Find(phone) is not { state: DeviceState.Device } d || d.serial == route) return;
        route = d.serial;
        SetQuality(d.transport);
        Restart();
        status.Text = L(d.transport == Transport.Usb ? "mirror.switched_usb" : "mirror.switched_wifi");
    }

    void StopStream()
    {
        var s = stream;
        stream = null;
        s?.Stop();
        ShowRecording(false);
    }

    async void Restart()
    {
        StopStream();
        var s = stream = new Stream(this);
        var (serial, q) = (route, (MirrorQuality)quality.SelectedIndex);
        status.Text = L(serial.StartsWith("link:") ? "mirror.approve_on_phone" : "mirror.starting");
        try { s.Session(await Task.Run(() => model.Core!.StartMirror(serial, DroiddeckCoreMethods.MirrorPreset(q), s))); }
        catch (Exception e) { if (stream == s) status.Text = AppModel.Describe(e); }
    }

    static string Place(Environment.SpecialFolder folder, string name, string ext)
    {
        var dir = Path.Combine(Environment.GetFolderPath(folder), "DroidDeck");
        Directory.CreateDirectory(dir);
        return Path.Combine(dir, $"{string.Join("_", name.Split(Path.GetInvalidFileNameChars()))} {DateTime.Now:yyyy-MM-dd HH.mm.ss}.{ext}");
    }

    void Photo()
    {
        if (picture.Source is not BitmapSource b) { status.Text = L("mirror.no_frame"); return; }
        try
        {
            var path = Place(Environment.SpecialFolder.MyPictures, name, "png");
            var png = new PngBitmapEncoder { Frames = { BitmapFrame.Create(b) } };
            using (var f = File.Create(path)) png.Save(f);
            status.Text = L("mirror.saved", Path.GetFileName(path));
            Native.ShowInExplorer(path);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { status.Text = L("mirror.photo_failed", e.Message); }
    }

    void Record()
    {
        if (stream is not { } s) return;
        if (s.Recording) { s.StopRecording(); return; }
        try
        {
            if (!s.StartRecording(Place(Environment.SpecialFolder.MyVideos, name, "mp4"))) { status.Text = L("mirror.no_frame"); return; }
            ShowRecording(true);
            status.Text = L("mirror.recording");
        }
        catch (Exception e) { status.Text = L("mirror.record_failed", e.Message); }
    }

    void ShowRecording(bool on)
    {
        ((TextBlock)record.Content).Text = on ? "\uE71A" : "\uE7C8";
        record.Tip(L(on ? "mirror.stop" : "mirror.record_help"));
        if (on) record.Colour(ForegroundProperty, Ui.Bad); else record.ClearValue(ForegroundProperty);
    }

    /// The window takes the phone's shape once, and again when the phone turns.
    void Shape(int w, int h)
    {
        var area = SystemParameters.WorkArea;
        double extraW = ActualWidth - ((FrameworkElement)picture.Parent).ActualWidth, extraH = ActualHeight - ((FrameworkElement)picture.Parent).ActualHeight;
        double k = Math.Min((area.Width * 0.9 - extraW) / w, ((sized ? Math.Max(ActualHeight, 600) : area.Height * 0.85) - extraH) / h);
        if (w > h) k = Math.Min(k, 900.0 / w);
        Width = Math.Max(MinWidth, w * k + extraW);
        Height = Math.Max(MinHeight, h * k + extraH);
        sized = true;
    }

    /// One running session. Packets arrive on the core's own thread.
    sealed class Stream(MirrorWindow window) : MirrorSink
    {
        readonly object gate = new();
        readonly Frame frame = new();
        MirrorSession? session;
        H264Decoder? decoder;
        Mp4Recorder? recorder;
        string recordPath = "";
        byte[] parameterSets = [];
        // What the phone sent since its last key frame, for the start of a recording.
        readonly List<(byte[] Data, bool Key)> sinceKey = [];
        long sinceKeyBytes;
        uint width, height;
        long lastTime;
        DateTime lastAt;
        bool stopped, failed;
        int waiting;
        WriteableBitmap? bitmap;

        void Ui(Action f) => window.Dispatcher.BeginInvoke(() => { if (window.stream == this) f(); });

        public void Session(MirrorSession s)
        {
            bool late;
            lock (gate) { session = s; late = stopped; }
            if (late) End(s); // closed or restarted while connecting
        }

        static void End(MirrorSession s) => Task.Run(() => { s.Stop(); s.Dispose(); });

        public void Stop()
        {
            StopRecording();
            MirrorSession? s;
            lock (gate)
            {
                stopped = true;
                s = session;
                session = null;
                decoder?.Dispose();
                decoder = null;
            }
            if (s != null) End(s);
        }

        public void OnStarted(string deviceName, uint codecId) => Ui(() => window.status.Text = L("mirror.connected_to", deviceName));

        public void OnSession(uint w, uint h)
        {
            StopRecording(); // a new size can't go on in the same video
            lock (gate)
            {
                decoder?.Dispose();
                decoder = null;
                failed = false;
                (width, height) = (w, h);
                sinceKey.Clear();
            }
            Ui(() => { window.status.Text = $"{w}×{h}"; window.Shape((int)w, (int)h); });
        }

        public void OnPacket(byte[] data, ulong ptsUs, bool config, bool keyFrame)
        {
            lock (gate)
            {
                if (stopped || failed || width == 0) return;
                try
                {
                    if (config) { parameterSets = data; return; }
                    // The decoder and the video file want SPS and PPS in front of a key frame.
                    var unit = keyFrame && parameterSets.Length > 0 && !HasParameterSets(data) ? [.. parameterSets, .. data] : data;
                    var time = (long)ptsUs * 10;
                    (lastTime, lastAt) = (time, DateTime.UtcNow);
                    if (keyFrame) { sinceKey.Clear(); sinceKeyBytes = 0; }
                    if (keyFrame || sinceKey.Count > 0)
                    {
                        sinceKey.Add((unit, keyFrame));
                        if ((sinceKeyBytes += unit.Length) > 64_000_000) sinceKey.Clear(); // then a recording waits for the next one
                    }
                    recorder?.Add(unit, time, keyFrame);
                    decoder ??= new H264Decoder(width, height);
                    decoder.Decode(unit, time, frame, Show);
                }
                catch (Exception e)
                {
                    failed = true;
                    Ui(() => window.status.Text = e is DllNotFoundException or System.Runtime.InteropServices.COMException { HResult: unchecked((int)0x80040154) } ? L("win.no_decoder") : e.Message);
                }
            }
        }

        static bool HasParameterSets(byte[] d) => d.Length > 4 && (d[2] == 1 ? d[3] : d[4]) is var b && (b & 0x1f) == 7;

        // If the window is still drawing the last picture, the newer one replaces it.
        void Show()
        {
            if (Interlocked.Exchange(ref waiting, 1) == 1) return;
            window.Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Render, () =>
            {
                Interlocked.Exchange(ref waiting, 0);
                if (window.stream != this) return;
                lock (frame)
                {
                    if (bitmap == null || bitmap.PixelWidth != frame.Width || bitmap.PixelHeight != frame.Height)
                        window.picture.Source = bitmap = new WriteableBitmap(frame.Width, frame.Height, 96, 96, PixelFormats.Bgr32, null);
                    bitmap.WritePixels(new Int32Rect(0, 0, frame.Width, frame.Height), frame.Pixels, frame.Width * 4, 0);
                }
            });
        }

        public void OnStopped(string reason)
        {
            StopRecording();
            Ui(() => window.status.Text = L("mirror.stopped", reason));
        }

        public bool Recording { get { lock (gate) return recorder != null; } }

        public bool StartRecording(string path)
        {
            lock (gate)
            {
                if (width == 0 || parameterSets.Length == 0) return false;
                recordPath = path;
                recorder = new Mp4Recorder(path, width, height, parameterSets);
                recorder.Begin(sinceKey, lastTime + (DateTime.UtcNow - lastAt).Ticks);
                return true;
            }
        }

        public void StopRecording()
        {
            Mp4Recorder? r;
            long end;
            lock (gate)
            {
                r = recorder;
                recorder = null;
                end = lastTime + (DateTime.UtcNow - lastAt).Ticks;
            }
            if (r == null) return;
            string? error = null;
            try
            {
                if (r.Started) r.Finish(end); else error = L("mirror.no_frame");
            }
            catch (Exception e) { error = e.Message; }
            r.Dispose();
            if (error != null) try { File.Delete(recordPath); } catch (IOException) { }
            var path = recordPath;
            window.Dispatcher.BeginInvoke(() =>
            {
                window.ShowRecording(false);
                window.status.Text = error != null ? L("mirror.record_failed", error) : L("mirror.saved", Path.GetFileName(path));
                if (error == null) Native.ShowInExplorer(path);
            });
        }
    }
}
