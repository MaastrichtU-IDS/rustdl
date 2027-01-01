//! `RUSTDL_SAT_INVERSE` in the entry points of the tableau and of `realize`. One test, alone in
//! its process, since it sets a variable.

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::convert::convert_ontology;
use owl_dl_core::ontology::InternalOntology;
use owl_dl_saturation::{
    InverseByDefault, sat_contexts_used, sat_inverse_enabled, saturate, saturate_for_realize,
    saturate_with_deadline, saturate_with_exists_facts,
};
use std::fmt::Write as _;
use std::io::Cursor;
use std::time::Instant;

fn parse(src: &str) -> InternalOntology {
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parses");
    convert_ontology(&onto).expect("converts")
}

fn set(value: Option<&str>) {
    // SAFETY: no other thread of this process reads the environment.
    #[allow(unsafe_code)]
    unsafe {
        match value {
            Some(v) => std::env::set_var("RUSTDL_SAT_INVERSE", v),
            None => std::env::remove_var("RUSTDL_SAT_INVERSE"),
        }
    }
}

/// Without the variable the outermost [`InverseByDefault`] decides, and with it the variable.
fn who_decides() {
    set(None);
    assert!(!sat_inverse_enabled() && !sat_contexts_used());
    {
        let _query = InverseByDefault::enter(false);
        let _classify = InverseByDefault::enter(true);
        assert!(!sat_inverse_enabled() && !sat_contexts_used());
    }
    {
        let _classify = InverseByDefault::enter(true);
        let _step = InverseByDefault::enter(false);
        assert!(sat_inverse_enabled());
        set(Some("0"));
        assert!(!sat_inverse_enabled() && !sat_contexts_used());
        set(None);
    }
    // What was counted stays worth telling.
    assert!(!sat_inverse_enabled() && sat_contexts_used());
    set(Some("1"));
    let _query = InverseByDefault::enter(false);
    assert!(sat_inverse_enabled());
}

/// A deadline that passes while the engine draws its conclusions from `A ⊑ F` is no abort: all
/// that follows without inverse roles was there before.
fn a_late_result_is_no_abort(src: &str) {
    let mut src = String::from(src.trim_end().strip_suffix(')').expect("the end"));
    for i in 0..600 {
        writeln!(src, "SubClassOf(:A{i} :A)").expect("a string");
    }
    for i in 0..40 {
        writeln!(src, "SubClassOf(:F :F{i})").expect("a string");
    }
    let input = parse(&(src + ")"));
    let id = |c: &str| {
        let c = input.vocabulary.class_id(&format!("http://t/{c}"));
        c.expect("declared")
    };
    let start = Instant::now();
    assert!(saturate(&input).contains(id("A599"), id("F39")));
    let whole = start.elapsed();
    for part in 1..25 {
        let (closure, aborted) =
            saturate_with_deadline(&input, Some(Instant::now() + whole * part / 12));
        if closure.contains(id("A"), id("F")) {
            assert!(!aborted, "{part}");
            assert!(closure.contains(id("A599"), id("A")));
            let all = closure.contains(id("A599"), id("F39"));
            assert!(all || closure.inverse_late(), "{part}");
        }
    }
}

#[test]
fn the_other_entry_points_use_it_too() {
    // The inverse of `r` has no name, so the engine gives it one, which has facts of its own.
    let src = "Prefix(:=<http://t/>)\nOntology(<http://t/o>\n\
         Declaration(Class(:A)) Declaration(Class(:D)) Declaration(Class(:E))\n\
         Declaration(Class(:F)) Declaration(Class(:T)) Declaration(ObjectProperty(:r))\n\
         SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
         SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r) :A) :D)\n\
         SubClassOf(ObjectIntersectionOf(:T :D) :E)\n\
         SubClassOf(ObjectSomeValuesFrom(:r :E) :F)\n\
         SubClassOf(:E ObjectSomeValuesFrom(ObjectInverseOf(:r) :A))\n)\n";
    let input = parse(src);
    let id = |c: &str| {
        let c = input.vocabulary.class_id(&format!("http://t/{c}"));
        c.expect("declared")
    };
    let (a, f) = (id("A"), id("F"));
    who_decides();
    set(None);
    assert!(!saturate_for_realize(&input).0.contains(a, f), "off");
    let _on = InverseByDefault::enter(true);
    assert!(saturate_for_realize(&input).0.contains(a, f));
    let (closure, facts, _) = saturate_with_exists_facts(&input);
    assert!(closure.contains(a, f));
    let roles = input.vocabulary.num_roles();
    assert!(facts.iter().any(|&(s, _, _)| s == a));
    assert!(facts.iter().all(|&(_, r, _)| (r.index() as usize) < roles));
    a_late_result_is_no_abort(src);
}
