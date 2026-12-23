using System.Globalization;
using System.Windows;
using System.Windows.Media;

namespace HBit.AboutKit;

/// <summary>
/// A hand of the five South African rand notes fanned out, like money held up to give, from R200
/// at the back to R10 in front. Drawn, not copied: only the values and colours, no portraits or
/// banknote artwork. Give it a Width and Height of about 3:2.
/// </summary>
public sealed class RandNotesFan : FrameworkElement
{
    internal static readonly (string Value, Color Color)[] Notes =
    {
        ("200", Color.FromRgb(0xE8, 0xA1, 0x3A)),
        ("100", Color.FromRgb(0x5B, 0x86, 0xC9)),
        ("50", Color.FromRgb(0xD9, 0x53, 0x4A)),
        ("20", Color.FromRgb(0xB8, 0x7A, 0x3D)),
        ("10", Color.FromRgb(0x4F, 0xA6, 0x5A)),
    };

    private static readonly Typeface ValueFace =
        new(new FontFamily("Segoe UI"), FontStyles.Normal, FontWeights.Black, FontStretches.Normal);

    /// <summary>The notes' drop shadow.</summary>
    public Color Shadow { get; set; } = Color.FromArgb(0x40, 0, 0, 0);

    protected override void OnRender(DrawingContext dc)
    {
        double w = ActualWidth, h = ActualHeight;
        if (w <= 0 || h <= 0) return;
        double noteH = h * 0.8;
        double noteW = noteH * 0.5;
        // All notes turn around one point under the middle, like a hand holding them.
        var pivot = new Point(w / 2, h * 0.9);
        double top = pivot.Y - noteH;
        double left = pivot.X - noteW / 2;
        double corner = noteW * 0.1;
        const double step = 19;
        double pixelsPerDip = VisualTreeHelper.GetDpi(this).PixelsPerDip;

        var shadow = Frozen(new SolidColorBrush(Shadow));
        var frame = new Pen(Frozen(new SolidColorBrush(Color.FromArgb(115, 255, 255, 255))), noteW * 0.025);
        frame.Freeze();
        var watermark = Frozen(new SolidColorBrush(Color.FromArgb(77, 255, 255, 255)));

        for (int i = 0; i < Notes.Length; i++)
        {
            var (value, color) = Notes[i];
            dc.PushTransform(new RotateTransform((i - 2) * step, pivot.X, pivot.Y));

            dc.DrawRoundedRectangle(shadow, null,
                new Rect(left + noteW * 0.05, top + noteW * 0.04, noteW, noteH), corner, corner);

            var fill = new LinearGradientBrush
            {
                MappingMode = BrushMappingMode.Absolute,
                StartPoint = new Point(left, top),
                EndPoint = new Point(left + noteW, top + noteH),
            };
            fill.GradientStops.Add(new GradientStop(AboutColors.Lerp(color, Colors.White, 0.28), 0));
            fill.GradientStops.Add(new GradientStop(color, 0.5));
            fill.GradientStops.Add(new GradientStop(AboutColors.Lerp(color, Colors.Black, 0.12), 1));
            fill.Freeze();
            dc.DrawRoundedRectangle(fill, null, new Rect(left, top, noteW, noteH), corner, corner);

            // A thin inner frame and a pale round watermark, as on a real note.
            double inset = noteW * 0.09;
            dc.DrawRoundedRectangle(null, frame,
                new Rect(left + inset, top + inset, noteW - inset * 2, noteH - inset * 2), noteW * 0.05, noteW * 0.05);
            dc.DrawEllipse(watermark, null, new Point(left + noteW / 2, top + noteH * 0.56), noteW * 0.24, noteW * 0.24);

            // The value in the top-left corner: the part the notes in front leave visible.
            var text = new FormattedText(value, CultureInfo.InvariantCulture, FlowDirection.LeftToRight,
                ValueFace, noteW * 0.22, Brushes.White, pixelsPerDip);
            dc.DrawText(text, new Point(left + inset * 1.6, top + inset * 1.5));

            dc.Pop();
        }
    }

    private static SolidColorBrush Frozen(SolidColorBrush b)
    {
        b.Freeze();
        return b;
    }
}
