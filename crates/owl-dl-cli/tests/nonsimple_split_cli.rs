//! #671 PR 5: an `EquivalentClasses` or `DisjointUnion` member that would need a name read both
//! ways is split into its two `SubClassOf` halves. Hand fixtures from Fable's plan review of
//! PR 5 (`fable-pr5/fx/hand_c*.ofn`), each adjudicated by `HermiT`, for the two mistakes a
//! random differential barely sees:
//!
//! - **a wrong reverse half** (`M⁻ ⊑ A` built from the positive rewriting): it shows only when
//!   the `∀` holds semantically without being written: a stronger filler (`hand_c14`), a range
//!   (`hand_c15`), a `DisjointUnion` member (`hand_c16`);
//! - **a wrong `≤` qualifier polarity** (`hand_c6`, `hand_c12`), and a qualifier that must not
//!   over-count (`hand_c5`: `C0` stays satisfiable).
//!
//! Every arm must give `HermiT`'s answer: flags off, the encoding, the encoding with the regime,
//! each with the wedge on and with the tableau alone. Negatives first.
#![allow(clippy::unwrap_used)]

use std::process::{Command, Output};

const E: (&str, &str) = ("RUSTDL_NONSIMPLE_ENCODE", "1");
const R: (&str, &str) = ("RUSTDL_NONSIMPLE_REGIME", "1");
const NW: (&str, &str) = ("RUSTDL_HYPERTABLEAU", "0");
const NWC: (&str, &str) = ("RUSTDL_WEDGE_CONSISTENCY", "0");
const EX: &str = "http://ex/#";

const ARMS: [&[(&str, &str)]; 6] = [
    &[],
    &[E],
    &[E, R],
    &[NW, NWC],
    &[NW, NWC, E],
    &[NW, NWC, E, R],
];

fn fixture(name: &str) -> String {
    format!(
        "{}/tests/fixtures/nonsimple_split/{name}.ofn",
        env!("CARGO_MANIFEST_DIR")
    )
}

/// One `rustdl` call with every inherited `RUSTDL_*` removed and `env` set; its stdout.
fn rustdl(args: &[&str], env: &[(&str, &str)]) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            cmd.env_remove(k);
        }
    }
    // The encoding is on by default since #671 PR 5, and the regime lift since #674. An arm
    // that does not set `ENCODE` or `REGIME` here means that flag off, as before, and an arm
    // that sets `=1` overrides this.
    cmd.env("RUSTDL_NONSIMPLE_ENCODE", "0");
    cmd.env("RUSTDL_NONSIMPLE_REGIME", "0");
    let out: Output = cmd.envs(env.iter().copied()).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?} {env:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A query and `HermiT`'s answer: `Sub(c, d, holds)` or `Unsat(c, is_unsat)`.
enum Q {
    Sub(&'static str, &'static str, bool),
    Unsat(&'static str, bool),
}

fn check(fx: &str, qs: &[Q]) {
    let path = fixture(fx);
    for env in ARMS {
        for q in qs {
            match *q {
                Q::Sub(c, d, want) => {
                    let got = rustdl(
                        &["subclass", &path, &format!("{EX}{c}"), &format!("{EX}{d}")],
                        env,
                    );
                    assert_eq!(
                        got,
                        if want { "yes" } else { "no" },
                        "{fx} {c} ⊑ {d} {env:?}"
                    );
                }
                Q::Unsat(c, want) => {
                    let got = rustdl(&["sat", &path, &format!("{EX}{c}")], env);
                    assert_eq!(got, if want { "unsat" } else { "sat" }, "{fx} {c} {env:?}");
                }
            }
        }
    }
}

/// `C0 ≡ C1 ⊓ ∀n0.C2`, `C3 ⊑ C1 ⊓ ∀n0.(C2 ⊓ C4)`: `C3 ⊑ C0` through a stronger filler.
#[test]
fn a_stronger_filler_reaches_the_reverse_half() {
    check(
        "hand_c14",
        &[Q::Sub("C1", "C0", false), Q::Sub("C3", "C0", true)],
    );
}

/// `Range(n0, C2)` makes `∀n0.C2` hold everywhere, so `C0 ≡ C1` and `C3 ⊑ C1 ⊑ C0`.
#[test]
fn a_range_reaches_the_reverse_half() {
    check(
        "hand_c15",
        &[
            Q::Sub("C0", "C3", false),
            Q::Sub("C1", "C0", true),
            Q::Sub("C3", "C0", true),
        ],
    );
}

/// `DisjointUnion(C0, C1, ∀n0.C2)`, `C3 ⊑ ∀n0.(C2 ⊓ C4)`: both members are under `C0`.
#[test]
fn a_disjoint_union_member_reaches_the_reverse_half() {
    check(
        "hand_c16",
        &[
            Q::Sub("C4", "C0", false),
            Q::Sub("C1", "C0", true),
            Q::Sub("C3", "C0", true),
        ],
    );
}

/// `C0 ≡ C1 ⊓ ≤0 s0.∀n0.C2`: every `s0`-successor of a `C3` has `∃n0.∃n0.¬C2`, so `C3 ⊑ C0`;
/// `C4 ⊑ C0 ⊓ ∃s0.∀n0.C2` is unsatisfiable.
#[test]
fn a_max_qualifier_keeps_its_polarity_in_an_equivalence() {
    check(
        "hand_c12",
        &[
            Q::Sub("C1", "C0", false),
            Q::Unsat("C3", false),
            Q::Sub("C3", "C0", true),
            Q::Unsat("C4", true),
        ],
    );
}

/// `C0 ⊑ ≤1 s0.∃n0.C1` with two disjoint `s0`-successors each two `n0`-steps above `C1`:
/// unsatisfiable. `hand_c5` is the same with `∀n0.C1` and `¬C1` below: satisfiable, so the
/// qualifier must not over-count.
#[test]
fn a_max_qualifier_counts_what_it_should() {
    check("hand_c6", &[Q::Unsat("C1", false), Q::Unsat("C0", true)]);
    check("hand_c5", &[Q::Unsat("C0", false)]);
}
