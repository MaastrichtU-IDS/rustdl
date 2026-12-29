//! #896: a `classify` without any time limit still limits the main-tableau retries that
//! `RUSTDL_WEDGE_DISTRUST_GAPS` asks for. One of them took hours on `galen`.
#![allow(clippy::unwrap_used, unsafe_code)]

use std::fmt::Write as _;
use std::io::Cursor;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

/// `pigeons` in one hole less: each `A` has every pigeon in some hole, and two in one hole
/// are below `clash`. That axiom has too many cases for the clauses, so the wedge's model
/// of `A` touches a gap; the main tableau tries every arrangement.
fn pigeons(pigeons: usize, clash: &str) -> SetOntology<RcStr> {
    let cases: String = ["B", "C", "D", "E"]
        .map(|x| format!("ObjectUnionOf(:{x}a :{x}b :{x}c) "))
        .concat();
    let holes = 0..pigeons - 1;
    let mut body = format!("SubClassOf(:A ObjectIntersectionOf({cases}))\n");
    for p in 0..pigeons {
        let some: Vec<_> = holes.clone().map(|h| format!(":X{p}_{h}")).collect();
        let some = some.join(" ");
        writeln!(body, "SubClassOf(:A ObjectUnionOf({some}))").unwrap();
        for (h, q) in holes.clone().flat_map(|h| (0..p).map(move |q| (h, q))) {
            let both = format!("ObjectIntersectionOf(:X{p}_{h} :X{q}_{h} {cases})");
            writeln!(body, "SubClassOf({both} {clash})").unwrap();
        }
    }
    let src = format!(
        "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Ontology(<http://t/x>\n{body})\n"
    );
    read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0
}

/// Whether `A ⊑ sup` was found (`None`: whether `A` is empty), and whether anything was cut.
/// Without the limit this takes hours for ten pigeons; with it, some seconds.
fn untimed(n: usize, clash: &'static str, sup: Option<&'static str>) -> (bool, bool) {
    static STRICT: std::sync::Once = std::sync::Once::new();
    // SAFETY: the only write, before any test of this binary reads the environment.
    STRICT.call_once(|| unsafe {
        std::env::set_var("RUSTDL_WEDGE_DISTRUST_INVALID", "1");
        std::env::set_var("RUSTDL_WEDGE_DISTRUST_GAPS", "3");
        std::env::set_var("RUSTDL_WEDGE_DISTRUST_GAPS_MS", "10000");
    });
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            // `classify` leaves the walk over the pairs without a limit, but gives each
            // probe of its last sweep 200 ms.
            let c = match sup {
                None => owl_dl_reasoner::classify(&pigeons(n, clash)),
                Some(_) => owl_dl_reasoner::classify_with_timeout(
                    &pigeons(n, clash),
                    owl_dl_reasoner::UNBOUNDED_PAIR_TIMEOUT,
                ),
            }
            .unwrap();
            let found = match sup {
                Some(sup) => c.is_subclass("http://t/A", sup),
                None => c.unsatisfiable_classes().contains(&"http://t/A"),
            };
            send.send((found, c.stats().timed_out_pairs > 0)).unwrap();
        })
        .unwrap();
    receive
        .recv_timeout(std::time::Duration::from_secs(300))
        .expect("the retry has a deadline")
}

#[test]
fn the_retry_of_a_class_ends_without_a_time_limit() {
    assert_eq!(untimed(3, "owl:Nothing", None), (true, false));
    assert_eq!(untimed(10, "owl:Nothing", None), (false, true));
}

#[test]
fn the_retry_of_a_pair_ends_without_a_time_limit() {
    let sup = Some("http://t/T");
    assert_eq!(untimed(3, ":T", sup), (true, false));
    assert_eq!(untimed(10, ":T", sup), (false, true));
}
