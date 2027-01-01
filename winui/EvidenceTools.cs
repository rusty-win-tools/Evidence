using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private void UpdateTitle()
    {
        Title = dirty ? "*Review — Rusty Evidence" : "Rusty Evidence";
        int count = reviews.Items.Count;
        reviewState.Text = count == 0 ? "No snapshots" :
            $"{count:N0} {(count == 1 ? "snapshot" : "snapshots")}  ·  {(dirty ? "Changes to export" : "Exported")}";
    }

    private async Task LoadModeAsync()
    {
        if (modeLoaded || busy) return;
        mode.IsEnabled = false;
        try
        {
            var value = await CallAsync(new { op = "mode" });
            mode.SelectedIndex = value.GetProperty("phrase").GetBoolean() ? 1 : 0;
        }
        finally
        {
            modeLoaded = true;
            mode.IsEnabled = !busy;
        }
    }

    private FrameworkElement Step(string title, TextBox box, Func<int> current, Func<int> total, Func<int, Task> navigate,
        bool persistent = false)
    {
        async Task GoAsync()
        {
            if (total() == 0) throw new InvalidOperationException("Choose a document or a review first.");
            if (!int.TryParse(box.Text, out int n) || n < 1 || n > total())
                throw new InvalidOperationException($"Enter a number from 1 to {total()}.");
            await navigate(n - 1);
        }
        AutomationProperties.SetName(box, title + " number");
        box.TextAlignment = TextAlignment.Right;
        box.Padding = new Thickness(6, 4, 6, 4);
        box.KeyDown += async (_, e) =>
        {
            if (e.Key != VirtualKey.Enter) return;
            e.Handled = true;
            await GuardAsync(() => RunAsync(GoAsync));
        };
        var back = IconButton("\uE76B", "Previous " + title);
        var next = IconButton("\uE76C", "Next " + title);
        back.Click += async (_, _) =>
        {
            if (current() > 0) await GuardAsync(() => RunAsync(() => navigate(current() - 1)));
        };
        next.Click += async (_, _) =>
        {
            if (current() + 1 < total()) await GuardAsync(() => RunAsync(() => navigate(current() + 1)));
        };
        var label = Caption(title);
        label.Margin = new Thickness(0, 8, 0, 0);
        var go = Command("Go", GoAsync);
        AutomationProperties.SetName(go, "Go to " + title.ToLowerInvariant());
        var controls = RustyUi.Toolbar(back, label, box, go, next);
        void Update()
        {
            controls.Visibility = ShowIf(total() > 1);
            back.IsEnabled = current() > 0;
            next.IsEnabled = current() + 1 < total();
        }
        Update();
        if (persistent) updateSteps.Add(Update);
        return controls;
    }

    private void CloseReader()
    {
        if (readerOrigin is not int page || busy) return;
        readerOrigin = null;
        returnButton.Visibility = Visibility.Collapsed;
        GoTo(page);
    }

    private void EnableFileDrop()
    {
        Root.AllowDrop = true;
        Root.DragOver += (_, e) =>
        {
            if (!e.DataView.Contains(StandardDataFormats.StorageItems)) return;
            e.Handled = true;
            e.AcceptedOperation = busy || hostDialog || hostCheckingClose ? DataPackageOperation.None : DataPackageOperation.Copy;
            e.DragUIOverride.Caption = "Review PDF or plain text documents";
        };
        Root.Drop += async (_, e) =>
        {
            if (!e.DataView.Contains(StandardDataFormats.StorageItems)) return;
            e.Handled = true;
            if (busy || hostDialog || hostCheckingClose) return;
            var deferral = e.GetDeferral();
            string[]? paths = null;
            try { await GuardAsync(async () => paths = (await e.DataView.GetStorageItemsAsync()).Select(f => f.Path).ToArray()); }
            finally { deferral.Complete(); }
            if (paths != null) await GuardAsync(() => ReviewPathsAsync(paths));
        };
    }

    private static void ValidateLocal(string[] paths)
    {
        if (paths.Length is 0 or > 512 || !paths.Chunk(64).All(LocalInputPaths))
            throw new InvalidOperationException("Choose up to 512 local files on this device.");
    }

    private Task ReviewPathsAsync(string[] paths)
    {
        if (busy || hostDialog || hostCheckingClose)
            throw new InvalidOperationException("Finish the current operation and try the selection again.");
        return RunAsync(() => ReviewFilesAsync(paths));
    }

    private async Task<JsonElement> BackgroundAsync(object request, StackPanel banner)
    {
        cancelRequested = false;
        string operation = banner == importProgress ? "Reading" : "Searching";
        var progress = new ProgressBar { IsIndeterminate = true };
        var label = RustyUi.Cell(operation + " documents…", muted: true);
        AutomationProperties.SetName(progress, operation + " documents");
        var cancel = ActionButton("Cancel", () =>
        {
            cancelRequested = true;
            label.Text = "Cancelling…";
            return Task.CompletedTask;
        });
        banner.Children.Clear();
        banner.Children.Add(Row(new FontIcon { Glyph = banner == importProgress ? "\uE8E5" : "\uE721", FontSize = 14 }, label, cancel));
        banner.Children.Add(progress);
        banner.Visibility = Visibility.Visible;
        try
        {
            var result = await CallAsync(request);
            while (result.TryGetProperty("running", out _))
            {
                int file = result.GetProperty("done").GetInt32(), count = result.GetProperty("total").GetInt32();
                int at = result.GetProperty("page").GetInt32(), pages = result.GetProperty("pages").GetInt32();
                double portion = pages > 0 ? (at - 1.0) / pages : 0;
                progress.IsIndeterminate = count == 1 && pages == 0;
                progress.Value = 100 * (file + portion) / count;
                string page = pages > 0 ? $"  ·  Page {at} of {pages}" : "";
                label.Text = cancelRequested ? "Cancelling…" : $"{operation} {file + 1} of {count}{page}  ·  {result.GetProperty("name")}";
                await Task.Delay(90);
                result = await CallAsync(new { op = "progress", cancel = cancelRequested });
            }
            if (result.TryGetProperty("cancelled", out _)) Notify("Cancelled. The index, search selections and snapshots are unchanged.");
            return result;
        }
        finally { banner.Visibility = Visibility.Collapsed; }
    }

    private async Task ReviewFilesAsync(string[] paths)
    {
        ValidateLocal(paths);
        GoTo(0);
        var pending = await BackgroundAsync(new { op = "reviewImport", paths, background = true }, importProgress);
        if (pending.TryGetProperty("cancelled", out _)) return;
        bool accepted = false;
        try
        {
            var rows = pending.GetProperty("files").EnumerateArray().ToArray();
            var duplicate = pending.GetProperty("skipped").GetInt32();
            int gaps = rows.Count(f => f.GetProperty("gaps").ToString().Length > 0);
            var list = List("Documents to add together");
            list.Height = Math.Clamp(Root.ActualHeight * .32, 145, 250);
            list.Header = CountHeader("Document", "Pages");
            foreach (var file in rows)
            {
                string name = file.GetProperty("name").ToString();
                string coverage = file.GetProperty("coverage").ToString();
                if (file.GetProperty("gaps").ToString().Length > 0) coverage = "Check gaps  ·  " + coverage;
                list.Items.Add(ListEntry(list.Items.Count, name, coverage, file.GetProperty("path").ToString(),
                    file.GetProperty("pages").ToString()));
            }
            var detail = Text("");
            list.SelectionChanged += (_, _) =>
            {
                if (list.SelectedIndex < 0) return;
                var file = rows[list.SelectedIndex];
                detail.Text = $"{file.GetProperty("path")}\n{file.GetProperty("gaps")}".TrimEnd();
            };
            list.SelectedIndex = 0;
            var summary = Heading($"{rows.Length} to add  ·  {gaps} with missing text");
            summary.TextWrapping = TextWrapping.Wrap;
            if (duplicate > 0) summary.Text += $"  ·  {duplicate} skipped as duplicates";
            var caution = Hint("Select a file to inspect extraction gaps. Adding these files resets search selections, not snapshots or files on disk.");
            var content = Layout(-1, summary, list, RustyUi.Inset(new ScrollViewer { Content = detail, MaxHeight = 90 }), caution);
            if (await ShowAsync("Review extracted documents", content, "Add documents") != ContentDialogResult.Primary) return;
            int first = documents.Items.Count;
            var response = await CallAsync(new { op = "import", confirmed = true });
            accepted = true;
            await SetDocumentsAsync(response, first);
            if (gaps > 0) Notify($"{gaps} documents have pages without searchable text. Review the extraction details.", InfoBarSeverity.Warning);
            else Notify($"Added {rows.Length} documents in memory.", InfoBarSeverity.Success);
        }
        finally { if (!accepted) await CallAsync(new { op = "discardImport" }); }
    }

    private async Task ClearAsync()
    {
        if (documents.Items.Count == 0) throw new InvalidOperationException("The document index is empty.");
        if (!await ConfirmAsync("Clear the document index?", "This removes all imported documents and search results from memory. Files and review snapshots are kept.", "Clear")) return;
        await SetDocumentsAsync(await CallAsync(new { op = "clear", confirmed = true }), 0);
    }

    private async Task MatchesAsync(int id)
    {
        var data = await CallAsync(new { op = "matches", id });
        var rows = data.GetProperty("rows").EnumerateArray().ToArray();
        int selected = data.GetProperty("selected").GetInt32();
        const int pageSize = 36;
        int page = selected / pageSize;
        var list = List("Match locations and excerpts");
        var empty = Prompt("\uE71C", "No matches in this filter", "Clear the filter to see all matching locations.");
        var body = new Grid { Height = Math.Clamp(Root.ActualHeight * .4, 175, 345), Children = { list, empty } };
        var status = Caption("");
        status.TextAlignment = TextAlignment.Center;
        status.VerticalAlignment = VerticalAlignment.Center;
        var previous = IconButton("\uE76B", "Previous page of matches");
        var next = IconButton("\uE76C", "Next page of matches");
        var filter = new TextBox { PlaceholderText = "Find in locations or excerpt previews…" };
        AutomationProperties.SetName(filter, "Filter match previews");
        void Fill(int target)
        {
            var visible = rows.Select((row, index) => (row, index))
                .Where(item => item.row.GetProperty("location").ToString().Contains(filter.Text, StringComparison.OrdinalIgnoreCase) ||
                        item.row.GetProperty("excerpt").ToString().Contains(filter.Text, StringComparison.OrdinalIgnoreCase)).ToArray();
            int pages = Math.Max(1, (visible.Length + pageSize - 1) / pageSize);
            page = Math.Clamp(target, 0, pages - 1);
            status.Text = $"{visible.Length} of {data.GetProperty("count")} matches";
            if (pages > 1) status.Text += $"  ·  Page {page + 1} of {pages}";
            previous.IsEnabled = page > 0;
            next.IsEnabled = page + 1 < pages;
            empty.Visibility = ShowIf(visible.Length == 0);
            list.Items.Clear();
            foreach (var (row, index) in visible.Skip(page * pageSize).Take(pageSize))
            {
                string excerpt = row.GetProperty("excerpt").ToString();
                var item = ListEntry(index, $"{index + 1}  ·  {row.GetProperty("location")}", excerpt, excerpt);
                list.Items.Add(item);
                if (index == selected) list.SelectedItem = item;
            }
            if (list.SelectedIndex < 0 && list.Items.Count > 0) list.SelectedIndex = 0;
            if (list.SelectedItem != null) list.ScrollIntoView(list.SelectedItem);
        }
        previous.Click += (_, _) => Fill(page - 1);
        next.Click += (_, _) => Fill(page + 1);
        filter.TextChanging += (_, _) => Fill(0);
        Fill(page);
        var content = Layout(-1, filter, body, Row(previous, status, next));
        var answer = await ShowAsync("Jump to a match", content, "Use match", requireSelection: list);
        if (answer == ContentDialogResult.Primary && list.SelectedItem is ListViewItem { Tag: int index })
            await AdjustAsync(id, index);
    }

    private async Task CopyCitationAsync(int id)
    {
        if (EditedQuery) throw new InvalidOperationException("Run the edited query first, or restore the previous search terms.");
        if (!await ConfirmAsync("Copy this citation?", "The query, file path, evidence status and any selected excerpt may remain in clipboard history.", "Copy")) return;
        var result = await CallAsync(new { op = "citation", id, confirmed = true });
        var data = new DataPackage();
        data.SetText(result.GetProperty("text").ToString());
        Clipboard.SetContent(data);
        Notify("Copied the source citation and evidence status.", InfoBarSeverity.Success);
    }

    private async Task HistoryAsync()
    {
        var history = await CallAsync(new { op = "history" });
        bool redo = history.GetProperty("redo").GetBoolean();
        string verb = redo ? "Redo" : "Undo";
        if (!await ConfirmAsync($"{verb} {history.GetProperty("change")}?",
            $"This affects snapshot {history.GetProperty("number")} in the current review. Existing exports will not change.", verb)) return;
        var result = await CallAsync(new { op = redo ? "redo" : "undo", confirmed = true });
        dirty = result.GetProperty("remaining").GetInt32() > 0;
        await ReviewsAsync(result.GetProperty("id").GetInt32());
    }

    private async Task<ContentDialogResult> ShowAsync(string title, UIElement content, string accept, string secondary = "",
        ListView? requireSelection = null)
    {
        if (hostDialog || hostClosing) return ContentDialogResult.None;
        var prompt = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = title, Content = content, PrimaryButtonText = accept,
            SecondaryButtonText = secondary, CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close,
            IsPrimaryButtonEnabled = requireSelection == null || requireSelection.SelectedItem != null
        };
        void CheckSelection(object sender, SelectionChangedEventArgs _) =>
            prompt.IsPrimaryButtonEnabled = ((ListView)sender).SelectedItem != null;
        if (requireSelection != null) requireSelection.SelectionChanged += CheckSelection;
        hostDialog = true;
        try { return await prompt.ShowAsync(); }
        finally
        {
            if (requireSelection != null) requireSelection.SelectionChanged -= CheckSelection;
            hostDialog = false;
        }
    }

    private async Task<bool> CanLeaveAsync()
    {
        if (busy)
        {
            Notify("Wait for the current operation to finish, or press Esc to cancel a search or import.");
            return false;
        }
        if (!dirty) return true;
        var answer = await ShowAsync("Export your review before closing?",
            Text("Unsaved snapshots and reviewer notes exist only in memory. Export creates a new text report with paths, excerpts and notes."),
            "Export all", "Discard");
        if (answer == ContentDialogResult.Primary) await RunAsync(() => ExportAsync(true));
        return !dirty || answer == ContentDialogResult.Secondary;
    }
}
