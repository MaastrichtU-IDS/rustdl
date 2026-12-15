//! The Unicode tables (#722 PR-U): they match the checked-in UCD snapshot, and the choices
//! the XSD 1.1 spec leaves open are pinned.

#![allow(clippy::unreadable_literal)]
use owl_dl_strings::unicode::{self, UNICODE_VERSION};
use owl_dl_strings::{Budget, Error, Lang, Refusal, RegexError};
use std::collections::BTreeMap;

const CATEGORIES_TXT: &str = include_str!("../ucd/16.0.0/DerivedGeneralCategory.txt");
const BLOCKS_TXT: &str = include_str!("../ucd/16.0.0/Blocks.txt");

/// `(code points, value)` per data line of a UCD file. An independent reading of the same
/// files the generator reads, so a hand edit of `unicode_tables.rs`, or a snapshot swapped
/// without regenerating, fails here.
fn ucd(text: &str) -> Vec<((u32, u32), String)> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .map(|l| {
            let (cps, v) = l.split_once(';').expect("a ';'");
            let cps = cps.trim();
            let (lo, hi) = cps.split_once("..").unwrap_or((cps, cps));
            let hex = |s: &str| u32::from_str_radix(s, 16).expect("hex");
            ((hex(lo), hex(hi)), v.trim().to_string())
        })
        .collect()
}

fn merge(mut v: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    v.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (lo, hi) in v {
        match out.last_mut() {
            Some(last) if lo <= last.1 + 1 => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    out
}

#[test]
fn tables_match_the_checked_in_snapshot() {
    assert_eq!(UNICODE_VERSION, "16.0.0");
    assert!(CATEGORIES_TXT.starts_with("# DerivedGeneralCategory-16.0.0.txt"));
    assert!(BLOCKS_TXT.starts_with("# Blocks-16.0.0.txt"));

    let mut cats: BTreeMap<String, Vec<(u32, u32)>> = BTreeMap::new();
    for (r, c) in ucd(CATEGORIES_TXT) {
        cats.entry(c).or_default().push(r);
    }
    assert_eq!(cats.len(), 30, "29 leaves + Cs");
    for (c, ranges) in cats {
        let raw = unicode::raw_category(&c);
        if c == "Cs" {
            assert!(raw.is_none(), "Cs is not in the XSD grammar");
        } else {
            assert_eq!(raw.map(<[_]>::to_vec), Some(merge(ranges)), "category {c}");
        }
    }

    let blocks: Vec<(String, (u32, u32))> = {
        let mut v: Vec<_> = ucd(BLOCKS_TXT)
            .into_iter()
            .map(|(r, name)| {
                (
                    name.chars()
                        .filter(|&c| !c.is_whitespace() && c != '_')
                        .collect(),
                    r,
                )
            })
            .collect();
        v.sort();
        v
    };
    let ours: Vec<(String, (u32, u32))> = unicode::raw_blocks()
        .iter()
        .map(|&(n, r)| (n.to_string(), r))
        .collect();
    assert_eq!(ours.len(), 338);
    assert_eq!(ours, blocks);
}

fn lang(p: &str) -> Lang {
    Lang::from_pattern(p, &Budget::default()).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn has(p: &str, c: u32) -> bool {
    lang(p).contains(&char::from_u32(c).expect("a char").to_string())
}

/// XSD 1.1 §G.4.2.3 encourages three Unicode 3.1 block names; each is accepted with the
/// range that section lists (and both test oracles use).
#[test]
fn superseded_block_names_have_their_xsd_1_0_ranges() {
    for (old, new) in [
        ("Greek", "GreekandCoptic"),
        (
            "CombiningMarksforSymbols",
            "CombiningDiacriticalMarksforSymbols",
        ),
    ] {
        assert_eq!(unicode::block(old), unicode::block(new), "{old}");
    }
    let pu = unicode::block("PrivateUse").expect("PrivateUse");
    assert_eq!(
        pu.ranges(),
        [
            (0xE000, 0xF8FF),
            (0xF_0000, 0xF_FFFD),
            (0x10_0000, 0x10_FFFD)
        ]
    );
    // Not the union of today's private-use blocks, which hold four noncharacters too.
    let today = [
        "PrivateUseArea",
        "SupplementaryPrivateUseArea-A",
        "SupplementaryPrivateUseArea-B",
    ]
    .iter()
    .map(|b| unicode::block(b).expect("a block"))
    .fold(owl_dl_strings::class::IntervalSet::empty(), |a, b| {
        a.union(&b)
    });
    assert!(today.contains(0xF_FFFE) && !pu.contains(0xF_FFFE));
    for (c, want) in [
        (0xF8FF, true),
        (0xF900, false),
        (0xF_FFFD, true),
        (0xF_FFFF, false),
    ] {
        assert_eq!(has("\\p{IsPrivateUse}", c), want, "U+{c:04X}");
    }
    // Other old names are unknown, so refused, never guessed.
    for p in [
        "\\p{IsCJKUnifiedIdeographsExtensionBX}",
        "\\p{IsGreekandcoptic}",
    ] {
        assert_eq!(
            Lang::from_pattern(p, &Budget::default()).err(),
            Some(Error::Regex(RegexError::Refused(Refusal::UnknownBlock))),
            "{p}"
        );
    }
}

/// `\i` / `\c` are XML 1.1 `NameStartChar` / `NameChar` (= XML 1.0 Fifth Edition), not the
/// Fourth Edition's letter tables, and include the supplementary planes up to U+EFFFF.
#[test]
fn name_characters_follow_xml_1_1() {
    for (c, start, name) in [
        (u32::from(':'), true, true),
        (u32::from('-'), false, true),
        (0xB7, false, true),
        (0x2FF, true, true),
        (0x300, false, true),
        (0x37E, false, false),
        (0x37F, true, true),
        (0x2070, true, true),
        (0x203F, false, true),
        (0xF900, true, true),
        (0xFDD0, false, false),
        (0x1_0000, true, true),
        (0xE_FFFF, true, true),
        (0xF_0000, false, false),
    ] {
        assert_eq!(has("\\i", c), start, "\\i U+{c:04X}");
        assert_eq!(has("\\c", c), name, "\\c U+{c:04X}");
        assert_eq!(has("\\I", c), !start, "\\I U+{c:04X}");
        assert_eq!(has("\\C", c), !name, "\\C U+{c:04X}");
    }
}

#[test]
fn word_digit_and_categories_follow_xsd_1_1() {
    // \w = everything but P, Z and C; C includes unassigned (Cn) and private use (Co).
    for (c, w) in [
        (u32::from('a'), true),
        (u32::from('+'), true),
        (0x301, true),
        (u32::from('_'), false),
        (u32::from(' '), false),
        (0xFDD0, false),
        (0xE000, false),
        (0x1_F600, true),
    ] {
        assert_eq!(has("\\w", c), w, "\\w U+{c:04X}");
        assert_eq!(has("\\W", c), !w, "\\W U+{c:04X}");
    }
    assert!(has("\\d", 0x661) && has("\\d", 0x1_D7CE) && !has("\\d", u32::from('a')));
    assert!(has("\\p{L}", 0x1_D400) && has("\\p{Lu}", 0x1_D400) && !has("\\p{Ll}", 0x1_D400));
    // The surrogate blocks are known blocks with no character of Σ.
    assert!(lang("\\p{IsHighSurrogates}").is_empty());
    assert!(lang("[\\p{IsBasicLatin}-[\\P{IsBasicLatin}]]").contains("a"));
}
