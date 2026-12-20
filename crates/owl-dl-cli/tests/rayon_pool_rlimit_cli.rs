//! #775: under an address-space limit (`ulimit -v` / `RLIMIT_AS`) the reasoner's worker
//! pool, one 32 MiB-stack thread per CPU, does not fit. The reasoner used to install it
//! as rayon's global pool and ignore the error; rayon allows one attempt at that, so the
//! first `par_iter` then panicked ("The global thread pool has not been initialized")
//! and `classify` exited 101. Now the pool is private and retried with fewer threads.
//!
//! `A ⊑ B ⊔ C`, `B ⊑ D`, `C ⊑ D` makes `A ⊑ D` a tableau pair, so classify reaches the
//! parallel pair loop. Linux only: it relies on `ulimit -v` limiting the address space.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use std::process::{Command, Output};

const ONTOLOGY: &str = "Prefix(:=<http://example.org/775#>)
Ontology(<http://example.org/775/pool-crash>
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))
SubClassOf(:A ObjectUnionOf(:B :C))
SubClassOf(:B :D)
SubClassOf(:C :D)
)
";

/// Address-space limit in KiB. The debug binary classifies this file in well under
/// it on one thread; 64 workers at 32 MiB of stack each (2 GiB) cannot fit.
const LIMIT_KIB: u32 = 400_000;

fn classify_under_limit(threads: &str, file: &std::path::Path) -> Output {
    Command::new("sh")
        .arg("-c")
        .arg(format!("ulimit -v {LIMIT_KIB} && exec \"$0\" \"$@\""))
        .arg(env!("CARGO_BIN_EXE_rustdl"))
        .args(["classify", "--json", "--pair-timeout-ms", "10000"])
        .arg(file)
        .env("RAYON_NUM_THREADS", threads)
        .env_remove("RUSTDL_RAYON_STACK_MB")
        .output()
        .unwrap()
}

fn assert_a_below_d(o: &Output, what: &str) {
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{what}: exit {:?}\n{stderr}", o.status);
    let json: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let rows = json["direct_subsumptions"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|r| r[0] == "http://example.org/775#A" && r[1] == "http://example.org/775#D"),
        "{what}: A ⊑ D missing from {json}"
    );
    assert_eq!(json["incomplete"], false, "{what}: {json}");
}

#[test]
fn classify_survives_a_pool_that_does_not_fit_the_address_space() {
    let file = std::env::temp_dir().join(format!("rustdl-775-{}.ofn", std::process::id()));
    std::fs::write(&file, ONTOLOGY).unwrap();

    // Control: one worker fits, so the limit leaves room to classify at all.
    let control = classify_under_limit("1", &file);
    assert_a_below_d(&control, "1 thread");
    let control_err = String::from_utf8_lossy(&control.stderr);
    assert!(
        !control_err.contains("worker pool"),
        "one thread must build at the first attempt: {control_err}"
    );

    // 64 workers do not fit: the first build fails, the retry with fewer threads runs.
    let many = classify_under_limit("64", &file);
    let _ = std::fs::remove_file(&file);
    assert_a_below_d(&many, "64 threads");
    let stderr = String::from_utf8_lossy(&many.stderr);
    assert!(
        stderr.contains("could not start the default worker pool"),
        "the limit must actually force a retry, or this test proves nothing: {stderr}"
    );
}
