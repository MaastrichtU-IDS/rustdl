//! `RUSTDL_SAT_INVERSE=1` out of time: the closure may then lack what follows from its last
//! results, so nothing may rely on its rows being transitive (#688).
//!
//! One test, in a process of its own: it sets the environment.

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_saturation::InverseDeadline;
use std::io::Cursor;
use std::time::Instant;

#[test]
fn a_late_closure_is_not_taken_to_be_transitive() {
    // SAFETY: the only test of this process, before any other thread is started.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("RUSTDL_SAT_INVERSE", "1");
    }
    let parse = |body: &str| -> SetOntology<RcStr> {
        let src = format!("Prefix(:=<http://t/>)\nOntology(<http://t/o>\n{body}\n)");
        let read = read_ofn(&mut Cursor::new(src), ParserConfiguration::default());
        read.expect("parses").0
    };
    let round_trip = parse(
        "InverseObjectProperties(:r :s)
         SubClassOf(:A ObjectSomeValuesFrom(:r :T))
         SubClassOf(ObjectSomeValuesFrom(:s :A) :D)
         SubClassOf(ObjectIntersectionOf(:T :D) :E)
         SubClassOf(ObjectSomeValuesFrom(:r :E) :F)",
    );
    // The inverse is of a role that nothing uses, so `classify` answers from the closure.
    let named = parse(
        "InverseObjectProperties(:r :s)
         SubClassOf(:A ObjectSomeValuesFrom(:q :T))
         SubClassOf(ObjectSomeValuesFrom(:q :T) :F)",
    );
    for late in [false, true] {
        let _over = InverseDeadline::enter(late.then(Instant::now));
        let c = owl_dl_reasoner::classify_saturation_only(&round_trip).expect("classifies");
        assert_eq!(c.is_subclass("http://t/A", "http://t/F"), !late);
        assert_eq!(c.skips_covered_supers(), !late);
        for (name, c) in [
            ("top down", owl_dl_reasoner::classify(&named)),
            ("pairs", owl_dl_reasoner::classify_n2(&named)),
        ] {
            let c = c.expect(name);
            assert!(c.is_subclass("http://t/A", "http://t/F"), "{name}");
            assert_eq!(c.stats().saturation_inverse_late, late, "{name}");
            assert_eq!(c.skips_covered_supers(), !late, "{name}");
        }
    }
}
