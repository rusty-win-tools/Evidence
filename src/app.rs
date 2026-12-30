use crate::{
    review::{self, Entry},
    search::{Hit, Matches, Mode, Query, Quote},
    source::{Budget, FORMATS, MAX_FILES, Source, file_name},
};
use pulse_ui::{
    self as p, Latest, Palette, Shell, eframe,
    egui::{self, Button, Color32, Context, Key, Label, Modifiers, RichText, ScrollArea, Ui},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const FILES: usize = 0;
const FIND: usize = 1;
const COMPARE: usize = 2;
const REVIEW: usize = 3;
const CHUNK: usize = 180;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Scope {
    All,
    Matches,
    Gaps,
}

struct Results {
    query: Query,
    by_file: Vec<Matches>,
    scope: Scope,
}

enum Event {
    Progress(String, f32),
    Imported(Vec<Arc<Source>>),
    Searched(Results),
    Saved(PathBuf),
    Error(String),
    Cancelled,
}

struct Job {
    events: Arc<Latest<Event>>,
    stop: Arc<AtomicBool>,
    saving: bool,
    label: String,
    progress: f32,
}

enum Confirm {
    Clear,
    RemoveFile,
    RemoveEntry,
    Close,
}

struct Reader {
    file: usize,
    page: usize,
    chunk: usize,
    hit: Option<Hit>,
}

pub struct Evidence {
    shell: Shell,
    page: usize,
    files: Vec<Arc<Source>>,
    selected: usize,
    pair: [usize; 2],
    input: String,
    mode: Mode,
    results: Option<Results>,
    entries: Vec<Entry>,
    entry: usize,
    finding: usize,
    dirty: bool,
    job: Option<Job>,
    reader: Option<Reader>,
    confirm: Option<Confirm>,
    closing: bool,
}

impl Evidence {
    pub fn new(_: &eframe::CreationContext<'_>, shell: Shell) -> Self {
        let mode = if std::fs::read(shell.dir.join("match-mode")).is_ok_and(|v| v == b"phrase") {
            Mode::Phrase
        } else {
            Mode::Nearby
        };
        Self {
            shell,
            page: FILES,
            files: Vec::new(),
            selected: 0,
            pair: [0, 1],
            input: String::new(),
            mode,
            results: None,
            entries: Vec::new(),
            entry: 0,
            finding: 0,
            dirty: false,
            job: None,
            reader: None,
            confirm: None,
            closing: false,
        }
    }

    fn start(
        &mut self,
        ctx: &Context,
        label: &str,
        saving: bool,
        task: impl FnOnce(&Latest<Event>, &AtomicBool) -> Event + Send + 'static,
    ) {
        let events = Latest::new(ctx);
        let stop = Arc::new(AtomicBool::new(false));
        let (out, cancel) = (events.clone(), stop.clone());
        let worker = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task(&out, &cancel)))
                        .unwrap_or_else(|_| {
                            Event::Error("Could not complete this operation.".into())
                        });
                out.post(result);
            });
        match worker {
            Ok(_) => {
                self.job = Some(Job {
                    events,
                    stop,
                    saving,
                    label: label.into(),
                    progress: 0.,
                })
            }
            Err(e) => self.shell.notice(format!("Cannot start worker: {e}")),
        }
    }

    fn receive(&mut self) {
        let Some(job) = &mut self.job else {
            return;
        };
        let Some(event) = job.events.take() else {
            return;
        };
        match event {
            Event::Progress(label, n) => {
                job.label = label;
                job.progress = n;
                return;
            }
            Event::Imported(files) => {
                self.selected = self.files.len();
                self.files.extend(files);
                self.reset_search();
                self.page = FILES;
            }
            Event::Searched(results) => {
                let mut found = results
                    .by_file
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| !m.hits.is_empty())
                    .map(|(i, _)| i);
                self.selected = found.next().unwrap_or(0);
                self.pair = [
                    self.selected,
                    found.next().unwrap_or(usize::from(self.selected == 0)),
                ];
                self.results = Some(results);
                self.page = FIND;
            }
            Event::Saved(path) => {
                self.dirty = false;
                self.shell.notice(format!("Saved {}", path.display()));
            }
            Event::Error(message) => self.shell.notice(message),
            Event::Cancelled => self.shell.notice("Cancelled. No changes made."),
        }
        self.job = None;
    }

    fn reset_search(&mut self) {
        if self.results.take().is_some() {
            self.shell
                .notice("Sources changed. Run the search again; review snapshots are unchanged.");
        }
        self.pair = [0, 1];
    }

    fn pick(&mut self, ctx: &Context) {
        if let Some(paths) = rfd::FileDialog::new()
            .set_title("Add documents to Evidence")
            .add_filter("PDF and plain documents", FORMATS)
            .pick_files()
        {
            self.import(ctx, paths);
        }
    }

    fn import(&mut self, ctx: &Context, paths: Vec<PathBuf>) {
        let mut new = Vec::new();
        for path in paths {
            if !self.files.iter().any(|f| f.path == path) && !new.contains(&path) {
                new.push(path);
            }
            if new.len() + self.files.len() > MAX_FILES {
                self.shell
                    .notice(format!("Choose fewer files. Workspace limit: {MAX_FILES}."));
                return;
            }
        }
        if new.is_empty() {
            self.shell
                .notice("Already imported. Remove a file to reload it.");
            return;
        }
        let mut budget = Budget::default();
        for f in &self.files {
            budget.words -= f.words;
            budget.bytes -= f.bytes;
        }
        self.start(ctx, "Preparing documents", false, move |events, stop| {
            let n = new.len();
            let mut sources = Vec::with_capacity(n);
            for (i, path) in new.into_iter().enumerate() {
                if stop.load(Ordering::Relaxed) {
                    return Event::Cancelled;
                }
                let name = format!("{} of {n} · {}", i + 1, file_name(&path));
                events.post(Event::Progress(name.clone(), i as f32 / n as f32));
                let source = Source::load(path, budget, |page, total| {
                    if page % 10 == 0 {
                        let part = page as f32 / total as f32;
                        events.post(Event::Progress(
                            format!("{name} · page {} of {total}", page + 1),
                            (i as f32 + part) / n as f32,
                        ));
                    }
                    !stop.load(Ordering::Relaxed)
                });
                budget.words -= source.words;
                budget.bytes -= source.bytes;
                sources.push(Arc::new(source));
            }
            if stop.load(Ordering::Relaxed) {
                Event::Cancelled
            } else {
                Event::Imported(sources)
            }
        });
    }

    fn run_query(&mut self, ctx: &Context) {
        let query = match Query::new(&self.input, self.mode) {
            Ok(q) => q,
            Err(e) => return self.shell.notice(e.to_string()),
        };
        let docs = self.files.clone();
        self.start(ctx, "Searching local index", false, move |events, stop| {
            let mut by_file = Vec::new();
            for (i, source) in docs.iter().enumerate() {
                if stop.load(Ordering::Relaxed) {
                    return Event::Cancelled;
                }
                events.post(Event::Progress(
                    format!("Searching {}", file_name(&source.path)),
                    i as f32 / docs.len() as f32,
                ));
                by_file.push(query.search(source));
            }
            if stop.load(Ordering::Relaxed) {
                Event::Cancelled
            } else {
                Event::Searched(Results {
                    query,
                    by_file,
                    scope: Scope::All,
                })
            }
        });
    }

    fn capture(&mut self, pair: bool) {
        let Some(results) = &self.results else {
            return;
        };
        let indexes = if pair {
            self.pair.to_vec()
        } else {
            (0..self.files.len()).collect()
        };
        let docs = indexes
            .iter()
            .map(|&i| (self.files[i].as_ref(), &results.by_file[i]));
        self.entries
            .push(Entry::capture(&results.query, docs, pair));
        self.entry = self.entries.len() - 1;
        self.finding = 0;
        self.dirty = true;
        self.shell
            .notice("Snapshot added. Add a note or export from Review.");
    }

    fn export(&mut self, ctx: &Context) {
        self.page = REVIEW;
        if self.entries.is_empty() {
            self.shell
                .notice("Add a search or comparison to Review first.");
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Export review to a new file")
            .set_file_name("Evidence review.txt")
            .add_filter("Plain text", &["txt"])
            .save_file()
        {
            let text = review::report(&self.entries);
            self.start(
                ctx,
                "Saving review",
                true,
                move |_, _| match review::write_new(&path, &text) {
                    Ok(()) => Event::Saved(path),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Event::Error(
                        "Choose a new file name. Evidence never replaces existing files.".into(),
                    ),
                    Err(e) => Event::Error(format!("Cannot save: {e}")),
                },
            );
        }
    }

    fn file_page(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Documents", |ui| {
            if p::primary(ui, t, "Add files").clicked() {
                self.pick(ui.ctx());
            }
            if !self.files.is_empty() && ui.button("Search files").clicked() {
                self.page = FIND;
            }
        });
        if self.files.is_empty() {
            p::panel(ui, t, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(30.);
                    ui.label(
                        RichText::new("\u{e8b7}")
                            .font(p::symbol(42.))
                            .color(t.accent),
                    );
                    ui.label(p::section("Drop documents here to start a review"));
                    ui.label("Text PDFs, TXT, Markdown, CSV, TSV and log files");
                    if p::primary(ui, t, "Choose documents  ·  Ctrl+O").clicked() {
                        self.pick(ui.ctx());
                    }
                    ui.add_space(24.);
                });
            });
            ui.label(p::small(t, "Files are indexed locally in memory. No OCR, uploads or saved copies. Review exports can contain full paths and excerpts."));
            return;
        }
        let issues = self
            .files
            .iter()
            .filter(|f| f.error.is_some() || f.unavailable > 0)
            .count();
        ui.horizontal_wrapped(|ui| {
            p::badge(ui, t, &format!("{} files", self.files.len()));
            let words = self.files.iter().map(|f| f.words).sum::<usize>();
            ui.label(format!("{words} words indexed"));
            if issues > 0 {
                ui.colored_label(t.warning, format!("{issues} with gaps or errors"));
            }
        });
        ui.columns(2, |cols| {
            let left = &mut cols[0];
            left.horizontal_wrapped(|ui| {
                if ui.button("Remove selected").clicked() { self.confirm = Some(Confirm::RemoveFile); }
                if ui.button("Clear files").clicked() { self.confirm = Some(Confirm::Clear); }
            });
            file_list(left, t, &self.files, None, &mut self.selected);
            let doc = &self.files[self.selected];
            ScrollArea::vertical().id_salt(("details", self.selected)).show(&mut cols[1], |ui| {
                p::panel(ui, t, |ui| {
                    ui.label(p::section(file_name(&doc.path)));
                    ui.add(Label::new(p::small(t, doc.path.display().to_string())).wrap().selectable(true));
                    ui.separator();
                    ui.label(doc.coverage());
                    if !doc.pages.is_empty() && ui.button("Read extracted text").clicked() {
                        self.reader = Some(reader_for(self.selected, None));
                    }
                    if doc.pdf {
                        ui.label(p::small(t, "PDF pages count from 1. Lines reflect extraction order. Scans and graphics are not read."));
                    } else if doc.error.is_none() {
                        ui.label(p::small(t, "Plain text uses actual line numbers. A form feed starts another page."));
                    }
                    if issues > 0 && (doc.error.is_some() || doc.unavailable > 0) {
                        ui.colored_label(t.warning, doc.gaps());
                    }
                });
            });
        });
    }

    fn need_files(&mut self, ui: &mut Ui) {
        p::empty(
            ui,
            self.shell.t,
            "\u{e8b7}",
            "Add documents first",
            "Drop files here, or use Ctrl+O to choose them.",
        );
        if ui.button("Choose documents").clicked() {
            self.pick(ui.ctx());
        }
    }

    fn search_page(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Search", |ui| {
            if let Some(result) = &self.results {
                let active =
                    self.input.trim() == result.query.input && self.mode == result.query.mode;
                if ui
                    .add_enabled(active, Button::new("Add all to review"))
                    .on_hover_text("One selected excerpt or gap per file, regardless of the filter")
                    .on_disabled_hover_text("Run the edited search before adding it.")
                    .clicked()
                {
                    self.capture(false);
                }
                if ui
                    .add_enabled(active && self.files.len() > 1, Button::new("Compare"))
                    .clicked()
                {
                    self.pair[0] = self.selected;
                    if self.pair[1] == self.selected {
                        self.pair[1] = usize::from(self.selected == 0);
                    }
                    self.page = COMPARE;
                }
            }
        });
        if self.files.is_empty() {
            return self.need_files(ui);
        }
        ui.horizontal(|ui| {
            let field = p::search(
                ui,
                &mut self.input,
                "e.g. warranty | guarantee",
                ui.available_width() - 300.,
            );
            let before = self.mode;
            egui::ComboBox::from_id_salt("match-mode")
                .width(180.)
                .selected_text(self.mode.label())
                .show_ui(ui, |ui| {
                    for mode in [Mode::Nearby, Mode::Phrase] {
                        ui.selectable_value(&mut self.mode, mode, mode.label());
                    }
                });
            if self.mode != before {
                let name = if self.mode == Mode::Phrase {
                    "phrase"
                } else {
                    "nearby"
                };
                if let Err(e) = p::save(&self.shell.dir.join("match-mode"), name) {
                    self.shell
                        .notice(format!("Could not save search preference: {e}"));
                }
            }
            if p::primary(ui, t, "Find").clicked()
                || (ui.is_enabled()
                    && field.lost_focus()
                    && ui.input(|i| i.key_pressed(Key::Enter)))
            {
                self.run_query(ui.ctx());
            }
        });
        let Some(results) = &mut self.results else {
            p::empty(
                ui,
                t,
                "\u{e721}",
                "Find a clause across all files",
                "Try return policy | refund. Separate alternatives with |. Whole words match without case or punctuation. Both modes stay on one page.",
            );
            return;
        };
        let count = results
            .by_file
            .iter()
            .filter(|m| !m.hits.is_empty())
            .count();
        let changed = self.input.trim() != results.query.input || self.mode != results.query.mode;
        let summary = if changed {
            format!(
                "Edits not applied. Showing: {} · {}",
                results.query.input,
                results.query.mode.label()
            )
        } else {
            format!(
                "{count} of {} files matched · | for alternatives · whole words · select one excerpt per file",
                self.files.len()
            )
        };
        ui.add(
            Label::new(p::small(t, &summary).color(if changed { t.warning } else { t.sub }))
                .truncate(),
        )
        .on_hover_text(summary);
        ui.columns(2, |cols| {
            cols[0].horizontal_wrapped(|ui| {
                ui.selectable_value(&mut results.scope, Scope::All, "All");
                ui.selectable_value(&mut results.scope, Scope::Matches, "Matches");
                ui.selectable_value(&mut results.scope, Scope::Gaps, "Gaps")
                    .on_hover_text("Missing, insufficient or partly unreadable evidence");
            });
            if !file_list(
                &mut cols[0],
                t,
                &self.files,
                Some(results),
                &mut self.selected,
            ) {
                return;
            }
            let i = self.selected;
            ScrollArea::vertical()
                .id_salt(("result", i))
                .show(&mut cols[1], |ui| {
                    if p::panel(ui, t, |ui| {
                        match_card(
                            ui,
                            t,
                            &self.files[i],
                            &results.query,
                            &mut results.by_file[i],
                        )
                    }) {
                        self.reader = Some(reader_for(i, results.by_file[i].current()));
                    }
                });
        });
    }

    fn compare_page(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Compare", |ui| {
            if self.results.is_some()
                && self.files.len() > 1
                && p::primary(ui, t, "Add pair to review").clicked()
            {
                self.capture(true);
            }
            if ui.button("Search").clicked() {
                self.page = FIND;
            }
        });
        if self.files.len() < 2 {
            p::empty(
                ui,
                t,
                "\u{e8b7}",
                "Choose at least two documents",
                "Use Ctrl+O to add files, then search for a clause.",
            );
            if ui.button("Add files").clicked() {
                self.pick(ui.ctx());
            }
            return;
        }
        let Some(results) = &mut self.results else {
            p::empty(
                ui,
                t,
                "\u{e721}",
                "Search before comparing",
                "Find a phrase or related terms across your documents.",
            );
            if ui.button("Search documents").clicked() {
                self.page = FIND;
            }
            return;
        };
        let title = format!("{} · {}", results.query.input, results.query.mode.label());
        ui.add(Label::new(p::section(&title)).truncate())
            .on_hover_text(title);
        ui.columns(2, |cols| {
            for (side, ui) in cols.iter_mut().enumerate() {
                let old = self.pair[side];
                let name = format!(
                    "{} · {}",
                    ["A", "B"][side],
                    file_name(&self.files[old].path)
                );
                egui::ComboBox::from_id_salt(("compare-file", side))
                    .width(ui.available_width() - 2.)
                    .wrap_mode(egui::TextWrapMode::Truncate)
                    .selected_text(name)
                    .show_ui(ui, |ui| {
                        for (i, file) in self.files.iter().enumerate() {
                            ui.selectable_value(
                                &mut self.pair[side],
                                i,
                                format!(
                                    "{} · {}",
                                    file_name(&file.path),
                                    results.by_file[i].count()
                                ),
                            )
                            .on_hover_text(file.path.display().to_string());
                        }
                    });
                if self.pair[side] == self.pair[1 - side] {
                    self.pair[1 - side] = old;
                }
            }
        });
        let [a, b] = self.pair.map(|i| {
            let m = &results.by_file[i];
            m.selected_quote(&self.files[i], &results.query)
                .filter(|_| !m.insufficient)
                .map(|q| q.text)
        });
        let summary = review::difference(a, b);
        ScrollArea::vertical().id_salt("comparison").show(ui, |ui| {
            p::panel(ui, t, |ui| {
                ui.label(p::small(
                    t,
                    "DATE & QUANTITY TEXT  ·  Selected excerpts only, not an interpretation",
                ));
                ui.label(summary);
                if let (Some(left), Some(right)) = (a, b) {
                    ui.collapsing("Words found on just one side", |ui| {
                        ui.label(p::small(t, "Ignores case, frequency and order."));
                        ui.label(review::wording(left, right));
                    });
                }
            });
            p::card_row(ui, t, 2, |cols| {
                for (side, ui) in cols.iter_mut().enumerate() {
                    let i = self.pair[side];
                    let m = &mut results.by_file[i];
                    if match_card(ui, t, &self.files[i], &results.query, m) {
                        self.reader = Some(reader_for(i, m.current()));
                    }
                }
            });
        });
    }

    fn review_page(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Review", |ui| {
            if !self.entries.is_empty() {
                if p::primary(ui, t, "Export all").clicked() {
                    self.export(ui.ctx());
                }
                if ui.button("Copy all").clicked() {
                    ui.ctx().copy_text(review::report(&self.entries));
                    self.shell.notice("Review copied to the clipboard.");
                }
            }
        });
        if self.entries.is_empty() {
            p::empty(
                ui,
                t,
                "\u{e8a5}",
                "Collect a review as you search",
                "Add one selected excerpt or gap for every file from Search, or a side-by-side pair from Compare.",
            );
            if ui.button("Search documents").clicked() {
                self.page = FIND;
            }
            return;
        }
        ui.label(p::small(t, "Snapshots keep full paths and excerpts, even after files are removed. Export to keep your review."));
        ui.columns(2, |cols| {
            let left = &mut cols[0];
            left.horizontal_wrapped(|ui| {
                p::badge(ui, t, &format!("{} snapshots", self.entries.len()));
                if ui.button("Remove selected").clicked() {
                    self.confirm = Some(Confirm::RemoveEntry);
                }
            });
            ScrollArea::vertical().id_salt("snapshots").show_rows(
                left,
                62.,
                self.entries.len(),
                |ui, rows| {
                    for i in rows {
                        let entry = &self.entries[i];
                        let kind = if entry.comparison.is_some() {
                            "Comparison"
                        } else {
                            "Search"
                        };
                        let detail = format!("{kind} · {} files", entry.findings.len());
                        if p::item(ui, t, &entry.title, &detail, i == self.entry).clicked() {
                            self.entry = i;
                            self.finding = 0;
                        }
                    }
                },
            );
            let entry = &mut self.entries[self.entry];
            ScrollArea::vertical()
                .id_salt(("snapshot", self.entry))
                .show(&mut cols[1], |ui| {
                    p::panel(ui, t, |ui| {
                        ui.label(p::section(&entry.title));
                        ui.label("Reviewer note");
                        self.dirty |= ui
                            .add(
                                egui::TextEdit::multiline(&mut entry.note)
                                    .id_salt(("note", self.entry))
                                    .hint_text("Add observations or questions")
                                    .desired_rows(3)
                                    .desired_width(f32::INFINITY),
                            )
                            .changed();
                        if let Some(text) = &entry.comparison {
                            ui.label(text);
                        }
                        ui.separator();
                        step(ui, &mut self.finding, entry.findings.len(), "File");
                        ui.add(
                            Label::new(&entry.findings[self.finding])
                                .wrap()
                                .selectable(true),
                        );
                    });
                });
        });
    }

    fn reader(&mut self, ctx: &Context) {
        let Some(view) = &mut self.reader else {
            return;
        };
        let doc = &self.files[view.file];
        let t = self.shell.t;
        let response = egui::Modal::new("reader".into())
            .frame(p::card(t))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 130.).min(840.));
                let mut close = false;
                p::header(ui, "Extracted text", |ui| {
                    close = ui.button("Close").clicked();
                });
                let path = doc.path.display().to_string();
                ui.add(Label::new(p::small(t, &path)).truncate())
                    .on_hover_text(path);
                if step(ui, &mut view.page, doc.pages.len(), "Page") {
                    view.chunk = 0;
                }
                let page = &doc.pages[view.page];
                if let Some(issue) = page.issue {
                    ui.colored_label(t.warning, issue);
                } else {
                    let n = page.words.len().div_ceil(CHUNK);
                    if n > 1 {
                        step(ui, &mut view.chunk, n, "Section");
                    }
                    let first = view.chunk * CHUNK;
                    let last = (first + CHUNK).min(page.words.len()) - 1;
                    let from = if first == 0 {
                        0
                    } else {
                        page.words[first].start as usize
                    };
                    let to = page
                        .words
                        .get(last + 1)
                        .map_or(page.text.len(), |w| w.start as usize);
                    ui.label(p::small(t, page.location(first, last, doc.pdf)));
                    ScrollArea::vertical()
                        .id_salt((view.file, view.page, view.chunk))
                        .max_height(ctx.content_rect().height() - 310.)
                        .show(ui, |ui| {
                            if let Some(results) = &self.results
                                && let Some(hit) = view.hit.filter(|h| h.page == view.page)
                            {
                                let section = results.query.span(doc, hit, from..to);
                                highlighted(ui, t, &section);
                            } else {
                                ui.add(Label::new(&page.text[from..to]).wrap().selectable(true));
                            }
                        });
                }
                close
            });
        if response.inner || response.should_close() {
            self.reader = None;
        }
    }

    fn confirmation(&mut self, ctx: &Context) {
        let Some(action) = &self.confirm else {
            return;
        };
        let (message, verb) = match action {
            Confirm::Clear => (
                "Remove all documents from memory? Files on disk and existing snapshots are unchanged.",
                "Clear files",
            ),
            Confirm::RemoveFile => (
                "Remove this document from the index? This does not delete the file or review snapshots.",
                "Remove",
            ),
            Confirm::RemoveEntry => ("Discard this snapshot and its note?", "Discard"),
            Confirm::Close => (
                "Your review has unexported changes. Close without saving them?",
                "Discard and close",
            ),
        };
        let mut yes = false;
        let dismissed = p::dialog(ctx, self.shell.t, "Confirm", |ui| {
            ui.label(message);
            ui.horizontal(|ui| {
                let cancel = ui.button("Cancel").clicked();
                yes = ui.button(verb).clicked();
                yes || cancel
            })
            .inner
        });
        if yes {
            match action {
                Confirm::Clear => {
                    self.files.clear();
                    self.selected = 0;
                    self.reset_search();
                }
                Confirm::RemoveFile => {
                    self.files.remove(self.selected);
                    self.selected = self.selected.min(self.files.len().saturating_sub(1));
                    self.reset_search();
                }
                Confirm::RemoveEntry => {
                    self.entries.remove(self.entry);
                    self.entry = self.entry.min(self.entries.len().saturating_sub(1));
                    self.finding = 0;
                    self.dirty = !self.entries.is_empty();
                }
                Confirm::Close => {
                    self.closing = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        if dismissed {
            self.confirm = None;
        }
    }
}

impl eframe::App for Evidence {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.receive();
        if !self.closing && ctx.input(|i| i.viewport().close_requested()) {
            if self.job.as_ref().is_some_and(|j| j.saving) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.shell.notice("Finishing export…");
            } else if self.dirty {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.reader = None;
                self.confirm = Some(Confirm::Close);
            }
        }
        if self.job.is_none() && self.confirm.is_none() && self.reader.is_none() {
            let paths = p::dropped(ctx);
            if !paths.is_empty() {
                self.import(ctx, paths);
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::O)) {
                self.pick(ctx);
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::S)) {
                self.export(ctx);
            } else if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::F)) {
                self.page = FIND;
            }
        }
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e8b7}", "Documents"),
                ("\u{e721}", "Search"),
                ("\u{e8c9}", "Compare"),
                ("\u{e8a5}", "Review"),
            ],
            "Ctrl+O   Add files\nCtrl+F   Search\nCtrl+S   Export review",
        );
        let t = self.shell.t;
        p::body(t).show(ctx, |ui| {
            if let Some(job) = &self.job {
                ui.horizontal(|ui| {
                    if !job.saving && ui.button("Cancel").clicked() {
                        job.stop.store(true, Ordering::Relaxed);
                    }
                    ui.spinner();
                    ui.add(Label::new(&job.label).truncate());
                });
                p::meter(ui, t, job.progress, t.accent);
            }
            ui.add_enabled_ui(
                self.job.is_none() && self.confirm.is_none() && self.reader.is_none(),
                |ui| match self.page {
                    FILES => self.file_page(ui),
                    FIND => self.search_page(ui),
                    COMPARE => self.compare_page(ui),
                    _ => self.review_page(ui),
                },
            );
        });
        self.reader(ctx);
        self.confirmation(ctx);
        self.shell.finish(ctx);
    }
}

fn reader_for(file: usize, hit: Option<Hit>) -> Reader {
    Reader {
        file,
        page: hit.map_or(0, |h| h.page),
        chunk: hit.map_or(0, |h| h.first / CHUNK),
        hit,
    }
}

fn file_list(
    ui: &mut Ui,
    t: Palette,
    files: &[Arc<Source>],
    results: Option<&Results>,
    selected: &mut usize,
) -> bool {
    let scope = results.map_or(Scope::All, |r| r.scope);
    let visible = (0..files.len())
        .filter(|&i| {
            results.is_none_or(|r| {
                let m = &r.by_file[i];
                match scope {
                    Scope::All => true,
                    Scope::Matches => !m.hits.is_empty(),
                    Scope::Gaps => m.hits.is_empty() || m.insufficient || files[i].unavailable > 0,
                }
            })
        })
        .collect::<Vec<_>>();
    if visible.is_empty() {
        ui.label(p::small(t, "No files in this filter."));
        return false;
    }
    if !visible.contains(selected) {
        *selected = visible[0];
    }
    ScrollArea::vertical()
        .id_salt(("files", results.is_some(), scope))
        .show_rows(ui, 62., visible.len(), |ui, rows| {
            for row in rows {
                let i = visible[row];
                let doc = &files[i];
                let name = format!("{} · {}", i + 1, file_name(&doc.path));
                let detail = if let Some(results) = results {
                    let m = &results.by_file[i];
                    if doc.index.is_empty() || m.hits.is_empty() || m.insufficient {
                        review::status(doc, m).to_owned()
                    } else {
                        format!("Matches: {} · {}", m.count(), doc.coverage())
                    }
                } else {
                    doc.coverage()
                };
                if p::item(ui, t, &name, &detail, i == *selected)
                    .on_hover_text(doc.path.display().to_string())
                    .clicked()
                {
                    *selected = i;
                }
            }
        });
    true
}

fn step(ui: &mut Ui, index: &mut usize, total: usize, name: &str) -> bool {
    let before = *index;
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(*index > 0, Button::new("‹"))
            .on_hover_text("Previous")
            .clicked()
        {
            *index -= 1;
        }
        ui.label(name);
        let mut number = *index + 1;
        if ui
            .add(egui::DragValue::new(&mut number).range(1..=total))
            .changed()
        {
            *index = number - 1;
        }
        ui.label(format!("of {total}"));
        if ui
            .add_enabled(*index + 1 < total, Button::new("›"))
            .on_hover_text("Next")
            .clicked()
        {
            *index += 1;
        }
    });
    *index != before
}

fn match_card(ui: &mut Ui, t: Palette, doc: &Source, query: &Query, m: &mut Matches) -> bool {
    ui.scope(|ui| {
        ui.add(Label::new(p::section(file_name(&doc.path))).truncate())
            .on_hover_text(doc.path.display().to_string());
        ui.add(
            Label::new(p::small(t, doc.path.display().to_string()))
                .wrap()
                .selectable(true),
        );
        if !m.hits.is_empty() {
            if step(ui, &mut m.selected, m.hits.len(), "Match") {
                m.insufficient = false;
            }
            if m.truncated {
                ui.colored_label(
                    t.warning,
                    "First 1,000 locations. Narrow the search for more.",
                );
            }
            ui.checkbox(&mut m.wider, "Include surrounding text");
            let quote = m.selected_quote(doc, query).unwrap();
            ui.label(RichText::new(&quote.location).color(t.accent));
            highlighted(ui, t, &quote);
            ui.label(p::small(
                t,
                format!(
                    "Detected values: {}",
                    review::list(review::values(quote.text))
                ),
            ));
            ui.checkbox(&mut m.insufficient, "Mark as insufficient evidence");
        }
        if m.hits.is_empty() || m.insufficient {
            ui.colored_label(t.warning, review::status(doc, m));
        }
        if doc.unavailable > 0 || doc.error.is_some() {
            ui.colored_label(t.warning, doc.gaps());
        }
        let open = !doc.pages.is_empty() && ui.button("Read in context").clicked();
        if m.hits.len() > 1 {
            ui.collapsing("Jump to a match", |ui| {
                ScrollArea::vertical().max_height(240.).show_rows(
                    ui,
                    62.,
                    m.hits.len(),
                    |ui, rows| {
                        for i in rows {
                            let q = query.quote(doc, m.hits[i]);
                            if p::item(
                                ui,
                                t,
                                &format!("{} · {}", i + 1, q.location),
                                &q.text.replace('\n', " "),
                                m.selected == i,
                            )
                            .clicked()
                            {
                                m.selected = i;
                                m.insufficient = false;
                            }
                        }
                    },
                );
            });
        }
        open
    })
    .inner
}

fn highlighted(ui: &mut Ui, t: Palette, quote: &Quote<'_>) {
    let mut job = egui::text::LayoutJob::default();
    let mut append = |s: &str, hit: bool| {
        job.append(
            s,
            0.,
            egui::TextFormat {
                font_id: if hit {
                    p::bold(16.)
                } else {
                    egui::FontId::proportional(16.)
                },
                color: if hit { t.accent } else { t.ink },
                background: if hit { t.hover } else { Color32::TRANSPARENT },
                ..Default::default()
            },
        );
    };
    let mut prev = 0;
    for r in &quote.highlights {
        append(&quote.text[prev..r.start], false);
        append(&quote.text[r.clone()], true);
        prev = r.end;
    }
    append(&quote.text[prev..], false);
    ui.add(Label::new(job).wrap().selectable(true));
}
