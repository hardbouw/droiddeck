using System.IO;
using System.IO.Pipes;
using System.Text;
using System.Windows;

namespace DroidDeckApp;

/// One DroidDeck per user: a second start hands its files to the running one and leaves.
static class Program
{
    static readonly string Channel = "DroidDeck-" + Environment.UserName + (Environment.GetEnvironmentVariable("DROIDDECK_DATA") is null ? "" : "-test");

    [STAThread]
    static int Main(string[] args)
    {
        using var one = new Mutex(true, Channel, out bool first);
        var files = args.Where(a => !a.StartsWith("--") && (File.Exists(a) || Directory.Exists(a))).Select(Path.GetFullPath).ToArray();
        bool background = args.Contains("--background");
        if (!first) { if (!background) Hand(files); return 0; }

        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown, ThemeMode = ThemeMode.System };
        app.DispatcherUnhandledException += (_, e) =>
        {
            // An error in one screen shouldn't end copies that are running.
            try { File.AppendAllText(Path.Combine(Tools.Home, "errors.txt"), $"{DateTime.Now:s} {e.Exception}\r\n\r\n"); } catch (IOException) { }
            AppModel.Shared?.Flash(e.Exception.Message);
            e.Handled = AppModel.Shared != null;
        };
        Directory.CreateDirectory(Tools.Home);
        Tools.Unpack();
        var window = new MainWindow(new AppModel());
        app.MainWindow = window;
        app.Startup += (_, _) =>
        {
            if (!background) window.Show();
            window.Model.Start();
            if (files.Length > 0) window.Model.TakeFiles(files);
            Listen(window);
        };
        app.Run();
        window.Model.Shutdown();
        return 0;
    }

    static void Hand(string[] files)
    {
        try
        {
            using var p = new NamedPipeClientStream(".", Channel, PipeDirection.Out, PipeOptions.CurrentUserOnly);
            p.Connect(3000);
            p.Write(Encoding.UTF8.GetBytes(string.Join('\n', files)));
        }
        catch (Exception e) when (e is IOException or TimeoutException or UnauthorizedAccessException) { }
    }

    static async void Listen(MainWindow window)
    {
        while (true)
        {
            try
            {
                using var p = new NamedPipeServerStream(Channel, PipeDirection.In, 1, PipeTransmissionMode.Byte, PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);
                await p.WaitForConnectionAsync();
                using var r = new StreamReader(p, Encoding.UTF8);
                var files = (await r.ReadToEndAsync()).Split('\n', StringSplitOptions.RemoveEmptyEntries);
                if (files.Length > 0) window.Model.TakeFiles(files); else window.Open();
            }
            catch (IOException) { await Task.Delay(500); }
        }
    }
}
