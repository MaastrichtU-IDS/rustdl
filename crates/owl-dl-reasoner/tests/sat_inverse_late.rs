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
    let src = "Prefix(:=<http://t/>)
Ontology(<http://t/o>
InverseObjectProperties(:r :s)
SubClassOf(:A ObjectSomeValuesFrom(:r :T))
SubClassOf(ObjectSomeValuesFrom(:s :A) :D)
SubClassOf(ObjectIntersectionOf(:T :D) :E)
SubClassOf(ObjectSomeValuesFrom(:r :E) :F)
)";
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parses");
    for late in [false, true] {
        let _over = InverseDeadline::enter(late.then(Instant::now));
        for (name, c) in [
            ("classify", owl_dl_reasoner::classify(&onto)),
            (
                "saturation only",
                owl_dl_reasoner::classify_saturation_only(&onto),
            ),
            ("pairs", owl_dl_reasoner::classify_n2(&onto)),
            ("top down", owl_dl_reasoner::classify_top_down(&onto)),
        ] {
            let c = c.expect(name);
            assert_eq!(c.stats().saturation_inverse_late, late, "{name}");
            assert_eq!(c.is_subclass("http://t/A", "http://t/F"), !late, "{name}");
            assert_eq!(c.skips_covered_supers(), !late, "{name}");
        }
    }
}
