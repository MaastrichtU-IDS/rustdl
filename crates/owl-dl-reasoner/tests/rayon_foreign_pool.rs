//! #775: `classify` called from a worker of a rayon pool that is not the reasoner's runs
//! its parallel loops on that caller's pool, as before #775. Moving them onto the
//! reasoner pool with `install` makes the foreign worker wait by running other jobs of
//! its own pool, and such a job can block on something the waiting caller holds.
//!
//! The shape: a one-thread foreign pool runs `rayon::join`, and both branches take the
//! same mutex, then classify. With a cross-pool `install`, branch A waits inside classify
//! while holding the mutex, its worker picks up branch B, and B blocks on the mutex
//! forever. The test gives the run 120 s and fails instead of hanging.
#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

/// `A ⊑ D` is a tableau pair, so classify reaches its parallel pair loop.
const ONTOLOGY: &str = "Prefix(:=<http://example.org/775#>)
Ontology(<http://example.org/775/foreign-pool>
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))
SubClassOf(:A ObjectUnionOf(:B :C))
SubClassOf(:B :D)
SubClassOf(:C :D)
)
";

// #792: the inverse-functional property forces E into D through the ABox.
// This inference needs D′ (#667), so the join exercises its cleanup path.
const WITH_DPRIME: &str = "Prefix(:=<http://example.org/775#>)
Ontology(
Declaration(Class(:D)) Declaration(Class(:E))
Declaration(ObjectProperty(:t))
Declaration(NamedIndividual(:a1)) Declaration(NamedIndividual(:a4))
InverseFunctionalObjectProperty(:t)
SubClassOf(:E ObjectHasValue(:t :a4))
ClassAssertion(:D :a1)
ObjectPropertyAssertion(:t :a1 :a4)
)
";

fn classify_holds(src: &str, sub: &str) -> bool {
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).unwrap();
    owl_dl_reasoner::classify_with_budget(&onto, Some(Duration::from_secs(30)), None)
        .unwrap()
        .is_subclass(sub, "http://example.org/775#D")
}

#[test]
fn classify_inside_a_foreign_pool_join_under_a_shared_mutex_completes() {
    check_join(ONTOLOGY, "http://example.org/775#A");
}

#[test]
fn dprime_cleanup_does_not_run_a_sibling_waiting_for_the_callers_mutex() {
    let bases = || owl_dl_reasoner::DPRIME_COUNTERS[0].load(std::sync::atomic::Ordering::Relaxed);
    let before = bases();
    check_join(WITH_DPRIME, "http://example.org/775#E");
    assert!(
        bases() >= before + 2,
        "both branches must exercise D′ cleanup"
    );
}

fn check_join(src: &'static str, sub: &'static str) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let lock = Mutex::new(());
        let foreign = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .stack_size(32 * 1024 * 1024)
            .build()
            .unwrap();
        let both = foreign.install(|| {
            rayon::join(
                || {
                    let _held = lock.lock().unwrap();
                    classify_holds(src, sub)
                },
                || {
                    let _held = lock.lock().unwrap();
                    classify_holds(src, sub)
                },
            )
        });
        let _ = tx.send(both);
    });
    let both = rx
        .recv_timeout(Duration::from_secs(120))
        .expect("classify inside a foreign pool's join did not finish in 120 s (deadlock)");
    assert_eq!(both, (true, true));
}
