use super::{Documents, Engine, Search};
use anyhow::{Context, Result, ensure};
use rusty_evidence_engine::{
    search::{Mode, Query},
    source::{Budget, FORMATS, MAX_FILES, Source, file_name},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
};

#[derive(Default)]
struct Progress {
    cancelled: AtomicBool,
    file: AtomicUsize,
    page: AtomicUsize,
    pages: AtomicUsize,
}

enum Outcome {
    Import(Documents, usize),
    Search(Search),
}

pub(super) struct Job {
    names: Vec<String>,
    progress: Arc<Progress>,
    worker: JoinHandle<Result<Outcome>>,
}

impl Job {
    fn new(
        names: Vec<String>,
        task: impl FnOnce(Arc<Progress>) -> Result<Outcome> + Send + 'static,
    ) -> Result<Self> {
        let progress = Arc::new(Progress::default());
        let signal = Arc::clone(&progress);
        let worker = thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(move || task(signal))?;
        Ok(Self {
            names,
            progress,
            worker,
        })
    }

    fn importing(existing: &Documents, req: &Value) -> Result<Self> {
        let paths: Vec<PathBuf> = serde_json::from_value(req["paths"].clone())?;
        let count = paths.len();
        ensure!(
            (1..=MAX_FILES).contains(&count),
            "Select between 1 and 512 files."
        );
        let mut seen: HashSet<_> = existing
            .iter()
            .map(|doc| doc.path.to_string_lossy().to_lowercase())
            .collect();
        let mut budget = Budget::default();
        for doc in existing {
            budget.bytes -= doc.bytes;
            budget.words -= doc.words;
        }
        let mut files = Vec::new();
        for path in paths {
            ensure!(crate::store::local(&path), "Select files on local drives.");
            let ext = path.extension().unwrap_or_default().to_string_lossy();
            ensure!(
                FORMATS.iter().any(|s| ext.eq_ignore_ascii_case(s)),
                "Choose PDF, TXT, TEXT, MD, MARKDOWN, CSV, TSV or LOG files."
            );
            let meta = path
                .symlink_metadata()
                .with_context(|| format!("Cannot open {}", path.display()))?;
            ensure!(
                meta.is_file(),
                "Choose regular files, not folders or links."
            );
            ensure!(
                meta.len() <= 64 * 1024 * 1024,
                "{} exceeds the 64 MiB file limit.",
                file_name(&path)
            );
            if seen.insert(path.to_string_lossy().to_lowercase()) {
                files.push(path);
            }
        }
        ensure!(
            !files.is_empty(),
            "No new files. Remove an existing document before reloading it."
        );
        ensure!(
            seen.len() <= MAX_FILES,
            "Choose fewer documents. The workspace holds 512 files."
        );
        let names = files.iter().map(|p| file_name(p)).collect();
        Self::new(names, move |progress| {
            let skipped = count - files.len();
            let mut docs = Vec::with_capacity(files.len());
            for (i, path) in files.into_iter().enumerate() {
                ensure!(!progress.cancelled.load(Relaxed), "Import cancelled.");
                progress.pages.store(0, Relaxed);
                progress.file.store(i, Relaxed);
                let doc = Source::load(path, budget, |page, pages| {
                    progress.page.store(page + 1, Relaxed);
                    progress.pages.store(pages, Relaxed);
                    !progress.cancelled.load(Relaxed)
                });
                if let Some(error) = &doc.error {
                    anyhow::bail!("No files added. {}: {error}", file_name(&doc.path));
                }
                budget.bytes -= doc.bytes;
                budget.words -= doc.words;
                docs.push(Arc::new(doc));
            }
            Ok(Outcome::Import(docs, skipped))
        })
    }

    fn searching(docs: Documents, req: &Value) -> Result<Self> {
        ensure!(!docs.is_empty(), "Add documents first.");
        let mode = if req["phrase"] == true {
            Mode::Phrase
        } else {
            Mode::Nearby
        };
        let query = Query::new(req["query"].as_str().context("Enter a search.")?, mode)?;
        let names = docs.iter().map(|doc| file_name(&doc.path)).collect();
        Self::new(names, move |progress| {
            let mut matches = Vec::with_capacity(docs.len());
            for (i, doc) in docs.into_iter().enumerate() {
                ensure!(!progress.cancelled.load(Relaxed), "Search cancelled.");
                progress.file.store(i, Relaxed);
                matches.push(query.search(&doc));
            }
            Ok(Outcome::Search(Search { query, matches }))
        })
    }

    fn status(&self) -> Value {
        let state = &self.progress;
        let file = state.file.load(Relaxed);
        json!({"running":true,"done":file,"total":self.names.len(),"name":self.names[file],
               "page":state.page.load(Relaxed),"pages":state.pages.load(Relaxed)})
    }
}

impl Engine {
    pub(super) fn run(&mut self, op: &str, req: &Value) -> Result<Value> {
        let job = if op == "reviewImport" {
            Job::importing(&self.docs, req)?
        } else {
            Job::searching(self.docs.clone(), req)?
        };
        let status = job.status();
        self.job = Some(job);
        if req["background"] == true {
            return Ok(status);
        }
        self.finish()
    }

    pub(super) fn progress(&mut self, cancel: bool) -> Result<Value> {
        let job = self.job.as_ref().context("No operation is in progress.")?;
        let state = &job.progress;
        if cancel {
            state.cancelled.store(true, Relaxed);
        }
        if job.worker.is_finished() {
            return self.finish();
        }
        Ok(job.status())
    }

    fn finish(&mut self) -> Result<Value> {
        let job = self.job.take().context("No operation is in progress.")?;
        let result = job.worker.join().map_err(|_| {
            anyhow::anyhow!("Could not process the documents. Your workspace has not changed.")
        })?;
        if job.progress.cancelled.load(Relaxed) {
            return Ok(json!({"cancelled":true}));
        }
        match result? {
            Outcome::Import(docs, skipped) => {
                let rows: Vec<_> = docs.iter().map(|doc| {
                    json!({"name":file_name(&doc.path),"path":doc.path,"coverage":doc.coverage(),
                           "gaps":doc.gaps(),"pages":doc.pages.len()})
                }).collect();
                self.pending = Some(docs);
                Ok(json!({"files":rows,"skipped":skipped}))
            }
            Outcome::Search(search) => {
                self.search = Some(search);
                Ok(self.catalog())
            }
        }
    }
}
