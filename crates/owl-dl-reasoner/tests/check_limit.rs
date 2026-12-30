//! #896: `realize`, `diagnose` and `classify_and_diagnose` draw on one limit for all that the
//! check of the wedge's models adds, also for what decides. One test: it sets the environment.

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;
use std::time::Duration;

const FRAME: &str = "Prefix(:=<http://t/>) Ontology(<http://t/x>
    SubClassOf(:C10 ObjectSomeValuesFrom(ObjectInverseOf(:r1) :C10))
    SubClassOf(:C10 ObjectAllValuesFrom(:r0 :C8)) SubClassOf(:C8 :C7)
    SubClassOf(:C7 ObjectSomeValuesFrom(:r0 ObjectSomeValuesFrom(:r0 :C0)))
    SubObjectPropertyOf(:r1 :r0) SubClassOf(:C8 ObjectMaxCardinality(1 :r0)))";

#[allow(unsafe_code)]
fn set(env: &[(&str, &str)]) {
    for key in [
        "RUSTDL_WEDGE_INVALID_REPAIR",
        "RUSTDL_WEDGE_DISTRUST_INVALID",
        "RUSTDL_LABEL_HEURISTIC",
        "RUSTDL_UNSAT_VIA_LABELS",
    ] {
        // SAFETY: this binary has one test, and nothing else runs while it sets them.
        unsafe { std::env::remove_var(key) };
    }
    for (key, value) in env {
        // SAFETY: as above.
        unsafe { std::env::set_var(key, value) };
    }
}

/// What `run` takes from an open limit.
fn taken(src: &str, run: impl Fn(&SetOntology<RcStr>)) -> Duration {
    let (onto, _) = read(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse");
    let limit = owl_dl_reasoner::one_check_limit();
    let before = limit.left();
    assert_eq!(before, Duration::from_secs(20));
    run(&onto);
    before.saturating_sub(limit.left())
}

#[test]
fn repairs_and_retries_are_charged() {
    let commands: [fn(&SetOntology<RcStr>); 3] = [
        |o| drop(owl_dl_reasoner::realize(o).expect("realize")),
        |o| drop(owl_dl_reasoner::diagnose(o).expect("diagnose")),
        |o| drop(owl_dl_reasoner::classify_and_diagnose(o).expect("both")),
    ];
    let no_repair = ("RUSTDL_WEDGE_INVALID_REPAIR", "0");
    let pairs_only = [
        no_repair,
        ("RUSTDL_LABEL_HEURISTIC", "0"),
        ("RUSTDL_UNSAT_VIA_LABELS", "0"),
    ];
    // `C10` empty: the retry of the class decides it, and no pair of it is left to ask.
    let empty = FRAME.replace(
        "SubObjectPropertyOf",
        "SubClassOf(:C10 ObjectComplementOf(:C0)) SubObjectPropertyOf",
    );
    for (n, run) in commands.into_iter().enumerate() {
        for (what, src, env, charged) in [
            ("repairs or retries", FRAME, &[][..], true),
            ("a class", &empty, &[no_repair][..], true),
            ("a pair", FRAME, &pairs_only[..], true),
            (
                "nothing",
                FRAME,
                &[("RUSTDL_WEDGE_DISTRUST_INVALID", "0")][..],
                false,
            ),
        ] {
            set(env);
            assert_eq!(taken(src, run) > Duration::ZERO, charged, "{n}: {what}");
        }
    }
}
