using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly ListView documents = List("Imported documents");
    private readonly ListView results = List("Search results by document");
    private readonly ListView reviews = List("Review snapshots");
    private readonly TextBlock fileInfo = Caption("No documents yet");
    private readonly TextBlock pathLabel = Text("Add PDFs or plain text documents to inspect the extracted text. No OCR or external viewer is used.");
    private readonly TextBlock issues = Text("");
    private readonly TextBlock pageLabel = Caption("");
    private readonly TextBlock pageText = Text("");
    private readonly TextBox pageNumber = new() { Width = 62, MaxLength = 4 };
    private readonly TextBox sectionNumber = new() { Width = 62, MaxLength = 4 };
    private readonly TextBox findingNumber = new() { Width = 62, MaxLength = 3 };
    private readonly Button returnButton = new() { Visibility = Visibility.Collapsed };
    private readonly ScrollViewer reader = new();
    private readonly TextBox query = new() { PlaceholderText = "Search whole words  ·  Use | for alternatives", MaxLength = 256 };
    private readonly ComboBox mode = Choice("Match mode", "All within 30 words", "Adjacent words");
    private readonly ComboBox scope = Choice("Filter results", "All documents", "Matches", "Gaps");
    private readonly TextBlock active = Caption("A search never crosses a page boundary.");
    private readonly StackPanel selection = new() { Spacing = 10 };
    private readonly ComboBox left = Choice("Document A");
    private readonly ComboBox right = Choice("Document B");
    private readonly TextBlock compareTitle = Heading("Add two documents and run a search.");
    private readonly TextBlock delta = Text("");
    private readonly TextBlock words = Text("");
    private readonly StackPanel sideA = new() { Spacing = 10 };
    private readonly StackPanel sideB = new() { Spacing = 10 };
    private readonly TextBlock reviewTitle = Heading("Add a search or comparison to Review.");
    private readonly TextBlock finding = Text("");
    private readonly TextBlock position = Caption("");
    private readonly TextBox note = new()
    {
        Header = "Reviewer note", PlaceholderText = "Record context, limitations or follow-up…", AcceptsReturn = true,
        TextWrapping = TextWrapping.Wrap, Height = 100, VerticalContentAlignment = VerticalAlignment.Top
    };
    private readonly StackPanel importProgress = new() { Visibility = Visibility.Collapsed, Spacing = 6 };
    private readonly StackPanel searchProgress = new() { Visibility = Visibility.Collapsed, Spacing = 6 };
    private readonly ScrollViewer selectedScroll = new();
    private readonly ScrollViewer findingScroll = new();
    private JsonElement files;
    private int? document, match, entry, readerOrigin;
    private int page, pages, chunk, chunks, item, findings;
    private bool busy, binding, noteChanged, dirty, cancelRequested, modeLoaded;
    private string? activeQuery;
    private string? executed;
    private bool phrase;
    private bool EditedQuery => executed != query.Text.Trim() || phrase != (mode.SelectedIndex == 1);

    private static TextBlock Text(string text) => new()
    {
        Text = text, IsTextSelectionEnabled = true, TextWrapping = TextWrapping.Wrap, FontSize = 15, LineHeight = 22
    };

    private static ListView List(string name)
    {
        var list = new ListView();
        AutomationProperties.SetName(list, name);
        return list;
    }

    private static ComboBox Choice(string label, params string[] options)
    {
        var combo = new ComboBox { PlaceholderText = label, HorizontalAlignment = HorizontalAlignment.Stretch };
        AutomationProperties.SetName(combo, label);
        foreach (var option in options) combo.Items.Add(option);
        if (options.Length > 0) combo.SelectedIndex = 0;
        return combo;
    }

    private static StackPanel Bar(params FrameworkElement[] controls)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 6 };
        foreach (var control in controls) row.Children.Add(control);
        return row;
    }

    private static Grid Layout(int fill, params FrameworkElement[] controls)
    {
        var grid = new Grid { RowSpacing = 9 };
        for (int i = 0; i < controls.Length; i++)
        {
            grid.RowDefinitions.Add(new RowDefinition { Height = i == fill ? new GridLength(1, GridUnitType.Star) : GridLength.Auto });
            Grid.SetRow(controls[i], i);
            grid.Children.Add(controls[i]);
        }
        return grid;
    }

    private static Grid Pair(FrameworkElement a, FrameworkElement b, bool equal = false)
    {
        var grid = new Grid { ColumnSpacing = 12 };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star), MinWidth = 228 });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(equal ? 1 : 2, GridUnitType.Star) });
        Grid.SetColumn(b, 1);
        grid.Children.Add(a);
        grid.Children.Add(b);
        return grid;
    }

    private static ListViewItem ListEntry(int id, string title, string info, string? tooltip = null)
    {
        var main = Label(title);
        main.TextWrapping = TextWrapping.Wrap;
        main.MaxLines = 2;
        var item = new ListViewItem
        {
            Tag = id, Content = Layout(-1, main, Caption(info)), Padding = new Thickness(8, 10, 8, 10),
            HorizontalContentAlignment = HorizontalAlignment.Stretch
        };
        if (tooltip != null) ToolTipService.SetToolTip(item, tooltip);
        return item;
    }

    private Button Command(string label, Func<Task> action, bool primary = false) =>
        ActionButton(label, () => RunAsync(action), primary);

    private void BuildPages()
    {
        ReceivePathsAsync = ReviewPathsAsync;
        EnableFileDrop();
        AutomationProperties.SetName(query, "Search terms");
        AutomationProperties.SetName(pageText, "Extracted text");
        ScrollViewer.SetVerticalScrollBarVisibility(note, ScrollBarVisibility.Auto);
        reader.Content = pageText;
        returnButton.Click += (_, _) => CloseReader();
        var filesPane = Card(Layout(1, fileInfo, documents, Bar(Command("Remove", RemoveAsync), Command("Clear", ClearAsync))));
        var navigation = Step("Page", pageNumber, () => page, () => pages, target => PageAsync(target));
        var section = Step("Section", sectionNumber, () => chunk, () => chunks, target => PageAsync(page, target));
        var preview = Card(Layout(4, new ScrollViewer { Content = pathLabel, MaxHeight = 54 },
            new ScrollViewer { Content = issues, MaxHeight = 78 }, navigation, pageLabel, reader, section));
        AddPage("Documents", "\uE8B7", Layout(1, importProgress, Pair(filesPane, preview)), LoadModeAsync,
            Bar(returnButton, ActionButton("Search", GoSearchAsync), Command("Add files", ImportAsync, true)));
        documents.SelectionChanged += async (_, _) =>
        {
            if (!busy && documents.SelectedItem is ListViewItem { Tag: int id })
                await GuardAsync(() => RunAsync(() => DocumentAsync(id)));
        };

        selectedScroll.Content = selection;
        selection.Children.Add(Text("Select a document after searching. Missing evidence is not proof of absence."));
        var searchBody = Pair(Card(Layout(1, scope, results)), Card(selectedScroll));
        var searchBar = Row(mode, query, Command("Find", SearchAsync, true));
        AddPage("Search", "\uE721", Layout(3, searchBar, active, searchProgress, searchBody),
            commands: Bar(ActionButton("Compare", () => { GoTo(2); return Task.CompletedTask; }),
                Command("Add all to review", () => CaptureAsync(false))));
        query.TextChanging += (_, _) => DescribeSearch();
        mode.SelectionChanged += async (_, _) =>
        {
            DescribeSearch();
            if (!binding && modeLoaded) await GuardAsync(async () =>
                await CallAsync(new { op = "mode", phrase = mode.SelectedIndex == 1 }));
        };
        query.KeyDown += async (_, e) =>
        {
            if (e.Key == VirtualKey.Enter) { e.Handled = true; await GuardAsync(() => RunAsync(SearchAsync)); }
        };
        scope.SelectionChanged += async (_, _) =>
        {
            if (!binding && activeQuery != null) await GuardAsync(() => RunAsync(ResultsAsync));
        };
        results.SelectionChanged += async (_, _) =>
        {
            if (!busy && results.SelectedItem is ListViewItem { Tag: int id })
                await GuardAsync(() => RunAsync(() => SelectAsync(id)));
        };

        compareTitle.TextTrimming = TextTrimming.CharacterEllipsis;
        var summary = Layout(-1, Caption("Literal dates and quantities in selected excerpts. Check wording and exceptions."), delta,
            new Expander { Header = "Words found on just one side", HorizontalAlignment = HorizontalAlignment.Stretch, Content = words });
        var comparison = Layout(-1, Card(summary), Pair(Card(sideA), Card(sideB), true));
        AddPage("Compare", "\uE8C9", Layout(2, compareTitle, Pair(left, right, true), new ScrollViewer { Content = comparison }),
            commands: Bar(ActionButton("Search", GoSearchAsync), Command("Add pair to review", () => CaptureAsync(true), true)));
        foreach (var picker in new[] { left, right })
            picker.SelectionChanged += async (_, _) =>
            {
                if (binding || activeQuery == null) return;
                await GuardAsync(() => RunAsync(async () =>
                {
                    if (left.SelectedIndex == right.SelectedIndex && left.Items.Count > 1)
                    {
                        binding = true;
                        var other = picker == left ? right : left;
                        other.SelectedIndex = picker.SelectedIndex == 0 ? 1 : 0;
                        binding = false;
                    }
                    await CompareAsync();
                }));
            };

        findingScroll.Content = finding;
        var reviewBody = Layout(1, reviewTitle, findingScroll, position,
            Step("File", findingNumber, () => item, () => findings, FindingAsync), note);
        var reviewList = Layout(0, reviews, Command("Copy snapshot", () => ExportAsync(false, true)),
            Command("Export snapshot", () => ExportAsync(true, true)), Command("Remove snapshot", DeleteAsync));
        AddPage("Review", "\uE8A5", Layout(1, Caption("Snapshots contain full paths, excerpts and notes. Export before closing to keep them."),
            Pair(Card(reviewList), Card(reviewBody))), commands: Bar(Command("Undo / redo", HistoryAsync), Command("Copy all", () => ExportAsync(false)),
                Command("Export all", () => ExportAsync(true), true)));
        note.IsReadOnly = true;
        note.TextChanging += (_, _) =>
        {
            if (!binding && entry != null) { noteChanged = dirty = true; UpdateTitle(); }
        };
        reviews.SelectionChanged += async (_, _) =>
        {
            if (!busy && reviews.SelectedItem is ListViewItem { Tag: int id })
                await GuardAsync(() => RunAsync(() => ShowEntryAsync(id)));
        };
        void Shortcut(VirtualKey key, Func<Task> command)
        {
            var accelerator = new KeyboardAccelerator { Key = key, Modifiers = VirtualKeyModifiers.Control };
            accelerator.Invoked += async (_, e) =>
            {
                if (hostDialog || busy || hostCheckingClose) return;
                e.Handled = true;
                await GuardAsync(() => RunAsync(command));
            };
            Root.KeyboardAccelerators.Add(accelerator);
        }
        Shortcut(VirtualKey.O, ImportAsync);
        Shortcut(VirtualKey.F, GoSearchAsync);
        Shortcut(VirtualKey.S, () => ExportAsync(true));
        var escape = new KeyboardAccelerator { Key = VirtualKey.Escape };
        escape.Invoked += (_, e) =>
        {
            if (hostDialog || hostCheckingClose) return;
            if (busy && (importProgress.Visibility == Visibility.Visible || searchProgress.Visibility == Visibility.Visible))
            {
                e.Handled = true;
                cancelRequested = true;
            }
            else if (!busy && hostIndex == 0 && readerOrigin != null) { e.Handled = true; CloseReader(); }
        };
        Root.KeyboardAccelerators.Add(escape);
        CanClosePreviewAsync = CanLeaveAsync;
    }

    private Task GoSearchAsync()
    {
        GoTo(1);
        query.Focus(FocusState.Programmatic);
        query.SelectAll();
        return Task.CompletedTask;
    }

    private async Task RunAsync(Func<Task> action)
    {
        if (busy || hostDialog) return;
        busy = true;
        note.IsReadOnly = query.IsReadOnly = true;
        pageNumber.IsReadOnly = sectionNumber.IsReadOnly = findingNumber.IsReadOnly = true;
        left.IsEnabled = right.IsEnabled = mode.IsEnabled = scope.IsEnabled = false;
        reviews.IsEnabled = documents.IsEnabled = results.IsEnabled = false;
        try
        {
            if (noteChanged)
            {
                await CallAsync(new { op = "note", id = entry, text = note.Text });
                noteChanged = false;
            }
            await action();
        }
        finally
        {
            busy = false;
            note.IsReadOnly = entry == null;
            query.IsReadOnly = false;
            pageNumber.IsReadOnly = sectionNumber.IsReadOnly = findingNumber.IsReadOnly = false;
            left.IsEnabled = right.IsEnabled = scope.IsEnabled = true;
            mode.IsEnabled = modeLoaded;
            reviews.IsEnabled = documents.IsEnabled = results.IsEnabled = true;
            UpdateTitle();
        }
    }

    private async Task ImportAsync()
    {
        var picker = new Microsoft.Windows.Storage.Pickers.FileOpenPicker(AppWindow.Id);
        foreach (string ext in new[] { ".pdf", ".txt", ".text", ".md", ".markdown", ".csv", ".tsv", ".log" }) picker.FileTypeFilter.Add(ext);
        var input = await picker.PickMultipleFilesAsync();
        if (input == null || input.Count == 0) return;
        await ReviewFilesAsync(input.Select(file => file.Path).ToArray());
    }

    private async Task RemoveAsync()
    {
        if (document is not int id) throw new InvalidOperationException("Select a document.");
        if (!await ConfirmAsync("Remove from the workspace?", "The file on disk and existing review snapshots are kept. Search selections will reset.", "Remove")) return;
        var response = await CallAsync(new { op = "remove", id, confirmed = true });
        await SetDocumentsAsync(response, id);
    }

    private async Task SetDocumentsAsync(JsonElement response, int first)
    {
        files = response.GetProperty("documents");
        readerOrigin = null;
        returnButton.Visibility = Visibility.Collapsed;
        activeQuery = executed = null;
        match = null;
        documents.Items.Clear();
        results.Items.Clear();
        selection.Children.Clear();
        selection.Children.Add(Text("Sources changed. Run a search to update the results."));
        active.Text = "Search all imported files. Use | between alternatives.";
        left.Items.Clear();
        right.Items.Clear();
        sideA.Children.Clear();
        sideB.Children.Clear();
        delta.Text = words.Text = "";
        compareTitle.Text = "Add two documents and run a search.";
        foreach (var f in files.EnumerateArray())
        {
            int id = f.GetProperty("id").GetInt32();
            var label = $"{id + 1}.  {f.GetProperty("name")}";
            documents.Items.Add(ListEntry(id, label, f.GetProperty("coverage").ToString(), f.GetProperty("path").ToString()));
            left.Items.Add("A  ·  " + label);
            right.Items.Add("B  ·  " + label);
        }
        fileInfo.Text = $"{documents.Items.Count} documents  ·  In memory";
        if (documents.Items.Count > 0) await DocumentAsync(Math.Min(first, documents.Items.Count - 1));
        else
        {
            document = null;
            pages = chunks = 0;
            pathLabel.Text = "Add documents to begin.";
            pageText.Inlines.Clear();
            issues.Text = pageLabel.Text = pageNumber.Text = sectionNumber.Text = "";
        }
    }

    private async Task DocumentAsync(int id, bool context = false)
    {
        readerOrigin = null;
        returnButton.Visibility = Visibility.Collapsed;
        document = documents.SelectedIndex = id;
        documents.ScrollIntoView(documents.SelectedItem);
        var doc = files[id];
        pages = doc.GetProperty("pages").GetInt32();
        pathLabel.Text = doc.GetProperty("path").ToString();
        issues.Text = doc.GetProperty("gaps").ToString();
        pageText.Inlines.Clear();
        pageLabel.Text = "";
        if (pages > 0) await PageAsync(0, 0, context);
    }

    private async Task PageAsync(int target, int section = 0, bool context = false)
    {
        if (document == null || target < 0 || target >= pages || section < 0 || (section > 0 && section >= chunks)) return;
        var result = await CallAsync(new { op = "page", id = document, page = target, chunk = section, context });
        page = result.GetProperty("page").GetInt32();
        chunk = result.GetProperty("chunk").GetInt32();
        chunks = result.GetProperty("chunks").GetInt32();
        pageLabel.Text = $"Page {result.GetProperty("number")} / {pages}  ·  Section {chunk + 1} / {chunks}";
        if (result.GetProperty("lines").GetString() is string lines) pageLabel.Text += $"  ·  {lines}";
        ToolTipService.SetToolTip(pageLabel, pageLabel.Text);
        pageNumber.Text = (page + 1).ToString();
        sectionNumber.Text = (chunk + 1).ToString();
        var mark = Highlight(pageText, result.GetProperty("segments"));
        if (result.GetProperty("issue").GetString() is string reason) pageText.Inlines.Add(new Run { Text = "\n" + reason });
        double offset = 0;
        if (context && mark != null)
        {
            pageText.UpdateLayout();
            offset = Math.Max(0, mark.ContentStart.GetCharacterRect(LogicalDirection.Forward).Y - 32);
        }
        reader.ChangeView(null, offset, null, true);
    }

    private static Run? Highlight(TextBlock block, JsonElement segments)
    {
        Run? match = null;
        block.Inlines.Clear();
        foreach (var segment in segments.EnumerateArray())
        {
            var run = new Run { Text = segment.GetProperty("text").ToString() };
            if (segment.GetProperty("match").GetBoolean())
            {
                match ??= run;
                run.FontWeight = Microsoft.UI.Text.FontWeights.Bold;
                run.Foreground = (Brush)Application.Current.Resources["PreviewAccent"];
                run.TextDecorations = Windows.UI.Text.TextDecorations.Underline;
            }
            block.Inlines.Add(run);
        }
        return match;
    }

    private void DescribeSearch()
    {
        if (activeQuery == null) return;
        int count = files.EnumerateArray().Count(f => f.GetProperty("hits").GetInt32() > 0);
        active.Text = EditedQuery ? "Edits not applied. Showing: " + activeQuery : $"{count} of {files.GetArrayLength()} files matched  ·  Choose one excerpt per file";
    }

    private async Task SearchAsync()
    {
        active.Text = "Searching indexed words…";
        JsonElement result;
        try
        {
            result = await BackgroundAsync(new { op = "search", query = query.Text, phrase = mode.SelectedIndex == 1,
                background = true }, searchProgress);
            if (result.TryGetProperty("cancelled", out _)) return;
        }
        finally
        {
            if (activeQuery == null) active.Text = "Search local documents. Use | between alternatives.";
            else DescribeSearch();
        }
        files = result.GetProperty("documents");
        activeQuery = result.GetProperty("query").ToString();
        executed = query.Text.Trim();
        phrase = mode.SelectedIndex == 1;
        int[] hits = files.EnumerateArray().Where(f => f.GetProperty("hits").GetInt32() > 0)
            .Select(f => f.GetProperty("id").GetInt32()).Take(2).ToArray();
        match = hits.FirstOrDefault();
        binding = true;
        scope.SelectedIndex = 0;
        left.SelectedIndex = match.Value;
        right.SelectedIndex = hits.Length > 1 ? hits[1] : files.GetArrayLength() > 1 ? (match == 0 ? 1 : 0) : -1;
        binding = false;
        DescribeSearch();
        await ResultsAsync();
        await CompareAsync();
    }

    private async Task ResultsAsync()
    {
        results.Items.Clear();
        foreach (var f in files.EnumerateArray())
        {
            bool has = f.GetProperty("hits").GetInt32() > 0, gap = f.GetProperty("gap").GetBoolean();
            if ((scope.SelectedIndex == 1 && !has) || (scope.SelectedIndex == 2 && !gap)) continue;
            int id = f.GetProperty("id").GetInt32();
            string info = $"{f.GetProperty("count")} matches  ·  " + (gap ? f.GetProperty("status") : f.GetProperty("coverage"));
            var row = ListEntry(id, $"{id + 1}.  {f.GetProperty("name")}", info, f.GetProperty("path").ToString());
            results.Items.Add(row);
            if (id == match) results.SelectedItem = row;
        }
        if (results.SelectedIndex < 0 && results.Items.Count > 0) results.SelectedIndex = 0;
        if (results.SelectedItem is ListViewItem { Tag: int selected }) await SelectAsync(selected);
        else
        {
            selection.Children.Clear();
            selection.Children.Add(Text("No documents in this filter."));
        }
    }

    private async Task SelectAsync(int id)
    {
        var detail = await CallAsync(new { op = "select", id });
        match = id;
        ShowExcerpt(selection, id, detail);
        selectedScroll.ChangeView(null, 0, null, true);
    }

    private async Task AdjustAsync(int id, int? selected = null, bool? wider = null, bool? insufficient = null)
    {
        await CallAsync(new { op = "select", id, selected, wider, insufficient });
        files = (await CallAsync(new { op = "list" })).GetProperty("documents");
        await ResultsAsync();
        await CompareAsync();
    }

    private void ShowExcerpt(StackPanel panel, int id, JsonElement detail)
    {
        panel.Children.Clear();
        var label = Heading(detail.GetProperty("name").ToString());
        label.TextWrapping = TextWrapping.Wrap;
        panel.Children.Add(label);
        var path = Caption(detail.GetProperty("path").ToString());
        path.IsTextSelectionEnabled = true;
        path.TextWrapping = TextWrapping.Wrap;
        path.MaxLines = 2;
        ToolTipService.SetToolTip(path, path.Text);
        panel.Children.Add(path);
        panel.Children.Add(Text(detail.GetProperty("status").ToString()));
        if (detail.GetProperty("gaps").ToString() is { Length: > 0 } gaps) panel.Children.Add(Text(gaps));
        int count = detail.GetProperty("hits").GetInt32();
        if (count > 0)
        {
            int at = detail.GetProperty("selected").GetInt32();
            var number = new TextBox { Text = (at + 1).ToString(), Width = 60, MaxLength = 4 };
            panel.Children.Add(Step("Match", number, () => at, () => count, n => AdjustAsync(id, n)));
            if (count > 1) panel.Children.Add(Command("Jump to a match", () => MatchesAsync(id)));
            if (detail.GetProperty("truncated").GetBoolean())
                panel.Children.Add(Text("Only the first 1,000 matches are available. Narrow your query to see other results."));
            panel.Children.Add(Caption($"{detail.GetProperty("location")}  ·  Match {at + 1} of {detail.GetProperty("count")}"));
            var text = Text("");
            Highlight(text, detail.GetProperty("segments"));
            panel.Children.Add(text);
            panel.Children.Add(Text("Detected values: " + detail.GetProperty("values")));
            var wide = new CheckBox { Content = "Include surrounding text", IsChecked = detail.GetProperty("wider").GetBoolean() };
            var reject = new CheckBox { Content = "Mark as insufficient evidence", IsChecked = detail.GetProperty("insufficient").GetBoolean() };
            wide.Click += async (_, _) => await GuardAsync(() => RunAsync(() => AdjustAsync(id, wider: wide.IsChecked == true)));
            reject.Click += async (_, _) => await GuardAsync(() => RunAsync(() => AdjustAsync(id, insufficient: reject.IsChecked == true)));
            panel.Children.Add(wide);
            panel.Children.Add(reject);
        }
        panel.Children.Add(Bar(Command("Read in context", async () =>
        {
            int origin = hostIndex;
            GoTo(0);
            await DocumentAsync(id, count > 0);
            readerOrigin = origin;
            returnButton.Content = origin == 2 ? "Back to compare" : "Back to results";
            returnButton.Visibility = Visibility.Visible;
        }), Command("Copy citation", () => CopyCitationAsync(id))));
    }

    private async Task CompareAsync()
    {
        if (activeQuery == null || left.SelectedIndex < 0 || right.SelectedIndex < 0) return;
        var pair = await CallAsync(new { op = "compare", left = left.SelectedIndex, right = right.SelectedIndex });
        compareTitle.Text = activeQuery;
        delta.Text = pair.GetProperty("delta").ToString();
        words.Text = pair.GetProperty("wording").GetString() ?? "Two supported excerpts are required.";
        ShowExcerpt(sideA, left.SelectedIndex, pair.GetProperty("left"));
        ShowExcerpt(sideB, right.SelectedIndex, pair.GetProperty("right"));
    }

    private async Task CaptureAsync(bool pair)
    {
        if (activeQuery == null || EditedQuery) throw new InvalidOperationException("Run the current search before adding a snapshot.");
        if (pair && right.SelectedIndex < 0) throw new InvalidOperationException("Choose two documents first.");
        var response = await CallAsync(new { op = "capture", pair, left = left.SelectedIndex, right = right.SelectedIndex });
        dirty = true;
        await ReviewsAsync(response.GetProperty("id").GetInt32());
        Notify("Snapshot added to Review. Export to keep it.", InfoBarSeverity.Success);
    }

    private async Task ReviewsAsync(int preferred)
    {
        var rows = await CallAsync(new { op = "entries" });
        reviews.Items.Clear();
        foreach (var row in rows.EnumerateArray())
        {
            var kind = row.GetProperty("pair").GetBoolean() ? "Comparison" : "Search";
            reviews.Items.Add(ListEntry(row.GetProperty("id").GetInt32(), row.GetProperty("title").ToString(),
                $"{kind}  ·  {row.GetProperty("count")} files"));
        }
        if (reviews.Items.Count == 0)
        {
            entry = null;
            findings = 0;
            reviewTitle.Text = "Add a search or comparison to Review.";
            note.Text = finding.Text = position.Text = findingNumber.Text = "";
            return;
        }
        reviews.SelectedIndex = Math.Min(preferred, reviews.Items.Count - 1);
        reviews.ScrollIntoView(reviews.SelectedItem);
        await ShowEntryAsync(reviews.SelectedIndex);
    }

    private async Task ShowEntryAsync(int id)
    {
        entry = id;
        await FindingAsync(0);
    }

    private async Task FindingAsync(int index)
    {
        if (entry == null || index < 0 || (index != 0 && index >= findings)) return;
        var result = await CallAsync(new { op = "entry", id = entry, finding = index });
        item = index;
        findings = result.GetProperty("count").GetInt32();
        reviewTitle.Text = result.GetProperty("title").ToString();
        reviewTitle.TextTrimming = TextTrimming.CharacterEllipsis;
        string? summary = result.GetProperty("comparison").GetString();
        finding.Text = (summary == null ? "" : summary + "\n\n") + result.GetProperty("finding");
        position.Text = $"Snapshot {entry.Value + 1} of {reviews.Items.Count}  ·  File {index + 1} of {findings}";
        findingNumber.Text = (index + 1).ToString();
        binding = true;
        note.Text = result.GetProperty("note").ToString();
        binding = false;
        findingScroll.ChangeView(null, 0, null, true);
    }

    private async Task DeleteAsync()
    {
        if (entry is not int id) throw new InvalidOperationException("Choose a snapshot.");
        if (!await ConfirmAsync("Remove this snapshot?", "Its citations and reviewer note will be lost. Documents are kept.", "Remove")) return;
        var result = await CallAsync(new { op = "delete", id, confirmed = true });
        dirty = result.GetProperty("remaining").GetInt32() > 0;
        await ReviewsAsync(id);
    }

    private async Task ExportAsync(bool save, bool single = false)
    {
        if (reviews.Items.Count == 0) throw new InvalidOperationException("Add a snapshot to Review first.");
        if (single && entry == null) throw new InvalidOperationException("Choose a review snapshot.");
        int? id = single ? entry : null;
        if (save)
        {
            var picker = new Microsoft.Windows.Storage.Pickers.FileSavePicker(AppWindow.Id)
            {
                SuggestedFileName = single ? "Evidence snapshot" : "Evidence review", DefaultFileExtension = ".txt"
            };
            picker.FileTypeChoices.Add("New text file", new List<string> { ".txt" });
            if ((await picker.PickSaveFileAsync())?.Path is not string path) return;
            ValidateLocal([path]);
            await CallAsync(new { op = "export", path, id });
            if (!single || reviews.Items.Count == 1) dirty = false;
            Notify(single ? "Snapshot exported. Other snapshots are not included." : "Review exported to a new text file.", InfoBarSeverity.Success);
        }
        else
        {
            if (!await ConfirmAsync(single ? "Copy this snapshot?" : "Copy all snapshots?",
                "Full file paths, excerpts and notes may remain in clipboard history.", "Copy")) return;
            var result = await CallAsync(new { op = "copy", id, confirmed = true });
            var data = new DataPackage();
            data.SetText(result.GetProperty("text").ToString());
            Clipboard.SetContent(data);
            Notify("Copied. Export the review to keep it.");
        }
    }
}
