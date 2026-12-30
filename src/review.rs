use crate::{
    search::{Matches, Query},
    source::Source,
};
use regex::Regex;
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, Write},
    path::Path,
    sync::LazyLock,
};

static VALUES: LazyLock<Regex> = LazyLock::new(|| {
    let month = r"(?:jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|jun(?:e)?|jul(?:y)?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?";
    let day = r"\d{1,2}(?:st|nd|rd|th)?";
    let year = r"(?:,?\s+\d{4})?";
    let units = r"(?:business\s+|calendar\s+|working\s+)?(?:hours?|hrs?|days?|weeks?|months?|years?|yrs?|minutes?|units?|items?|miles?|km|kg|gb|dollars?|euros?|pounds?|percent|usd|eur|gbp|cad|aud|inr|times|claims?|visits?|repairs?|replacements?)";
    Regex::new(&format!(
        r"(?ix)
          \b\d{{4}}[-/.]\d{{1,2}}[-/.]\d{{1,2}}\b
        | \b\d{{1,2}}[-/.]\d{{1,2}}[-/.]\d{{2,4}}\b
        | \b{month}\s+(?:\d{{4}}|{day}{year})\b
        | \b{day}\s+{month}{year}\b
        | (?:[-+−]?\s*[$€£¥₹]\s*|\b(?:usd|eur|gbp|cad|aud|inr)\s+|[-+−]|\b)
          \d+(?:[,.]\d+)*(?:\s*%|[\s-]*{units}\b)?
        | \b(?:one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|fifteen|twenty|thirty|sixty|ninety|hundred)[\s-]+{units}\b"
    )).unwrap()
});

pub fn values(text: &str) -> BTreeSet<&str> {
    VALUES.find_iter(text).map(|m| m.as_str().trim()).collect()
}

pub fn list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let text = items.into_iter().collect::<Vec<_>>().join("  ·  ");
    if text.is_empty() {
        "None detected".into()
    } else {
        text
    }
}

pub fn difference(left: Option<&str>, right: Option<&str>) -> String {
    let (Some(left), Some(right)) = (left, right) else {
        return "Two supported excerpts are needed to compare values.".into();
    };
    let a = values(left);
    let b = values(right);
    if a.is_empty() && b.is_empty() {
        return "No recognizable dates or quantities in these excerpts.".into();
    }
    if a == b {
        return "Same detected date and quantity text. Check the wording and exceptions.".into();
    }
    format!(
        "Only in A: {}\nOnly in B: {}",
        list(a.difference(&b).copied()),
        list(b.difference(&a).copied())
    )
}

pub fn wording(left: &str, right: &str) -> String {
    fn words(text: &str) -> std::collections::BTreeMap<String, &str> {
        let mut words = std::collections::BTreeMap::new();
        for word in text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().any(char::is_alphabetic))
        {
            words.entry(word.to_lowercase()).or_insert(word);
        }
        words
    }
    let a = words(left);
    let b = words(right);
    let only_a = a
        .iter()
        .filter_map(|(k, v)| (!b.contains_key(k)).then_some(*v));
    let only_b = b
        .iter()
        .filter_map(|(k, v)| (!a.contains_key(k)).then_some(*v));
    format!(
        "Words only in A: {}\nWords only in B: {}",
        list(only_a),
        list(only_b)
    )
}

pub fn status(doc: &Source, matches: &Matches) -> &'static str {
    if doc.error.is_some() || doc.index.is_empty() {
        "Unsupported · cannot check"
    } else if matches.hits.is_empty() {
        "Missing evidence · no match in searchable text"
    } else if matches.insufficient {
        "Missing evidence · reviewer marked the match insufficient"
    } else {
        "Text match · verify context"
    }
}

pub struct Entry {
    pub title: String,
    pub findings: Vec<String>,
    pub comparison: Option<String>,
    pub note: String,
}

impl Entry {
    pub fn capture<'a>(
        query: &Query,
        documents: impl Iterator<Item = (&'a Source, &'a Matches)>,
        pair: bool,
    ) -> Self {
        let mut excerpts = Vec::new();
        let mut findings = Vec::new();
        for (i, (doc, matches)) in documents.enumerate() {
            let key = if pair {
                ["A", "B"][i].to_string()
            } else {
                (i + 1).to_string()
            };
            let mut finding = format!(
                "[{key}] {}\n{}\n{}",
                doc.path.display(),
                status(doc, matches),
                doc.coverage()
            );
            if doc.unavailable > 0 || doc.error.is_some() {
                finding.push_str(&format!("\n{}", doc.gaps()));
            }
            let quote = matches.selected_quote(doc, query);
            if let Some(q) = &quote {
                let value_text = list(values(q.text));
                let matched = list(q.highlights.iter().map(|range| &q.text[range.clone()]));
                finding.push_str(&format!(
                    "\n{} · Match {} of {}\nMatched words: {matched}\nDetected values: {value_text}\nExcerpt:\n",
                    q.location,
                    matches.selected + 1,
                    matches.count()
                ));
                for line in q.text.split('\n') {
                    finding.push_str(&format!("  | {line}\n"));
                }
            }
            excerpts.push(quote.filter(|_| !matches.insufficient).map(|q| q.text));
            findings.push(finding);
        }
        let comparison = pair.then(|| {
            let mut summary = difference(excerpts[0], excerpts[1]);
            if let [Some(a), Some(b)] = excerpts[..] {
                summary.push_str("\n\nWord sets (ignoring case, frequency and order)\n");
                summary.push_str(&wording(a, b));
            }
            summary
        });
        Self {
            title: format!("{} · {}", query.input, query.mode.label()),
            findings,
            comparison,
            note: String::new(),
        }
    }
}

pub fn report(entries: &[Entry]) -> String {
    let mut text = "EVIDENCE  |  Document review\n\
        Local text snapshots. PDF pages count from 1; PDF lines refer to extraction order.\n\
        No OCR. Text matches are not findings of coverage. Missing evidence is not proof of absence.\n\
        Values are literal patterns, not normalized or interpreted. Check the original documents.\n\
        Searches use whole words, ignoring case and punctuation; | separates alternatives.\n\
        Counts marked + show the first 1,000 locations. One excerpt is shown per matching file.\n".to_owned();
    for (i, entry) in entries.iter().enumerate() {
        text.push_str(&format!("\n======= {}. {} =======\n", i + 1, entry.title));
        if let Some(diff) = &entry.comparison {
            text.push_str(&format!(
                "Date / quantity text in selected excerpts\n{diff}\n"
            ));
        }
        for finding in &entry.findings {
            text.push_str(&format!("\n{finding}\n"));
        }
        if !entry.note.trim().is_empty() {
            text.push_str("\nReviewer note:\n");
            for line in entry.note.lines() {
                text.push_str(&format!("  > {line}\n"));
            }
        }
    }
    text
}

pub fn write_new(path: &Path, text: &str) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    if let Err(error) = file
        .write_all(text.as_bytes())
        .and_then(|_| file.sync_all())
    {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}
