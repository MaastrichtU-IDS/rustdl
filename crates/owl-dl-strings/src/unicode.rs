//! The character sets behind `\p{…}`, `\P{…}`, `\i`, `\c`, `\w` and `\d` (XSD 1.1 Part 2
//! §G.4.2.2–§G.4.2.5), at one pinned Unicode version, [`UNICODE_VERSION`].
//!
//! **One snapshot.** Both the general categories and the blocks come from the Unicode
//! Character Database files checked in at `crates/owl-dl-strings/ucd/16.0.0/`
//! (`DerivedGeneralCategory.txt`, `Blocks.txt`; Unicode License v3), turned into
//! `unicode_tables.rs` by `scripts/gen-unicode-tables.py`. Nothing here depends on another
//! crate's tables, so a dependency update cannot change what a pattern means.
//!
//! **Why 16.0.0.** XSD 1.1 requires the Unicode version it cites (3.1.0, §K.1) or any later
//! one, and leaves the choice implementation-defined (§G.4.2.2, §G.4.2.3). 16.0.0 is the
//! newest version an independent XSD 1.1 regex engine implements exactly (elementpath's own
//! tables), and `CPython` 3.14's `unicodedata` is also 16.0.0, so the tables and the oracle
//! fixtures can be checked against two separate builds of the same data.
//!
//! Every set returned here is a subset of Σ (XML `Char`): the surrogate blocks, for example,
//! denote the empty set.

use crate::class::IntervalSet;
pub use crate::unicode_tables::UNICODE_VERSION;
use crate::unicode_tables::{BLOCKS, CATEGORIES};

/// The general category `name` as XSD 1.1 writes it (`[88]`–`[95]`): a leaf (`Lu`, `Nd`,
/// `Cn`, …) or a major class (`L`, `M`, `N`, `P`, `Z`, `S`, `C`, the union of its leaves).
/// `None` for anything else, including `Cs`, which the grammar excludes.
#[must_use]
pub fn category(name: &str) -> Option<IntervalSet> {
    let ranges: Vec<(u32, u32)> = match name.len() {
        1 if "LMNPZSC".contains(name) => CATEGORIES
            .iter()
            .filter(|(c, _)| c.starts_with(name))
            .flat_map(|(_, r)| r.iter().copied())
            .collect(),
        2 => raw_category(name)?.to_vec(),
        _ => return None,
    };
    Some(sigma_part(ranges))
}

/// The block whose XSD 1.1 normalized name (§G.4.2.3: white space and underbars removed,
/// hyphens and case kept) is `name`, e.g. `BasicLatin`, `Latin-1Supplement`,
/// `GreekandCoptic`. The lookup is exact: §G.4.2.3 does not ask a processor to normalize the
/// name written in the pattern, so `basiclatin` is not a block here.
///
/// Three names from Unicode 3.1 that later versions renamed are also accepted, as §G.4.2.3
/// encourages, each with the range that section lists for it:
/// - `Greek` = U+0370–U+03FF (now `GreekandCoptic`);
/// - `CombiningMarksforSymbols` = U+20D0–U+20FF (now `CombiningDiacriticalMarksforSymbols`);
/// - `PrivateUse` = U+E000–U+F8FF ∪ U+F0000–U+FFFFD ∪ U+100000–U+10FFFD. Unicode 3.1 gave
///   three blocks that name; this is their union, which is not the union of today's three
///   private-use blocks (those also hold the four noncharacters U+FFFFE, U+FFFFF, U+10FFFE
///   and U+10FFFF).
///
/// Both test oracles (Xerces and elementpath) give these three exactly these ranges.
/// `None` for an unknown name; the parser refuses it.
#[must_use]
pub fn block(name: &str) -> Option<IntervalSet> {
    if let Ok(i) = BLOCKS.binary_search_by(|(b, _)| (*b).cmp(name)) {
        return Some(sigma_part([BLOCKS[i].1]));
    }
    let superseded: &[(u32, u32)] = match name {
        "Greek" => &[(0x0370, 0x03FF)],
        "CombiningMarksforSymbols" => &[(0x20D0, 0x20FF)],
        "PrivateUse" => &[
            (0xE000, 0xF8FF),
            (0xF_0000, 0xF_FFFD),
            (0x10_0000, 0x10_FFFD),
        ],
        _ => return None,
    };
    Some(sigma_part(superseded.iter().copied()))
}

/// `\i`: XML `NameStartChar` (XSD 1.1 §G.4.2.5 cites XML 1.1; XML 1.0 Fifth Edition has the
/// same production, [4]):
///
/// ```text
/// NameStartChar ::= ":" | [A-Z] | "_" | [a-z] | [#xC0-#xD6] | [#xD8-#xF6] | [#xF8-#x2FF]
///                 | [#x370-#x37D] | [#x37F-#x1FFF] | [#x200C-#x200D] | [#x2070-#x218F]
///                 | [#x2C00-#x2FEF] | [#x3001-#xD7FF] | [#xF900-#xFDCF] | [#xFDF0-#xFFFD]
///                 | [#x10000-#xEFFFF]
/// ```
///
/// The production does not depend on the Unicode version.
#[must_use]
pub fn name_start_char() -> IntervalSet {
    sigma_part(NAME_START)
}

/// `\c`: XML `NameChar` ([4a]): `NameStartChar | "-" | "." | [0-9] | #xB7 |
/// [#x0300-#x036F] | [#x203F-#x2040]`.
#[must_use]
pub fn name_char() -> IntervalSet {
    sigma_part(NAME_START.iter().copied().chain([
        (0x2D, 0x2E),
        (0x30, 0x39),
        (0xB7, 0xB7),
        (0x0300, 0x036F),
        (0x203F, 0x2040),
    ]))
}

/// `\w`: `[#x0000-#x10FFFF]-[\p{P}\p{Z}\p{C}]`. `\p{C}` includes `Cn`, so an unassigned code
/// point is not a word character.
#[must_use]
pub fn word_char() -> IntervalSet {
    let not_word = ["P", "Z", "C"]
        .iter()
        .filter_map(|c| category(c))
        .fold(IntervalSet::empty(), |acc, s| acc.union(&s));
    not_word.complement()
}

/// `\d`: `\p{Nd}`.
#[must_use]
pub fn digit() -> IntervalSet {
    category("Nd").unwrap_or_default()
}

const NAME_START: [(u32, u32); 16] = [
    (0x3A, 0x3A),
    (0x41, 0x5A),
    (0x5F, 0x5F),
    (0x61, 0x7A),
    (0xC0, 0xD6),
    (0xD8, 0xF6),
    (0xF8, 0x2FF),
    (0x370, 0x37D),
    (0x37F, 0x1FFF),
    (0x200C, 0x200D),
    (0x2070, 0x218F),
    (0x2C00, 0x2FEF),
    (0x3001, 0xD7FF),
    (0xF900, 0xFDCF),
    (0xFDF0, 0xFFFD),
    (0x1_0000, 0xE_FFFF),
];

fn sigma_part(ranges: impl IntoIterator<Item = (u32, u32)>) -> IntervalSet {
    IntervalSet::from_ranges(ranges).intersect(&IntervalSet::sigma())
}

/// A leaf category's raw UCD ranges, before the intersection with Σ. For the table sync
/// test.
#[doc(hidden)]
#[must_use]
pub fn raw_category(name: &str) -> Option<&'static [(u32, u32)]> {
    CATEGORIES
        .binary_search_by(|(c, _)| (*c).cmp(name))
        .ok()
        .map(|i| CATEGORIES[i].1)
}

/// Every block's normalized name and raw UCD range, sorted by name. For the table sync test.
#[doc(hidden)]
#[must_use]
pub fn raw_blocks() -> &'static [(&'static str, (u32, u32))] {
    BLOCKS
}
