//! Differential test of the XSD regex parser and automata against checked-in answers of an
//! independent XSD engine (JDK Xerces regex and the JDK W3C XML Schema validator, agreeing,
//! run with strict escapes). See the fixture header for provenance.
//!
//! The contract checked on every row:
//! - the oracle says **invalid** → we must not produce a language (an `Invalid` or a
//!   `Refused` error);
//! - the oracle says **match / nomatch** and we produce a language → it must agree;
//! - the oracle says match / nomatch and we refuse → allowed (sound: the caller keeps its
//!   approximation) and counted;
//! - the oracle says match / nomatch and we say `Invalid` → a disagreement, allowed only for
//!   patterns on [`TOLERATED_INVALID`];
//! - a row on [`DEVIATIONS`] is one where the oracle departs from the XSD 1.1 spec: there the
//!   fixture must still hold the oracle's answer and we must give the spec's.
//!
//! Since #722 PR-U the 221 rows whose patterns use `\p`, `\d`, `\i`, `\c`, `\w` or
//! subtraction are decided rather than refused, and all agree with the oracle, including
//! the 11 with a supplementary character (where Xerces reads every code point as unassigned:
//! rule X2 of `tests/unicode_oracle.rs`), so no row here needs a tolerance tag. The
//! Unicode-dependent constructs are tested against three engines in `tests/unicode_oracle.rs`.
//!
//! **Independence.** The oracle shares no code with this crate. The property tests in
//! `tests/algebra.rs` are a different kind of check: their reference matcher runs on this
//! crate's own parser output and `IntervalSet`, so they test the automata, not the parser
//! or the character classes. Those are covered here and by `class_boundary_differential`.

#![allow(clippy::many_single_char_names, clippy::format_collect)]
use owl_dl_strings::{Budget, Error, Lang, RegexError};

const FIXTURE: &str = include_str!("fixtures/xsd_oracle.tsv");

/// Patterns the oracle accepts and we reject as invalid, each with the reason we are
/// stricter. Empty: none are tolerated today.
const TOLERATED_INVALID: &[&str] = &[];

/// `(pattern, string, oracle's answer, spec answer)` where the oracle (Xerces, both
/// routes) departs from XSD 1.1, adjudicated against the spec.
///
/// XSD 1.1 Part 2 §G.4.2.6: the wildcard `.` is `[^\n\r]`. Xerces' `.` also excludes
/// U+2028 and U+2029 (Java's line terminators), while its own `[^\n\r]`, `[^a]` and `\S`
/// include them, so only `.` differs (#724 review: ~298k pairs checked, no other
/// disagreement).
const DEVIATIONS: &[(&str, &str, bool, bool)] = &[
    (".", "\u{2028}", false, true),
    (".", "\u{2029}", false, true),
    (".*", "\u{2028}", false, true),
    (".*", "\u{2029}", false, true),
];

fn deviation(p: &str, s: &str) -> Option<(bool, bool)> {
    DEVIATIONS
        .iter()
        .find(|d| d.0 == p && d.1 == s)
        .map(|d| (d.2, d.3))
}

fn unhex(s: &str) -> String {
    let bytes: Vec<u8> = (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
        .collect();
    String::from_utf8(bytes).expect("utf-8")
}

#[test]
fn agrees_with_the_xsd_oracle() {
    let mut cache: std::collections::HashMap<String, Result<Lang, Error>> =
        std::collections::HashMap::new();
    let (mut rows, mut decided, mut refused, mut seen_deviations) = (0, 0, 0, 0);
    let mut failures = Vec::new();
    for line in FIXTURE.lines().filter(|l| !l.starts_with('#')) {
        let mut f = line.split('\t');
        let (p, s, v) = (
            unhex(f.next().expect("pattern")),
            unhex(f.next().expect("string")),
            f.next().expect("verdict"),
        );
        rows += 1;
        let lang = cache
            .entry(p.clone())
            .or_insert_with(|| Lang::from_pattern(&p, &Budget::default()));
        match (v, &*lang) {
            ("invalid", Ok(_)) => failures.push(format!("{p:?}: oracle invalid, we accept")),
            ("invalid", Err(_)) => {}
            ("match" | "nomatch", Ok(l)) => {
                decided += 1;
                if let Some((oracle, spec)) = deviation(&p, &s) {
                    seen_deviations += 1;
                    if (v == "match") != oracle || l.contains(&s) != spec {
                        failures.push(format!(
                            "{p:?} vs {s:?}: deviation row: oracle {v} (recorded {oracle}), we {} \
                             (spec {spec})",
                            l.contains(&s)
                        ));
                    }
                } else if l.contains(&s) != (v == "match") {
                    failures.push(format!("{p:?} vs {s:?}: oracle {v}, we {}", l.contains(&s)));
                }
            }
            ("match" | "nomatch", Err(Error::Regex(RegexError::Refused(_)))) => refused += 1,
            ("match" | "nomatch", Err(e)) => {
                if !TOLERATED_INVALID.contains(&p.as_str()) {
                    failures.push(format!("{p:?}: oracle valid ({v}), we {e}"));
                }
            }
            (other, _) => panic!("unknown verdict {other}"),
        }
    }
    failures.sort();
    failures.dedup();
    assert!(
        failures.is_empty(),
        "{} disagreements:\n{}",
        failures.len(),
        failures.join("\n")
    );
    // The fixture must exercise the exact path, not only refusals, and every deviation.
    assert!(
        rows > 5_000 && decided > 4_000,
        "rows {rows}, decided {decided}, refused {refused}"
    );
    assert_eq!(
        seen_deviations,
        DEVIATIONS.len(),
        "a DEVIATIONS row is missing from the fixture"
    );
}

/// Class-boundary ±1 differential: every row's pattern is a character class, so none may be
/// refused or invalid, and every answer must equal the oracle's.
#[test]
fn class_boundary_differential() {
    let fixture = include_str!("fixtures/class_boundary.tsv");
    let (mut classes, mut pairs) = (0, 0);
    let mut failures = Vec::new();
    for line in fixture.lines().filter(|l| !l.starts_with('#')) {
        let (p, rest) = line.split_once('\t').expect("tab");
        let p = unhex(p);
        let lang = Lang::from_pattern(&p, &Budget::default())
            .unwrap_or_else(|e| panic!("{p:?}: a class must have a language: {e}"));
        classes += 1;
        for item in rest.split(',') {
            let (s, v) = item.rsplit_once(':').expect("colon");
            let s = unhex(s);
            pairs += 1;
            if lang.contains(&s) != (v == "m") {
                failures.push(format!(
                    "{p:?} vs {s:?}: oracle {v}, we {}",
                    lang.contains(&s)
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} disagreements:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert_eq!((classes, pairs), (3_857, 88_134));
}

/// Live differential against the oracle binary, on fresh random cases. Run with
/// `XSD_REGEX_ORACLE=…/xsd-regex-oracle cargo test -p owl-dl-strings -- --ignored`.
#[test]
#[ignore = "needs the XSD_REGEX_ORACLE binary (a JDK); CI has none"]
fn live_oracle_smoke() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    let bin = std::env::var("XSD_REGEX_ORACLE").expect("set XSD_REGEX_ORACLE");
    let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    let pairs: Vec<(String, String)> = FIXTURE
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| {
            let mut f = l.split('\t');
            (unhex(f.next().expect("p")), unhex(f.next().expect("s")))
        })
        .enumerate()
        .filter(|(i, (p, s))| *i < 500 || deviation(p, s).is_some())
        .map(|(_, r)| r)
        .collect();
    let mut child = Command::new(bin)
        .args(["--engines", "xerces", "--strict-escapes"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn oracle");
    let mut stdin = child.stdin.take().expect("stdin");
    let input: String = pairs
        .iter()
        .map(|(p, s)| format!("{}\t{}\n", hex(p), hex(s)))
        .collect();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let out: Vec<String> = BufReader::new(child.stdout.take().expect("stdout"))
        .lines()
        .map(|l| l.expect("line"))
        .collect();
    writer.join().expect("join").expect("write");
    assert!(child.wait().expect("wait").success());
    assert_eq!(out.len(), pairs.len());
    let mut seen_deviations = 0;
    for ((p, s), v) in pairs.iter().zip(&out) {
        if let Ok(l) = Lang::from_pattern(p, &Budget::default()) {
            assert_ne!(v, "invalid", "{p:?}");
            if let Some((oracle, spec)) = deviation(p, s) {
                seen_deviations += 1;
                assert_eq!(v == "match", oracle, "{p:?} vs {s:?}: the oracle changed");
                assert_eq!(l.contains(s), spec, "{p:?} vs {s:?}");
            } else {
                assert_eq!(l.contains(s), v == "match", "{p:?} vs {s:?}");
            }
        }
    }
    assert_eq!(seen_deviations, DEVIATIONS.len());
}
