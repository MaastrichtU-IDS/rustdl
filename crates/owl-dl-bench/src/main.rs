//! Benchmark harness for rustdl.
//!
//! Two modes:
//!
//! - `bench classify FILE`: parse `FILE` as an OWL functional-syntax
//!   ontology, run `classify`, print the orchestrator stats plus
//!   wall-clock timing.
//! - `bench synthetic-el [--classes N] [--chain-depth D]`: generate
//!   a synthetic EL partonomy of `N` classes connected by a
//!   transitive `partOf` chain of depth `D`, run `classify`, print
//!   stats + timing. Useful as a baseline for the saturation
//!   engine without leaning on any external corpus.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};

mod matrix;

/// Wrap `body` in a pprof CPU profiler when the `profile` feature is
/// enabled and `RUSTDL_PROFILE=path/to/flamegraph.svg` is set. Sampling
/// is signal-based (SIGPROF), so it works without `perf_event_paranoid`
/// changes.
///
/// `RUSTDL_PROFILE_SECONDS` (default 60) bounds the wall-clock budget:
/// after that many seconds the flamegraph is written and the process
/// exits with code 0, killing any still-running work. Useful for
/// workloads like pizza.ofn that don't finish naturally.
///
/// No-op when the env var is unset or the feature is off.
#[cfg(feature = "profile")]
fn with_profile<F: FnOnce() -> Result<()> + Send + 'static>(body: F) -> Result<()> {
    use anyhow::anyhow;
    let Ok(path) = std::env::var("RUSTDL_PROFILE") else {
        return body();
    };
    let secs: u64 = std::env::var("RUSTDL_PROFILE_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let guard = pprof::ProfilerGuardBuilder::default()
        .frequency(199)
        .blocklist(&["libc", "libgcc", "pthread", "vdso"])
        .build()
        .map_err(|e| anyhow!("pprof start: {e}"))?;
    let handle = std::thread::spawn(body);
    std::thread::sleep(std::time::Duration::from_secs(secs));
    let report = guard
        .report()
        .build()
        .map_err(|e| anyhow!("pprof report: {e}"))?;
    let file =
        std::fs::File::create(&path).with_context(|| format!("creating flamegraph at {path}"))?;
    report
        .flamegraph(file)
        .map_err(|e| anyhow!("flamegraph write: {e}"))?;
    eprintln!("flamegraph written to {path} after {secs}s wall");
    // If the body finished before the timer, prefer its result.
    if handle.is_finished() {
        return handle.join().expect("classify thread panicked");
    }
    // Body still running — write the report and exit cleanly.
    std::process::exit(0);
}

#[cfg(not(feature = "profile"))]
fn with_profile<F: FnOnce() -> Result<()> + Send + 'static>(body: F) -> Result<()> {
    body()
}
use clap::{Parser, Subcommand};
use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{classify, classify_with_timeout};

#[derive(Parser, Debug)]
#[command(name = "owl-dl-bench", version, about = "rustdl benchmark harness")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Classify the given .ofn ontology and print stats + timing.
    Classify {
        /// Path to the OWL functional-syntax ontology.
        file: PathBuf,
    },
    /// Single-class satisfiability probe — useful with
    /// `--features profile` to get a flamegraph of one `decide()` call
    /// without the parallel pair-loop noise.
    Sat {
        /// Path to the OWL functional-syntax ontology.
        file: PathBuf,
        /// Full IRI of the class to probe.
        iri: String,
        /// Optional cooperative wall-clock deadline in milliseconds.
        /// Without it, the probe runs unbounded; with it, the tableau
        /// returns `None` after the budget and we report
        /// `verdict: timeout`. Letting the bench return cleanly is
        /// also what lets the `counters` feature dump its histogram
        /// on Drop — `timeout(1)` SIGTERM kills the process before
        /// the Drop runs, so use this instead.
        #[arg(long)]
        deadline_ms: Option<u64>,
    },
    /// Generate a synthetic EL chain ontology in memory and classify
    /// it. Useful as a baseline for the saturation engine on inputs
    /// of controlled shape and size.
    SyntheticEl {
        /// Total number of leaf classes in the chain.
        #[arg(long, default_value = "50")]
        classes: usize,
        /// Anchor class with a trigger axiom at the end of the chain.
        /// Always 1 currently; here for forward-compat with multi-tag
        /// variants.
        #[arg(long, default_value = "1")]
        anchors: usize,
        /// Re-run the classification this many times; report `med`,
        /// `min`, and `max` wall-clock instead of a single sample.
        /// Defaults to 1 (single run). Pair with `--repeats 10` to
        /// drown trial-to-trial system noise (~30 % at the ms scale
        /// on a shared 16-core box).
        #[arg(long, default_value = "1")]
        repeats: usize,
    },
    /// Walk a directory of .ofn ontologies, classify each, report
    /// per-file and aggregate stats. Used to see how the
    /// saturation/tableau orchestrator behaves on a real fixture
    /// corpus.
    Corpus {
        /// Directory containing .ofn ontologies.
        dir: PathBuf,
        /// Suppress per-file output; only print the aggregate
        /// summary at the end.
        #[arg(long)]
        quiet: bool,
        /// Re-run each fixture this many times and report the median
        /// elapsed time per file (plus min/max). The aggregate
        /// `wall clock (sum)` line sums medians. Use `--repeats 5`
        /// or higher to drown out trial-to-trial system noise when
        /// bisecting perf changes — a single run on a shared 16-core
        /// machine has ~30% variance at the millisecond scale.
        #[arg(long, default_value = "1")]
        repeats: usize,
        /// Per-pair tableau deadline in milliseconds. Without it the
        /// classifier runs unbounded and will HANG on a wine-class
        /// ontology (combinatorial nominal+cardinality+disjunction);
        /// with it, cut pairs default to "not subsumed" (sound — every
        /// reported subsumption still holds) so the harness returns a
        /// bounded result. Mirrors `rustdl classify --pair-timeout-ms`.
        #[arg(long)]
        pair_timeout_ms: Option<u64>,
    },
    /// Run the authoritative reasoner×ontology performance matrix.
    Matrix {
        #[arg(long, default_value = "curated")]
        tier: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value = "25")]
        pair_timeout_ms: u64,
        #[arg(long, default_value = "120")]
        global_timeout_s: u64,
        #[arg(long)]
        resume: bool,
    },
}

fn parse_ofn(path: &Path) -> Result<SetOntology<RcStr>> {
    use horned_owl::io::owx::reader::read as read_owx;
    use owl_dl_core::rdf::read_rdf_xml;
    // Content-sniff so this works on OFN (ORE), OWX (pilot canon), and
    // RDF/XML (BioPortal) alike.
    let src = std::fs::read_to_string(path)
        .with_context(|| format!("opening ontology file: {}", path.display()))?;
    let cfg = ParserConfiguration::default();
    let mut reader = std::io::Cursor::new(src.as_bytes().to_vec());
    if src.contains("<rdf:RDF") || src.contains("<rdf:Description") {
        read_rdf_xml(src.as_bytes())
            .map_err(|e| anyhow::anyhow!("parsing RDF/XML ontology {}: {e}", path.display()))
    } else if src.trim_start().starts_with('<') {
        let (o, _) = read_owx(&mut reader, cfg)
            .map_err(|e| anyhow::anyhow!("parsing OWX ontology {}: {e}", path.display()))?;
        Ok(o)
    } else {
        let (o, _) = read(&mut reader, cfg)
            .map_err(|e| anyhow::anyhow!("parsing OFN ontology {}: {e}", path.display()))?;
        Ok(o)
    }
}

/// Generate a synthetic EL partonomy:
///
/// ```text
/// Declaration(Class(:C0)), …, Declaration(Class(:C{N-1}))
/// Declaration(Class(:Anchor))
/// Declaration(ObjectProperty(:partOf))
/// TransitiveObjectProperty(:partOf)
/// SubClassOf(:C{i} ObjectSomeValuesFrom(:partOf :C{i+1}))    for i = 0..N-2
/// SubClassOf(ObjectSomeValuesFrom(:partOf :C{N-1}) :Anchor)
/// ```
///
/// This is the canonical "partOf chain" shape — every Cᵢ should
/// classify as `Anchor` purely via saturation (chain rule + range
/// trigger). Tableau calls measure the orchestrator's overhead on
/// the non-subsumed pairs.
fn synthetic_el_ontology(num_classes: usize, _anchors: usize) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    s.push_str("Prefix(:=<http://bench.test/>)\n");
    s.push_str("Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n");
    s.push_str("Ontology(<http://bench.test/synth>\n");
    s.push_str("    Declaration(ObjectProperty(:partOf))\n");
    s.push_str("    TransitiveObjectProperty(:partOf)\n");
    s.push_str("    Declaration(Class(:Anchor))\n");
    for i in 0..num_classes {
        let _ = writeln!(s, "    Declaration(Class(:C{i}))");
    }
    for i in 0..num_classes - 1 {
        let j = i + 1;
        let _ = writeln!(
            s,
            "    SubClassOf(:C{i} ObjectSomeValuesFrom(:partOf :C{j}))"
        );
    }
    let last = num_classes - 1;
    let _ = writeln!(
        s,
        "    SubClassOf(ObjectSomeValuesFrom(:partOf :C{last}) :Anchor)"
    );
    s.push_str(")\n");
    s
}

fn run_classify(ontology: &SetOntology<RcStr>) -> Result<()> {
    let start = Instant::now();
    let h = classify(ontology).context("classify")?;
    let elapsed = start.elapsed();
    let stats = h.stats();
    println!(
        "completeness_guaranteed={} dropped={:?}",
        h.completeness_guaranteed(),
        stats.dropped.by_kind()
    );
    println!("classes: {}", h.classes().len());
    println!(
        "subsumption: saturation={} tableau={}",
        stats.saturation_subsumption_hits, stats.tableau_subsumption_calls
    );
    println!(
        "satisfiability probes: saturation={} wedge_unsat={} wedge_sat={} tableau={}",
        stats.saturation_unsat_hits,
        stats.wedge_unsat_probe_hits,
        stats.wedge_sat_probe_hits,
        stats.tableau_unsat_calls
    );
    println!("unsat classes: {}", h.unsatisfiable_classes().len());
    println!("elapsed: {elapsed:.3?}");
    Ok(())
}

/// Like [`run_classify`] but classifies `repeats` times and reports
/// `med` / `min` / `max` wall-clock. Stats are read from the first
/// run since they're deterministic per the convert+sort guarantee.
fn run_classify_repeated(ontology: &SetOntology<RcStr>, repeats: usize) -> Result<()> {
    if repeats <= 1 {
        return run_classify(ontology);
    }
    let mut times: Vec<std::time::Duration> = Vec::with_capacity(repeats);
    let mut first: Option<owl_dl_reasoner::Classification> = None;
    for _ in 0..repeats {
        let start = Instant::now();
        let h = classify(ontology).context("classify")?;
        times.push(start.elapsed());
        if first.is_none() {
            first = Some(h);
        }
    }
    times.sort();
    let median = times[times.len() / 2];
    let min = *times.first().expect("repeats >= 2 ⇒ times non-empty");
    let max = *times.last().expect("repeats >= 2 ⇒ times non-empty");
    let h = first.expect("first present after success loop");
    let stats = h.stats();
    println!(
        "completeness_guaranteed={} dropped={:?}",
        h.completeness_guaranteed(),
        stats.dropped.by_kind()
    );
    println!("classes: {}", h.classes().len());
    println!(
        "subsumption: saturation={} tableau={}",
        stats.saturation_subsumption_hits, stats.tableau_subsumption_calls
    );
    println!(
        "satisfiability probes: saturation={} wedge_unsat={} wedge_sat={} tableau={}",
        stats.saturation_unsat_hits,
        stats.wedge_unsat_probe_hits,
        stats.wedge_sat_probe_hits,
        stats.tableau_unsat_calls
    );
    println!("unsat classes: {}", h.unsatisfiable_classes().len());
    println!("elapsed: med={median:.3?} min={min:.3?} max={max:.3?} (n={repeats})");
    Ok(())
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let cli = Cli::parse();
    with_profile(|| run(cli))
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Classify { file } => {
            let onto = parse_ofn(&file)?;
            run_classify(&onto)?;
        }
        Command::Sat {
            file,
            iri,
            deadline_ms,
        } => {
            let onto = parse_ofn(&file)?;
            let start = Instant::now();
            let verdict = match deadline_ms {
                None => Some(
                    owl_dl_reasoner::is_class_satisfiable(&onto, &iri)
                        .context("rustdl sat probe")?,
                ),
                Some(ms) => owl_dl_reasoner::is_class_satisfiable_with_timeout(
                    &onto,
                    &iri,
                    std::time::Duration::from_millis(ms),
                )
                .context("rustdl sat probe")?,
            };
            let elapsed = start.elapsed();
            println!("class: {iri}");
            match verdict {
                Some(true) => println!("verdict: sat"),
                Some(false) => println!("verdict: unsat"),
                None => println!("verdict: timeout"),
            }
            println!("wall: {:.3} ms", elapsed.as_secs_f64() * 1000.0);
        }
        Command::SyntheticEl {
            classes,
            anchors,
            repeats,
        } => {
            anyhow::ensure!(classes >= 2, "need at least 2 classes for the chain");
            let src = synthetic_el_ontology(classes, anchors);
            let mut reader = std::io::Cursor::new(src);
            let (onto, _): (SetOntology<RcStr>, _) =
                read(&mut reader, ParserConfiguration::default())
                    .map_err(|e| anyhow::anyhow!("synthesised ontology failed to parse: {e}"))?;
            run_classify_repeated(&onto, repeats.max(1))?;
        }
        Command::Corpus {
            dir,
            quiet,
            repeats,
            pair_timeout_ms,
        } => run_corpus(&dir, quiet, repeats, pair_timeout_ms)?,
        Command::Matrix {
            tier,
            out,
            pair_timeout_ms,
            global_timeout_s,
            resume,
        } => {
            let home = std::env::var("HOME").unwrap_or_default();
            let tools = std::path::PathBuf::from(
                std::env::var("RUSTDL_EVAL_TOOLS").unwrap_or(format!("{home}/eval-tools")),
            );
            let args = matrix::MatrixArgs {
                tier,
                out,
                pair_timeout_ms,
                global_timeout_s,
                resume,
                work_dir: tools.join("work"),
                tools,
                rustdl_bin: std::path::PathBuf::from(
                    std::env::var("RUSTDL_BIN")
                        .unwrap_or(format!("{home}/code/rustdl/target/release/rustdl")),
                ),
                repo_root: std::path::PathBuf::from(
                    std::env::var("RUSTDL_REPO").unwrap_or(format!("{home}/code/rustdl")),
                ),
            };
            matrix::run_matrix(&args)?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn run_corpus(dir: &Path, quiet: bool, repeats: usize, pair_timeout_ms: Option<u64>) -> Result<()> {
    let repeats = repeats.max(1);
    let mut paths: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(std::result::Result::ok)
        .filter(|e| {
            e.file_type().is_file() && e.path().extension().and_then(|s| s.to_str()) == Some("ofn")
        })
        .map(|e| e.path().to_owned())
        .collect();
    paths.sort();
    let total = paths.len();
    let mut total_classes = 0usize;
    let mut total_pure_el = 0usize;
    let mut total_sat_sub = 0usize;
    let mut total_tab_sub = 0usize;
    let mut total_sat_unsat = 0usize;
    let mut total_tab_unsat = 0usize;
    let mut total_wedge_unsat = 0usize;
    let mut total_wedge_sat = 0usize;
    let mut total_elapsed = std::time::Duration::ZERO;
    let mut failures: Vec<(PathBuf, String)> = Vec::new();
    for path in &paths {
        let onto = match parse_ofn(path) {
            Ok(o) => o,
            Err(e) => {
                failures.push((path.clone(), format!("{e:#}")));
                continue;
            }
        };
        // Run `repeats` times, keep stats from the first run (they're
        // deterministic per the convert+sort guarantee), report
        // median wall clock. Min/max are surfaced in per-file output
        // when more than one repeat is requested.
        let mut times: Vec<std::time::Duration> = Vec::with_capacity(repeats);
        let mut first_stats: Option<owl_dl_reasoner::ClassificationStats> = None;
        let mut classes_len = 0usize;
        let mut err: Option<String> = None;
        for _ in 0..repeats {
            let start = Instant::now();
            let result = match pair_timeout_ms {
                Some(ms) => classify_with_timeout(&onto, std::time::Duration::from_millis(ms)),
                None => classify(&onto),
            };
            match result.context("classify") {
                Ok(h) => {
                    times.push(start.elapsed());
                    if first_stats.is_none() {
                        eprintln!(
                            "{} completeness_guaranteed={} dropped={:?}",
                            path.display(),
                            h.completeness_guaranteed(),
                            h.stats().dropped.by_kind()
                        );
                        first_stats = Some(h.stats());
                        classes_len = h.classes().len();
                    }
                }
                Err(e) => {
                    err = Some(format!("{e:#}"));
                    break;
                }
            }
        }
        if let Some(e) = err {
            failures.push((path.clone(), e));
            continue;
        }
        times.sort();
        // `times` is non-empty here: the inner loop pushed at least
        // one element before any `err` path could break out, and
        // failures are handled by the `if let Some(e)` above.
        let median = times[times.len() / 2];
        let min = *times.first().expect("times non-empty after success");
        let max = *times.last().expect("times non-empty after success");
        let stats = first_stats.expect("first stats present on success");
        if !quiet {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("?");
            if repeats > 1 {
                println!(
                    "{:50} classes={:4} mode={:6} sat-sub={:5} tab-sub={:5} sat-unsat={:3} tab-unsat={:3} med={:>9.3?} min={:>9.3?} max={:>9.3?}",
                    name,
                    classes_len,
                    if stats.pure_el_mode { "EL" } else { "hybrid" },
                    stats.saturation_subsumption_hits,
                    stats.tableau_subsumption_calls,
                    stats.saturation_unsat_hits,
                    stats.tableau_unsat_calls,
                    median,
                    min,
                    max,
                );
            } else {
                println!(
                    "{:50} classes={:4} mode={:6} sat-sub={:5} tab-sub={:5} sat-unsat={:3} tab-unsat={:3} {:>9.3?}",
                    name,
                    classes_len,
                    if stats.pure_el_mode { "EL" } else { "hybrid" },
                    stats.saturation_subsumption_hits,
                    stats.tableau_subsumption_calls,
                    stats.saturation_unsat_hits,
                    stats.tableau_unsat_calls,
                    median,
                );
            }
        }
        total_classes += classes_len;
        if stats.pure_el_mode {
            total_pure_el += 1;
        }
        total_sat_sub += stats.saturation_subsumption_hits;
        total_tab_sub += stats.tableau_subsumption_calls;
        total_sat_unsat += stats.saturation_unsat_hits;
        total_tab_unsat += stats.tableau_unsat_calls;
        total_wedge_unsat += stats.wedge_unsat_probe_hits;
        total_wedge_sat += stats.wedge_sat_probe_hits;
        total_elapsed += median;
    }
    println!();
    println!("# corpus summary");
    println!(
        "  files: {total}   successful: {ok}   failures: {fail}",
        ok = total - failures.len(),
        fail = failures.len()
    );
    println!("  classes (sum): {total_classes}");
    println!("  pure-EL files: {total_pure_el} / {total}");
    println!("  subsumption queries: saturation={total_sat_sub} tableau={total_tab_sub}");
    println!(
        "  satisfiability probes: saturation={total_sat_unsat} wedge_unsat={total_wedge_unsat} \
         wedge_sat={total_wedge_sat} tableau={total_tab_unsat}"
    );
    if repeats > 1 {
        println!("  wall clock (sum of medians, {repeats} repeats each): {total_elapsed:.3?}");
    } else {
        println!("  wall clock (sum): {total_elapsed:.3?}");
    }
    if !failures.is_empty() {
        println!();
        println!("# failures");
        for (path, msg) in failures {
            println!("  {}: {msg}", path.display());
        }
    }
    Ok(())
}
