//! #664: the main tableau's pair-blocking required only a SUBSET of the blocker's parent
//! labels. A blocker can lean on its richer parent (an `∃R⁻.K` met by a `K` parent
//! under `InverseFunctional(R)`, `par1`; a `∀R⁻` chain back to an ancestor, `inv1`;
//! a compound `≤1 R⁻.(∃W.B)` qualifier, `b1`), and the unravelled copy of the blocked
//! node then has neither: `sat` and `subclass` read an unsat class satisfiable, with no
//! caveat, wedge on or off. `st_uv` (Fable's #664 review): a node under a blocked
//! ancestor, its labels stale, must not serve as a blocker on the default (anywhere)
//! path; equal parents with indirect blocking but no such refusal read it satisfiable. The fix requires equal parent labels
//! (`RUSTDL_TABLEAU_PARENT_EQ_BLOCK`, default on).
//!
//! Each case has a control that differs in one axiom; `HermiT` gives every verdict here
//! (and Konclude agrees on `par1`/`inv1`). Probes: `~/rustdl/sweeps/bugfix/661/fable*/`,
//! `~/rustdl/sweeps/bugfix/664/canary/`. `classify` still trusts the wedge's `Sat`
//! here (#661), so it is checked only for withholding its guarantee.

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;

const EX: &str = "http://ex/#";
const NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";

/// (name, `Q` unsat per `HermiT`, body).
const CASES: &[(&str, bool, &str)] = &[
    (
        "par1",
        true,
        r"Declaration(Class(:Q)) Declaration(Class(:P)) Declaration(Class(:A)) Declaration(Class(:K))
Declaration(ObjectProperty(:R)) Declaration(ObjectProperty(:S))
InverseFunctionalObjectProperty(:R)
SubClassOf(:Q :P) SubClassOf(:Q :K) SubClassOf(:Q ObjectSomeValuesFrom(:S :P))
SubClassOf(:P ObjectSomeValuesFrom(:R :A))
SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:R) :K))
SubClassOf(:K ObjectAllValuesFrom(ObjectInverseOf(:S) owl:Nothing))",
    ),
    (
        "par1_ctl",
        false,
        r"Declaration(Class(:Q)) Declaration(Class(:P)) Declaration(Class(:A)) Declaration(Class(:K))
Declaration(ObjectProperty(:R)) Declaration(ObjectProperty(:S))
SubClassOf(:Q :P) SubClassOf(:Q :K) SubClassOf(:Q ObjectSomeValuesFrom(:S :P))
SubClassOf(:P ObjectSomeValuesFrom(:R :A))
SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:R) :K))
SubClassOf(:K ObjectAllValuesFrom(ObjectInverseOf(:S) owl:Nothing))",
    ),
    (
        "inv1",
        true,
        r"Declaration(Class(:Q)) Declaration(Class(:P)) Declaration(Class(:A)) Declaration(Class(:D)) Declaration(Class(:X)) Declaration(Class(:Y)) Declaration(Class(:G))
Declaration(ObjectProperty(:S)) Declaration(ObjectProperty(:U)) Declaration(ObjectProperty(:W)) Declaration(ObjectProperty(:V)) Declaration(ObjectProperty(:Z))
SubClassOf(:Q ObjectSomeValuesFrom(:S :P))
SubClassOf(:P ObjectSomeValuesFrom(:U :A))
SubClassOf(:A ObjectSomeValuesFrom(:W :D))
SubClassOf(:D ObjectAllValuesFrom(ObjectInverseOf(:W) :X))
SubClassOf(:X ObjectAllValuesFrom(ObjectInverseOf(:U) :Y))
SubClassOf(:X ObjectSomeValuesFrom(:V :G))
SubClassOf(:G ObjectSomeValuesFrom(:Z :P))
SubClassOf(:Y ObjectAllValuesFrom(ObjectInverseOf(:Z) owl:Nothing))",
    ),
    (
        "inv1_ctl",
        false,
        r"Declaration(Class(:Q)) Declaration(Class(:P)) Declaration(Class(:A)) Declaration(Class(:D)) Declaration(Class(:X)) Declaration(Class(:Y)) Declaration(Class(:G))
Declaration(ObjectProperty(:S)) Declaration(ObjectProperty(:U)) Declaration(ObjectProperty(:W)) Declaration(ObjectProperty(:V)) Declaration(ObjectProperty(:Z))
SubClassOf(:Q ObjectSomeValuesFrom(:S :P))
SubClassOf(:P ObjectSomeValuesFrom(:U :A))
SubClassOf(:A ObjectSomeValuesFrom(:W :D))
SubClassOf(:D ObjectAllValuesFrom(ObjectInverseOf(:W) :X))
SubClassOf(:X ObjectAllValuesFrom(ObjectInverseOf(:U) :Y))
SubClassOf(:X ObjectSomeValuesFrom(:V :G))
SubClassOf(:G ObjectSomeValuesFrom(:Z :P))",
    ),
    (
        "b1",
        true,
        r"Declaration(Class(:Q)) Declaration(Class(:P)) Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:K)) Declaration(Class(:Z))
Declaration(ObjectProperty(:R)) Declaration(ObjectProperty(:S)) Declaration(ObjectProperty(:T)) Declaration(ObjectProperty(:W))
SubClassOf(:Q :P) SubClassOf(:Q :K) SubClassOf(:Q ObjectSomeValuesFrom(:S :P))
SubClassOf(:P ObjectSomeValuesFrom(:R :A))
SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:R) ObjectIntersectionOf(:K ObjectSomeValuesFrom(:W :B))))
SubClassOf(:A ObjectMaxCardinality(1 ObjectInverseOf(:R) ObjectSomeValuesFrom(:W :B)))
SubClassOf(:P ObjectSomeValuesFrom(:W :B))
SubClassOf(:K ObjectAllValuesFrom(ObjectInverseOf(:S) owl:Nothing))",
    ),
    (
        "b1_ctl",
        false,
        r"Declaration(Class(:Q)) Declaration(Class(:P)) Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:K)) Declaration(Class(:Z))
Declaration(ObjectProperty(:R)) Declaration(ObjectProperty(:S)) Declaration(ObjectProperty(:T)) Declaration(ObjectProperty(:W))
SubClassOf(:Q :P) SubClassOf(:Q :K) SubClassOf(:Q ObjectSomeValuesFrom(:S :P))
SubClassOf(:P ObjectSomeValuesFrom(:R :A))
SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:R) ObjectIntersectionOf(:K ObjectSomeValuesFrom(:W :B))))

SubClassOf(:P ObjectSomeValuesFrom(:W :B))
SubClassOf(:K ObjectAllValuesFrom(ObjectInverseOf(:S) owl:Nothing))",
    ),
    (
        "st_uv",
        true,
        r"Declaration(Class(:Q)) Declaration(Class(:P)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:W)) Declaration(Class(:Z)) Declaration(Class(:Lp)) Declaration(Class(:M)) Declaration(Class(:Bad)) Declaration(Class(:D1)) Declaration(Class(:D2))
Declaration(ObjectProperty(:k1)) Declaration(ObjectProperty(:k2)) Declaration(ObjectProperty(:k3)) Declaration(ObjectProperty(:k4)) Declaration(ObjectProperty(:k5)) Declaration(ObjectProperty(:u)) Declaration(ObjectProperty(:v)) Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))
SubClassOf(:Q ObjectSomeValuesFrom(:k1 :P))
SubClassOf(:Q ObjectSomeValuesFrom(:k2 :P))
SubClassOf(:Q ObjectSomeValuesFrom(:k3 :D1))
SubClassOf(:D1 ObjectSomeValuesFrom(:k4 :D2))
SubClassOf(:D2 ObjectSomeValuesFrom(:k5 :B))
SubClassOf(:P ObjectSomeValuesFrom(:u :B))
SubClassOf(:P ObjectSomeValuesFrom(:v :Z))
SubClassOf(:Z ObjectAllValuesFrom(ObjectInverseOf(:v) :Lp))
SubClassOf(:B ObjectSomeValuesFrom(:r :C))
SubClassOf(:C ObjectSomeValuesFrom(:s :W))
SubClassOf(:W ObjectAllValuesFrom(ObjectInverseOf(:s) ObjectAllValuesFrom(ObjectInverseOf(:r) :M)))
SubClassOf(:M ObjectAllValuesFrom(ObjectInverseOf(:k5) :Bad))
DisjointClasses(:D2 :Bad)",
    ),
    (
        "st_uv_ctl",
        false,
        r"Declaration(Class(:Q)) Declaration(Class(:P)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:W)) Declaration(Class(:Z)) Declaration(Class(:Lp)) Declaration(Class(:M)) Declaration(Class(:Bad)) Declaration(Class(:D1)) Declaration(Class(:D2))
Declaration(ObjectProperty(:k1)) Declaration(ObjectProperty(:k2)) Declaration(ObjectProperty(:k3)) Declaration(ObjectProperty(:k4)) Declaration(ObjectProperty(:k5)) Declaration(ObjectProperty(:u)) Declaration(ObjectProperty(:v)) Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))
SubClassOf(:Q ObjectSomeValuesFrom(:k1 :P))
SubClassOf(:Q ObjectSomeValuesFrom(:k2 :P))
SubClassOf(:Q ObjectSomeValuesFrom(:k3 :D1))
SubClassOf(:D1 ObjectSomeValuesFrom(:k4 :D2))
SubClassOf(:D2 ObjectSomeValuesFrom(:k5 :B))
SubClassOf(:P ObjectSomeValuesFrom(:u :B))
SubClassOf(:P ObjectSomeValuesFrom(:v :Z))
SubClassOf(:Z ObjectAllValuesFrom(ObjectInverseOf(:v) :Lp))
SubClassOf(:B ObjectSomeValuesFrom(:r :C))
SubClassOf(:C ObjectSomeValuesFrom(:s :W))
SubClassOf(:W ObjectAllValuesFrom(ObjectInverseOf(:s) ObjectAllValuesFrom(ObjectInverseOf(:r) :M)))
SubClassOf(:M ObjectAllValuesFrom(ObjectInverseOf(:k5) :Bad))",
    ),
];

fn onto(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<{EX}>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
         Ontology(<http://ex/o>
{body}
)
"
    );
    read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0
}

#[test]
fn the_per_query_surfaces_match_hermit() {
    for (name, unsat, body) in CASES {
        let o = onto(body);
        let q = format!("{EX}Q");
        assert_eq!(
            owl_dl_reasoner::is_class_satisfiable(&o, &q).unwrap(),
            !unsat,
            "{name}: sat Q"
        );
        assert_eq!(
            owl_dl_reasoner::is_subclass_of(&o, &q, NOTHING).unwrap(),
            *unsat,
            "{name}: Q ⊑ owl:Nothing"
        );
    }
}

/// `classify` trusts the wedge's `Sat` on these (#661); it must not certify a miss.
#[test]
fn classify_does_not_certify_a_miss() {
    for (name, unsat, body) in CASES.iter().filter(|c| c.1) {
        let c = owl_dl_reasoner::classify(&onto(body)).unwrap();
        let found = c
            .unsatisfiable_classes()
            .contains(&format!("{EX}Q").as_str());
        assert!(
            found || !c.completeness_guaranteed(),
            "{name}: unsat={unsat}, found={found}"
        );
    }
}

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!(
            "../../owl-dl-cli/tests/fixtures/tableau_parent_eq/",
            $name,
            ".ofn"
        ))
    };
}

/// #664 v5 (Fable's reviews of #672), each a full ontology with a control. `HermiT`
/// gives every verdict.
/// - `ml1`, `ml2`: a merge gives the blocker's parent edge a second role (`{R,S}`
///   against `{R}`), so equal parent labels are not enough: the edge-role sets must
///   match too.
/// - `ml2t`: `ml2` plus a `TransitiveObjectProperty`, which puts it outside the
///   regime (a transitive role is lowered to a chain); edge-set equality still holds
///   there.
/// - `g1`: the inverse is read only through `SubObjectPropertyOf(ObjectInverseOf(W) Wi)`
///   and `∀Wi`; a syntactic "has an inverse restriction" gate missed it.
/// - `late1`: a role chain carries a requirement past the parent (#671). The gate keeps
///   it outside the regime, where the historical condition runs; inside, the `Rel(E)`
///   condition reads it satisfiable.
/// - `late2`: `late1` with the chain unrolled into `∀r⁻` steps, inside the regime.
/// - `ne2`, `ne3`: a suspended node holds an edge to a nominal `o` and is the only
///   witness of `o`'s `∃s⁻.F`, so it must keep expanding (`F` leads to `C` at `o`,
///   which is `¬C`). Main refutes `Q`; step A read it satisfiable.
/// - `nc1`, `nc2`: the same through a directly blocked node (wrong on main's `sat`
///   too: siblings block each other only under anywhere blocking).
/// - `nkm3`, `nkm4`: a suspended node sits between the blocked node and the nominal's
///   witness, whose requirements lean on it (introduced by step A). `na2`, `na3`,
///   `nmm3`, `nmy3`: the blocked node is the witness's parent (wrong on main's `sat`).
///   A nominal's `∃`/`≥` no longer counts a blocked neighbour (the safe-neighbour rule).
/// - `ne2m1`, `nc1m1`, `na2m1`: `ne2`, `nc1`, `na2` with the nominal's `∃s⁻.X` as
///   `≥ 1 s⁻.X`, which stays a `Min` and goes through `apply_min`.
/// - `nkm3_if`, `nkm4_mxW`, `na2_if`, `na3_mxT`, `nmm3_mx1W`, `nmy3_mxW` (Fable's fix4
///   re-review): the base case plus a `≤` at `o` that counts the witness
///   (`InverseFunctional(s)`, `≤2 s⁻`, `≤2 s⁻.W`, `≤1 s⁻.W`). The witness is then
///   `nn`-guarded, never suspended, and its own `∃` leaned on its blocked parent chain;
///   the safe-neighbour rule now applies at a guarded node too. `keep127`: the `≤` sits
///   at a second nominal `p` (found by the mutation fuzz; no control).
/// - `rv2_two`, `rv2m_two`: the witness becomes blocked by a search decision at its
///   parent, two `saturate` calls after its last label, so only the nominal's `Sat`-leaf
///   revisit brings `o` back (`∃` through `apply_exists`, `≥1` through `apply_min`).
const V5_CASES: &[(&str, bool, &str)] = &[
    ("ml1", true, fixture!("ml1")),
    ("ml1_ctl", false, fixture!("ml1_ctl")),
    ("ml2", true, fixture!("ml2")),
    ("ml2_ctl", false, fixture!("ml2_ctl")),
    ("ml2t", true, fixture!("ml2t")),
    ("ml2t_ctl", false, fixture!("ml2t_ctl")),
    ("g1", true, fixture!("g1")),
    ("g1_ctl", false, fixture!("g1_ctl")),
    ("late1", true, fixture!("late1")),
    ("late1_ctl", false, fixture!("late1_ctl")),
    ("late2", true, fixture!("late2")),
    ("late2_ctl", false, fixture!("late2_ctl")),
    ("ne2", true, fixture!("ne2")),
    ("ne2_ctl", false, fixture!("ne2_ctl")),
    ("ne3", true, fixture!("ne3")),
    ("ne3_ctl", false, fixture!("ne3_ctl")),
    ("nc1", true, fixture!("nc1")),
    ("nc1_ctl", false, fixture!("nc1_ctl")),
    ("nc2", true, fixture!("nc2")),
    ("nc2_ctl", false, fixture!("nc2_ctl")),
    ("nkm3", true, fixture!("nkm3")),
    ("nkm3_ctl", false, fixture!("nkm3_ctl")),
    ("nkm4", true, fixture!("nkm4")),
    ("nkm4_ctl", false, fixture!("nkm4_ctl")),
    ("na2", true, fixture!("na2")),
    ("na2_ctl", false, fixture!("na2_ctl")),
    ("na3", true, fixture!("na3")),
    ("na3_ctl", false, fixture!("na3_ctl")),
    ("nmm3", true, fixture!("nmm3")),
    ("nmm3_ctl", false, fixture!("nmm3_ctl")),
    ("nmy3", true, fixture!("nmy3")),
    ("nmy3_ctl", false, fixture!("nmy3_ctl")),
    ("ne2m1", true, fixture!("ne2m1")),
    ("ne2m1_ctl", false, fixture!("ne2m1_ctl")),
    ("nc1m1", true, fixture!("nc1m1")),
    ("nc1m1_ctl", false, fixture!("nc1m1_ctl")),
    ("na2m1", true, fixture!("na2m1")),
    ("na2m1_ctl", false, fixture!("na2m1_ctl")),
    ("nkm3_if", true, fixture!("nkm3_if")),
    ("nkm3_if_ctl", false, fixture!("nkm3_if_ctl")),
    ("nkm4_mxW", true, fixture!("nkm4_mxW")),
    ("nkm4_mxW_ctl", false, fixture!("nkm4_mxW_ctl")),
    ("na2_if", true, fixture!("na2_if")),
    ("na2_if_ctl", false, fixture!("na2_if_ctl")),
    ("na3_mxT", true, fixture!("na3_mxT")),
    ("na3_mxT_ctl", false, fixture!("na3_mxT_ctl")),
    ("nmm3_mx1W", true, fixture!("nmm3_mx1W")),
    ("nmm3_mx1W_ctl", false, fixture!("nmm3_mx1W_ctl")),
    ("nmy3_mxW", true, fixture!("nmy3_mxW")),
    ("nmy3_mxW_ctl", false, fixture!("nmy3_mxW_ctl")),
    ("rv2_two", true, fixture!("rv2_two")),
    ("rv2_two_ctl", false, fixture!("rv2_two_ctl")),
    ("rv2m_two", true, fixture!("rv2m_two")),
    ("rv2m_two_ctl", false, fixture!("rv2m_two_ctl")),
    ("keep127", true, fixture!("keep127")),
];

#[test]
fn the_v5_cases_match_hermit() {
    for (name, unsat, src) in V5_CASES {
        let o: SetOntology<RcStr> =
            read_ofn(&mut Cursor::new(*src), ParserConfiguration::default())
                .unwrap()
                .0;
        let q = format!("{EX}Q");
        assert_eq!(
            owl_dl_reasoner::is_class_satisfiable(&o, &q).unwrap(),
            !unsat,
            "{name}: sat Q"
        );
        assert_eq!(
            owl_dl_reasoner::is_subclass_of(&o, &q, NOTHING).unwrap(),
            *unsat,
            "{name}: Q ⊑ owl:Nothing"
        );
    }
}
