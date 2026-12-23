using System.Collections.ObjectModel;
using System.ComponentModel;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Threading;
using uniffi.droiddeck_core;
using static DroidDeckApp.Text;

namespace DroidDeckApp.Views;

sealed record FileRow(FileEntry File, string FolderText)
{
    public string Path => File.path;
    public string Name => File.name;
    public string Size => File.isDir ? "—" : Bytes(File.size);
    public string Modified => Date(File.mtime);
    public string Ext => File.isDir ? "" : Extension(File.name);
    public string Kind => File.isDir ? L("col.folder") : Ext.ToUpperInvariant();
    public string Glyph => File.isDir ? "\uE8B7" : Ext switch
    {
        "jpg" or "jpeg" or "png" or "heic" or "webp" or "gif" => "\uEB9F",
        "mp4" or "mov" or "mkv" or "webm" or "3gp" => "\uE8B2",
        "mp3" or "m4a" or "flac" or "wav" or "ogg" or "opus" => "\uE8D6",
        "apk" => "\uE7B8",
        "zip" or "7z" or "rar" => "\uE8B7",
        _ => "\uE8A5",
    };
}

sealed class FilesView : ContentControl
{
    /// Marks drags that started in this list.
    public const string FromPhone = "DroidDeck.PhoneFiles";

    readonly AppModel model;
    readonly DataGrid table;
    readonly ComboBox volumeBox = new() { Width = 180 };
    readonly TextBox filter = Ui.Input(L("label.filter"), 200);
    readonly WrapPanel crumbs = new() { VerticalAlignment = VerticalAlignment.Center };
    readonly TextBox pathBox = new() { Visibility = Visibility.Collapsed };
    readonly Button back, forward, up, paste, download;
    readonly TextBlock status = Ui.Small(""), error = Ui.Label("", brush: Ui.Bad), searchText = Ui.Label("");
    readonly DockPanel searchBar, editBar;
    readonly StackPanel editList = new();
    readonly TextBlock editText = Ui.Label("");
    readonly DataGridColumn folderColumn;

    StorageVolume[] volumes = [];
    string path = "/storage/emulated/0", phone = "";
    FileEntry[] entries = [];
    FileEntry[]? results; // null = browsing a folder
    List<FileRow> shown = [];
    int token;
    bool busy, filling;
    readonly Stack<string> goneBack = [], goneForward = [];
    (string[] Paths, bool Cut)? clip;
    readonly Dictionary<ulong, (string Local, bool Preview)> pending = [];
    // Remembered between runs.
    bool thorough, hidden, foldersFirst, ascending;
    string sortKey;
    Point? dragFrom;

    string? Serial => model.Selected?.serial;
    bool On(string key, bool normal) => model.Core?.GetSetting("win." + key) is { Length: > 0 } v ? v == "1" : normal;
    void Remember(string key, bool v) => model.Core?.SetSetting("win." + key, v ? "1" : "0");

    public FilesView(AppModel model)
    {
        this.model = model;
        Focusable = false;
        thorough = On("filesThorough", false);
        hidden = On("showHidden", false);
        foldersFirst = On("foldersFirst", true);
        ascending = On("sortAscending", true);
        sortKey = model.Core?.GetSetting("win.sortKey") is { Length: > 0 } k ? k : "Name";

        folderColumn = Ui.Col(L("col.folder"), "FolderText", 220);
        table = Ui.Table(
            Ui.Custom<FileRow>(L("col.name"), r => Ui.Row(10, Ui.Icon(r.Glyph, 16, r.File.isDir ? Ui.Accent : Ui.Secondary), Ui.Label(r.Name, wrap: false)).Margin(8), sort: "Name"),
            Ui.Col(L("col.size"), "Size", 90, right: true), Ui.Col(L("col.modified"), "Modified", 160), Ui.Col(L("col.kind"), "Kind", 90), folderColumn);
        table.AllowDrop = true;
        table.Sorting += (_, e) =>
        {
            e.Handled = true;
            ascending = sortKey != e.Column.SortMemberPath || !ascending;
            sortKey = e.Column.SortMemberPath;
            Remember("sortAscending", ascending);
            model.Core?.SetSetting("win.sortKey", sortKey);
            Show();
        };
        table.SelectionChanged += (_, _) => ShowStatus();
        table.MouseDoubleClick += (_, e) => { if (Ui.RowAt(e.OriginalSource)?.Item is FileRow r) Open(r.File); };
        table.PreviewKeyDown += TableKey;
        table.Menu<FileRow>(FillMenu);
        table.PreviewMouseLeftButtonDown += (_, e) => dragFrom = Ui.RowAt(e.OriginalSource) != null ? e.GetPosition(table) : null;
        table.PreviewMouseMove += MaybeDrag;
        table.DragOver += Over;
        table.Drop += Dropped;

        back = Ui.IconButton("\uE72B", L("action.back"), GoBack);
        forward = Ui.IconButton("\uE72A", L("action.forward"), GoForward);
        up = Ui.IconButton("\uE74A", L("action.up"), GoUp);
        paste = Ui.IconButton("\uE77F", L("action.paste"), () => Paste(path));
        download = Ui.IconButton("\uE896", L("action.download"), () => Download(Picked()));
        volumeBox.SelectionChanged += (_, _) => { if (!filling && volumeBox.SelectedIndex >= 0) Go(volumes[volumeBox.SelectedIndex].path); };
        filter.ToolTip = L("files.filter_help");
        filter.TextChanged += (_, _) => { if (filter.Text == "" && results != null) CloseSearch(); else if (results == null) Show(); };
        filter.KeyDown += (_, e) => { if (e.Key == Key.Enter) Search(); };
        pathBox.KeyDown += (_, e) =>
        {
            if (e.Key is not (Key.Enter or Key.Escape)) return;
            e.Handled = true;
            EditPath(false);
            var t = pathBox.Text.Trim();
            if (e.Key == Key.Enter && t.StartsWith('/')) Go(t.Length > 1 ? t.TrimEnd('/') : t);
        };
        pathBox.LostKeyboardFocus += (_, _) => EditPath(false);

        var options = Ui.IconButton("\uE71C", L("label.sort_by"), () => { });
        options.ContextMenu = new ContextMenu();
        void Option(string text, bool on, Action<bool> set)
        {
            var m = new MenuItem { Header = L(text), IsCheckable = true, IsChecked = on };
            m.Click += (_, _) => set(m.IsChecked);
            options.ContextMenu.Items.Add(m);
        }
        Option("label.thorough", thorough, v => Remember("filesThorough", thorough = v));
        Option("label.show_hidden", hidden, v => { Remember("showHidden", hidden = v); Show(); });
        Option("label.folders_first", foldersFirst, v => { Remember("foldersFirst", foldersFirst = v); Show(); });
        options.Tip(L("label.show_hidden") + ", " + L("label.folders_first"));
        options.Click += (_, _) => { options.ContextMenu.PlacementTarget = options; options.ContextMenu.IsOpen = true; };

        searchBar = Ui.Bar(searchText, Ui.Button(L("action.cancel"), CloseSearch)).Margin(0, 8);
        editBar = Ui.Bar(Ui.Column(4, editText, editList)).Margin(0, 8);
        editBar.Visibility = searchBar.Visibility = error.Visibility = Visibility.Collapsed;

        Content = Ui.Layout(
            (Ui.Bar(Ui.Row(6, volumeBox, back, forward, up),
                Ui.Row(6, Ui.WithHint(filter), Ui.IconButton("\uE721", L("action.search_phone"), Search), options,
                    Ui.IconButton("\uE72C", L("action.refresh"), () => Reload()), Ui.IconButton("\uE8F4", L("action.new_folder"), NewFolder), paste,
                    Ui.IconButton("\uE898", L("action.upload"), PickUpload), download)), false),
            (Ui.Bar(new Grid { Children = { crumbs, pathBox } }, Ui.IconButton("\uE70F", L("files.type_path"), () => EditPath(true))).Margin(0, 8), false),
            (error, false), (editBar, false), (searchBar, false), (table.Margin(0, 8), true), (status.Margin(0, 6), false));

        PreviewKeyDown += (_, e) =>
        {
            var key = e.Key == Key.System ? e.SystemKey : e.Key;
            var mod = Keyboard.Modifiers;
            if (mod == ModifierKeys.Alt && key == Key.Left) GoBack();
            else if (mod == ModifierKeys.Alt && key == Key.Right) GoForward();
            else if (mod == ModifierKeys.Alt && key == Key.Up) GoUp();
            else if (mod == ModifierKeys.Control && key == Key.L) EditPath(true);
            else if (mod == ModifierKeys.Control && key == Key.F) filter.Focus();
            else if (mod == (ModifierKeys.Control | ModifierKeys.Shift) && key == Key.N) NewFolder();
            else if (key == Key.F5) Reload();
            else return;
            e.Handled = true;
        };
        model.Changed += w =>
        {
            if (w == "devices" && model.SelectedPhone != phone) LoadVolumes();
            if (w is "edits" or "devices") ShowEdits();
        };
        model.TransferChanged += OnTransfer;
        LoadVolumes();
        ShowEdits();
    }

    // ---------------- browsing ----------------

    async void LoadVolumes()
    {
        var s = Serial;
        if (model.Core == null || s == null) { phone = ""; entries = []; Show(); return; }
        // Keyed by phone, so moving between USB and Wi-Fi keeps the folder.
        var now = model.SelectedPhone!;
        bool other = phone != now;
        phone = now;
        volumes = await Task.Run(() => model.Core.Volumes(s));
        if (phone != now) return; // another phone was chosen meanwhile
        filling = true;
        volumeBox.Items.Clear();
        foreach (var v in volumes) volumeBox.Items.Add(v.label);
        filling = false;
        if (other || !volumes.Any(v => Inside(path, v.path)))
        {
            goneBack.Clear();
            goneForward.Clear();
            clip = null;
            CloseSearch();
            path = volumes.FirstOrDefault()?.path ?? "/";
        }
        Reload();
    }

    async void Reload(string? select = null)
    {
        if (model.Core == null || Serial is not { } s) return;
        var p = path;
        busy = true;
        ShowStatus();
        ShowPath();
        FileEntry[]? list = null;
        string? err = null;
        try { list = await Task.Run(() => model.Core.ListDir(s, p)); }
        catch (Exception e) { err = AppModel.Describe(e); }
        // A slower, older listing must not replace the folder shown now.
        if (p != path || s != Serial) return;
        busy = false;
        ShowError(err);
        if (list != null) entries = list;
        Show(select);
    }

    void ShowError(string? e)
    {
        error.Text = e ?? "";
        error.Visibility = e == null ? Visibility.Collapsed : Visibility.Visible;
    }

    void Show(string? select = null)
    {
        var picked = select != null ? [select] : Picked().ToHashSet();
        var rows = (results ?? entries).Where(f => hidden || !f.name.StartsWith('.'))
            .Where(f => results != null || filter.Text == "" || f.name.Contains(filter.Text.Trim(), StringComparison.CurrentCultureIgnoreCase))
            .Select(f => new FileRow(f, Pretty(Parent(f.path))));
        IOrderedEnumerable<FileRow> By<T>(Func<FileRow, T> key, IComparer<T>? c = null) => ascending ? rows.OrderBy(key, c) : rows.OrderByDescending(key, c);
        var sorted = sortKey switch
        {
            "Size" => By(r => r.File.size),
            "Modified" => By(r => r.File.mtime),
            "Kind" => By(r => r.Ext),
            "FolderText" => By(r => r.FolderText, Native.Natural),
            _ => By(r => r.Name, Native.Natural),
        };
        shown = (foldersFirst ? sorted.OrderBy(r => r.File.isDir ? 0 : 1) : sorted).ToList();
        folderColumn.Visibility = results != null ? Visibility.Visible : Visibility.Collapsed;
        table.ItemsSource = shown;
        foreach (var c in table.Columns) c.SortDirection = c.SortMemberPath == sortKey ? (ascending ? ListSortDirection.Ascending : ListSortDirection.Descending) : null;
        foreach (var r in shown.Where(r => picked.Contains(r.Path))) table.SelectedItems.Add(r);
        if (select != null && table.SelectedItem != null) table.ScrollIntoView(table.SelectedItem);
        ShowStatus();
        ShowPath();
    }

    void ShowStatus()
    {
        var sel = table.SelectedItems.Cast<FileRow>().ToList();
        var parts = new List<string> { L("files.n_items", shown.Count) };
        if (sel.Count > 0) parts.Add(L("files.n_selected", sel.Count, Bytes((ulong)sel.Where(r => !r.File.isDir).Sum(r => (decimal)r.File.size))));
        if (volumes.FirstOrDefault(v => Inside(path, v.path)) is { totalBytes: > 0 } vol) parts.Add(L("files.free", Bytes(vol.freeBytes)));
        status.Text = busy ? "…" : string.Join(" · ", parts);
        download.IsEnabled = sel.Count > 0;
        paste.Visibility = clip != null ? Visibility.Visible : Visibility.Collapsed;
        back.IsEnabled = goneBack.Count > 0;
        forward.IsEnabled = goneForward.Count > 0;
        up.IsEnabled = path != "/" && !volumes.Any(v => v.path == path);
    }

    /// "Internal storage/DCIM/Camera"
    string Pretty(string p) => volumes.FirstOrDefault(v => Inside(p, v.path)) is { } v ? v.label + p[v.path.Length..] : p;

    void ShowPath()
    {
        crumbs.Children.Clear();
        void Crumb(string text, string to)
        {
            if (crumbs.Children.Count > 0) crumbs.Children.Add(Ui.Icon("\uE76C", 10, Ui.Secondary).Margin(2, 0, 2));
            var b = Ui.Button(text, () => Go(to));
            b.Padding = new Thickness(6, 3, 6, 3);
            b.Background = null;
            b.BorderThickness = new Thickness(0);
            crumbs.Children.Add(b);
        }
        var v = volumes.FirstOrDefault(v => Inside(path, v.path));
        var at = v?.path ?? "";
        Crumb(v?.label ?? "/", v?.path ?? "/");
        foreach (var part in path[at.Length..].Split('/', StringSplitOptions.RemoveEmptyEntries)) Crumb(part, at += "/" + part);
        filling = true;
        volumeBox.SelectedIndex = v == null ? -1 : Array.IndexOf(volumes, v);
        filling = false;
    }

    void EditPath(bool on)
    {
        pathBox.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
        crumbs.Visibility = on ? Visibility.Collapsed : Visibility.Visible;
        if (!on) return;
        pathBox.Text = path;
        pathBox.Focus();
        pathBox.SelectAll();
    }

    void Go(string to, string? select = null)
    {
        if (to == path && results == null) return;
        if (to != path) { goneBack.Push(path); goneForward.Clear(); }
        Move(to, select);
    }

    void Move(string to, string? select)
    {
        path = to;
        token++;
        results = null;
        searchBar.Visibility = Visibility.Collapsed;
        entries = [];
        filter.Text = "";
        Reload(select);
    }

    void GoUp() { if (up.IsEnabled) Go(Parent(path), path); }

    void GoBack()
    {
        if (!goneBack.TryPop(out var p)) return;
        goneForward.Push(path);
        // Coming back up: select the folder we were in.
        var child = path != p && Inside(path, p) ? p.TrimEnd('/') + "/" + path[(p.TrimEnd('/').Length + 1)..].Split('/')[0] : null;
        Move(p, child);
    }

    void GoForward()
    {
        if (!goneForward.TryPop(out var p)) return;
        goneBack.Push(path);
        Move(p, null);
    }

    // ---------------- search ----------------

    async void Search()
    {
        var q = filter.Text.Trim();
        if (q == "" || model.Core == null || Serial is not { } s) return;
        int mine = ++token;
        string root = path;
        bool deep = thorough;
        results = [];
        searchText.Text = L("files.searching", q);
        searchBar.Visibility = Visibility.Visible;
        Show();
        FileEntry[]? found = null;
        string? err = null;
        try { found = await Task.Run(() => model.Core.SearchFiles(s, root, q, 2000, deep)); }
        catch (Exception e) { err = AppModel.Describe(e); }
        if (mine != token) return; // a newer search, or Cancel
        ShowError(err);
        results = found;
        searchText.Text = L("label.search_results") + ": " + L("files.results_for", found?.Length ?? 0, q, Pretty(root));
        if (found == null) searchBar.Visibility = Visibility.Collapsed;
        Show();
    }

    void CloseSearch()
    {
        token++;
        if (results == null) return;
        results = null;
        searchBar.Visibility = Visibility.Collapsed;
        filter.Text = "";
        Show();
    }

    // ---------------- actions ----------------

    string[] Picked() => table.SelectedItems.Cast<FileRow>().Select(r => r.Path).ToArray();

    void Act(string what, Action<DroidDeck, string> f)
    {
        if (Serial is { } s) model.Run(what, c => f(c, s), () => Reload(), () => Reload());
    }

    void TableKey(object sender, KeyEventArgs e)
    {
        var one = table.SelectedItems.Count == 1 ? (table.SelectedItem as FileRow)?.File : null;
        var ctrl = Keyboard.Modifiers == ModifierKeys.Control;
        if (e.Key == Key.Enter && one != null) Open(one);
        else if (e.Key == Key.Space && one is { isDir: false }) Fetch(one, true);
        else if (e.Key == Key.F2 && one != null) Rename(one);
        else if (e.Key == Key.Delete && table.SelectedItems.Count > 0) Delete();
        else if (e.Key == Key.Back) GoUp();
        else if (ctrl && e.Key == Key.C) SetClip(false);
        else if (ctrl && e.Key == Key.X) SetClip(true);
        else if (ctrl && e.Key == Key.V && clip != null) Paste(path);
        else return;
        e.Handled = true;
    }

    void FillMenu(ContextMenu menu, List<FileRow> rows)
    {
        void Add(string text, Action f, string? glyph = null) => menu.Items.Add(Ui.Item(L(text), f, glyph));
        if (rows.Count == 1)
        {
            var f = rows[0].File;
            Add("action.open", () => Open(f), "\uE8E5");
            if (results != null) Add("action.show_in_folder", () => Go(Parent(f.path), f.path), "\uE8B7");
            if (!f.isDir) Add("action.edit", () => Edit(f), "\uE70F");
            if (!f.isDir) Add("action.quick_look", () => Fetch(f, true), "\uE890");
            if (f.isDir && clip != null) Add("action.paste_into", () => Paste(f.path));
            Add("action.rename", () => Rename(f), "\uE8AC");
            Add("action.duplicate", () => Act(L("action.duplicate"), (c, s) => c.Duplicate(s, f.path)));
            if (Extension(f.name) == "apk") Add("action.install_apk", () => InstallFromPhone(f), "\uE7B8");
        }
        if (rows.Count > 0)
        {
            Add("action.cut", () => SetClip(true), "\uE8C6");
            Add("action.copy", () => SetClip(false), "\uE8C8");
        }
        if (clip != null) Add("action.paste", () => Paste(path), "\uE77F");
        if (rows.Count > 0)
        {
            menu.Items.Add(new Separator());
            Add("action.download", () => Download(Picked()), "\uE896");
            menu.Items.Add(new Separator());
            Add("action.delete", Delete, "\uE74D");
        }
        else Add("action.new_folder", NewFolder, "\uE8F4");
    }

    void Open(FileEntry f) { if (f.isDir) Go(f.path); else Fetch(f, false); }

    /// Get a read-only copy through the queue, then open or preview it.
    void Fetch(FileEntry f, bool preview)
    {
        if (Serial is not { } s) return;
        model.Run(L(preview ? "action.quick_look" : "action.open"), c => c.OpenCopy(s, f.path), c =>
        {
            pending[c.transferId] = (c.localPath, preview);
            // A small file can be done before we get here.
            if (model.Transfers.TryGetValue(c.transferId, out var t)) OnTransfer(t, null);
        });
    }

    void OnTransfer(TransferInfo t, TransferState? was)
    {
        if (t.state is TransferState.Queued or TransferState.Running) return;
        if (pending.Remove(t.id, out var p) && t.state == TransferState.Done)
        {
            if (p.Preview && PreviewWindow.CanShow(p.Local)) new PreviewWindow(model, p.Local).Show();
            else model.OpenLocal(p.Local);
        }
        // Reload when a copy into this folder finishes.
        if (t.direction == TransferDirection.Push && was != t.state && Parent(t.remotePath) == path) Reload();
    }

    void Edit(FileEntry f)
    {
        if (Serial is not { } s) return;
        model.Run(L("action.edit"), c => c.EditInPlace(s, f.path), local =>
        {
            model.OpenLocal(local);
            model.Flash(L("files.editing_one", f.name));
        });
    }

    /// Files open for editing on this phone; a failed save shows here too.
    void ShowEdits()
    {
        var d = model.Selected;
        var mine = d == null ? [] : model.Edits.Where(e => e.device == d.serial || d.otherRoutes.Contains(e.device) || (d.phoneId != "" && e.device == d.phoneId)).ToArray();
        editBar.Visibility = mine.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        editText.Text = L("files.editing", mine.Length);
        editList.Children.Clear();
        foreach (var e in mine)
            editList.Children.Add(Ui.Bar(
                Ui.Small($"{Text.Name(e.remotePath)} · {(e.lastError == "" ? L("files.saved_times", e.uploads) : e.lastError)}", e.lastError == "" ? Ui.Secondary : Ui.Warn),
                Ui.Row(6, Ui.Button(L("action.open"), () => Native.Open(e.localPath)), Ui.Button(L("action.show_in_finder"), () => Native.ShowInExplorer(e.localPath)), Ui.Button(L("action.stop_editing"), () => model.StopEdit(e)))));
    }

    void Rename(FileEntry f)
    {
        if (Dialogs.AskText(L("action.rename"), f.name) is not { } name || name == f.name || name.Contains('/')) return;
        Act(L("action.rename"), (c, s) => c.Rename(s, f.path, Parent(f.path).TrimEnd('/') + "/" + name));
    }

    void Delete()
    {
        var paths = Picked();
        if (paths.Length == 0) return;
        var what = paths.Length == 1 ? Text.Name(paths[0]) : L("files.n_items", paths.Length);
        if (Dialogs.Ask(L("msg.confirm_delete"), what, L("action.delete"), L("action.cancel")) != 0) return;
        Act(L("action.delete"), (c, s) => { foreach (var p in paths) c.Delete(s, p); });
    }

    void NewFolder()
    {
        string name = L("action.new_folder"), free = name;
        for (int i = 2; entries.Any(e => e.name.Equals(free, StringComparison.OrdinalIgnoreCase)); i++) free = $"{name} {i}";
        if (Dialogs.AskText(name, free) is not { } n || n.Contains('/')) return;
        var p = path.TrimEnd('/') + "/" + n;
        Act(name, (c, s) => c.Mkdir(s, p));
    }

    void SetClip(bool cut)
    {
        var p = Picked();
        if (p.Length > 0) clip = (p, cut);
        ShowStatus();
    }

    /// Put the cut or copied phone files into `dir`.
    async void Paste(string dir)
    {
        if (clip is not { } c || model.Core == null || Serial is not { } s) return;
        string[] clash = [];
        try { clash = await Task.Run(() => model.Core.PhoneConflicts(s, c.Paths, dir)); } catch (CoreException) { }
        if (Dialogs.Conflict(clash) is not { } policy) return;
        model.Run(L(c.Cut ? "action.cut" : "action.copy"), x => c.Cut ? x.MoveItems(s, c.Paths, dir, policy) : x.CopyItems(s, c.Paths, dir, policy), _ =>
        {
            if (c.Cut) clip = null;
            Reload();
        }, () => Reload());
    }

    void Download(string[] paths)
    {
        if (model.Core == null || Serial is not { } s || paths.Length == 0) return;
        var dir = model.Core.GetSetting("win.downloadFolder");
        if (string.IsNullOrEmpty(dir) || !Directory.Exists(dir)) dir = Dialogs.PickFolder(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads"));
        if (dir == null || Dialogs.Conflict(model.Core.PullConflicts(paths, dir)) is not { } policy) return;
        model.Run(L("action.download"), c => c.PullMany(s, paths, dir, policy), _ => model.Go(Page.Transfers));
    }

    void InstallFromPhone(FileEntry f)
    {
        if (Serial is not { } s || Dialogs.Ask(L("msg.install_apk_q", f.name, model.NameOf(s)), L("msg.install_apk_info"), L("action.install"), L("action.cancel")) != 0) return;
        model.Flash(L("msg.installing", f.name));
        model.Run(L("action.install_apk"), c =>
        {
            var dir = Directory.CreateTempSubdirectory("DroidDeck").FullName;
            try { return c.InstallApk(s, Pull(c, s, f.path, dir, null)); }
            finally { Directory.Delete(dir, true); }
        }, _ => model.Flash(L("msg.installed") + ": " + f.name));
    }

    /// Copy one item into `dir` and wait for it. Returns the copy's path.
    static string Pull(DroidDeck c, string serial, string remote, string dir, Func<bool>? cancelled)
    {
        var id = c.PullMany(serial, [remote], dir, ConflictPolicy.KeepBoth)[0];
        while (true)
        {
            var t = c.Transfers().FirstOrDefault(t => t.id == id) ?? throw new IOException(L("msg.copy_failed"));
            if (t.state == TransferState.Done) return t.localPath;
            if (t.state is TransferState.Failed or TransferState.Cancelled) throw new IOException(t.error == "" ? L("msg.copy_failed") : t.error);
            if (cancelled?.Invoke() == true) c.CancelTransfer(id);
            Thread.Sleep(80);
        }
    }

    void PickUpload() => Upload(Dialogs.PickFiles(), path);

    async void Upload(string[] files, string dir)
    {
        if (files.Length == 0 || model.Core == null || Serial is not { } s) return;
        string[] clash = [];
        try { clash = await Task.Run(() => model.Core.PushConflicts(s, files, dir)); } catch (CoreException) { }
        if (Dialogs.Conflict(clash) is not { } policy) return;
        model.Run(L("action.upload"), c => c.PushMany(s, files, dir, policy), ids => model.Flash(L("transfers.queued") + ": " + ids.Length));
    }

    // ---------------- drag and drop ----------------

    void MaybeDrag(object sender, MouseEventArgs e)
    {
        if (dragFrom is not { } from || e.LeftButton != MouseButtonState.Pressed) return;
        var now = e.GetPosition(table);
        if (Math.Abs(now.X - from.X) < 6 && Math.Abs(now.Y - from.Y) < 6) return;
        dragFrom = null;
        if (Serial is not { } s || Picked() is not { Length: > 0 } paths || model.Core == null) return;
        var core = model.Core;
        DragDrop.DoDragDrop(table, new PhoneFiles(paths, () => Task.Run(() =>
        {
            // The files are fetched only when they are dropped.
            var dir = Directory.CreateTempSubdirectory("DroidDeckDrag").FullName;
            return paths.Select(p => { var f = Pull(core, s, p, dir, null); Native.MarkAsDownload(f); return f; }).ToArray();
        }), model), DragDropEffects.Copy | DragDropEffects.Move);
    }

    void Over(object sender, DragEventArgs e)
    {
        var folder = (Ui.RowAt(e.OriginalSource)?.Item as FileRow)?.File is { isDir: true } f ? f : null;
        bool ours = e.Data.GetDataPresent(FromPhone);
        e.Effects = ours ? (folder != null ? DragDropEffects.Move : DragDropEffects.None)
            : e.Data.GetDataPresent(DataFormats.FileDrop) ? DragDropEffects.Copy : DragDropEffects.None;
        e.Handled = true;
    }

    void Dropped(object sender, DragEventArgs e)
    {
        e.Handled = true;
        var folder = (Ui.RowAt(e.OriginalSource)?.Item as FileRow)?.File is { isDir: true } f ? f.path : null;
        if (e.Data.GetData(FromPhone) is string[] phoneFiles)
        {
            // Rows dropped on a folder of the phone move into it.
            if (folder == null || phoneFiles.Contains(folder)) return;
            clip = (phoneFiles, true);
            Dispatcher.BeginInvoke(() => Paste(folder));
        }
        else if (e.Data.GetData(DataFormats.FileDrop) is string[] files) Dispatcher.BeginInvoke(() => Upload(files, folder ?? path));
    }
}

/// Phone files being dragged out: Windows is told there are files at once, and gets them on the drop.
sealed class PhoneFiles(string[] phone, Func<Task<string[]>> fetch, AppModel model) : IDataObject
{
    string[]? local;

    public object? GetData(string format, bool autoConvert) => format == FilesView.FromPhone ? phone : format == DataFormats.FileDrop ? Files() : null;

    string[] Files()
    {
        // Programs also ask while the pointer only passes over them.
        if (local != null || Native.MouseDown) return local ?? [];
        var frame = new DispatcherFrame();
        fetch().ContinueWith(t =>
        {
            if (t.IsCompletedSuccessfully) local = t.Result;
            else model.Ui.BeginInvoke(() => model.Flash(L("msg.copy_failed") + ": " + AppModel.Describe(t.Exception!.InnerException!)));
            frame.Continue = false;
        });
        Dispatcher.PushFrame(frame); // the window keeps working while it copies
        return local ??= [];
    }

    public object? GetData(string format) => GetData(format, true);
    public object? GetData(Type format) => null;
    public bool GetDataPresent(string format, bool autoConvert) => GetFormats().Contains(format);
    public bool GetDataPresent(string format) => GetDataPresent(format, true);
    public bool GetDataPresent(Type format) => false;
    public string[] GetFormats(bool autoConvert) => GetFormats();
    public string[] GetFormats() => [DataFormats.FileDrop, FilesView.FromPhone];
    public void SetData(object data) { }
    public void SetData(string format, object data) { }
    public void SetData(Type format, object data) { }
    public void SetData(string format, object data, bool autoConvert) { }
}
