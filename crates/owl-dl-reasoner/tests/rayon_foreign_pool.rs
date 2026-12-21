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

fn classify_holds_a_below_d() -> bool {
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(ONTOLOGY), ParserConfiguration::default()).unwrap();
    owl_dl_reasoner::classify_with_budget(&onto, Some(Duration::from_secs(30)), None)
        .unwrap()
        .is_subclass("http://example.org/775#A", "http://example.org/775#D")
}

#[test]
fn classify_inside_a_foreign_pool_join_under_a_shared_mutex_completes() {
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
                    classify_holds_a_below_d()
                },
                || {
                    let _held = lock.lock().unwrap();
                    classify_holds_a_below_d()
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
