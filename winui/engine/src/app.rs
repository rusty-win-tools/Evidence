mod jobs;

use anyhow::{Context, Result, bail, ensure};
use rusty_evidence_engine::{
    review::{self, Entry},
    search::{Matches, Query, Quote},
    source::{Source, file_name},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

type Documents = Vec<Arc<Source>>;

struct Search {
    query: Query,
    matches: Vec<Matches>,
}

#[derive(Default)]
pub struct Engine {
    docs: Documents,
    search: Option<Search>,
    entries: Vec<Entry>,
    job: Option<jobs::Job>,
    pending: Option<Documents>,
    history: Option<ReviewChange>,
    redo: bool,
}

enum ReviewChange {
    Snapshot(usize, Option<Entry>),
    Note(usize, String),
}

impl ReviewChange {
    fn swap(&mut self, entries: &mut Vec<Entry>) -> usize {
        match self {
            Self::Snapshot(id, original) => {
                if let Some(entry) = original.take() {
                    entries.insert(*id, entry);
                } else {
                    *original = Some(entries.remove(*id));
                }
                *id
            }
            Self::Note(id, previous) => {
                std::mem::swap(previous, &mut entries[*id].note);
                *id
            }
        }
    }
}

fn matching_mode(req: &Value) -> Result<Value> {
    let path = crate::data_dir()?.join("match-mode");
    if let Some(phrase) = req["phrase"].as_bool() {
        crate::store::save(&path, if phrase { "phrase" } else { "nearby" })?;
        return Ok(json!(true));
    }
    let phrase = match path.metadata() {
        Ok(info) if info.len() == 6 => std::fs::read(&path)? == b"phrase",
        Ok(_) => false,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    Ok(json!({"phrase":phrase}))
}

fn index(req: &Value) -> Result<usize> {
    req["id"]
        .as_u64()
        .map(|n| n as usize)
        .context("Choose an item.")
}

fn segments(quote: &Quote<'_>) -> Vec<Value> {
    let mut out = Vec::new();
    let mut from = 0;
    for hit in &quote.highlights {
        if from < hit.start {
            out.push(json!({"text":quote.text[from..hit.start],"match":false}));
        }
        out.push(json!({"text":quote.text[hit.clone()],"match":true}));
        from = hit.end;
    }
    if from < quote.text.len() {
        out.push(json!({"text":quote.text[from..],"match":false}));
    }
    out
}

fn excerpt(document: &Source, query: &Query, matches: &Matches) -> Value {
    let mut result = json!({"path":document.path,"name":file_name(&document.path),"gaps":document.gaps(),
        "coverage":document.coverage(),"status":review::status(document,matches),"count":matches.count(),
        "hits":matches.hits.len(),"truncated":matches.truncated,"selected":matches.selected,
        "insufficient":matches.insufficient,"wider":matches.wider,"pages":document.pages.len()});
    if let Some(quote) = matches.selected_quote(document, query) {
        result["segments"] = json!(segments(&quote));
        result["location"] = json!(quote.location);
        result["values"] = json!(review::list(review::values(quote.text)));
    }
    result
}

#[derive(Deserialize)]
struct Pair {
    left: usize,
    right: usize,
}

impl Engine {
    fn results(&self) -> Result<&Search> {
        self.search.as_ref().context("Run a search first.")
    }

    fn pair(&self, req: &Value) -> Result<[usize; 2]> {
        let Pair { left, right } =
            serde_json::from_value(req.clone()).context("Choose two documents.")?;
        ensure!(
            left < self.docs.len() && right < self.docs.len() && left != right,
            "Choose two different documents."
        );
        Ok([left, right])
    }

    fn locations(&self, req: &Value) -> Result<Value> {
        let search = self.results()?;
        let id = index(req)?;
        let doc = self.docs.get(id).context("Choose a document.")?;
        let matches = &search.matches[id];
        let rows: Vec<_> = matches
            .hits
            .iter()
            .map(|hit| {
                let quote = search.query.quote(doc, *hit);
                let excerpt: String = quote.text.chars().take(180).collect();
                json!({"location":quote.location,"excerpt":excerpt.replace('\n'," ")})
            })
            .collect();
        Ok(json!({"rows":rows,"selected":matches.selected,"count":matches.count()}))
    }

    fn citation(&self, req: &Value) -> Result<Value> {
        let search = self.results()?;
        let id = index(req)?;
        let doc = self.docs.get(id).context("Choose a document.")?;
        let entry = Entry::capture(
            &search.query,
            std::iter::once((doc.as_ref(), &search.matches[id])),
            false,
        );
        Ok(json!({"text":review::report(&[entry])}))
    }

    fn catalog(&self) -> Value {
        let docs: Vec<_> = self
            .docs
            .iter()
            .enumerate()
            .map(|(id, doc)| {
                let mut row = json!({"id":id,"name":file_name(&doc.path),"path":doc.path,
                "pages":doc.pages.len(),"coverage":doc.coverage(),"gaps":doc.gaps(),"pdf":doc.pdf});
                if let Some(search) = &self.search {
                    let hits = &search.matches[id];
                    row["hits"] = json!(hits.hits.len());
                    row["count"] = json!(hits.count());
                    row["gap"] =
                        json!(hits.hits.is_empty() || hits.insufficient || doc.unavailable > 0);
                    row["status"] = json!(review::status(doc, hits));
                }
                row
            })
            .collect();
        let query = self
            .search
            .as_ref()
            .map(|s| format!("{} · {}", s.query.input, s.query.mode.label()));
        json!({"documents":docs,"query":query})
    }

    fn read(&self, req: &Value) -> Result<Value> {
        const CHUNK: usize = 16_384;
        let id = index(req)?;
        let doc = self.docs.get(id).context("Choose a document.")?;
        let selected = self
            .search
            .as_ref()
            .and_then(|s| s.matches[id].current().map(|hit| (&s.query, hit)));
        let (page, chunk) = if req["context"] == true {
            let (_, hit) = selected.context("Choose a match.")?;
            (
                hit.page,
                doc.pages[hit.page].words[hit.first].start as usize / CHUNK,
            )
        } else {
            (
                req["page"].as_u64().unwrap_or_default() as usize,
                req["chunk"].as_u64().unwrap_or_default() as usize,
            )
        };
        let p = doc
            .pages
            .get(page)
            .context("No readable page at that location.")?;
        let chunks = p.text.len().div_ceil(CHUNK).max(1);
        ensure!(chunk < chunks, "Select a section on this page.");
        // Never split a searchable word between sections or lose its highlight.
        let edge = |offset: usize| {
            let offset = p.text.floor_char_boundary(offset.min(p.text.len()));
            let i = p
                .words
                .partition_point(|word| (word.end as usize) <= offset);
            p.words
                .get(i)
                .filter(|word| (word.start as usize) < offset)
                .map_or(offset, |word| word.end as usize)
        };
        let range = edge(chunk * CHUNK)..edge((chunk + 1) * CHUNK);
        let first = p
            .words
            .partition_point(|word| (word.end as usize) <= range.start);
        let end = p
            .words
            .partition_point(|word| (word.start as usize) < range.end);
        let lines = (first < end).then(|| p.location(first, end - 1, doc.pdf));
        let text = if let Some((query, hit)) = selected
            && hit.page == page
        {
            segments(&query.span(doc, hit, range))
        } else {
            vec![json!({"text":p.text[range],"match":false})]
        };
        Ok(
            json!({"page":page,"number":p.number,"pages":doc.pages.len(),"chunk":chunk,"chunks":chunks,
            "segments":text,"issue":p.issue,"name":file_name(&doc.path),"lines":lines}),
        )
    }

    fn choose(&mut self, req: &Value) -> Result<Value> {
        let id = index(req)?;
        let search = self.search.as_mut().context("Run a search first.")?;
        let matches = search.matches.get_mut(id).context("Choose a document.")?;
        if let Some(next) = req["selected"].as_u64() {
            ensure!(
                (next as usize) < matches.hits.len(),
                "Choose an existing match."
            );
            if next as usize != matches.selected {
                matches.selected = next as usize;
                matches.insufficient = false;
            }
        }
        if let Some(wider) = req["wider"].as_bool() {
            matches.wider = wider;
        }
        if let Some(value) = req["insufficient"].as_bool() {
            ensure!(matches.current().is_some(), "No matching excerpt.");
            matches.insufficient = value;
        }
        Ok(excerpt(&self.docs[id], &search.query, matches))
    }

    fn compare(&self, req: &Value) -> Result<Value> {
        let [a, b] = self.pair(req)?;
        let search = self.results()?;
        let [left, right] = [a, b].map(|i| {
            let m = &search.matches[i];
            m.selected_quote(&self.docs[i], &search.query)
                .filter(|_| !m.insufficient)
                .map(|q| q.text)
        });
        let words = left.zip(right).map(|(a, b)| review::wording(a, b));
        Ok(
            json!({"delta":review::difference(left,right),"wording":words,
            "left":excerpt(&self.docs[a],&search.query,&search.matches[a]),
            "right":excerpt(&self.docs[b],&search.query,&search.matches[b])}),
        )
    }

    fn capture(&mut self, req: &Value) -> Result<Value> {
        let pair = req["pair"] == true;
        let ids = if pair {
            self.pair(req)?.to_vec()
        } else {
            (0..self.docs.len()).collect()
        };
        let search = self.results()?;
        let docs = ids
            .iter()
            .map(|&i| (self.docs[i].as_ref(), &search.matches[i]));
        self.entries.push(Entry::capture(&search.query, docs, pair));
        self.history = Some(ReviewChange::Snapshot(self.entries.len() - 1, None));
        self.redo = false;
        Ok(json!({"id": self.entries.len()-1}))
    }

    pub fn handle(&mut self, req: &Value) -> Result<Value> {
        let op = req["op"].as_str().context("Choose a command.")?;
        if op == "progress" {
            return self.progress(req["cancel"] == true);
        }
        ensure!(
            self.job.is_none(),
            "Finish or cancel the current operation first."
        );
        ensure!(
            self.pending.is_none() || matches!(op, "list" | "import" | "discardImport"),
            "Finish reviewing the selected documents first."
        );
        match op {
            "mode" => return matching_mode(req),
            "list" => {}
            "reviewImport" | "search" => return self.run(op, req),
            "import" if req["confirmed"] == true => {
                self.docs.extend(
                    self.pending
                        .take()
                        .context("Review files before importing.")?,
                );
                self.search = None;
            }
            "discardImport" => {
                self.pending = None;
                return Ok(json!(true));
            }
            "remove" if req["confirmed"] == true => {
                let id = index(req)?;
                ensure!(id < self.docs.len(), "Choose a document.");
                self.docs.remove(id);
                self.search = None;
            }
            "clear" if req["confirmed"] == true => {
                self.docs.clear();
                self.search = None;
            }
            "page" => return self.read(req),
            "matches" => return self.locations(req),
            "citation" if req["confirmed"] == true => return self.citation(req),
            "select" => return self.choose(req),
            "compare" => return self.compare(req),
            "capture" => return self.capture(req),
            "entries" => {
                let entries:Vec<_> = self.entries.iter().enumerate().map(|(id,e)|
                    json!({"id":id,"title":e.title,"count":e.findings.len(),"pair":e.comparison.is_some()})).collect();
                return Ok(json!(entries));
            }
            "entry" => {
                let entry = self
                    .entries
                    .get(index(req)?)
                    .context("Select a snapshot.")?;
                let pos = req["finding"].as_u64().unwrap_or_default() as usize;
                let finding = entry.findings.get(pos).context("Select a finding.")?;
                return Ok(
                    json!({"title":entry.title,"note":entry.note,"finding":finding,
                    "position":pos,"count":entry.findings.len(),"comparison":entry.comparison}),
                );
            }
            "note" => {
                let id = index(req)?;
                let entry = self.entries.get_mut(id).context("Select a snapshot.")?;
                let text = req["text"]
                    .as_str()
                    .context("Missing note.")?
                    .replace("\r\n", "\n")
                    .replace('\r', "\n");
                if entry.note != text {
                    self.history = Some(ReviewChange::Note(
                        id,
                        std::mem::replace(&mut entry.note, text),
                    ));
                    self.redo = false;
                }
                return Ok(json!(true));
            }
            "delete" if req["confirmed"] == true => {
                let i = index(req)?;
                ensure!(i < self.entries.len(), "Select a snapshot.");
                self.history = Some(ReviewChange::Snapshot(i, Some(self.entries.remove(i))));
                self.redo = false;
                return Ok(json!({"remaining":self.entries.len()}));
            }
            "history" => {
                let change = self.history.as_ref().context("No review change to undo.")?;
                let (id, label) = match change {
                    ReviewChange::Note(id, _) => (*id, "reviewer note"),
                    ReviewChange::Snapshot(id, original) => (
                        *id,
                        if original.is_some() != self.redo {
                            "snapshot removal"
                        } else {
                            "snapshot addition"
                        },
                    ),
                };
                return Ok(json!({"number":id+1,"change":label,"redo":self.redo}));
            }
            "undo" | "redo" => {
                ensure!(
                    req["confirmed"] == true && self.redo == (op == "redo"),
                    "Confirm the current review change."
                );
                let id = self
                    .history
                    .as_mut()
                    .context("No review change to undo.")?
                    .swap(&mut self.entries);
                self.redo = !self.redo;
                return Ok(json!({"id":id,"remaining":self.entries.len()}));
            }
            "export" | "copy" => {
                ensure!(
                    !self.entries.is_empty(),
                    "Add a search or pair to Review first."
                );
                let entries = if req["id"].is_number() {
                    std::slice::from_ref(
                        self.entries
                            .get(index(req)?)
                            .context("Select a snapshot.")?,
                    )
                } else {
                    &self.entries
                };
                let text = review::report(entries);
                if op == "copy" {
                    ensure!(
                        req["confirmed"] == true,
                        "Confirm copying to the clipboard."
                    );
                    return Ok(json!({"text":text}));
                }
                let path = PathBuf::from(req["path"].as_str().context("Choose a file.")?);
                ensure!(
                    crate::store::local(&path)
                        && path
                            .extension()
                            .is_some_and(|s| s.eq_ignore_ascii_case("txt")),
                    "Choose a new local .txt file."
                );
                review::write_new(&path, &text)
                    .context("Cannot export. Choose an unused filename.")?;
                return Ok(json!(true));
            }
            _ => bail!("Choose an Evidence command and confirm the change."),
        }
        Ok(self.catalog())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn workspace(dir: &tempfile::TempDir) -> Result<Engine> {
        let a = std::path::absolute(dir.path().join("A.txt"))?;
        let b = std::path::absolute(dir.path().join("B.txt"))?;
        fs::write(&a, "Warranty: 12 months.\nWarranty: 6 months.")?;
        fs::write(&b, "Overview\x0cWarranty: 24 months.")?;
        let mut app = Engine::default();
        app.handle(&json!({"op":"reviewImport","paths":[a,b]}))?;
        app.handle(&json!({"op":"import","confirmed":true}))?;
        app.handle(&json!({"op":"search","query":"warranty"}))?;
        Ok(app)
    }

    #[test]
    fn rejection_excludes_a_quote_until_another_match_is_selected() -> Result<()> {
        let dir = tempfile::tempdir_in("src")?;
        let mut app = workspace(&dir)?;
        let pair = json!({"op":"compare","left":0,"right":1});
        app.handle(&json!({"op":"select","id":0,"insufficient":true}))?;
        assert!(app.handle(&pair)?["wording"].is_null());
        app.handle(&json!({"op":"select","id":0,"selected":1}))?;
        let comparison = app.handle(&pair)?;
        assert!(comparison["delta"].as_str().unwrap().contains("6 months"));
        assert_eq!(comparison["left"]["insufficient"], false);
        let page = app.handle(&json!({"op":"page","id":1,"context":true}))?;
        assert_eq!(page["number"], 2);
        assert_eq!(page["segments"][0]["match"], true);
        Ok(())
    }

    #[test]
    fn citations_and_notes_survive_source_removal_and_existing_exports_are_preserved() -> Result<()>
    {
        let dir = tempfile::tempdir_in("src")?;
        let mut app = workspace(&dir)?;
        app.handle(&json!({"op":"capture","pair":true,"left":0,"right":1}))?;
        app.handle(&json!({"op":"note","id":0,"text":"Verify wording"}))?;
        app.handle(&json!({"op":"remove","id":1,"confirmed":true}))?;
        assert!(app.handle(&json!({"op":"capture"})).is_err());
        let path = std::path::absolute(dir.path().join("review.txt"))?;
        let export = json!({"op":"export","path":path});
        app.handle(&export)?;
        assert!(app.handle(&export).is_err());
        let text = fs::read_to_string(&path)?;
        assert!(
            text.contains("Verify wording")
                && text.contains("Page 2")
                && text.contains("24 months")
        );
        Ok(())
    }

    #[test]
    fn mixed_or_cancelled_import_never_replaces_search_and_staged_content_is_immutable()
    -> Result<()> {
        let dir = tempfile::tempdir_in("src")?;
        let mut app = workspace(&dir)?;
        let doc = std::path::absolute(dir.path().join("C.MD"))?;
        let bad = std::path::absolute(dir.path().join("D.txt"))?;
        fs::write(&doc, "Reviewed clause.")?;
        fs::write(&bad, b"\x00binary")?;
        assert!(
            app.handle(&json!({"op":"reviewImport","paths":[doc,bad]}))
                .is_err()
        );
        assert!(
            app.handle(&json!({"op":"reviewImport","paths":[doc,doc.with_extension("exe")]}))
                .is_err()
        );
        assert!(
            app.handle(&json!({"op":"import","confirmed":true}))
                .is_err()
        );
        let review = json!({"op":"reviewImport","paths":[doc,doc]});
        assert_eq!(app.handle(&review)?["skipped"], 1);
        assert!(app.handle(&json!({"op":"import"})).is_err());
        app.handle(&json!({"op":"discardImport"}))?;
        assert_eq!(app.handle(&json!({"op":"select","id":0}))?["hits"], 2);
        app.handle(&review)?;
        fs::write(&doc, "Replaced after review.")?;
        app.handle(&json!({"op":"import","confirmed":true}))?;
        let page = app.handle(&json!({"op":"page","id":2}))?;
        assert_eq!(page["segments"][0]["text"], "Reviewed clause.");
        Ok(())
    }

    #[test]
    fn cancelled_search_preserves_the_previous_location_and_gap_citation() -> Result<()> {
        let dir = tempfile::tempdir_in("src")?;
        let mut app = workspace(&dir)?;
        let matches = app.handle(&json!({"op":"matches","id":0}))?;
        assert_eq!(matches["rows"][1]["location"], "Page 1 · line 2");
        app.handle(&json!({"op":"select","id":0,"selected":1,"insufficient":true}))?;
        app.handle(&json!({"op":"search","query":"missing","background":true}))?;
        assert!(app.handle(&json!({"op":"clear","confirmed":true})).is_err());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.handle(&json!({"op":"progress","cancel":true}))?["cancelled"] != true {
            ensure!(std::time::Instant::now() < deadline, "Search did not stop.");
            std::thread::yield_now();
        }
        let citation = app.handle(&json!({"op":"citation","id":0,"confirmed":true}))?;
        let text = citation["text"].as_str().unwrap();
        assert!(
            text.contains("Page 1 · line 2")
                && text.contains("6 months")
                && text.contains("insufficient")
        );
        Ok(())
    }

    #[test]
    fn undo_recovers_edited_snapshot_after_documents_are_cleared() -> Result<()> {
        let dir = tempfile::tempdir_in("src")?;
        let mut app = workspace(&dir)?;
        app.handle(&json!({"op":"capture"}))?;
        app.handle(&json!({"op":"note","id":0,"text":"Verify on page 2."}))?;
        app.handle(&json!({"op":"delete","id":0,"confirmed":true}))?;
        app.handle(&json!({"op":"clear","confirmed":true}))?;
        assert!(app.handle(&json!({"op":"undo"})).is_err());
        app.handle(&json!({"op":"undo","confirmed":true}))?;
        let snapshot = app.handle(&json!({"op":"copy","id":0,"confirmed":true}))?;
        let text = snapshot["text"].as_str().unwrap();
        assert!(text.contains("Verify on page 2.") && text.contains("24 months"));
        app.handle(&json!({"op":"redo","confirmed":true}))?;
        assert!(
            app.handle(&json!({"op":"entries"}))?
                .as_array()
                .unwrap()
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn a_word_crossing_a_reader_boundary_is_highlighted_once_without_text_loss() -> Result<()> {
        let dir = tempfile::tempdir_in("src")?;
        let path = std::path::absolute(dir.path().join("long.txt"))?;
        let body = format!("{}warranty café", " ".repeat(16_381));
        fs::write(&path, &body)?;
        let mut app = Engine::default();
        app.handle(&json!({"op":"reviewImport","paths":[path]}))?;
        app.handle(&json!({"op":"import","confirmed":true}))?;
        app.handle(&json!({"op":"search","query":"warranty"}))?;
        let first = app.handle(&json!({"op":"page","id":0,"context":true}))?;
        assert_eq!(first["segments"][1]["match"], true);
        assert_eq!(first["segments"][1]["text"], "warranty");
        let next = app.handle(&json!({"op":"page","id":0,"chunk":1}))?;
        assert_eq!(next["segments"][0]["text"], " café");
        Ok(())
    }
}
