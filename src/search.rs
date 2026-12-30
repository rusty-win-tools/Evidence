use crate::source::{Page, Position, Source};
use anyhow::{Result, ensure};
use std::ops::Range;

const WINDOW: u32 = 30;
pub const MAX_HITS: usize = 1_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Nearby,
    Phrase,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Nearby => "All within 30 words",
            Self::Phrase => "Adjacent words",
        }
    }
}

pub struct Query {
    pub input: String,
    pub mode: Mode,
    groups: Vec<Vec<String>>,
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub page: usize,
    pub first: usize,
    pub last: usize,
    group: usize,
}

#[derive(Default)]
pub struct Matches {
    pub hits: Vec<Hit>,
    pub truncated: bool,
    pub selected: usize,
    pub insufficient: bool,
    pub wider: bool,
}

impl Matches {
    pub fn current(&self) -> Option<Hit> {
        self.hits.get(self.selected).copied()
    }

    pub fn selected_quote<'a>(&self, doc: &'a Source, query: &Query) -> Option<Quote<'a>> {
        self.current()
            .map(|hit| query.extract(doc, hit, self.wider))
    }

    pub fn count(&self) -> String {
        format!(
            "{}{}",
            self.hits.len(),
            if self.truncated { "+" } else { "" }
        )
    }
}

impl Query {
    pub fn new(input: &str, mode: Mode) -> Result<Self> {
        let mut groups = Vec::new();
        let input = input.trim();
        ensure!(input.chars().count() <= 256, "Use at most 256 characters.");
        for group in input.split('|') {
            let mut words = group
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_lowercase)
                .collect::<Vec<_>>();
            ensure!(!words.is_empty(), "Enter words on each side of |.");
            ensure!(
                words.len() <= WINDOW as usize,
                "Use at most {WINDOW} words per alternative."
            );
            if mode == Mode::Nearby {
                words.sort_unstable();
                words.dedup();
            }
            groups.push(words);
        }
        ensure!(groups.len() <= 8, "Use at most eight alternatives.");
        Ok(Self {
            input: input.to_owned(),
            mode,
            groups,
        })
    }

    pub fn search(&self, source: &Source) -> Matches {
        let mut hits = Vec::new();
        for (group, words) in self.groups.iter().enumerate() {
            let Some(lists) = words
                .iter()
                .map(|word| source.index.get(word))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            // Drive intersections from the least common term, never scan page text.
            let anchor = (0..lists.len()).min_by_key(|&i| lists[i].len()).unwrap();
            let mut seen = std::collections::HashSet::new();
            for &at in lists[anchor] {
                let span = if lists.len() == 1 {
                    Some((at.word, at.word))
                } else if self.mode == Mode::Phrase {
                    phrase(&lists, anchor, at)
                } else {
                    nearby(&lists, anchor, at)
                };
                if let Some((first, last)) = span {
                    if !seen.insert((at.page, first, last)) {
                        continue;
                    }
                    hits.push(Hit {
                        page: at.page as usize,
                        first: first as usize,
                        last: last as usize,
                        group,
                    });
                    if seen.len() > MAX_HITS {
                        break;
                    }
                }
            }
        }
        hits.sort_unstable_by_key(|h| (h.page, h.first, h.last, h.group));
        hits.dedup_by_key(|h| (h.page, h.first, h.last));
        let truncated = hits.len() > MAX_HITS;
        hits.truncate(MAX_HITS);
        Matches {
            hits,
            truncated,
            ..Default::default()
        }
    }

    pub fn quote<'a>(&self, source: &'a Source, hit: Hit) -> Quote<'a> {
        self.extract(source, hit, false)
    }

    fn extract<'a>(&self, source: &'a Source, hit: Hit, wider: bool) -> Quote<'a> {
        let page = &source.pages[hit.page];
        let range = page.excerpt(hit.first, hit.last, !source.pdf, wider);
        self.span(source, hit, range)
    }

    pub fn span<'a>(&self, source: &'a Source, hit: Hit, range: Range<usize>) -> Quote<'a> {
        let page = &source.pages[hit.page];
        let highlights = page.words[hit.first..=hit.last]
            .iter()
            .map(|word| word.start as usize..word.end as usize)
            .filter(|r| r.start >= range.start && r.end <= range.end)
            .filter(|r| self.groups[hit.group].contains(&page.text[r.clone()].to_lowercase()))
            .map(|r| r.start - range.start..r.end - range.start)
            .collect();
        Quote {
            location: page.location(hit.first, hit.last, source.pdf),
            text: &page.text[range],
            highlights,
        }
    }
}

pub struct Quote<'a> {
    pub location: String,
    pub text: &'a str,
    pub highlights: Vec<Range<usize>>,
}

fn phrase(lists: &[&Vec<Position>], anchor: usize, at: Position) -> Option<(u32, u32)> {
    let start = at.word.checked_sub(anchor as u32)?;
    lists
        .iter()
        .enumerate()
        .all(|(i, positions)| {
            i == anchor
                || positions
                    .binary_search(&Position {
                        page: at.page,
                        word: start + i as u32,
                    })
                    .is_ok()
        })
        .then_some((start, start + lists.len() as u32 - 1))
}

fn nearby(lists: &[&Vec<Position>], anchor: usize, at: Position) -> Option<(u32, u32)> {
    let mut points = vec![(at.word, anchor)];
    let low = Position {
        page: at.page,
        word: at.word.saturating_sub(WINDOW - 1),
    };
    let high = Position {
        page: at.page,
        word: at.word + WINDOW - 1,
    };
    for (term, list) in lists.iter().enumerate() {
        if term == anchor {
            continue;
        }
        let start = list.partition_point(|&p| p < low);
        let mut local = list[start..].iter().take_while(|&&p| p <= high).peekable();
        local.peek()?;
        points.extend(local.map(|p| (p.word, term)));
    }
    // A nearest word on each side can span more than the limit. Instead take
    // the shortest complete window containing this exact anchor occurrence.
    points.sort_unstable();
    let mut counts = [0_u32; WINDOW as usize];
    let (mut found, mut left, mut best) = (0, 0, None);
    let mut shortest = WINDOW;
    for (right, term) in &points {
        if counts[*term] == 0 {
            found += 1;
        }
        counts[*term] += 1;
        while found == lists.len() {
            let (start, first_term) = points[left];
            if right - start < shortest {
                shortest = right - start;
                best = Some((start, *right));
            }
            left += 1;
            counts[first_term] -= 1;
            if counts[first_term] == 0 {
                found -= 1;
            }
        }
    }
    best
}

impl Page {
    pub fn location(&self, first: usize, last: usize, pdf: bool) -> String {
        let start = self.words[first].line;
        let end = self.words[last].line;
        let lines = if start == end {
            format!("line {start}")
        } else {
            format!("lines {start}–{end}")
        };
        format!(
            "Page {} · {}{lines}",
            self.number,
            if pdf { "extracted " } else { "" }
        )
    }

    fn excerpt(&self, first: usize, last: usize, plain: bool, wider: bool) -> Range<usize> {
        let boundary = |i: usize| {
            let gap = &self.text[self.words[i - 1].end as usize..self.words[i].start as usize];
            gap.len() > 64
                || (!wider
                    && ((plain && gap.contains('\n'))
                        || (gap.contains(['.', '!', '?', ';'])
                            && gap.contains(char::is_whitespace))))
        };
        let (left, right) = if wider { (44, 55) } else { (24, 32) };
        let mut start = first;
        while start > 0 && first - start < left && !boundary(start) {
            start -= 1;
        }
        let mut end = last;
        while end + 1 < self.words.len() && end - last < right && !boundary(end + 1) {
            end += 1;
        }
        let mut from = self.words[start].start as usize;
        let mut to = self.words[end].end as usize;
        while self.words[start].start as usize - from < 12
            && let Some(c) = self.text[..from]
                .chars()
                .next_back()
                .filter(|c| "$€£¥₹(+−-".contains(*c))
        {
            from -= c.len_utf8();
        }
        while to - (self.words[end].end as usize) < 12
            && let Some(c) = self.text[to..]
                .chars()
                .next()
                .filter(|c| ".?!:;%)".contains(*c))
        {
            to += c.len_utf8();
        }
        from..to
    }
}
