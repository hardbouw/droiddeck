using System;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Input;
using System.Windows.Interop;

namespace HBit.AboutKit;

/// <summary>
/// The About page in its own window. Usually: <c>HBit.AboutKit.AboutWindow.Show(this, version);</c>
/// </summary>
public sealed class AboutWindow : Window
{
    /// <summary>The page inside the window.</summary>
    public AboutPage PageControl { get; }

    public AboutWindow(string version, AboutTheme? theme = null, AboutBundle? bundle = null, string? initialSection = null)
    {
        PageControl = new AboutPage(version, theme, bundle, initialSection);
        var name = PageControl.Bundle?.Data.Page.Name ?? "";
        Title = name.Length > 0 ? $"About {name}" : "About";
        Content = PageControl;
        Background = AboutUi.Brush(PageControl.PageColors.Background);
        Width = 560;
        Height = Math.Min(860, SystemParameters.WorkArea.Height - 40);
        MinWidth = 380;
        MinHeight = 420;
        ShowInTaskbar = false;
        ResizeMode = ResizeMode.CanResizeWithGrip;
        WindowStartupLocation = WindowStartupLocation.CenterOwner;
        // Esc closes an open popup first, then the window.
        KeyDown += (_, e) =>
        {
            if (e.Key == Key.Escape && !e.Handled)
            {
                e.Handled = true;
                Close();
            }
        };
        SourceInitialized += (_, _) => DarkTitleBar(!PageControl.PageColors.IsLight);
    }

    /// <summary>Shows the About window over <paramref name="owner"/> until it is closed.</summary>
    /// <param name="owner">The app's window (null: centred on the screen).</param>
    /// <param name="version">Shown as "Version x"; e.g. the assembly version.</param>
    /// <param name="theme">The page's colours; null follows Windows' light/dark mode and accent.</param>
    public static void Show(Window? owner, string version, AboutTheme? theme = null)
    {
        var w = new AboutWindow(version, theme);
        if (owner != null && owner.IsLoaded) w.Owner = owner;
        else w.WindowStartupLocation = WindowStartupLocation.CenterScreen;
        w.ShowDialog();
    }

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attribute, ref int value, int size);

    /// <summary>A dark title bar on a dark page (Windows 10 20H1 and later; ignored elsewhere).</summary>
    private void DarkTitleBar(bool dark)
    {
        try
        {
            var hwnd = new WindowInteropHelper(this).Handle;
            int on = dark ? 1 : 0;
            DwmSetWindowAttribute(hwnd, 20, ref on, sizeof(int)); // DWMWA_USE_IMMERSIVE_DARK_MODE
        }
        catch (Exception)
        {
            // Older Windows: keep the default title bar.
        }
    }
}
