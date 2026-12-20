//! #775 in one process: when the worker pool does not fit an address-space limit,
//! `classify` must still answer, and keep answering on later calls. Before the fix the
//! first `par_iter` panicked because rayon's one-shot global pool setup had failed, and
//! every later call in the process panicked the same way (the Python module raised
//! `PanicException` until the interpreter restarted).
//!
//! `RLIMIT_AS` is process-wide, so the parent test re-runs this test binary under
//! `ulimit -v` and the child does the classifying. Linux only.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;
use std::time::Duration;

const ONTOLOGY: &str = "Prefix(:=<http://example.org/775#>)
Ontology(<http://example.org/775/pool-crash>
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))
SubClassOf(:A ObjectUnionOf(:B :C))
SubClassOf(:B :D)
SubClassOf(:C :D)
)
";

const CHILD_ENV: &str = "RUSTDL_TEST_775_CHILD";

/// Address-space limit in KiB: room for the test binary and one worker, not for 64
/// workers at 32 MiB of stack each.
const LIMIT_KIB: u32 = 400_000;

/// The body, run only in the limited child: two classifications in a row.
#[test]
fn child_classifies_twice_under_the_limit() {
    if std::env::var_os(CHILD_ENV).is_none() {
        return;
    }
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(ONTOLOGY), ParserConfiguration::default()).unwrap();
    for call in 1..=2 {
        let c = owl_dl_reasoner::classify_with_budget(&onto, Some(Duration::from_secs(10)), None)
            .unwrap();
        assert!(
            c.is_subclass("http://example.org/775#A", "http://example.org/775#D"),
            "call {call}: A ⊑ D missing"
        );
        assert_eq!(c.stats().timed_out_pairs, 0, "call {call}: a pair was cut");
    }
    println!("775-CHILD-OK");
}

#[test]
fn classify_twice_when_the_pool_does_not_fit_the_address_space() {
    let exe = std::env::current_exe().unwrap();
    let o = output_within_120_s(
        std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("ulimit -v {LIMIT_KIB} && exec \"$0\" \"$@\""))
            .arg(exe)
            .args([
                "--exact",
                "child_classifies_twice_under_the_limit",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD_ENV, "1")
            .env("RAYON_NUM_THREADS", "64")
            .env_remove("RUSTDL_RAYON_STACK_MB"),
    );
    let stdout = String::from_utf8_lossy(&o.stdout);
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(
        o.status.success() && stdout.contains("775-CHILD-OK"),
        "child failed: {:?}\n{stdout}\n{stderr}",
        o.status
    );
    assert!(
        stderr.contains("could not start the default worker pool"),
        "the limit must actually force a retry, or this test proves nothing: {stderr}"
    );
}

/// Runs `cmd` with its output captured, killing it and failing after 120 s, so a hang
/// (a deadlocked pool) fails the test instead of the CI job.
fn output_within_120_s(cmd: &mut std::process::Command) -> std::process::Output {
    use std::process::Stdio;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while child.try_wait().unwrap().is_none() {
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the child ran for over 120 s and was killed");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    child.wait_with_output().unwrap()
}
