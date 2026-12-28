//! `shared-model`: the hidden diagnostic for [`owl_dl_verify::shared_model`].

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Result;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_verify::shared_model::{Limits, Report, run};

#[derive(clap::Args, Debug)]
pub(crate) struct Args {
    /// Path to an OWL ontology (.ofn/.owl/.owx/.omn — format sniffed).
    pub(crate) file: PathBuf,
    /// One line per class: IRI, status (`certified`, `unsatisfiable` by the closure, or
    /// `open`), and for a certified class the superclasses that remain undecided.
    #[arg(long)]
    list: bool,
    /// With `--list`: every superclass that is not refuted, those of the closure included.
    #[arg(long, requires = "list")]
    supers: bool,
    /// Stop the construction at this estimate of its heap, in MB.
    #[arg(long)]
    max_mb: Option<usize>,
    /// Stop the construction at this number of contexts.
    #[arg(long)]
    max_contexts: Option<usize>,
    /// Build for at most this many classes at a time. 0: batches only when all together are
    /// too many.
    #[arg(long, default_value_t = 0)]
    batch: usize,
    /// Stop after this time, with what is certified by then.
    #[arg(long)]
    max_seconds: Option<u64>,
    /// Rounds of revising choices, per order of alternatives.
    #[arg(long)]
    choice_rounds: Option<usize>,
    /// Ask the tableau whether the clashing classes are unsatisfiable by the axioms that the
    /// construction used on the way to the clash. A class it proves is one.
    #[arg(long)]
    prove: bool,
}

fn prove(
    out: &mut impl Write,
    r: &Report,
    ontology: &SetOntology<RcStr>,
    until: Instant,
) -> Result<()> {
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let clashes = owl_dl_reasoner::clashes(r, &internal);
    let started = Instant::now();
    let empty = owl_dl_reasoner::unsatisfiable_by(&internal, &clashes, until);
    let axioms: std::collections::BTreeSet<u32> =
        clashes.iter().flat_map(|z| z.1).copied().collect();
    writeln!(
        out,
        "# proved unsatisfiable: {} of {} clashing, by {} of {} axioms, {:.1} s",
        empty.len(),
        clashes.len(),
        axioms.len(),
        internal.axioms.len(),
        started.elapsed().as_secs_f64()
    )?;
    for c in empty {
        writeln!(
            out,
            "{} unsatisfiable (proved)",
            internal.vocabulary.class_iri(c)
        )?;
    }
    Ok(())
}

/// Whether something was certified, or could have been.
pub(crate) fn execute(args: &Args, ontology: &SetOntology<RcStr>) -> Result<bool> {
    let mut limits = Limits::default();
    if let Some(mb) = args.max_mb {
        limits.max_bytes = mb.saturating_mul(1_000_000);
    }
    if let Some(n) = args.max_contexts {
        limits.max_contexts = n;
    }
    if let Some(n) = args.choice_rounds {
        limits.max_choice_rounds = n;
    }
    limits.batch = args.batch;
    limits.deadline = args
        .max_seconds
        .map(|s| Instant::now() + Duration::from_secs(s));
    let mut out = std::io::stdout().lock();
    let started = Instant::now();
    match run(ontology, &limits) {
        Ok(report) => {
            let until = owl_dl_reasoner::proofs_until(started, None);
            print(&mut out, &report, args)?;
            if args.prove {
                prove(&mut out, &report, ontology, until)?;
            }
            Ok(true)
        }
        Err(nothing) => {
            writeln!(out, "# nothing certified: {nothing}")?;
            Ok(false)
        }
    }
}

fn print(out: &mut impl Write, r: &Report, args: &Args) -> Result<()> {
    let certified = r.certificate.certified();
    let pairs: usize = r.open.values().map(Vec::len).sum();
    let decided = r.open.values().filter(|v| v.is_empty()).count();
    let unsatisfiable = r.closure_unsatisfiable.len();
    writeln!(out, "# classes: {}", r.classes.len())?;
    writeln!(out, "# certified satisfiable: {certified}")?;
    writeln!(out, "# superclasses all decided: {decided}")?;
    writeln!(out, "# open pairs of certified classes: {pairs}")?;
    writeln!(out, "# unsatisfiable by the closure: {unsatisfiable}")?;
    writeln!(
        out,
        "# open classes: {} ({} clash in the construction: a lead, not a result)",
        r.classes.len() - certified - unsatisfiable,
        r.clashing.len()
    )?;
    if !r.contradictions.is_empty() {
        writeln!(
            out,
            "# DEFECT: {} certified facts contradict the saturation closure",
            r.contradictions.len()
        )?;
    }
    for (i, attempt) in r.attempts.iter().enumerate() {
        writeln!(out, "# candidate {i}: {attempt}")?;
    }
    let c = &r.certificate;
    writeln!(
        out,
        "# first model: {} elements, {} edges, {} rounds of checking, {} elements removed",
        c.elements, c.edges, c.rounds, c.removed
    )?;
    for (kind, n) in &c.first_violations {
        writeln!(out, "#   violated at first: {kind} {n}")?;
    }
    writeln!(
        out,
        "# cost: {} contexts, {} facts, {} rounds of choices, {} MB estimated",
        r.cost.contexts,
        r.cost.facts,
        r.cost.choice_rounds,
        r.cost.peak_bytes / 1_000_000
    )?;
    if !args.list {
        return Ok(());
    }
    for (i, iri) in (0u32..).zip(&r.classes) {
        if let Some(open) = r.open.get(&i) {
            write!(out, "{iri} certified")?;
            let shown = match r.certificate.supers(i) {
                Some(supers) if args.supers => supers,
                _ => open,
            };
            for &d in shown {
                write!(out, " {}", r.classes[d as usize])?;
            }
            writeln!(out)?;
        } else if r.closure_unsatisfiable.contains(&i) {
            writeln!(out, "{iri} unsatisfiable")?;
        } else if r.clashing.contains(&i) {
            writeln!(out, "{iri} open clash")?;
        } else {
            writeln!(out, "{iri} open")?;
        }
    }
    Ok(())
}
