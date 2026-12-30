use crate::{
    review::{Entry, difference, report, values, write_new},
    search::{MAX_HITS, Mode, Query},
    source::{Budget, Source},
};
use pdf_extract::{Document, Object, Stream, dictionary};
use std::{fs, path::PathBuf};

fn parse(name: &str, bytes: &[u8]) -> Source {
    Source::parse(name.into(), bytes, Budget::default(), |_, _| true).unwrap()
}

fn sample_pdf() -> Vec<u8> {
    let mut pdf = Document::with_version("1.5");
    let tree = pdf.new_object_id();
    let font = pdf.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let image = pdf.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 1, "Height" => 1,
            "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8
        },
        vec![128],
    ));
    let mut pages = Vec::new();
    for payload in [
        "BT /F1 12 Tf 10 200 Td (Conditions apply.) Tj ET",
        "q 200 0 0 200 10 10 cm /Image1 Do Q",
        "BT /F1 12 Tf 10 200 Td (Limited warranty: 24 months.) Tj ET",
    ] {
        let stream = pdf.add_object(Stream::new(dictionary! {}, payload.as_bytes().to_vec()));
        let id = pdf.add_object(dictionary! {
            "Type" => "Page", "Parent" => tree, "Contents" => stream,
            "Resources" => dictionary! { "Font" => dictionary! {"F1" => font}, "XObject" => dictionary! {"Image1" => image} },
            "MediaBox" => vec![0.into(), 0.into(), 400.into(), 400.into()],
        });
        pages.push(Object::Reference(id));
    }
    pdf.objects.insert(
        tree,
        dictionary! { "Type" => "Pages", "Count" => 3, "Kids" => pages }.into(),
    );
    let catalog = pdf.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    pdf.trailer.set("Root", catalog);
    let mut bytes = Vec::new();
    pdf.save_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn pdf_image_gap_does_not_shift_later_citations() {
    let source = parse("supplier.PDF", &sample_pdf());
    assert_eq!(source.pages.len(), 3);
    assert_eq!(source.unavailable, 1);
    assert!(source.gaps().contains("Page(s): 2"));
    let query = Query::new("limited warranty", Mode::Phrase).unwrap();
    let matches = query.search(&source);
    let quote = query.quote(&source, matches.current().unwrap());
    assert!(quote.location.contains("Page 3"));
    assert_eq!(quote.text, "Limited warranty: 24 months.");
    let text = report(&[Entry::capture(
        &query,
        [(&source, &matches)].into_iter(),
        false,
    )]);
    assert!(text.contains("supplier.PDF") && text.contains("no OCR") && text.contains("Page 3"));
}

#[test]
fn preserves_utf16_words_and_line_numbers_without_crossing_pages() {
    let content = "\u{feff}Préface\r\nRemboursement – ÉTÉ\r\nlimité\u{c}Refusé.";
    let bytes = content
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let doc = parse("clauses.txt", &bytes);
    let query = Query::new("été limité | refund", Mode::Phrase).unwrap();
    let quote = query.quote(&doc, query.search(&doc).current().unwrap());
    assert_eq!(quote.location, "Page 1 · lines 2–3");
    assert_eq!(&quote.text[quote.highlights[0].clone()], "ÉTÉ");
    let page = &doc.pages[0].text;
    let suffix = query.span(
        &doc,
        query.search(&doc).current().unwrap(),
        page.find("limité").unwrap()..page.len(),
    );
    assert_eq!(suffix.highlights.len(), 1);
    assert_eq!(&suffix.text[suffix.highlights[0].clone()], "limité");
    let absent = Query::new("limité refusé", Mode::Nearby).unwrap();
    assert!(absent.search(&doc).hits.is_empty());
}

#[test]
fn proximity_uses_a_complete_window_and_phrase_requires_order_and_repetitions() {
    let doc = parse(
        "terms.txt",
        format!("pay {} fee or pay late. Pay pay.", "x ".repeat(30)).as_bytes(),
    );
    let near = Query::new("fee pay late", Mode::Nearby).unwrap();
    let hit = near.search(&doc).current().unwrap();
    let quote = near.quote(&doc, hit);
    let words: Vec<_> = quote
        .highlights
        .iter()
        .map(|r| &quote.text[r.clone()])
        .collect();
    assert_eq!(words, ["fee", "pay", "late"]);
    let exact = Query::new("pay fee | pay pay", Mode::Phrase).unwrap();
    assert_eq!(exact.search(&doc).hits.len(), 1);
    assert!(
        Query::new("or x", Mode::Nearby)
            .unwrap()
            .search(&doc)
            .current()
            .is_some()
    );
    let far = parse("far.txt", format!("a {} b", "x ".repeat(29)).as_bytes());
    assert!(
        Query::new("a b", Mode::Nearby)
            .unwrap()
            .search(&far)
            .current()
            .is_none()
    );
    assert!(Query::new("terms || fee", Mode::Phrase).is_err());
}

#[test]
fn caps_each_files_results_independently_and_keeps_page_order() {
    let doc = parse(
        "many.txt",
        format!("rare\u{c}{}", "pay ".repeat(MAX_HITS + 10)).as_bytes(),
    );
    let query = Query::new("pay | rare | pay", Mode::Nearby).unwrap();
    let matches = query.search(&doc);
    assert!(matches.truncated);
    assert_eq!(matches.hits.len(), MAX_HITS);
    assert_eq!(matches.hits[0].page, 0);
    assert_eq!(matches.hits[1].page, 1);
    let other = parse("other.txt", b"pay once");
    assert_eq!(query.search(&other).hits.len(), 1);
}

#[test]
fn reports_only_literal_differences_and_excludes_reviewer_rejections() {
    let left = parse(
        r"old\plan.txt",
        b"Warranty: 12 months, $1,250.00 until May 1, 2027.",
    );
    let right = parse(
        r"new\plan.txt",
        b"Warranty: 24 months, $1,250.00 until 2028-05-01.",
    );
    let query = Query::new("warranty", Mode::Nearby).unwrap();
    let a = query.search(&left);
    let mut b = query.search(&right);
    let entry = Entry::capture(&query, [(&left, &a), (&right, &b)].into_iter(), true);
    let delta = entry.comparison.as_ref().unwrap();
    assert!(delta.contains("12 months") && delta.contains("24 months"));
    assert!(delta.contains("May 1, 2027") && delta.contains("2028-05-01"));
    assert!(!delta.contains("$1,250.00"));
    b.insufficient = true;
    let rejected = Entry::capture(&query, [(&left, &a), (&right, &b)].into_iter(), true);
    assert_eq!(rejected.comparison.unwrap(), difference(None, None));
    let text = report(&[entry]);
    assert!(text.contains(r"old\plan.txt") && text.contains(r"new\plan.txt"));
    let detected = values("15 business days, 3.5%, 14/07/2029, two years");
    assert_eq!(detected.len(), 4);
    assert!(detected.contains("15 business days") && detected.contains("3.5%"));
}

#[test]
fn wider_excerpts_include_adjacent_terms_but_cannot_cross_pages() {
    let a = parse(
        "a.txt",
        b"Warranty:\nRepairs not covered for 12 months.\x0cDelivery: 7 days.",
    );
    let b = parse("b.txt", b"Warranty:\nRepairs covered for 24 months.");
    let query = Query::new("warranty", Mode::Phrase).unwrap();
    let mut ma = query.search(&a);
    let mut mb = query.search(&b);
    assert_eq!(ma.selected_quote(&a, &query).unwrap().text, "Warranty:");
    ma.wider = true;
    mb.wider = true;
    let review = Entry::capture(&query, [(&a, &ma), (&b, &mb)].into_iter(), true);
    let text = report(&[review]);
    assert!(text.contains("Words only in A: not"));
    assert!(text.contains("Only in B: 24 months"));
    assert!(text.contains("Matched words: Warranty"));
    assert!(!text.contains("Delivery"));
}

#[test]
fn no_match_and_unreadable_input_are_not_conflated() {
    let other = parse("policy.txt", b"Returns accepted.");
    let blank = parse("empty.txt", b" \n");
    let q = Query::new("warranty", Mode::Nearby).unwrap();
    let (ma, mb) = (q.search(&other), q.search(&blank));
    let text = report(&[Entry::capture(
        &q,
        [(&other, &ma), (&blank, &mb)].into_iter(),
        true,
    )]);
    assert!(text.contains("Missing evidence") && text.contains("cannot check"));
    assert!(!text.contains("Excerpt:") && text.contains("not proof of absence"));
    let invalid = |bytes: &[u8]| {
        Source::parse("bad.txt".into(), bytes, Budget::default(), |_, _| true).is_err()
    };
    assert!(invalid(b"\xff") && invalid(b"text\0data") && invalid(b"\xff\xfe\xff"));
}

#[test]
fn local_load_and_export_do_not_overwrite_input() {
    let dir = PathBuf::from(format!("evidence-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("review.txt");
    write_new(&path, "Coverage: 14 days").unwrap();
    let doc = Source::load(path.clone(), Budget::default(), |_, _| true);
    let attempt = write_new(&path, "new report");
    let bytes = fs::read(&path).unwrap();
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
    assert!(doc.index.contains_key("coverage"));
    assert!(attempt.is_err());
    assert_eq!(bytes, b"Coverage: 14 days");
}
