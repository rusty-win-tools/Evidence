using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Input;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly ListView documents = List("Imported documents");
    private readonly ListView results = List("Search results by document");
    private readonly ListView reviews = List("Review snapshots");
    private readonly TextBlock fileInfo = Caption("No documents yet");
    private readonly TextBlock pathLabel = Text("");
    private readonly TextBlock issues = Text("");
    private readonly Border gapDetails = new() { Visibility = Visibility.Collapsed };
    private readonly Border documentView = new() { Visibility = Visibility.Collapsed };
    private readonly Border documentEmpty = RustyUi.Empty("\uE8A5", "Inspect searchable text",
        "Add files or drop PDFs and plain text documents here. Evidence reads the text layer locally, without OCR or an external viewer.");
    private readonly TextBlock pageLabel = Caption("");
    private readonly TextBlock pageText = Text("");
    private readonly TextBox pageNumber = new() { Width = 62, MaxLength = 4 };
    private readonly TextBox sectionNumber = new() { Width = 62, MaxLength = 4 };
    private readonly TextBox findingNumber = new() { Width = 62, MaxLength = 3 };
    private readonly List<Action> updateSteps = [];
    private readonly Button returnButton = new() { Visibility = Visibility.Collapsed };
    private readonly ScrollViewer reader = new();
    private readonly TextBox query = new() { PlaceholderText = "Search whole words  ·  Use | for alternatives", MaxLength = 256 };
    private readonly ComboBox mode = Choice("Match mode", "All within 30 words", "Adjacent words");
    private readonly ComboBox scope = Choice("Filter results", "All documents", "Matches", "Gaps");
    private readonly TextBlock active = Hint("");
    private readonly Border searchView = new() { Visibility = Visibility.Collapsed };
    private readonly Border searchEmpty = RustyUi.Empty("\uE721", "Search within each page",
        "Enter whole words or alternatives separated by |. Missing evidence is not proof of absence.");
    private readonly Button captureSearch = new() { Content = "Add all to review", IsEnabled = false };
    private readonly Button capturePair = new() { Content = "Add pair to review", IsEnabled = false };
    private readonly StackPanel selection = new() { Spacing = 10 };
    private readonly ComboBox left = Choice("Document A");
    private readonly ComboBox right = Choice("Document B");
    private readonly TextBlock compareTitle = Heading("");
    private readonly Border compareEmpty = RustyUi.Empty("\uE8C9", "Compare two sources",
        "Add two or more documents, run a search and choose a passage in each document.");
    private readonly Border compareView = new() { Visibility = Visibility.Collapsed };
    private readonly TextBlock delta = Text("");
    private readonly TextBlock words = Text("");
    private readonly StackPanel sideA = new() { Spacing = 10 };
    private readonly StackPanel sideB = new() { Spacing = 10 };
    private readonly TextBlock reviewTitle = Heading("");
    private readonly Border reviewEmpty = RustyUi.Empty("\uE8A5", "No snapshots yet",
        "Use Add all to review in Search, or Add pair to review in Compare. Snapshots keep their citations even when you remove source documents.");
    private readonly Border reviewView = new() { Visibility = Visibility.Collapsed };
    private readonly TextBlock reviewState = Hint("No snapshots");
    private readonly TextBlock comparisonNote = Text("");
    private readonly Panel reviewActions = RustyUi.Toolbar();
    private readonly TextBlock finding = Text("");
    private readonly TextBlock position = Caption("");
    private readonly TextBox note = new()
    {
        Header = "Reviewer note", PlaceholderText = "Record context, limitations or follow-up…", AcceptsReturn = true,
        TextWrapping = TextWrapping.Wrap, Height = 110, VerticalContentAlignment = VerticalAlignment.Top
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

    private static TextBlock Hint(string text)
    {
        var hint = Caption(text);
        hint.TextWrapping = TextWrapping.Wrap;
        hint.TextTrimming = TextTrimming.None;
        return hint;
    }

    private static Border Prompt(string glyph, string title, string detail)
    {
        var prompt = RustyUi.Empty(glyph, title, detail);
        prompt.Style = StyleFor("Inset");
        return prompt;
    }

    private static ListView List(string name)
    {
        var list = new ListView { ItemContainerStyle = StyleFor("ResultItem") };
        AutomationProperties.SetName(list, name);
        return list;
    }

    private static ComboBox Choice(string label, params string[] options)
    {
        var combo = new ComboBox { PlaceholderText = label, MinWidth = 0, HorizontalAlignment = HorizontalAlignment.Stretch };
        AutomationProperties.SetName(combo, label);
        foreach (var option in options) combo.Items.Add(option);
        if (options.Length > 0) combo.SelectedIndex = 0;
        return combo;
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

    private static ScrollViewer Split(FrameworkElement list, FrameworkElement content, double minimum = 350)
    {
        const double split = 665;
        var index = Card(list);
        index.Padding = new Thickness(12);
        var detail = Card(content);
        var scroll = new ScrollViewer { Content = RustyUi.Pair(index, detail, split, .55) };
        scroll.SizeChanged += (_, e) =>
        {
            detail.Height = Math.Max(minimum, e.NewSize.Height);
            index.Height = e.NewSize.Width < split ? 240 : detail.Height;
        };
        return scroll;
    }

    private static Grid CountRow(FrameworkElement label, string count, bool header = false) =>
        RustyUi.Cells((label, 3.3), (RustyUi.Cell(count, numeric: true, muted: header), 1));

    private static Border CountHeader(string label, string count)
    {
        var header = RustyUi.Inset(CountRow(Caption(label), count, header: true));
        header.Padding = new Thickness(12, 7, 14, 7);
        return header;
    }

    private static ListViewItem ListEntry(int id, string title, string info, string? tooltip = null, string? count = null)
    {
        var main = RustyUi.Cell(title);
        main.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
        main.TextWrapping = TextWrapping.Wrap;
        main.MaxLines = 2;
        var description = RustyUi.Cell(info, muted: true);
        description.TextWrapping = TextWrapping.Wrap;
        description.MaxLines = 3;
        var item = new ListViewItem
        {
            Tag = id, Content = new StackPanel { Spacing = 4, Children =
            {
                count == null ? main : CountRow(main, count), description
            } }
        };
        AutomationProperties.SetName(item, $"{title}, {info}");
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
        AutomationProperties.SetName(reader, "Document reader");
        AutomationProperties.SetName(selectedScroll, "Selected evidence and citation");
        AutomationProperties.SetName(findingScroll, "Snapshot details");
        ScrollViewer.SetVerticalScrollBarVisibility(note, ScrollBarVisibility.Auto);
        pageText.MaxWidth = 850;
        pageText.FontSize = 16;
        pageText.LineHeight = 24;
        reader.Content = pageText;
        returnButton.Click += (_, _) => CloseReader();
        var fileActions = RustyUi.Toolbar(Command("Remove", RemoveAsync), Command("Clear", ClearAsync));
        var filesPane = Layout(1, fileInfo, documents, fileActions);
        var navigation = Step("Page", pageNumber, () => page, () => pages, target => PageAsync(target), persistent: true);
        var section = Step("Section", sectionNumber, () => chunk, () => chunks, target => PageAsync(page, target), persistent: true);
        gapDetails.Style = StyleFor("Inset");
        gapDetails.Child = new ScrollViewer { Content = issues, MaxHeight = 72 };
        pathLabel.FontSize = 14;
        var information = new StackPanel { Spacing = 7, Children =
        {
            new ScrollViewer { Content = pathLabel, MaxHeight = 50 }, gapDetails,
            RustyUi.Toolbar(navigation, section), pageLabel
        } };
        documentView.Child = Split(filesPane, Layout(1, information, reader), 404);
        var preview = new Grid { Children = { documentView, documentEmpty } };
        AddPage("Documents", "\uE8B7", Layout(1, importProgress, preview), LoadModeAsync,
            RustyUi.Toolbar(returnButton, ActionButton("Search", GoSearchAsync), Command("Add files", ImportAsync, true)));
        documents.SelectionChanged += async (_, _) =>
        {
            if (!busy && documents.SelectedItem is ListViewItem { Tag: int id })
                await GuardAsync(() => RunAsync(() => DocumentAsync(id)));
        };

        selectedScroll.Content = selection;
        active.MaxLines = 2;
        active.TextTrimming = TextTrimming.CharacterEllipsis;
        results.Header = CountHeader("Document", "Hits");
        searchView.Child = Split(Layout(1, scope, results), selectedScroll);
        var searchBody = new Grid { Children = { searchView, searchEmpty } };
        var searchBar = RustyUi.Pair(mode, Row(new FontIcon { Glyph = "\uE721", FontSize = 15 },
            query, Command("Find", SearchAsync, true)), 560, .43);
        capturePair.Style = StyleFor("AccentButtonStyle");
        captureSearch.Click += async (_, _) => await GuardAsync(() => RunAsync(() => CaptureAsync(false)));
        capturePair.Click += async (_, _) => await GuardAsync(() => RunAsync(() => CaptureAsync(true)));
        DescribeSearch();
        AddPage("Search", "\uE721", Layout(3, searchBar, active, searchProgress, searchBody),
            commands: RustyUi.Toolbar(ActionButton("Compare", () => { GoTo(2); return Task.CompletedTask; }), captureSearch));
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

        compareTitle.TextWrapping = TextWrapping.Wrap;
        compareTitle.MaxLines = 2;
        var wording = new Expander
        {
            Header = "Words found on just one side", HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch, Content = words
        };
        var summary = Card(Layout(-1, Hint("Literal dates and quantities in the selected excerpts. Check wording and exceptions."), delta, wording));
        var comparison = new StackPanel { Spacing = 12, Children =
        {
            compareTitle, RustyUi.Pair(left, right, 635), summary, RustyUi.Pair(Card(sideA), Card(sideB), 635)
        } };
        compareView.Child = comparison;
        AddPage("Compare", "\uE8C9", new ScrollViewer { Content = new Grid { Children = { compareView, compareEmpty } } },
            commands: RustyUi.Toolbar(ActionButton("Search", GoSearchAsync), capturePair));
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

        reviews.Header = CountHeader("Snapshot", "Files");
        reviewTitle.TextWrapping = TextWrapping.Wrap;
        reviewTitle.MaxLines = 2;
        findingScroll.Content = new StackPanel { Spacing = 12, Children = { comparisonNote, finding } };
        var navigate = Step("File", findingNumber, () => item, () => findings, FindingAsync, persistent: true);
        var tools = RustyUi.Toolbar(Command("Copy snapshot", () => ExportAsync(false, true)),
            Command("Export snapshot", () => ExportAsync(true, true)), Command("Remove snapshot", DeleteAsync));
        var snapshot = Layout(2, reviewTitle, RustyUi.Toolbar(navigate, position), RustyUi.Inset(findingScroll), note, tools);
        reviewView.Child = Split(Layout(0, reviews, reviewState), snapshot, 450);
        reviewView.SizeChanged += (_, e) => note.Height = Math.Clamp(e.NewSize.Height * .24, 96, 190);
        reviewActions.Children.Add(Command("Copy all", () => ExportAsync(false)));
        reviewActions.Children.Add(Command("Export all", () => ExportAsync(true), true));
        reviewActions.Visibility = Visibility.Collapsed;
        var reviewBody = new Grid { Children = { reviewView, reviewEmpty } };
        AddPage("Review", "\uE8A5", Layout(1, Hint("Snapshots contain full paths, excerpts and notes. Export before closing to keep them."), reviewBody),
            commands: RustyUi.Toolbar(Command("Undo / redo", HistoryAsync), reviewActions));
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
        capturePair.IsEnabled = captureSearch.IsEnabled = false;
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
            left.IsEnabled = right.IsEnabled = scope.IsEnabled = activeQuery != null;
            mode.IsEnabled = modeLoaded;
            reviews.IsEnabled = documents.IsEnabled = results.IsEnabled = true;
            foreach (var update in updateSteps) update();
            UpdateCapture();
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
        searchView.Visibility = Visibility.Collapsed;
        searchEmpty.Visibility = Visibility.Visible;
        left.Items.Clear();
        right.Items.Clear();
        sideA.Children.Clear();
        sideB.Children.Clear();
        delta.Text = words.Text = "";
        compareView.Visibility = Visibility.Collapsed;
        compareEmpty.Visibility = Visibility.Visible;
        foreach (var f in files.EnumerateArray())
        {
            int id = f.GetProperty("id").GetInt32();
            var label = $"{id + 1}.  {f.GetProperty("name")}";
            documents.Items.Add(ListEntry(id, label, f.GetProperty("coverage").ToString(), f.GetProperty("path").ToString()));
            left.Items.Add("A  ·  " + label);
            right.Items.Add("B  ·  " + label);
        }
        fileInfo.Text = $"{documents.Items.Count:N0} {(documents.Items.Count == 1 ? "document" : "documents")}  ·  In memory";
        DescribeSearch();
        documentView.Visibility = ShowIf(documents.Items.Count > 0);
        documentEmpty.Visibility = ShowIf(documents.Items.Count == 0);
        if (documents.Items.Count > 0) await DocumentAsync(Math.Min(first, documents.Items.Count - 1));
        else
        {
            document = null;
            pages = chunks = 0;
            pathLabel.Text = "";
            pageText.Inlines.Clear();
            pageText.TextHighlighters.Clear();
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
        page = chunk = chunks = 0;
        pathLabel.Text = doc.GetProperty("path").ToString();
        issues.Text = doc.GetProperty("gaps").ToString();
        gapDetails.Visibility = ShowIf(issues.Text.Length > 0);
        pageText.Inlines.Clear();
        pageText.TextHighlighters.Clear();
        pageLabel.Text = "";
        if (pages > 0) await PageAsync(0, 0, context);
        else
        {
            pageNumber.Text = sectionNumber.Text = "";
            pageLabel.Text = "No pages available for inspection.";
            ToolTipService.SetToolTip(pageLabel, null);
        }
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
        block.TextHighlighters.Clear();
        var highlights = new TextHighlighter();
        int position = 0;
        foreach (var segment in segments.EnumerateArray())
        {
            var run = new Run { Text = segment.GetProperty("text").ToString() };
            if (segment.GetProperty("match").GetBoolean())
            {
                match ??= run;
                run.FontWeight = Microsoft.UI.Text.FontWeights.Bold;
                highlights.Ranges.Add(new TextRange { StartIndex = position, Length = run.Text.Length });
                run.TextDecorations = Windows.UI.Text.TextDecorations.Underline;
            }
            block.Inlines.Add(run);
            position += run.Text.Length;
        }
        if (match != null) block.TextHighlighters.Add(highlights);
        return match;
    }

    private void UpdateCapture()
    {
        captureSearch.IsEnabled = !busy && activeQuery != null && !EditedQuery;
        capturePair.IsEnabled = captureSearch.IsEnabled && left.SelectedIndex >= 0 && right.SelectedIndex >= 0 &&
            left.SelectedIndex != right.SelectedIndex;
    }

    private void DescribeSearch()
    {
        UpdateCapture();
        if (activeQuery == null)
        {
            active.Text = documents.Items.Count == 0 ? "Add files in Documents before searching." : "A search never crosses a page boundary.";
            ToolTipService.SetToolTip(active, null);
            return;
        }
        int count = files.EnumerateArray().Count(f => f.GetProperty("hits").GetInt32() > 0);
        active.Text = EditedQuery ? "Edits not applied. Showing: " + activeQuery : $"{count} of {files.GetArrayLength()} files matched  ·  Choose one excerpt per file";
        compareTitle.Text = EditedQuery ? "Previous search: " + activeQuery : activeQuery;
        ToolTipService.SetToolTip(active, active.Text);
        ToolTipService.SetToolTip(compareTitle, compareTitle.Text);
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
        finally { DescribeSearch(); }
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
        searchView.Visibility = Visibility.Visible;
        searchEmpty.Visibility = Visibility.Collapsed;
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
            string count = f.GetProperty("count").ToString();
            string info = gap ? f.GetProperty("status").ToString() : f.GetProperty("coverage").ToString();
            if (gap && has) info += $"  ·  {f.GetProperty("coverage")}";
            var row = ListEntry(id, $"{id + 1}.  {f.GetProperty("name")}", info, f.GetProperty("path").ToString(), count);
            AutomationProperties.SetName(row, $"{f.GetProperty("name")}, {count} matches, {info}");
            results.Items.Add(row);
            if (id == match) results.SelectedItem = row;
        }
        if (results.SelectedIndex < 0 && results.Items.Count > 0) results.SelectedIndex = 0;
        if (results.SelectedItem is ListViewItem { Tag: int selected } chosen)
        {
            results.ScrollIntoView(chosen);
            await SelectAsync(selected);
        }
        else
        {
            selection.Children.Clear();
            selection.Children.Add(Prompt("\uE71C", "No documents in this filter", "Choose All documents to inspect each source, or run a different search."));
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
        double offset = selectedScroll.VerticalOffset;
        await CallAsync(new { op = "select", id, selected, wider, insufficient });
        files = (await CallAsync(new { op = "list" })).GetProperty("documents");
        await ResultsAsync();
        if (selected == null && match == id)
        {
            selectedScroll.UpdateLayout();
            selectedScroll.ChangeView(null, offset, null, true);
        }
        await CompareAsync();
    }

    private void ShowExcerpt(StackPanel panel, int id, JsonElement detail, string? side = null)
    {
        panel.Children.Clear();
        var label = Heading((side == null ? "" : $"{side}  ·  ") + detail.GetProperty("name"));
        label.TextWrapping = TextWrapping.Wrap;
        label.MaxLines = 2;
        ToolTipService.SetToolTip(label, label.Text);
        panel.Children.Add(label);
        var path = RustyUi.Cell(detail.GetProperty("path").ToString(), muted: true);
        path.IsTextSelectionEnabled = true;
        path.TextWrapping = TextWrapping.Wrap;
        path.MaxLines = 2;
        panel.Children.Add(path);
        panel.Children.Add(Text(detail.GetProperty("status").ToString()));
        if (detail.GetProperty("gaps").ToString() is { Length: > 0 } gaps)
            panel.Children.Add(new ScrollViewer { MaxHeight = 90, Content = Text(gaps) });
        int count = detail.GetProperty("hits").GetInt32();
        if (count > 0)
        {
            int at = detail.GetProperty("selected").GetInt32();
            if (count > 1)
            {
                var number = new TextBox { Text = (at + 1).ToString(), Width = 66, MaxLength = 4 };
                panel.Children.Add(RustyUi.Toolbar(Step("Match", number, () => at, () => count, n => AdjustAsync(id, n)),
                    Command("Jump to a match", () => MatchesAsync(id))));
            }
            if (detail.GetProperty("truncated").GetBoolean())
                panel.Children.Add(Hint("Only the first 1,000 matches are available. Narrow your query to see other results."));
            var location = Hint($"{detail.GetProperty("location")}  ·  Match {at + 1} of {detail.GetProperty("count")}");
            var text = Text("");
            Highlight(text, detail.GetProperty("segments"));
            panel.Children.Add(RustyUi.Inset(new StackPanel { Spacing = 7, Children = { location, text } }));
            panel.Children.Add(new StackPanel { Spacing = 4, Children =
            {
                Caption("Detected dates and quantities"), Text(detail.GetProperty("values").ToString())
            } });
            var wide = new CheckBox { Content = "Include surrounding text", IsChecked = detail.GetProperty("wider").GetBoolean() };
            var reject = new CheckBox { Content = "Mark as insufficient evidence", IsChecked = detail.GetProperty("insufficient").GetBoolean() };
            ToolTipService.SetToolTip(reject, "Exclude this passage from differences. Choosing another match clears the mark.");
            wide.Click += async (_, _) => await GuardAsync(() => RunAsync(() => AdjustAsync(id, wider: wide.IsChecked == true)));
            reject.Click += async (_, _) => await GuardAsync(() => RunAsync(() => AdjustAsync(id, insufficient: reject.IsChecked == true)));
            panel.Children.Add(RustyUi.Toolbar(wide, reject));
        }
        else panel.Children.Add(Hint("Missing evidence is not proof of absence. Check the source and any extraction gaps."));
        panel.Children.Add(RustyUi.Toolbar(Command("Read in context", async () =>
        {
            int origin = hostIndex;
            GoTo(0);
            await DocumentAsync(id, count > 0);
            readerOrigin = origin;
            returnButton.Content = origin == 2 ? "Back to compare" : "Back to results";
            returnButton.Visibility = Visibility.Visible;
            reader.StartBringIntoView();
        }), Command("Copy citation", () => CopyCitationAsync(id))));
    }

    private async Task CompareAsync()
    {
        if (activeQuery == null || left.SelectedIndex < 0 || right.SelectedIndex < 0) return;
        var pair = await CallAsync(new { op = "compare", left = left.SelectedIndex, right = right.SelectedIndex });
        compareView.Visibility = Visibility.Visible;
        compareEmpty.Visibility = Visibility.Collapsed;
        DescribeSearch();
        delta.Text = pair.GetProperty("delta").ToString();
        words.Text = pair.GetProperty("wording").GetString() ?? "Two supported excerpts are required.";
        ShowExcerpt(sideA, left.SelectedIndex, pair.GetProperty("left"), "A");
        ShowExcerpt(sideB, right.SelectedIndex, pair.GetProperty("right"), "B");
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
            string title = row.GetProperty("title").ToString();
            string count = row.GetProperty("count").ToString();
            var snapshot = ListEntry(row.GetProperty("id").GetInt32(), title, kind, count: count);
            AutomationProperties.SetName(snapshot, $"{kind}: {title}, {count} files");
            reviews.Items.Add(snapshot);
        }
        reviewView.Visibility = reviewActions.Visibility = ShowIf(reviews.Items.Count > 0);
        reviewEmpty.Visibility = ShowIf(reviews.Items.Count == 0);
        if (reviews.Items.Count == 0)
        {
            entry = null;
            findings = 0;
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
        ToolTipService.SetToolTip(reviewTitle, reviewTitle.Text);
        string? summary = result.GetProperty("comparison").GetString();
        comparisonNote.Visibility = ShowIf(summary != null);
        comparisonNote.Text = summary ?? "";
        finding.Text = result.GetProperty("finding").ToString();
        position.Text = $"Snapshot {entry.Value + 1} of {reviews.Items.Count}  ·  File {index + 1} of {findings}";
        position.Margin = new Thickness(0, findings > 1 ? 8 : 0, 0, 0);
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
