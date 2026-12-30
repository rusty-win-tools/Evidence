use anyhow::{Context, Result, bail, ensure};
use pdf_extract::{Document, PlainTextOutput, output_doc_page};
use std::{
    collections::HashMap,
    fs,
    panic::catch_unwind,
    path::{Path, PathBuf},
};

pub const FORMATS: &[&str] = &["pdf", "txt", "text", "md", "markdown", "csv", "tsv", "log"];
pub const MAX_FILES: usize = 512;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_PAGES: usize = 2_000;

#[derive(Clone, Copy)]
pub struct Budget {
    pub bytes: usize,
    pub words: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            bytes: 96 * 1024 * 1024,
            words: 6_000_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub page: u32,
    pub word: u32,
}

#[derive(Clone, Copy)]
pub struct Word {
    pub start: u32,
    pub end: u32,
    pub line: u32,
}

pub struct Page {
    pub number: u32,
    pub text: String,
    pub words: Vec<Word>,
    pub issue: Option<&'static str>,
}

pub struct Source {
    pub path: PathBuf,
    pub pdf: bool,
    pub pages: Vec<Page>,
    pub index: HashMap<String, Vec<Position>>,
    pub error: Option<String>,
    pub unavailable: usize,
    pub bytes: usize,
    pub words: usize,
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn decode(bytes: &[u8]) -> Result<String> {
    let text = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        ensure!(bytes.len().is_multiple_of(2), "Incomplete UTF-16 text.");
        let units = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                if bytes[0] == 0xff {
                    u16::from_le_bytes(*pair)
                } else {
                    u16::from_be_bytes(*pair)
                }
            })
            .collect::<Vec<_>>();
        String::from_utf16(&units).context("Invalid UTF-16 text.")?
    } else {
        std::str::from_utf8(bytes)
            .context("Save this document as UTF-8 or UTF-16 with a BOM.")?
            .trim_start_matches('\u{feff}')
            .to_owned()
    };
    ensure!(
        !text.chars().any(|c| c.is_control() && !c.is_whitespace()),
        "This looks like binary data. Choose a plain text document."
    );
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

impl Source {
    fn empty(path: PathBuf) -> Self {
        Self {
            path,
            pdf: false,
            pages: Vec::new(),
            index: HashMap::new(),
            error: None,
            unavailable: 0,
            bytes: 0,
            words: 0,
        }
    }

    pub fn load(path: PathBuf, budget: Budget, progress: impl Fn(usize, usize) -> bool) -> Self {
        let result = catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<_> {
            let ext = path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            ensure!(
                FORMATS.contains(&ext.as_str()),
                "Choose a PDF or plain document (TXT, MD, CSV, TSV or LOG)."
            );
            let info = fs::metadata(&path)?;
            ensure!(info.is_file(), "Choose individual files, not folders.");
            ensure!(
                info.len() <= MAX_BYTES as u64,
                "File exceeds 64 MiB. Split it and retry."
            );
            Self::parse(path.clone(), &fs::read(&path)?, budget, progress)
        }));
        let mut failed = Self::empty(path);
        failed.error = Some(match result {
            Ok(Ok(source)) => return source,
            Ok(Err(err)) => format!("{err:#}"),
            Err(_) => "The document parser could not read this file.".into(),
        });
        failed
    }

    pub(crate) fn parse(
        path: PathBuf,
        bytes: &[u8],
        budget: Budget,
        progress: impl Fn(usize, usize) -> bool,
    ) -> Result<Self> {
        let mut doc = Self::empty(path);
        doc.pdf = doc
            .path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        if doc.pdf {
            let pdf = Document::load_mem(bytes).context("Cannot open PDF")?;
            ensure!(
                !pdf.is_encrypted(),
                "Locked PDF. Import an unlocked copy you are permitted to read."
            );
            let pages = pdf.get_pages();
            ensure!(!pages.is_empty(), "PDF has no readable page tree.");
            ensure!(
                pages.len() <= MAX_PAGES,
                "Split PDFs over {MAX_PAGES} pages before importing."
            );
            // The all-pages helper stops at the first error. Keep the original page
            // numbers and surface gaps instead of silently losing later evidence.
            for (i, &number) in pages.keys().enumerate() {
                ensure!(progress(i, pages.len()), "Import cancelled.");
                let result = catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut out = String::new();
                    output_doc_page(&pdf, &mut PlainTextOutput::new(&mut out), number).map(|_| out)
                }));
                let (text, issue) = match result {
                    Ok(Ok(text)) => (text, None),
                    _ => (String::new(), Some("PDF page extraction failed.")),
                };
                doc.add_page(number, text, 1, issue, budget)?;
            }
        } else {
            let text = decode(bytes)?;
            let mut first_line = 1;
            for (i, page) in text.split('\u{c}').enumerate() {
                ensure!(
                    i < MAX_PAGES,
                    "Too many form-feed pages; split the document."
                );
                doc.add_page(i as u32 + 1, page.to_owned(), first_line, None, budget)?;
                first_line += page.bytes().filter(|b| *b == b'\n').count() as u32;
            }
        }
        Ok(doc)
    }

    fn add_page(
        &mut self,
        number: u32,
        text: String,
        mut line: u32,
        mut issue: Option<&'static str>,
        budget: Budget,
    ) -> Result<()> {
        self.bytes += text.len();
        ensure!(
            self.bytes <= budget.bytes,
            "Workspace text limit (96 MiB). Remove files or split this document."
        );
        let mut words = Vec::new();
        let mut start = None;
        for (offset, c) in text.char_indices().chain([(text.len(), ' ')]) {
            if c.is_alphanumeric() {
                start.get_or_insert(offset);
            } else {
                if let Some(at) = start.take() {
                    if self.words >= budget.words {
                        bail!(
                            "Workspace limit (6 million words). Remove files or split this document."
                        );
                    }
                    ensure!(
                        offset - at <= 4096,
                        "An unusually long word prevents indexing. Export as plain text first."
                    );
                    let token = text[at..offset].to_lowercase();
                    self.index.entry(token).or_default().push(Position {
                        page: self.pages.len() as u32,
                        word: words.len() as u32,
                    });
                    words.push(Word {
                        start: at as u32,
                        end: offset as u32,
                        line,
                    });
                    self.words += 1;
                }
                if c == '\n' {
                    line += 1;
                }
            }
        }
        if words.is_empty() {
            self.unavailable += 1;
            issue.get_or_insert(if self.pdf {
                "No searchable text. Blank, scanned or unsupported page; no OCR."
            } else {
                "No searchable words on this page."
            });
        }
        self.pages.push(Page {
            number,
            text,
            words,
            issue,
        });
        Ok(())
    }

    pub fn coverage(&self) -> String {
        if self.error.is_some() {
            return "Not imported".into();
        }
        let total = self.pages.len();
        if self.unavailable == 0 {
            format!(
                "{} words · {total} page{}",
                self.words,
                if total == 1 { "" } else { "s" }
            )
        } else {
            format!("{} of {total} pages searchable", total - self.unavailable)
        }
    }

    pub fn gaps(&self) -> String {
        if let Some(message) = &self.error {
            return format!("Not searched: {message}");
        }
        if self.unavailable == 0 {
            return String::new();
        }
        let mut reasons = std::collections::BTreeMap::<_, Vec<_>>::new();
        for page in &self.pages {
            if let Some(reason) = page.issue {
                reasons
                    .entry(reason)
                    .or_default()
                    .push(page.number.to_string());
            }
        }
        reasons
            .into_iter()
            .map(|(reason, pages)| format!("{reason} Page(s): {}", pages.join(", ")))
            .collect::<Vec<_>>()
            .join("\n")
    }
}
