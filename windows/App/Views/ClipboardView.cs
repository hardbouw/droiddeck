using System.Windows;
using System.Windows.Controls;
using uniffi.droiddeck_core;
using static DroidDeckApp.Text;

namespace DroidDeckApp.Views;

sealed class ClipboardView : ContentControl
{
    readonly AppModel model;
    readonly ListBox list = new() { BorderThickness = new Thickness(0), Background = null, HorizontalContentAlignment = HorizontalAlignment.Stretch };

    public ClipboardView(AppModel model)
    {
        this.model = model;
        Focusable = false;
        ScrollViewer.SetHorizontalScrollBarVisibility(list, ScrollBarVisibility.Disabled);
        var search = Ui.Input(L("label.search"), 260);
        search.TextChanged += (_, _) => { model.ClipQuery = search.Text; model.ReloadClips(); };
        var auto = Ui.Check(L("label.clip_auto"), model.ClipAuto, model.SetClipAuto);
        model.Changed += w =>
        {
            if (w == "clips") Fill();
            if (w == "clipAuto") auto.IsChecked = model.ClipAuto;
        };
        Content = Ui.Layout(
            (Ui.Bar(Ui.Row(12, Ui.WithHint(search), auto), Ui.Row(8,
                Ui.Button(L("action.clip_push"), model.PushClipboard), Ui.Button(L("action.clip_pull"), model.PullClipboard),
                Ui.Button(L("action.clear"), () => { model.Core?.ClipClear(); model.ReloadClips(); }))), false),
            (Ui.Small(L("clip.hotkeys")).Margin(0, 10), false),
            (Ui.Small(model.HotKeysTaken.Count == 0 ? "" : L("msg.hotkeys_taken", string.Join(", ", model.HotKeysTaken)), Ui.Warn).Margin(0, 2, 0, 8), false),
            (list, true));
        list.MouseDoubleClick += (_, _) => { if (list.SelectedItem is ListBoxItem { Tag: ClipEntry c }) model.CopyClip(c); };
        Fill();
    }

    void Fill()
    {
        list.Items.Clear();
        foreach (var c in model.Clips)
        {
            UIElement what = c.kind == "image" && Ui.Picture(c.imagePath, 240) is { } img
                ? new Image { Source = img, MaxHeight = 120, HorizontalAlignment = HorizontalAlignment.Left }
                : Ui.Label(c.text).Do(t => { t.MaxHeight = 80; t.TextTrimming = TextTrimming.CharacterEllipsis; });
            var row = Ui.Bar(Ui.Bar(Ui.Column(3, what, Ui.Small($"{(c.device == "" ? L("label.this_computer") : c.device)} · {Date(c.ts)}")), c.pinned ? Ui.Icon("\uE718", 14, Ui.Warn) : null));
            var icon = Ui.Icon(c.source == "phone" ? "\uE8EA" : "\uE7F8", 16, Ui.Secondary).Margin(0, 2, 12);
            icon.VerticalAlignment = VerticalAlignment.Top;
            DockPanel.SetDock(icon, Dock.Left);
            row.Children.Insert(0, icon);
            var i = new ListBoxItem { Content = row, Tag = c, Padding = new Thickness(10, 8, 10, 8) };
            i.ContextMenu = new ContextMenu();
            i.ContextMenu.Items.Add(Ui.Item(L("action.copy"), () => model.CopyClip(c), "\uE8C8"));
            if (c.kind == "text") i.ContextMenu.Items.Add(Ui.Item(L("action.resend"), () => { var s = model.Selected?.serial ?? ""; model.Run(L("action.resend"), x => x.ResendClip(c.id, s), () => model.Flash(L("msg.sent"))); }, "\uE724"));
            i.ContextMenu.Items.Add(Ui.Item(L(c.pinned ? "action.unpin" : "action.pin"), () => { model.Core?.ClipSetPinned(c.id, !c.pinned); model.ReloadClips(); }, "\uE718"));
            i.ContextMenu.Items.Add(Ui.Item(L("action.delete"), () => { model.Core?.ClipDelete(c.id); model.ReloadClips(); }, "\uE74D"));
            list.Items.Add(i);
        }
    }
}
