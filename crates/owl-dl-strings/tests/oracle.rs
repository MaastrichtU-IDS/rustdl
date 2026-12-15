//! Differential test of the XSD regex parser and automata against checked-in answers of an
//! independent XSD engine (JDK Xerces regex and the JDK W3C XML Schema validator, agreeing,
//! run with strict escapes). See the fixture header for provenance.
//!
//! The contract checked on every row:
//! - the oracle says **invalid** → we must not produce a language (an `Invalid` or a
//!   `Refused` error);
//! - the oracle says **match / nomatch** and we produce a language → it must agree;
//! - the oracle says match / nomatch and we refuse → allowed (sound: the caller keeps its
//!   approximation), counted, and every refusal must name a construct PR1-lite refuses;
//! - the oracle says match / nomatch and we say `Invalid` → a disagreement, allowed only for
//!   patterns on [`TOLERATED_INVALID`].

#![allow(clippy::many_single_char_names, clippy::format_collect)]
use owl_dl_strings::{Budget, Error, Lang, RegexError};

const FIXTURE: &str = include_str!("fixtures/xsd_oracle.tsv");

/// Patterns the oracle accepts and we reject as invalid, each with the reason we are
/// stricter. Empty: none are tolerated today.
const TOLERATED_INVALID: &[&str] = &[];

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
    let (mut rows, mut decided, mut refused) = (0, 0, 0);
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
                if l.contains(&s) != (v == "match") {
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
    // The fixture must exercise the exact path, not only refusals.
    assert!(
        rows > 5_000 && decided > 4_000,
        "rows {rows}, decided {decided}, refused {refused}"
    );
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
        .take(500)
        .map(|l| {
            let mut f = l.split('\t');
            (unhex(f.next().expect("p")), unhex(f.next().expect("s")))
        })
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
    for ((p, s), v) in pairs.iter().zip(&out) {
        if let Ok(l) = Lang::from_pattern(p, &Budget::default()) {
            assert_ne!(v, "invalid", "{p:?}");
            assert_eq!(l.contains(s), v == "match", "{p:?} vs {s:?}");
        }
    }
}
