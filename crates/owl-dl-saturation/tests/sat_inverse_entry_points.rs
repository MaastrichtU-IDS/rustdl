//! `RUSTDL_SAT_INVERSE` in the entry points of the tableau and of `realize`. One test, alone in
//! its process, since it sets a variable.

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::convert::convert_ontology;
use owl_dl_saturation::{saturate_for_realize, saturate_with_exists_facts};
use std::io::Cursor;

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
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parses");
    let input = convert_ontology(&onto).expect("converts");
    let id = |c: &str| {
        let c = input.vocabulary.class_id(&format!("http://t/{c}"));
        c.expect("declared")
    };
    let (a, f) = (id("A"), id("F"));
    assert!(!saturate_for_realize(&input).0.contains(a, f), "off");
    // SAFETY: no other thread of this process reads the environment.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("RUSTDL_SAT_INVERSE", "1");
    }
    assert!(saturate_for_realize(&input).0.contains(a, f));
    let (closure, facts, _) = saturate_with_exists_facts(&input);
    assert!(closure.contains(a, f));
    let roles = input.vocabulary.num_roles();
    assert!(facts.iter().any(|&(s, _, _)| s == a));
    assert!(facts.iter().all(|&(_, r, _)| (r.index() as usize) < roles));
}
