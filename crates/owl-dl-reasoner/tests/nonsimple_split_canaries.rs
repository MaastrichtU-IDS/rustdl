//! #671 PR 5: canaries for the two costs a name read both ways (`Z`) put on the wedge, one per
//! cause. Each runs the wedge engine on one class of the input (as the wedge reads it with the
//! encoding off) and of the encoding (as `RUSTDL_NONSIMPLE_ENCODE=1` hands it over) and
//! compares the graph each builds.
//!
//! - **An `∃` name** (`Z ⊑ ∃t.C`, `C ⊑ ∀t⁻.Z`): the back run puts `Z` on every node with a
//!   `t`-path to a `C` node, and `Z ⊑ ∃t.C` then builds a fresh `C` witness there
//!   (Fable's plan review of PR 5, `regen32`; here 33 nodes for the input, 529 encoded without
//!   the split).
//! - **A `∀` name** (`⊤ ⊑ Z ⊔ ∃t.¬C`): a disjunction at every node of every model
//!   (`ore_ont_12433`: wedge branches per class 4 → 316; here 0 → 37 on a 12-node spine).
//!
//! The split (`A ≡ M` → `A ⊑ M⁺`, `M⁻ ⊑ A`) removes both: no canary may build more than
//! twice the nodes, or take more than twice the branches, of the input's own run.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;

use owl_dl_core::ir::ClassId;
use owl_dl_core::nonsimple::{Encoded, Marker, encode_ref, max_added_axioms};
use owl_dl_core::ontology::InternalOntology;
use owl_dl_tableau::hyper::{HyperEngine, HyperResult};

fn parse(body: &str) -> InternalOntology {
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    let src = format!("Prefix(:=<http://ex/#>)\nOntology(<http://ex/c>\n{body}\n)");
    let (onto, _): (
        horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
        _,
    ) = read_ofn(
        &mut std::io::Cursor::new(src),
        ParserConfiguration::default(),
    )
    .unwrap();
    owl_dl_core::convert::convert_ontology(&onto).unwrap()
}

/// `(verdict, nodes, branches)` of the wedge on `class`, over `o` as clausified.
fn wedge(o: &InternalOntology, class: &str) -> (HyperResult, usize, u64) {
    let clauses = owl_dl_core::clause::clausify(o);
    let root: ClassId = o
        .vocabulary
        .class_id(&format!("http://ex/#{class}"))
        .unwrap();
    let mut eng = HyperEngine::new(&clauses, root);
    let v = eng.decide(64);
    (v, eng.node_count(), eng.stats().branches_taken)
}

/// The input's run and the encoding's, after checking the encoding applied.
fn both(body: &str, class: &str) -> ((HyperResult, usize, u64), (HyperResult, usize, u64)) {
    let o = parse(body);
    let mut enc: Encoded<'_> = encode_ref(&o, max_added_axioms());
    assert_eq!(enc.marker(), Marker::Applied);
    enc.drop_chains();
    (wedge(&o, class), wedge(enc.ontology(), class))
}

/// `regen32`: a 32-step `∃t` chain with `t` transitive and one `Aᵢ ≡ G ⊓ ∃t.Cᵢ` per step.
fn regen(n: usize) -> String {
    let mut s = String::from(
        "TransitiveObjectProperty(:t)\n\
         SubClassOf(:C0 ObjectUnionOf(:P :Q))\n\
         SubClassOf(:C0 ObjectAllValuesFrom(:t ObjectUnionOf(:P :H)))\n",
    );
    for i in 0..n {
        let j = i + 1;
        let _ = write!(
            s,
            "SubClassOf(:C{i} ObjectSomeValuesFrom(:t :C{j}))\n\
             EquivalentClasses(:A{j} ObjectIntersectionOf(:G ObjectSomeValuesFrom(:t :C{j})))\n"
        );
    }
    s
}

#[test]
fn an_exists_name_does_not_regenerate_witnesses_along_a_chain() {
    let ((dv, dn, _), (ev, en, _)) = both(&regen(32), "C0");
    assert_eq!((dv, ev), (HyperResult::Sat, HyperResult::Sat));
    assert!(dn >= 33, "the chain itself: {dn} nodes");
    assert!(en <= 2 * dn, "encoded {en} nodes, input {dn}");
}

/// The shape of `ore_ont_12433`'s one `∀` name (`UnicellularOrganism ≡ … ⊓ ∀hasProperPart.¬Cell`),
/// reduced: a `s`-spine of distinct classes `Cᵢ`, each two `t`-steps above a `Cell`. With the
/// name, every spine node gets `Z ⊔ ∃t.Cell`; `Z` (`∀t.¬Cell`, run along `t`) clashes two steps
/// down, so each node branches and then builds a fresh `Cell`. Without it, the input's own
/// reverse half fires only on `G`, which no spine node carries.
fn forall_name(n: usize) -> String {
    let mut s = String::from(
        "TransitiveObjectProperty(:t)\n\
         EquivalentClasses(:U ObjectIntersectionOf(:G ObjectAllValuesFrom(:t ObjectComplementOf(:Cell))))\n",
    );
    for i in 0..n {
        let j = i + 1;
        let _ = write!(
            s,
            "SubClassOf(:C{i} ObjectIntersectionOf(ObjectSomeValuesFrom(:s :C{j}) ObjectSomeValuesFrom(:t :M{i})))\n\
             SubClassOf(:M{i} ObjectSomeValuesFrom(:t :K{i}))\n\
             SubClassOf(:K{i} :Cell)\n"
        );
    }
    s
}

#[test]
fn a_forall_name_does_not_branch_at_every_node() {
    let ((dv, dn, db), (ev, en, eb)) = both(&forall_name(12), "C0");
    assert_eq!((dv, ev), (HyperResult::Sat, HyperResult::Sat));
    assert!(eb <= 2 * db.max(1), "encoded {eb} branches, input {db}");
    assert!(en <= 2 * dn, "encoded {en} nodes, input {dn}");
}
