//! Opt-in reuse of complete OFN records in a single committed revision.
//!
//! The scanner only proposes boundaries. horned-owl parses every initial
//! document, every changed header and all changed blocks on both sides.
//! An unchanged block was already parsed in the same prefix environment.
//! Never reuse a source with two records for one annotated component.
use super::{ElSession, RcStr, SetOntology, parse};
use anyhow::Result as AnyResult;
use horned_owl::model::MutableOntology;
use std::collections::HashSet;
use std::ops::Range;

type Source = SetOntology<RcStr>;

// Bound the extra retained input and the transient block index independently
// of the protocol's line limit. Larger documents still use ordinary replace.
const MAX_BYTES: usize = 96 << 20;
const MAX_BLOCKS: usize = 250_000;

struct Layout {
    header: usize,
    records: usize,
    blocks: Vec<Range<usize>>,
    // Record counts per block, needed when skipping the lexical scan.
    sizes: Vec<u8>,
    // Transient old/new block pairs, removed before committing.
    hits: Vec<(usize, usize)>,
}

pub(super) struct Snapshot {
    text: String,
    layout: Layout,
    #[cfg(test)]
    reused: bool,
}

/// Return the next cache only after a successful commit. A failed parse
/// or update leaves the caller's old text paired with the old revision.
pub(super) fn replace(
    session: &mut ElSession,
    old: Option<&Snapshot>,
    text: String,
) -> AnyResult<Option<Snapshot>> {
    let mut next = match Snapshot::with_prior(text, old) {
        Ok(next) => next,
        Err(text) => {
            session.replace(parse(&text)?)?;
            return Ok(None);
        }
    };
    let hits = std::mem::take(&mut next.layout.hits);
    if let Some((add, del)) = old.and_then(|s| s.delta(&next, session, &hits)) {
        session.apply(&add, &del)?;
        #[cfg(test)]
        let next = Snapshot {
            reused: true,
            ..next
        };
        return Ok(Some(next));
    }
    let source = parse(&next.text)?;
    let unique = next.unique(&source);
    session.replace(source)?;
    Ok(unique.then_some(next))
}

fn space(b: &[u8], mut i: usize) -> usize {
    loop {
        while matches!(b.get(i), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            i += 1;
        }
        if b.get(i) != Some(&b'#') {
            return i;
        }
        while i < b.len() && !matches!(b[i], b'\n' | b'\r') {
            i += 1;
        }
    }
}

// Match the stream reader's lexical rules. Whitespace, comments and even
// blank lines inside a literal or nested expression are never boundaries.
fn end(b: &[u8], mut i: usize) -> Option<usize> {
    let mut depth = 1;
    while let Some(&c) = b.get(i) {
        i += 1;
        match c {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            b'<' => i += b[i..].iter().position(|&x| x == b'>')? + 1,
            b'#' => i = space(b, i - 1),
            b'"' => loop {
                let x = *b.get(i)?;
                i += 1;
                match x {
                    b'"' => break,
                    b'\\' if matches!(b.get(i), Some(b'"' | b'\\')) => i += 1,
                    _ => {}
                }
            },
            _ => {}
        }
    }
    None
}

impl Snapshot {
    pub(super) fn scan(text: String) -> Result<Self, String> {
        Self::with_prior(text, None)
    }

    fn with_prior(text: String, prior: Option<&Self>) -> Result<Self, String> {
        match Layout::with_prior(&text, prior) {
            Some(layout) => Ok(Self {
                text,
                layout,
                #[cfg(test)]
                reused: false,
            }),
            None => Err(text),
        }
    }

    pub(super) fn unique(&self, source: &Source) -> bool {
        self.layout.records == source.iter().count()
    }

    fn blocks(&self) -> impl Iterator<Item = &str> {
        self.layout.blocks.iter().map(|r| &self.text[r.clone()])
    }

    // The full header (including ontology annotations and version) is
    // always reparsed. Only whole axiom blocks are eligible for reuse.
    fn fragment(&self, changed: &str) -> Option<Source> {
        let header = &self.text[..self.layout.header];
        let text = format!("{header}\n{changed})");
        let source = parse(&text).ok()?;
        // A set collapses duplicates, including different spellings of
        // the same IRI. Decline the shortcut on a many-to-one mapping.
        (Layout::scan(&text)?.records == source.iter().count()).then_some(source)
    }

    fn delta(
        &self,
        next: &Self,
        session: &ElSession,
        hits: &[(usize, usize)],
    ) -> Option<(Source, Source)> {
        if self.text[..self.layout.header] != next.text[..next.layout.header] {
            return None;
        }
        let mut positions = HashSet::new();
        let mut pending = Vec::new();
        let mut used = vec![false; self.layout.blocks.len()];
        let mut same = vec![false; next.layout.blocks.len()];
        for &(a, b) in hits {
            if std::mem::replace(&mut used[a], true) {
                return None;
            }
            same[b] = true;
        }
        positions.extend(
            self.blocks()
                .zip(used)
                .filter_map(|(r, u)| (!u).then_some(r)),
        );
        pending.extend(
            next.blocks()
                .zip(same)
                .filter_map(|(r, u)| (!u).then_some(r)),
        );
        // Avoid parsing two large fragments on an unrelated replacement.
        let budget = usize::midpoint(self.text.len(), next.text.len()) + 4096;
        let mut removed = String::new();
        let mut added = String::new();
        for s in pending {
            if !positions.remove(s) {
                if added.len() + s.len() > budget {
                    return None;
                }
                added.push_str(s);
                added.push('\n');
            }
        }
        for s in positions {
            if removed.len() + s.len() + added.len() > budget {
                return None;
            }
            removed.push_str(s);
            removed.push('\n');
        }
        let before = self.fragment(&removed)?;
        let after = next.fragment(&added)?;
        let mut add = Source::new();
        for a in &after {
            if !before.i().contains(a) {
                // A new spelling might duplicate an unchanged record.
                if session.source().i().contains(a) {
                    return None;
                }
                add.insert(a.clone());
            }
        }
        let del = before
            .iter()
            .filter(|a| !after.i().contains(a))
            .cloned()
            .collect();
        Some((add, del))
    }
}

impl Layout {
    fn scan(text: &str) -> Option<Self> {
        Self::with_prior(text, None)
    }
    fn with_prior(text: &str, prior: Option<&Snapshot>) -> Option<Self> {
        if text.len() > MAX_BYTES || text.contains("_:") {
            return None;
        }
        let b = text.as_bytes();
        let mut i = space(b, 0);
        while b[i..].starts_with(b"Prefix(") {
            i = space(b, end(b, i + 7)?);
        }
        if !b[i..].starts_with(b"Ontology(") {
            return None;
        }
        i = space(b, i + 9);
        let mut records = 0;
        for _ in 0..2 {
            if b.get(i) != Some(&b'<') {
                break;
            }
            records = 1; // ontology and version form one OntologyID
            i = space(b, i + b[i..].iter().position(|&x| x == b'>')? + 1);
        }
        while b[i..].starts_with(b"Annotation(") {
            records += 1;
            i = space(b, end(b, i + 11)?);
        }
        let header = i;
        let mut blocks = Vec::new();
        let mut cursor = 0;
        let mut sizes = Vec::new();
        let mut hits = Vec::new();
        // An anchor only selects a candidate. Always compare every byte
        // through its closing parenthesis from a known record boundary.
        // Bound speculative comparisons even for long, near-identical runs.
        let mut remaining = b.len().saturating_mul(2);
        let mut anchors = std::collections::HashMap::new();
        if let Some(s) = prior {
            for (idx, r) in s.layout.blocks.iter().enumerate() {
                if let Some(key) = s.text.as_bytes().get(r.start..r.start + 64) {
                    // A collision keeps only the last candidate. Missing an
                    // earlier match costs a scan, never a false hit.
                    anchors.insert(key, idx);
                }
            }
        }
        let mut start = i;
        let mut count = 0u8;
        while *b.get(i)? != b')' {
            if count == 0
                && let Some(s) = prior
            {
                let old = &s.layout.blocks;
                let mut matches = |&n: &usize| {
                    old.get(n).is_some_and(|r| {
                        if r.len() > remaining {
                            return false;
                        }
                        remaining -= r.len();
                        b[i..].starts_with(&s.text.as_bytes()[r.clone()])
                    })
                };
                if let Some(n) = Some(cursor)
                    .filter(&mut matches)
                    .or_else(|| anchors.get(b.get(i..i + 64)?).copied().filter(matches))
                {
                    if blocks.len() >= MAX_BLOCKS {
                        return None;
                    }
                    let stop = i + old[n].len();
                    let size = s.layout.sizes[n];
                    hits.push((n, blocks.len()));
                    blocks.push(i..stop);
                    sizes.push(size);
                    records += usize::from(size);
                    cursor = n + 1;
                    i = space(b, stop);
                    start = i;
                    continue;
                }
            }
            let name = i;
            while b.get(i).is_some_and(u8::is_ascii_alphabetic) {
                i += 1;
            }
            let keyword = &text[name..i];
            // Excludes imports, misplaced headers and unsupported syntax.
            if *b.get(i)? != b'('
                || !matches!(
                    keyword,
                    "Declaration"
                        | "AnnotationAssertion"
                        | "SubAnnotationPropertyOf"
                        | "SubClassOf"
                        | "EquivalentClasses"
                        | "DisjointClasses"
                        | "SubObjectPropertyOf"
                        | "TransitiveObjectProperty"
                )
            {
                return None;
            }
            let stop = end(b, i + 1)?;
            i = space(b, stop);
            records += 1;
            count += 1;
            // Group adjacent records only for index efficiency. Formatting
            // affects hit rate, never whether a record is complete.
            if keyword == "Declaration" || count == 32 || i - stop > 1 || b.get(i) == Some(&b')') {
                if blocks.len() >= MAX_BLOCKS {
                    return None;
                }
                blocks.push(start..stop);
                sizes.push(count);
                start = i;
                count = 0;
            }
        }
        (space(b, i + 1) == b.len()).then_some(Self {
            header,
            records,
            blocks,
            sizes,
            hits,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::incremental::Service;
    use serde_json::json;

    fn start(text: &str) -> Service {
        let mut service = Service::new(true);
        service
            .transact(
                json!({"op":"init","functional_syntax":text})
                    .to_string()
                    .as_bytes(),
            )
            .expect("init");
        service
    }

    fn check(service: &mut Service, text: &str, expect_delta: bool) {
        assert_eq!(verify(service, text), expect_delta);
    }

    fn verify(service: &mut Service, text: &str) -> bool {
        let session = service.state.as_ref().expect("session");
        let base = session.revision();
        service
            .transact(
                json!({"op":"replace","base_revision":base,"functional_syntax":text})
                    .to_string()
                    .as_bytes(),
            )
            .expect("replace");
        let session = service.state.as_ref().expect("session");
        assert_eq!(session.revision(), base + 1);
        let source = parse(text).expect("independent full parse");
        assert_eq!(session.source().iter().count(), source.iter().count());
        assert!(source.iter().all(|a| session.source().i().contains(a)));
        let fresh = ElSession::new(source).expect("fresh");
        let (a, b) = (session.taxonomy(None), fresh.taxonomy(None));
        assert_eq!(a.rows, b.rows);
        assert_eq!(a.unsatisfiable, b.unsatisfiable);
        assert_eq!(a.inconsistent, b.inconsistent);
        assert_eq!(a.consistency_undetermined, b.consistency_undetermined);
        assert_eq!(a.completeness_guaranteed, b.completeness_guaranteed);
        assert_eq!(a.dropped, b.dropped);
        service.previous.as_ref().is_some_and(|s| s.reused)
    }

    #[test]
    fn exact_skip_preserves_group_size_and_resumes_after_an_edit() {
        use std::fmt::Write as _;
        let mut group = String::new();
        for n in 0..32 {
            write!(group, "SubClassOf(<urn:A{n}> <urn:B>)").expect("write to string");
        }
        let text = format!("Ontology({group}Declaration(Class(<urn:C>)))");
        let prior = Snapshot::scan(text.clone()).expect("valid layout");
        let same = Layout::with_prior(&text, Some(&prior)).expect("unchanged");
        assert_eq!(same.hits, [(0, 0), (1, 1)]);
        assert_eq!(same.records, 33);
        let edited = text.replace("A31", "D31");
        let changed = Layout::with_prior(&edited, Some(&prior)).expect("changed last record");
        assert!(!changed.hits.contains(&(0, 0)));
        assert_eq!(changed.records, 33);
        let mut service = start(&text);
        check(&mut service, &edited, true);
        check(&mut service, &text, true);
    }

    #[test]
    fn shared_anchor_reordering_and_duplicate_recovery() {
        let name = "a".repeat(90);
        let block = |id| format!("Declaration(Class(<urn:{name}{id}>))");
        let (a, b, c) = (block(1), block(2), block(3));
        let mut s = start(&format!("Ontology({a}{b}{c})"));
        check(&mut s, &format!("Ontology({c}{a}{b})"), true);
        check(&mut s, &format!("Ontology({c}{c}{a}{b})"), false);
        check(&mut s, &format!("Ontology({a}{b})"), false);
        check(&mut s, &format!("Ontology({b}{c})"), true);
    }

    #[test]
    fn header_only_changes_match_a_full_parse() {
        let base = r#"Ontology(<urn:o> <urn:v1> Annotation(rdfs:label "one") Declaration(Class(<urn:A>)))"#;
        for next in [
            base.replace("urn:o", "urn:p"),
            base.replace("v1", "v2"),
            base.replace("one", "two"),
        ] {
            let mut s = start(base);
            check(&mut s, &next, false);
            check(&mut s, &next, true);
        }
        let mut s = start(base);
        let import = base.replace("Annotation(", "Import(<urn:other>) Annotation(");
        assert!(parse(&import).is_err());
        assert!(
            s.transact(
                json!({"op":"replace","base_revision":1,"functional_syntax":import})
                    .to_string()
                    .as_bytes()
            )
            .is_err()
        );
        assert_eq!(s.state.as_ref().expect("session").revision(), 1);
        check(&mut s, base, true);
    }

    #[test]
    fn moved_block_keeps_exact_bounds_and_rejects_an_edited_tail() {
        let stem = "x".repeat(80);
        let block = |id| format!("Declaration(Class(<urn:{stem}{id}>))");
        let (a, b) = (block(1), "Declaration(Class(<urn:B>))");
        let prior = Snapshot::scan(format!("Ontology({a}{b})")).expect("layout");
        let moved = format!("Ontology({b}{a})");
        let scan = Layout::with_prior(&moved, Some(&prior)).expect("moved layout");
        assert!(scan.hits.contains(&(0, 1)));
        assert_eq!(&moved[scan.blocks[1].clone()], a);
        let edited = format!("Ontology({b}{})", block(2));
        let scan = Layout::with_prior(&edited, Some(&prior)).expect("edited layout");
        assert!(!scan.hits.contains(&(0, 1)));
    }

    #[test]
    fn lexical_boundaries_and_exact_metadata() {
        let base = r#"Prefix(:=<urn:ex:>)
Ontology(<urn:example> <urn:v1>
Annotation(rdfs:label "first")
Declaration(Class(:A))
# comment with ( ) and "
AnnotationAssertion(rdfs:label :A "café \"x\" \\\\ # )

SubClassOf(:A :C)")
SubClassOf(Annotation(rdfs:label "α") :A ObjectIntersectionOf(:B <urn:x#D>))
SubClassOf(:B # unmatched ) in comment
:C))"#;
        let mut s = start(base);
        let changed = base
            .replace("v1", "v2")
            .replace("first", "second")
            .replace("α", "β")
            .replace(":B <urn:x#D>", ":E <urn:x#D>");
        check(&mut s, &changed, false);
        let crlf = changed.replace('\n', "\r\n");
        check(&mut s, &crlf.replacen("\r\n", "\n", 1), false);
        // A byte change before Ontology( invalidates the prefix environment.
        check(&mut s, &crlf, false);
        check(&mut s, base, false);
        check(&mut s, base, true);
    }

    #[test]
    fn duplicate_occurrences_and_aliases_cannot_hide_a_deletion() {
        let base = "Prefix(:=<urn:>) Ontology(Declaration(Class(:A)) SubClassOf(:A :B))";
        for alias in ["Declaration(Class(:A))", "Declaration(Class(<urn:A>))"] {
            let repeated = base.replace("SubClassOf", &format!("{alias} SubClassOf"));
            let mut s = start(base);
            check(&mut s, &repeated, false);
            assert!(s.previous.is_none());
            check(&mut s, base, false);
            check(&mut s, "Prefix(:=<urn:>) Ontology()", true);
            let mut s = start(&repeated);
            assert!(s.previous.is_none());
            check(&mut s, base, false);
        }
    }

    #[test]
    fn prefix_rebinding_and_unsupported_documents_use_full_parse() {
        let a = "Prefix(:=<urn:a:>) Ontology(SubClassOf(:A :B))";
        let b = a.replace("urn:a:", "urn:b:");
        let mut s = start(a);
        check(&mut s, &b, false);
        check(&mut s, &b, true);
        check(
            &mut s,
            "Ontology(Declaration(Class(<urn:A>)) ObjectPropertyDomain(<urn:p> <urn:A>))",
            false,
        );
        assert!(s.previous.is_none());
        check(&mut s, a, false);
        assert!(Layout::scan("Ontology(AnnotationAssertion(rdfs:label _:a \"blank\"))").is_none());
        assert!(Layout::scan("Ontology(Import(<urn:bad>))").is_none());
    }

    #[test]
    fn rejection_is_atomic_and_apply_invalidates_cache() {
        let base = "Ontology(Declaration(Class(<urn:A>)))";
        let mut s = start(base);
        for bad in [
            "Ontology(Import(<urn:other>))",
            "Ontology(SubClassOf(<urn:A>))",
            "Ontology(Declaration(Class(<urn:A>))) garbage",
            "Ontology(AnnotationAssertion(rdfs:label <urn:A> \"oops))",
            "Ontology(Declaration(Class(<urn:A>)) Annotation(rdfs:label \"late\"))",
        ] {
            assert!(
                s.transact(
                    json!({"op":"replace","base_revision":1,"functional_syntax":bad})
                        .to_string()
                        .as_bytes()
                )
                .is_err()
            );
            assert_eq!(s.previous.as_ref().expect("unchanged").text, base);
            assert_eq!(s.state.as_ref().expect("session").revision(), 1);
        }
        check(&mut s, base, true);
        let edit = json!({"op":"apply","base_revision":2,"additions":"Ontology(SubClassOf(<urn:A> owl:Nothing))","removals":"Ontology()"});
        s.transact(edit.to_string().as_bytes()).expect("apply");
        assert!(s.previous.is_none());
        check(&mut s, base, false);
        check(&mut s, "Ontology()", true);
    }

    #[test]
    fn reorder_repartition_and_change_annotated_support() {
        let terms = (0..72)
            .map(|i| format!("SubClassOf(<urn:A{i}> <urn:A{}>)", i + 1))
            .collect::<Vec<_>>();
        let mut s = start("Ontology()");
        for step in 0..16 {
            let mut list = terms.clone();
            list.rotate_left(step * 3);
            list.remove(step);
            for tag in 0..step % 3 {
                list.push(format!(
                    "SubClassOf(Annotation(rdfs:label \"{tag}\") <urn:A20> owl:Nothing)"
                ));
            }
            let separator = if step % 2 == 0 { "\n\n" } else { " " };
            check(&mut s, &format!("Ontology({})", list.join(separator)), true);
        }
    }

    #[test]
    fn stale_request_and_failed_apply_preserve_previous_source() {
        let mut s = start("Ontology()");
        for bad in [
            json!({"op":"replace","base_revision":0,"functional_syntax":"Ontology(Declaration(Class(<urn:B>)))"}),
            json!({"op":"apply","base_revision":1,"additions":"Ontology()","removals":"broken"}),
        ] {
            assert!(s.transact(bad.to_string().as_bytes()).is_err());
            assert_eq!(s.previous.as_ref().expect("cache").text, "Ontology()");
        }
        check(&mut s, "Ontology(Declaration(Class(<urn:C>)))", true);
    }

    #[test]
    fn unrelated_bulk_replacement_falls_back() {
        let doc = |prefix| {
            format!(
                "Ontology({})",
                (0..200)
                    .map(|i| format!("Declaration(Class(<urn:{prefix}:{i}>))"))
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        };
        let mut s = start(&doc("old"));
        check(&mut s, &doc("new"), false);
        check(&mut s, &doc("new"), true);
    }

    #[test]
    #[ignore = "set RUSTDL_ORE_LIST to a newline-separated list of EL OFN paths"]
    fn exact_ore_replay() {
        let paths = std::fs::read_to_string(std::env::var_os("RUSTDL_ORE_LIST").expect("paths"))
            .expect("read list");
        let (mut steps, mut reused) = (0, 0);
        for path in paths.lines() {
            let text = std::fs::read_to_string(path).expect("input");
            let mut s = start(&text);
            let body = text.trim_end().strip_suffix(')').expect("OFN");
            let changed = format!("{body}\nSubClassOf(<urn:5a:new> <urn:5a:super>))");
            for next in [&changed, &text] {
                reused += usize::from(verify(&mut s, next));
                steps += 1;
            }
        }
        assert!(reused > 0);
        eprintln!("syntax reuse {reused}/{steps}");
    }

    #[test]
    #[ignore = "set RUSTDL_SNAPSHOTS to a path list of compatible OFN releases"]
    fn exact_release_replay() {
        let paths = std::env::var_os("RUSTDL_SNAPSHOTS").expect("paths");
        let paths: Vec<_> = std::env::split_paths(&paths).collect();
        assert!(paths.len() > 1);
        let mut s = start(&std::fs::read_to_string(&paths[0]).expect("first"));
        for p in paths.iter().skip(1).chain(paths.iter().rev().skip(1)) {
            let text = std::fs::read_to_string(p).expect("release");
            let prior = s.previous.as_ref().expect("previous release");
            let layout = Layout::scan(&text).expect("compatible release");
            let unchanged = prior.text[..prior.layout.header] == text[..layout.header];
            check(&mut s, &text, unchanged);
            check(&mut s, &text, true);
        }
    }
}
