//! `rustdl` command-line interface.
//!
//! Subcommands map 1:1 to the public reasoner API:
//! - `consistent FILE`                — `is_consistent`
//! - `sat FILE CLASS_IRI`             — `is_class_satisfiable`
//! - `subclass FILE SUB SUP`          — `is_subclass_of`
//! - `classify FILE`                  — `classify`
//!
//! All commands parse one OWL functional-syntax (`.ofn`) ontology
//! from disk via horned-owl. Verdicts go to stdout; tracing/logging
//! goes to stderr.

/// musl's allocator takes a global lock, which on the static Linux release
/// binaries cost ~10x wall on multithreaded classification. See the comment on
/// the `mimalloc` dependency in this crate's `Cargo.toml`.
#[cfg(target_env = "musl")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use horned_owl::curie::PrefixMapping;
use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::io::omn::AsManchester;
use horned_owl::io::omn::reader::read as read_omn;
use horned_owl::model::{AnnotationSubject, AnnotationValue, Component, RcStr};
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::owx::read_owx;
use owl_dl_core::rdf::read_rdf_xml;
use owl_dl_reasoner::justify::{Entailment, JustifyOutcome, Verdict};
use owl_dl_reasoner::{
    Classification, Realization, classify_n2, classify_n2_with_timeout,
    classify_saturation_only_with_budget, classify_with_budget, inferred_data_property_values,
    inferred_object_property_values, instances_of_reporting, instances_of_saturation_only,
    is_class_satisfiable_with_stats, is_instance_of_reporting, is_instance_of_saturation_only,
    is_subclass_of_saturation_only, is_subclass_of_with_stats, realize, realize_saturation_only,
};
use owl_dl_reasoner::{
    ConsistencySignals, ProveEntailmentResult, prove_entailment_rcstr_reporting,
    render_proof_with_defs,
};

mod finite;
mod incremental;
mod json_out;
mod report;
mod shared_model;

#[derive(Parser, Debug)]
#[command(name = "rustdl", version, about = "OWL DL reasoner (rustdl)")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Print version information and exit.
    #[arg(long)]
    info: bool,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Search finite models of a Functional Syntax ontology and check each witness.
    FiniteModel(finite::Args),
    /// Serve one experimental incremental classification session on stdin/stdout.
    Incremental {
        /// Read one JSON request per line and flush one response per request.
        #[arg(long, required = true)]
        jsonl: bool,
        /// Cache the last eligible Functional Syntax snapshot for replace requests.
        #[arg(long)]
        reuse_syntax: bool,
    },
    /// Diagnostic (layer 2 of the pure-EL guard): what the EL lowering drops or weakens
    /// on an input the saturation fast path certifies complete. Empty `classify` and
    /// `realize` lists mean the certification is backed by the rules the saturator got.
    /// One JSON object on stdout.
    #[command(hide = true)]
    Unlowered {
        /// Path to an ontology file.
        file: PathBuf,
    },
    /// Decide whether the input ontology is consistent (has any model).
    Consistent {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
        /// Emit a single machine-readable JSON object on stdout (schema v1);
        /// diagnostics stay on stderr. The stable contract for tooling.
        #[arg(long)]
        json: bool,
        /// Reject non-regular role chains using the HKS component check before reasoning.
        /// This is a structural check, not a complete OWL 2 DL profile validator.
        #[arg(long)]
        require_regular: bool,
    },
    /// Inferred disjointness: disjoint class pairs (entailment) + disjoint
    /// object/data property pairs (structural). `--json` for tooling.
    Disjoint {
        /// Path to an ontology file.
        file: PathBuf,
        /// Per-pair `C ⊓ D` probe deadline in ms (0 = unbounded). Default 1000.
        #[arg(long, default_value_t = 1000)]
        pair_timeout_ms: u64,
        /// Emit a single machine-readable JSON object on stdout (schema v1).
        #[arg(long)]
        json: bool,
    },
    /// Object + data property hierarchies (structural subsumption over
    /// declared properties). `--json` for tooling.
    PropertyHierarchy {
        /// Path to an ontology file.
        file: PathBuf,
        /// Emit a single machine-readable JSON object on stdout (schema v1).
        #[arg(long)]
        json: bool,
    },
    /// Inferred individual (in)equality: entailed same-individual groups
    /// (`same_individuals`) + entailed different-individual pairs
    /// (`different_individuals`). `--json` for tooling.
    Individuals {
        /// Path to an ontology file.
        file: PathBuf,
        /// Per-pair probe deadline in ms (0 = unbounded). Default 1000.
        #[arg(long, default_value_t = 1000)]
        pair_timeout_ms: u64,
        /// Emit a single machine-readable JSON object on stdout (schema v1).
        #[arg(long)]
        json: bool,
    },
    /// Inferred property values over named individuals: entailed OBJECT
    /// property triples (`inferred_object_property_values`, sound seed +
    /// bounded entailment extension) + entailed DATA property quads
    /// (`inferred_data_property_values`, structural passthrough). `--json`
    /// for tooling.
    PropertyValues {
        /// Path to an ontology file.
        file: PathBuf,
        /// Per-pair entailment-probe deadline in ms (0 = unbounded).
        /// Default 1000. Data values are structural (no deadline).
        #[arg(long, default_value_t = 1000)]
        pair_timeout_ms: u64,
        /// Emit a single machine-readable JSON object on stdout (schema v1).
        #[arg(long)]
        json: bool,
    },
    /// Decide whether a named class is satisfiable in the ontology.
    Sat {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
        /// Full IRI of the class to test.
        class_iri: String,
    },
    /// Decide whether SUB ⊑ SUP is entailed by the ontology.
    Subclass {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
        /// Full IRI of the sub-class.
        sub: String,
        /// Full IRI of the super-class.
        sup: String,
        /// Skip the `sub ⊓ ¬sup` tableau probe and answer only from
        /// the EL closure. Sound under-approximation: a `yes` is
        /// genuine; `no` may be a missed positive that the full
        /// classifier would detect.
        #[arg(long)]
        saturation_only: bool,
    },
    /// Compute the full class hierarchy of the ontology.
    Classify {
        /// Path to an OWL ontology (.ofn / .owx / .owl / .rdf / .omn —
        /// format auto-detected from the extension).
        file: PathBuf,
        /// Per-pair tableau timeout in milliseconds; `0` = unbounded.
        /// Pairs exceeding the budget default to `not subsumed` (a
        /// sound under-approximation — never a false subsumption, but
        /// real subsumptions may be missed). When any pair times out,
        /// the run prints a prominent INCOMPLETE warning to stderr.
        /// Default **5 ms** (was 1000 until v0.4.19); pass
        /// `--pair-timeout-ms 0` for no time limit per pair (node caps and
        /// trusted wedge `Sat` answers can still leave the result incomplete) and
        /// `--pair-timeout-ms 1000` to restore the pre-v0.4.19 behaviour
        /// exactly.
        ///
        /// The old default was "the empirical knee on pizza" — tuned on
        /// one ontology. A 1,920-ontology two-arm sweep at 5 ms found
        /// **16 recoveries, 0 regressions and −15.9% wall**, with
        /// ΔMISSED **+8 (+1.04%)** and FP=0 over a 400-ontology
        /// Konclude ∪ `HermiT` net. On the hard tail the engines never
        /// terminate on a pair — they only burn the whole budget and
        /// time out having found nothing — so a large budget buys no
        /// completeness and starves the phases that do the work
        /// (`ore_ont_934` spent ~108 s in `unsat_probe` and never
        /// reached `tier_walk`; at 5 ms it classifies in 50 s with
        /// FP=0/MISSED=0 against an adjudicated oracle).
        ///
        /// **1 ms was screened and rejected**: ΔMISSED +360 (+46.75%),
        /// ~9× the gate. The completeness cliff sits between 1 and 5.
        ///
        /// This default is coupled to `RUSTDL_CLASSIFY_PROBE_ON_INCOMPLETE`,
        /// which must stay ON: a small budget empties `unsatisfiable_idxs`
        /// and would otherwise disable the classify inconsistency detector,
        /// reporting `consistent: true` on `ore_ont_16372`, which three
        /// reasoners call inconsistent.
        #[arg(long, default_value_t = 5)]
        pair_timeout_ms: u64,
        /// Global wall-clock budget for the WHOLE classify, in
        /// milliseconds; `0` = unbounded (the default). Bounds total time
        /// regardless of pair count — pairs still undecided when the
        /// deadline passes default to `not subsumed` (a sound
        /// under-approximation: FP=0, real subsumptions may be missed).
        /// Composes with `--pair-timeout-ms`: each probe is cut at the
        /// smaller of the per-pair budget and the time left on the global
        /// deadline.
        ///
        /// Parse time is charged against the budget. By default parsing and
        /// conversion always finish, and once they have used the budget up,
        /// saturation and preparation run unbounded so the run still returns
        /// an answer: wall can then far exceed N (#162). Set
        /// `RUSTDL_HARD_GLOBAL_DEADLINE=1` to hold the whole run to the
        /// deadline: conversion and preparation stop at it, and a parse still
        /// running then is abandoned. The run then takes about N, and the
        /// answer may be empty (always sound, flagged incomplete, consistency
        /// unchecked). `--n2-classify` ignores the global budget once
        /// parsing is done, but in hard mode its parse is still abandoned at
        /// the deadline.
        #[arg(long, default_value_t = 0)]
        global_timeout_ms: u64,
        /// Deprecated no-op: top-down classification is now the
        /// default. Flag is retained so existing scripts keep
        /// working. To get the legacy `n²` pair-loop behaviour
        /// (useful for benchmarking only), pass `--n2-classify`.
        #[arg(long, hide = true)]
        top_down: bool,
        /// Use the legacy `n²` pairwise classifier instead of the
        /// default top-down path. Strictly slower on every workload
        /// measured (pizza, family, RO, SIO, GO); kept available for
        /// benchmarking and regression cross-checks.
        #[arg(long)]
        n2_classify: bool,
        /// Skip every tableau probe and report only the hierarchy
        /// derivable from the EL saturation closure. Returns a
        /// sound under-approximation — every reported subsumption
        /// is real, but subsumptions that need tableau reasoning
        /// (cardinality, disjunction-with-clash, nominal merges,
        /// …) are missed. On large mostly-EL workloads (SIO, GO,
        /// SULO) this is dramatically faster — SIO drops from
        /// ~270 s to a few seconds while losing < 0.1% of
        /// subsumptions. Not recommended on SROIQ-heavy inputs
        /// (pizza loses ~20 %).
        ///
        /// To opt into the hypertableau sound-accelerator wedge (H4),
        /// set the `RUSTDL_HYPERTABLEAU=1` environment variable — it
        /// tries the hyperresolution engine before each tableau
        /// subsumption probe and trusts its sound `Unsat` verdicts.
        /// Default off. (Env var, not a flag, to avoid an `unsafe`
        /// `set_var` under the crate's `unsafe_code` deny.)
        #[arg(long)]
        saturation_only: bool,
        /// Emit a single machine-readable JSON object on stdout (schema v1);
        /// diagnostics stay on stderr. The stable contract for tooling.
        #[arg(long)]
        json: bool,
    },
    /// Decide whether INDIVIDUAL is provably an instance of CLASS.
    Instance {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
        /// Full IRI of the class.
        class_iri: String,
        /// Full IRI of the individual.
        individual_iri: String,
        /// Skip the `{a} ⊓ ¬C` tableau probe and answer only from
        /// told class assertions + the EL saturation closure.
        /// Sound under-approximation: a `yes` is genuine; `no` may
        /// be a missed positive that the full classifier would
        /// detect.
        #[arg(long)]
        saturation_only: bool,
    },
    /// List every individual provably in CLASS.
    Instances {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
        /// Full IRI of the class.
        class_iri: String,
        /// Skip every per-individual tableau probe; list only the
        /// individuals the EL closure proves are members. Sound
        /// under-approximation. Counterpart to
        /// `classify --saturation-only` for `ABox` queries.
        #[arg(long)]
        saturation_only: bool,
    },
    /// Satisfiability of a Manchester class expression.
    SatExpr {
        /// Path to an ontology file.
        file: PathBuf,
        /// Manchester-syntax class expression, e.g. `:A and not :B`.
        ce: String,
        /// Emit a single machine-readable JSON object on stdout (schema v1).
        #[arg(long)]
        json: bool,
    },
    /// Whether `SubClassOf(sub-ce, sup-ce)` is entailed, for two Manchester
    /// class expressions.
    SubclassExpr {
        /// Path to an ontology file.
        file: PathBuf,
        /// Manchester-syntax sub-class expression.
        sub_ce: String,
        /// Manchester-syntax super-class expression.
        sup_ce: String,
        /// Emit a single machine-readable JSON object on stdout (schema v1).
        #[arg(long)]
        json: bool,
    },
    /// Named individuals entailed to be instances of a Manchester class
    /// expression.
    InstancesExpr {
        /// Path to an ontology file.
        file: PathBuf,
        /// Manchester-syntax class expression.
        ce: String,
        /// Emit a single machine-readable JSON object on stdout (schema v1).
        #[arg(long)]
        json: bool,
    },
    /// Realize the ontology: per-individual most-specific entailed types.
    Realize {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
        /// Skip every tableau probe (both classify and per-individual
        /// instance check) and report only the type assignments
        /// derivable from the EL saturation closure + told class
        /// assertions. Sound under-approximation — symmetric to the
        /// `classify --saturation-only` flag.
        #[arg(long)]
        saturation_only: bool,
        /// Also print inferred object property assertions (subject<TAB>property<TAB>object).
        #[arg(long)]
        properties: bool,
        /// Emit a single machine-readable JSON object on stdout (schema v1);
        /// diagnostics stay on stderr. The stable contract for tooling.
        #[arg(long)]
        json: bool,
    },
    /// Decide SUB ⊑ SUP and report which engine (EL saturation or
    /// tableau) produced the verdict. Useful for understanding
    /// orchestrator behaviour on real ontologies.
    Explain {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
        /// Full IRI of the sub-class.
        sub: String,
        /// Full IRI of the super-class.
        sup: String,
    },
    /// Print signature-locality statistics: number of classes,
    /// number of connected components in the co-occurrence graph,
    /// and the size of the largest component. Diagnostic for the
    /// module-extraction pre-filter (see
    /// `docs/module-extraction-plan.md`).
    LocalityStats {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
    },
    /// Print absorbed-TBox statistics: rule counts and the
    /// residual-GCI shape breakdown. Diagnostic for the lazy-
    /// unfolding plan (see `docs/lazy-unfolding-plan.md`).
    TboxStats {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
    },
    /// Classify each residual GCI by its lazy-unfolding trigger
    /// (`Eager` / `DeferOr` / `DeferNot` / `DeferAll` / `EagerExists`) and
    /// print the histogram. Bounds the expected win from
    /// lazy-unfolding Phase 2 — see `docs/lazy-unfolding-plan.md`.
    ResidualTriggers {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
    },
    /// Classify each residual GCI by **which absorption technique would
    /// remove it** (`domain_absorbable` / `binary_absorbable` /
    /// `nominal_absorbable` / `card_antecedent_n_gt_1` /
    /// `qualified_exists_antecedent` / `genuinely_disjunctive`) and print the
    /// histogram. Report-only — changes no reasoning behaviour. See
    /// `docs/2026-08-01-absorption-is-the-bottleneck.md`.
    ResidualAbsorbability {
        /// Path to an OWL ontology (.ofn/.owl/.owx/.omn — format sniffed).
        file: PathBuf,
        /// Emit one machine-readable `tsv:` line instead of the histogram
        /// (for the population census).
        #[arg(long)]
        tsv: bool,
    },
    /// Print DL-clause shape statistics (hypertableau Phase H0):
    /// total clauses, Horn vs disjunctive, ⊥-headed, ∃-headed,
    /// and deferred (constructs the H0 clausifier doesn't yet
    /// handle). See `docs/hypertableau-scoping.md`.
    ClauseStats {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
    },
    /// Print the role-box analysis of non-simple roles (#671, report only): components, non-simple
    /// roles, chains, regularity, automaton states, out-of-profile uses, and whether the
    /// ontology could be encoded or why not.
    NonsimpleReport {
        /// Path to an OWL ontology (.ofn/.owl/.owx/.omn — format sniffed).
        file: PathBuf,
    },
    /// Write the #671 automaton encoding of an ontology as OWL functional syntax (diagnostic:
    /// no engine reads it yet). Prints what the encoding did: `applied`, `not_needed`, or the
    /// fallback. `--raw` writes the unencoded conversion instead, for a like-for-like
    /// comparison with another reasoner.
    #[command(hide = true)]
    NonsimpleEncode {
        /// Path to an OWL ontology (.ofn/.owl/.owx/.omn — format sniffed).
        file: PathBuf,
        /// Where to write the OFN document.
        #[arg(long)]
        out: PathBuf,
        /// Write the conversion without the encoding.
        #[arg(long)]
        raw: bool,
        /// Leave out transitivity and property-chain axioms (what the wedge will drop once
        /// it reads the encoding), so another reasoner must answer from the state runs alone.
        /// With `--raw` it is the control: the chains go and nothing replaces them. Either way
        /// they are dropped only when the encoding applies.
        #[arg(long)]
        drop_chains: bool,
    },
    /// Explain WHY an entailment holds: print a responsible-axiom set (minimal where guaranteed;
    /// each says whether it is).
    Justify {
        /// Path to the ontology (.ofn).
        file: PathBuf,
        /// Query (full IRIs): `subclass S T` | `unsat C` | `instance I C` |
        /// `equivalent A B` | `disjoint A B` | `inconsistent` |
        /// `subproperty P Q` | `equiv-property P Q` | `disjoint-property P Q` |
        /// `property A P B` | `same A B` | `different A B` |
        /// `subdata-property DP DQ` | `equiv-data-property DP DQ` |
        /// `disjoint-data-property DP DQ` |
        /// `data-value A DP V` (V = `"lex"^^xsd:type` or `"lex"`).
        #[arg(num_args = 1..)]
        query: Vec<String>,
        /// Print ALL justifications (capped by --max), not just one.
        #[arg(long)]
        all: bool,
        /// Cap on the number of justifications printed with --all.
        #[arg(long, default_value_t = 10)]
        max: usize,
        /// Gloss each axiom with the rdfs:label of the entities it mentions.
        #[arg(long)]
        labels: bool,
        /// Weaken each justification axiom to its responsible fragment (laconic).
        #[arg(long)]
        laconic: bool,
        /// Emit machine-readable JSON (schema v1) instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Suggest minimal axiom removals to break an unwanted entailment.
    Repair {
        /// Path to the ontology (.ofn / .owx / .owl / .rdf / .omn).
        file: PathBuf,
        /// Query (same forms as `justify`): `unsat C` | `subclass S T` |
        /// `inconsistent` | `instance I C` | … (see `justify --help`).
        #[arg(num_args = 1..)]
        query: Vec<String>,
        /// Cap on the number of repairs printed (smallest first).
        #[arg(long, default_value_t = 10)]
        max: usize,
        /// Gloss each axiom with the rdfs:label of the entities it mentions.
        #[arg(long)]
        labels: bool,
    },
    /// Print a step-level DL proof tree for `SUB ⊑ SUP`.
    ///
    /// For entailments in the EL saturation fragment, prints a complete
    /// step-level proof with one line per rule application.
    /// For SROIQ entailments (tableau-only), prints the axiom-level
    /// justification with a note that step proofs are unavailable.
    Prove {
        /// Path to an OWL ontology (.ofn / .owx / .owl / .rdf / .omn).
        file: PathBuf,
        /// Full IRI of the sub-class.
        sub: String,
        /// Full IRI of the super-class.
        sup: String,
        /// Re-verify each recorded proof step against its rule's
        /// semantic definition (slower; for debugging).
        #[arg(long)]
        verify_proof: bool,
        /// Emit machine-readable JSON (schema v1) instead of text.
        #[arg(long)]
        json: bool,
        /// With `--json`: when the step proof uses an axiom that is not a source axiom
        /// (`builtin_axioms` / `derived_axioms`), also search a source-only justification
        /// of the same entailment and emit it as `justification_fallback` (#594). One extra
        /// justification search, only then.
        #[arg(long, requires = "json")]
        source_fallback: bool,
    },
    /// Diagnose a broken ontology: partition unsatisfiable classes into ROOT
    /// (genuine causes) and DERIVED (collateral), justify the roots, and on an
    /// inconsistent ontology report the responsible axioms.
    Diagnose {
        /// Path to the ontology (.ofn / .owx / .owl / .rdf / .omn).
        file: PathBuf,
        /// Print ALL justifications per root (capped by --max), not just one.
        #[arg(long)]
        all: bool,
        /// Cap on the number of justifications printed with --all.
        #[arg(long, default_value_t = 10)]
        max: usize,
        /// Gloss each axiom with the rdfs:label of the entities it mentions.
        #[arg(long)]
        labels: bool,
    },
    /// Generate a self-contained HTML debugging report (consistency, root/derived
    /// unsatisfiable classes, justifications, and repair suggestions).
    Report {
        /// Path to the ontology (.ofn / .owx / .owl / .rdf / .omn).
        file: PathBuf,
        /// Write the HTML to this file (default: stdout).
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Gloss each axiom with the rdfs:label of the entities it mentions.
        #[arg(long)]
        labels: bool,
        /// Maximum number of root classes given full justify+repair detail.
        #[arg(long, default_value_t = 50)]
        max_roots: usize,
    },
    /// Hypertableau Phase H2b wall probe: run the hyperresolution
    /// engine's concept-satisfiability decision once per named class
    /// and report timing + branching. NOTE: a *performance probe*,
    /// not a correctness claim — the clausifier defers
    /// cardinality/nominals, so `Sat` is not sound for the full
    /// ontology (`Unsat` is). See `docs/hypertableau-scoping.md`.
    HyperSat {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
        /// Max branching-recursion depth.
        #[arg(long, default_value_t = 256)]
        depth: usize,
        /// Per-class wall budget in ms (0 = unbounded).
        #[arg(long, default_value_t = 5000)]
        per_class_timeout_ms: u64,
    },
    /// Hypertableau Phase H2c wall probe: decide every ordered
    /// class-pair subsumption via the hyperresolution engine (¬B
    /// injection) and report timing + branching. This reaches the
    /// pizza wall that bare `hyper-sat` does not. Same probe caveat:
    /// an entailed (`Unsat`) verdict is sound for the full ontology,
    /// "not subsumed" is not. See `docs/hypertableau-scoping.md` §H2c.
    HyperClassifyProbe {
        /// Path to an OWL functional-syntax (.ofn) ontology.
        file: PathBuf,
        /// Max branching-recursion depth.
        #[arg(long, default_value_t = 256)]
        depth: usize,
        /// Per-pair wall budget in ms (0 = unbounded).
        #[arg(long, default_value_t = 5000)]
        per_pair_timeout_ms: u64,
        /// Print every entailed (`Unsat`) subsumption as a `sub\tsup`
        /// TSV line (prefixed `S\t`) for set comparison against a
        /// reference reasoner's hierarchy closure.
        #[arg(long)]
        dump_subsumptions: bool,
    },
    /// Build a finite model for a pure-EL ontology from its reported EL
    /// closure (`owl-dl-verify`) and check its axioms against it directly,
    /// without going through the saturator/wedge/tableau this crate's own
    /// answers come from. A negative-certificate instrument, not a
    /// reasoner. **This model is NOT proven canonical** — see
    /// `docs/known-limitations/verify-two-expansion-paths-split-a-witness.md`.
    ///
    /// A `Violated` verdict means the model built from the reported closure
    /// fails an axiom. Given a faithful builder, that means the closure is
    /// incomplete. The builder itself is an under-approximation in places,
    /// and every known imprecision found so far points toward a SPURIOUS
    /// violation, never toward a false all-clear — three such cases are
    /// reproduced in the doc linked above. **A `Violated` is a strong lead
    /// requiring adjudication, not a proof.** Gated on
    /// `owl_dl_reasoner::analyze_fragment(&internal) ==
    /// FragmentClassification::PureEl` — anything else is `Unresolved`
    /// (out of scope, not a verdict about the ontology).
    ///
    /// Exit codes are distinct so a corpus sweep can bucket outcomes
    /// without parsing stdout: **0** `Verified` (the model satisfies every
    /// axiom checked — no lead found), **2** `Violated` (the model built
    /// independently fails an axiom — a lead; see the adjudication caveat
    /// above), **3** `Unresolved` (out of fragment, a bound was tripped, an
    /// axiom/concept shape this checker does not yet handle, or content
    /// axioms were dropped at conversion before this checker ever saw them
    /// — never treated as `Verified`), **1** I/O or parse errors.
    VerifyEl {
        /// Path to an OWL ontology (.ofn / .owx / .owl / .rdf / .omn —
        /// format auto-detected from the extension).
        file: PathBuf,
        /// Emit a single machine-readable JSON object on stdout (schema v1);
        /// diagnostics stay on stderr.
        #[arg(long)]
        json: bool,
        /// Override the construction round limit. Hitting it yields an unresolved verdict.
        #[arg(long)]
        max_rounds: Option<usize>,
    },
    /// Diagnostic: build one finite model for all classes and print what it certifies, what
    /// stays open, and the cost. No other command uses it. Exit code 3: nothing certified.
    #[command(hide = true)]
    SharedModel(shared_model::Args),
}

/// The ontology serializations the CLI can read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OntFormat {
    /// OWL Functional Syntax (`.ofn`).
    Ofn,
    /// OWL/XML (`.owx`).
    Owx,
    /// RDF/XML (`.owl`, `.rdf`).
    RdfXml,
    /// OWL Manchester Syntax (`.omn`).
    Omn,
}

/// Detect the ontology serialization from a content sniff, falling back
/// to the file extension when the content is inconclusive.
///
/// **Content wins over extension** when it unambiguously identifies the
/// format. This is deliberate: real-world corpora (e.g. the ORE 2015
/// pool) ship OWL-functional-syntax files with a `.owl` extension, and
/// the pure-extension router fed those to the RDF/XML reader, which
/// **panics** (an `unwrap` on the oxrdf parse error deep inside
/// horned-owl) instead of erroring. Sniffing routes such a file to the
/// functional-syntax reader, which parses it correctly.
fn detect_format(src: &str, ext: Option<&str>) -> OntFormat {
    // First meaningful line: skip a leading BOM, blank lines, and
    // OFN/Turtle-style `#` comments.
    let first = src
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .unwrap_or("");

    // OWL Functional Syntax begins with `Prefix(` or `Ontology(`.
    if first.starts_with("Prefix(") || first.starts_with("Ontology(") {
        return OntFormat::Ofn;
    }

    // OWL Manchester Syntax uses colon-form keywords — `Prefix:` /
    // `Ontology:` document headers or a top-level frame keyword. This is
    // unambiguous against OFN (which uses the paren form `Prefix(`).
    if first.starts_with("Prefix:")
        || first.starts_with("Ontology:")
        || first.starts_with("Class:")
        || first.starts_with("ObjectProperty:")
        || first.starts_with("DataProperty:")
        || first.starts_with("AnnotationProperty:")
        || first.starts_with("Individual:")
        || first.starts_with("Datatype:")
    {
        return OntFormat::Omn;
    }

    // XML family: distinguish OWL/XML (`<Ontology>` root) from RDF/XML
    // (`<rdf:RDF>` root) by scanning a short prefix; fall back to the
    // extension for ambiguous XML.
    if first.starts_with('<') {
        let head: String = src.chars().take(4096).collect();
        if head.contains("<rdf:RDF") || head.contains("<RDF") {
            return OntFormat::RdfXml;
        }
        if head.contains("<Ontology") {
            return OntFormat::Owx;
        }
        return match ext {
            Some("owx") => OntFormat::Owx,
            _ => OntFormat::RdfXml,
        };
    }

    // Inconclusive content: trust the extension, defaulting to OFN
    // (backward-compatible with the historical behaviour).
    match ext {
        Some("owx") => OntFormat::Owx,
        Some("owl" | "rdf") => OntFormat::RdfXml,
        Some("omn") => OntFormat::Omn,
        _ => OntFormat::Ofn,
    }
}

/// Parse an ontology. The serialization is detected from a content sniff
/// ([`detect_format`]), falling back to the file extension — so a file
/// whose extension misrepresents its content (e.g. OWL-functional syntax
/// in a `.owl` file) is still read by the correct reader rather than
/// panicking in the RDF/XML reader.
fn parse_ofn(path: &Path) -> Result<SetOntology<RcStr>> {
    let src = std::fs::read_to_string(path)
        .with_context(|| format!("opening ontology file: {}", path.display()))?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase);
    let format = detect_format(&src, ext.as_deref());
    let mut reader = std::io::Cursor::new(&src);
    let cfg = ParserConfiguration::default();
    let ontology: SetOntology<RcStr> = match format {
        OntFormat::Owx => read_owx(&src)
            .map(|(o, _)| o)
            .map_err(|e| parse_error("OWX", path, &e))?,
        OntFormat::RdfXml => {
            read_rdf_xml(src.as_bytes()).map_err(|e| parse_error("RDF/XML", path, &e))?
        }
        OntFormat::Ofn => read_ofn(&mut reader, cfg)
            .map(|(o, _)| o)
            .map_err(|e| parse_error("OFN", path, &e))?,
        OntFormat::Omn => read_omn(&mut reader, cfg)
            .map(|(o, _)| o)
            .map_err(|e| parse_error("Manchester", path, &e))?,
    };
    note_collapsed_operands(&ontology);
    Ok(ontology)
}

/// A reader's error for the ontology at `path`, with #698's hint when it is horned-owl's
/// nesting limit.
fn parse_error(format: &str, path: &Path, e: &dyn std::fmt::Display) -> anyhow::Error {
    let msg = format!("parsing {format} ontology {}: {e}", path.display());
    match owl_dl_core::parse_limits::nesting_limit_hint(&msg) {
        Some(hint) => anyhow::anyhow!("{msg}\n{hint}"),
        None => anyhow::anyhow!(msg),
    }
}

/// #538: say on stderr when an n-ary axiom repeated an operand. The operands are a set
/// (OWL 2 Structural Specification §2.1), so `DisjointClasses(:C :C)` says nothing and
/// `DifferentIndividuals(:a :a :b)` says only `a ≠ b`; a reader expecting the list
/// reading can see here why an answer it expected is absent.
fn note_collapsed_operands(onto: &SetOntology<RcStr>) {
    let c = owl_dl_core::set_operands::count(onto);
    if !c.is_empty() {
        eprintln!(
            "note: {} axiom(s) repeated an operand, read as a set (OWL 2 §2.1); {} of them \
             have one operand left and say nothing",
            c.axioms, c.vacuous
        );
        if c.class_disjointness > 0 {
            eprintln!(
                "note: {} of them are DisjointClasses or DisjointUnion axioms; some reasoners \
                 read a repeated class there as empty, so classify does not guarantee \
                 completeness",
                c.class_disjointness
            );
        }
    }
}

/// Like [`parse_ofn`] but also returns the [`PrefixMapping`] collected by the
/// reader (so the caller can produce abbreviated IRIs in Manchester output).
/// The OFN and OWX readers expose a full `PrefixMapping`; the RDF/XML reader
/// does not, so that path returns a default (empty) mapping.
fn parse_ofn_with_pm(path: &Path) -> Result<(SetOntology<RcStr>, PrefixMapping)> {
    let src = std::fs::read_to_string(path)
        .with_context(|| format!("opening ontology file: {}", path.display()))?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase);
    let format = detect_format(&src, ext.as_deref());
    let mut reader = std::io::Cursor::new(&src);
    let cfg = ParserConfiguration::default();
    let parsed = match format {
        OntFormat::Owx => read_owx(&src).map_err(|e| parse_error("OWX", path, &e)),
        OntFormat::RdfXml => read_rdf_xml(src.as_bytes())
            .map(|o| (o, PrefixMapping::default()))
            .map_err(|e| parse_error("RDF/XML", path, &e)),
        OntFormat::Ofn => read_ofn(&mut reader, cfg).map_err(|e| parse_error("OFN", path, &e)),
        OntFormat::Omn => {
            read_omn(&mut reader, cfg).map_err(|e| parse_error("Manchester", path, &e))
        }
    };
    if let Ok((onto, _)) = &parsed {
        note_collapsed_operands(onto);
    }
    parsed
}

/// Parse a Manchester-syntax class expression (`ce`) against the prefix map
/// collected from the ontology file (so e.g. `:A` resolves via the file's
/// default namespace), for the `*-expr` subcommands (issue #48).
fn parse_ce(pm: &PrefixMapping, s: &str) -> Result<horned_owl::model::ClassExpression<RcStr>> {
    let build: horned_owl::model::Build<RcStr> = horned_owl::model::Build::new();
    horned_owl::io::omn::reader::parse_class_expression(s, pm, &build)
        .map_err(|e| anyhow::anyhow!("parsing class expression '{s}': {e}"))
}

const RDFS_LABEL: &str = "http://www.w3.org/2000/01/rdf-schema#label";

/// Map every entity IRI to its first `rdfs:label` literal (if any). Used by
/// `justify --labels` to gloss opaque IRIs (e.g. SIO numeric codes).
fn build_label_map(onto: &SetOntology<RcStr>) -> std::collections::HashMap<String, String> {
    let mut m = std::collections::HashMap::new();
    for ac in onto {
        if let Component::AnnotationAssertion(aa) = &ac.component {
            if aa.ann.ap.0.as_ref() != RDFS_LABEL {
                continue;
            }
            if let (AnnotationSubject::IRI(iri), AnnotationValue::Literal(lit)) =
                (&aa.subject, &aa.ann.av)
            {
                m.entry(iri.as_ref().to_string())
                    .or_insert_with(|| lit.literal().clone());
            }
        }
    }
    m
}

/// The local name of an IRI — the part after the last `#` or `/`.
fn local_name(iri: &str) -> &str {
    iri.rsplit(['#', '/']).next().unwrap_or(iri)
}

fn print_classification(h: &Classification) {
    let stdout = std::io::stdout();
    let mut out = BufWriter::with_capacity(1 << 16, stdout.lock());
    let _ = write_classification(&mut out, h);
    let _ = out.flush();
}

/// Print a prominent stderr warning if any class pair hit the per-pair
/// timeout — those pairs were recorded as "not subsumed", so the
/// hierarchy may be missing real subsumptions. Sound (no false edges),
/// but the user must know the result is an under-approximation.
/// The global budget left for classification once parsing has been paid for.
///
/// `--global-timeout-ms N` promises a bound on the WHOLE run, so the clock has to
/// include the parse that already happened. Charging it is the difference between
/// the flag meaning "N ms of reasoning" and "N ms of wall": on `ore_ont_7192`
/// parsing alone is 10.8 s, so a 55 s budget produced a ~66 s wall and blew a 60 s
/// cap that the same run finished under with NO deadline at all. Measured A/B on
/// one commit, verdict-preserving (identical row counts): `ore_ont_7192`
/// 68.6 s → 54.6 s, `ore_ont_2574` 45.8 s → 42.5 s.
///
/// `0` means unbounded and stays unbounded. `saturating_sub` floors at zero: if
/// parsing already outspent the budget the deadline is effectively "now", every
/// probe is cut, and the run returns the sound partial hierarchy rather than
/// silently running on.
///
/// **Honest bound.** By default this does not make the flag a hard wall cap —
/// parsing and conversion always finish — it stops the budget being *extended*
/// by work that already happened. With `RUSTDL_HARD_GLOBAL_DEADLINE=1`,
/// conversion stops at the deadline (`RUSTDL_CONVERT_DEADLINE`) and a parse that
/// outlasts it is abandoned (`RUSTDL_PARSE_DEADLINE`, see
/// [`classify_with_parse_deadline`]), #162. See
/// `docs/2026-08-16-global-deadline-does-not-bound-wall.md`.
fn global_budget_after_parse(
    global_timeout_ms: u64,
    parse_elapsed: std::time::Duration,
) -> Option<std::time::Duration> {
    (global_timeout_ms != 0)
        .then(|| std::time::Duration::from_millis(global_timeout_ms).saturating_sub(parse_elapsed))
}

/// The arguments of `rustdl classify` (`top_down` is a no-op and not carried).
struct ClassifyArgs {
    file: PathBuf,
    pair_timeout_ms: u64,
    global_timeout_ms: u64,
    n2_classify: bool,
    saturation_only: bool,
    json: bool,
}

/// The per-pair limit of the top-down classifier for `--pair-timeout-ms`.
fn top_down_pair_limit(pair_timeout_ms: u64) -> Option<std::time::Duration> {
    Some(match pair_timeout_ms {
        0 => owl_dl_reasoner::UNBOUNDED_PAIR_TIMEOUT,
        ms => std::time::Duration::from_millis(ms),
    })
}

/// `rustdl classify`. `after_parse` runs once the file is parsed; `false` means
/// the caller has given up on this run (see [`classify_with_parse_deadline`]),
/// so nothing is classified or printed.
fn run_classify(args: &ClassifyArgs, after_parse: impl FnOnce() -> bool) -> Result<()> {
    let ClassifyArgs {
        file,
        pair_timeout_ms,
        global_timeout_ms,
        n2_classify,
        saturation_only,
        json,
    } = args;
    let (pair_timeout_ms, global_timeout_ms) = (*pair_timeout_ms, *global_timeout_ms);
    // Opt-in phase timing (`RUSTDL_TIMING=1`): separate parse (horned-owl
    // read) from classify (convert/preprocess + reasoning), so the wall can
    // be compared apples-to-apples with reasoners whose reported time
    // excludes parsing (e.g. Konclude's `reason_ms`). Default output
    // unchanged.
    let timing = std::env::var_os("RUSTDL_TIMING").is_some();
    let t_parse = std::time::Instant::now();
    let onto = parse_ofn(file)?;
    if !after_parse() {
        return Ok(());
    }
    let parse_ms = t_parse.elapsed().as_secs_f64() * 1000.0;
    // 0 = unbounded; any positive value bounds each pair / the whole run.
    let timeout = (pair_timeout_ms != 0).then(|| std::time::Duration::from_millis(pair_timeout_ms));
    let global_budget = global_budget_after_parse(global_timeout_ms, t_parse.elapsed());
    let t_classify = std::time::Instant::now();
    let h = if *saturation_only {
        classify_saturation_only_with_budget(&onto, global_budget)
            .context("classify_saturation_only")?
    } else if *n2_classify {
        // Legacy n² path honors only the per-pair budget.
        match timeout {
            Some(t) => classify_n2_with_timeout(&onto, t).context("classify_n2_with_timeout")?,
            None => classify_n2(&onto).context("classify_n2")?,
        }
    } else {
        // Default top-down path. An explicit `--pair-timeout-ms 0` is handed down
        // as such: `None` would keep the sweep's 200 ms per-probe limit.
        classify_with_budget(&onto, top_down_pair_limit(pair_timeout_ms), global_budget)
            .context("classify_with_budget")?
    };
    let classify_ms = t_classify.elapsed().as_secs_f64() * 1000.0;
    // `RUSTDL_UNREAD_ROLES`: the counts below are those of the run that gave the result.
    if let Some(unread) = &h.stats().unread {
        unread.discarded.take_back();
    }
    if timing {
        eprintln!("TIMING parse_ms={parse_ms:.1} classify_ms={classify_ms:.1}");
    }
    // Read the conversion's dropped-axiom tally off the result rather
    // than calling `dropped_block`, which re-runs `convert_ontology`.
    // That second conversion is invisible when reasoning dominates and
    // ruinous when it does not: `ore_ont_868` spends 42 s of a 92 s
    // classify in conversion, so paying it twice was ~46% of the wall.
    let dropped = h.stats().dropped.by_kind().clone();
    if *json {
        warn_rdf_json(&dropped);
    }
    if *json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json_out::build_classify_json(&h, dropped))?
        );
        warn_classify_incomplete(&h.stats(), pair_timeout_ms, global_timeout_ms);
        warn_if_hierarchy_blind(&h.stats());
        warn_if_abox_blind(h.stats().wedge_abox_blind);
        warn_if_tbox_individuals_unseeded(h.stats().tbox_individuals_unseeded_count);
        warn_if_unread_undecided(&h.stats());
        warn_if_models_unchecked();
        warn_if_clauses_refused(h.stats().wedge_clauses_refused, "RUSTDL_HYPERTABLEAU=0");
        warn_if_clauses_deferred(h.stats().wedge_clauses_deferred);
        warn_if_complex_disjoint_unverified(h.stats().complex_disjoint_unverified, "classify");
        warn_if_string_check_incomplete(h.stats().string_check_incomplete, "classify");
        note_trusted_wedge_consistency("classify", h.stats().relies_on_trusted_consistency);
        note_saturation_only("classify", *saturation_only && !h.completeness_guaranteed());
        note_universal_role(classify_universal_role(&h));
        note_data_case_split(classify_data_case_split(&h));
        note_nonsimple_out_of_profile(h.stats().nonsimple_out_of_profile);
        exit_if_no_verdict(h.stats().no_verdict_pairs > 0);
        return Ok(());
    }
    print_classification(&h);
    note_trusted_wedge_consistency("classify", h.stats().relies_on_trusted_consistency);
    // On the pure-EL fragment the closure is the full answer (`completeness_guaranteed`).
    note_saturation_only("classify", *saturation_only && !h.completeness_guaranteed());
    warn_classify_incomplete(&h.stats(), pair_timeout_ms, global_timeout_ms);
    warn_if_hierarchy_blind(&h.stats());
    warn_if_abox_blind(h.stats().wedge_abox_blind);
    warn_if_tbox_individuals_unseeded(h.stats().tbox_individuals_unseeded_count);
    warn_if_unread_undecided(&h.stats());
    warn_if_models_unchecked();
    warn_if_clauses_refused(h.stats().wedge_clauses_refused, "RUSTDL_HYPERTABLEAU=0");
    warn_if_clauses_deferred(h.stats().wedge_clauses_deferred);
    warn_if_complex_disjoint_unverified(h.stats().complex_disjoint_unverified, "classify");
    warn_if_string_check_incomplete(h.stats().string_check_incomplete, "classify");
    warn_if_dropped(&dropped);
    note_universal_role(classify_universal_role(&h));
    note_data_case_split(classify_data_case_split(&h));
    note_nonsimple_out_of_profile(h.stats().nonsimple_out_of_profile);
    exit_if_no_verdict(h.stats().no_verdict_pairs > 0);
    Ok(())
}

/// `RUSTDL_UNREAD_ROLES`: what the result rests on that the run did not prove.
fn warn_if_unread_undecided(stats: &owl_dl_reasoner::ClassificationStats) {
    let undecided = stats.unread_fillers_undecided;
    if undecided > 0 {
        let left_out = stats.unread.as_ref().map_or(0, |u| u.left_out);
        eprintln!(
            "\n⚠  NOT GUARANTEED COMPLETE: RUSTDL_UNREAD_ROLES=1 left out {left_out} axiom(s) \
             that matter only if a class they refer to is empty, and for {undecided} such \
             class(es) it is not proved that they are not. Every reported subsumption holds; \
             some may be missing. RUSTDL_UNREAD_ROLES=0 uses all axioms."
        );
    }
}

/// #543's flag on a classification, masked by a proved inconsistency (as
/// `classify --json` reports it).
fn classify_universal_role(h: &Classification) -> bool {
    let stats = h.stats();
    stats.universal_role_ordinary && !stats.inconsistent
}

/// #589's flag on a classification, masked by a proved inconsistency (as
/// `classify --json` reports it).
fn classify_data_case_split(h: &Classification) -> bool {
    let stats = h.stats();
    stats.data_case_split_risk && !stats.inconsistent
}

/// Stack for the classify worker thread, which parses: sized from the input like the
/// command's own thread (#699, `owl_dl_core::nesting::parse_stack_bytes`), since the readers
/// recurse once per nesting level. At least 64 MiB; reserved, not committed.
fn classify_worker_stack(file: &Path) -> usize {
    let len = std::fs::metadata(file).map_or(0, |m| m.len());
    owl_dl_core::nesting::parse_stack_bytes(len)
}

/// `rustdl classify` with the parse held to the global deadline
/// (`RUSTDL_PARSE_DEADLINE`, hard mode, #162).
///
/// horned-owl's reader cannot be interrupted, and the parsed ontology (`Rc`
/// based) cannot cross threads, so the WHOLE command runs on a worker thread.
/// It reports when the parse is done and then waits for a go-ahead; this thread
/// waits for that report at most until the deadline. In time: go-ahead, and the
/// worker classifies under the rest of the budget exactly as `run_classify`
/// would on this thread (conversion and preparation are held to the deadline by
/// hard mode). Too late: the worker is never told to go on, this thread prints
/// the empty, fully flagged answer and exits the process, which ends the parse.
/// The go-ahead handshake means the two answers can never both be printed.
fn classify_with_parse_deadline(args: ClassifyArgs) -> Result<()> {
    use std::sync::mpsc::{RecvTimeoutError, channel};
    let start = std::time::Instant::now();
    let budget = std::time::Duration::from_millis(args.global_timeout_ms);
    let (json, global_timeout_ms) = (args.json, args.global_timeout_ms);
    let (parsed_tx, parsed_rx) = channel::<()>();
    let (go_tx, go_rx) = channel::<()>();
    let worker = std::thread::Builder::new()
        .name("rustdl-classify".into())
        .stack_size(classify_worker_stack(&args.file))
        .spawn(move || {
            run_classify(&args, move || {
                parsed_tx.send(()).is_ok() && go_rx.recv().is_ok()
            })
        })
        .context("spawning the classify thread")?;
    match parsed_rx.recv_timeout(budget.saturating_sub(start.elapsed())) {
        Ok(()) => {
            // The worker blocks on this; it cannot fail while the worker waits.
            let _ = go_tx.send(());
        }
        // The worker returned before reporting a parse: a parse error, which
        // `join` below hands back.
        Err(RecvTimeoutError::Disconnected) => {}
        Err(RecvTimeoutError::Timeout) => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json_out::parse_timed_out_classify_json())?
                );
            }
            eprintln!(
                "\n⚠  INCOMPLETE: the {global_timeout_ms} ms global budget ran out while \
                 parsing (RUSTDL_HARD_GLOBAL_DEADLINE=1), so nothing was classified. \
                 RUSTDL_PARSE_DEADLINE=0 waits for the parse instead."
            );
            std::io::stdout().flush()?;
            std::process::exit(0);
        }
    }
    match worker.join() {
        Ok(result) => result,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// #388 / #583: some individual's direct types hold a pair whose subsumption was left
/// undecided. Says what may decide it: that the check did not run, or the remedies for
/// the cut causes. `depth_capped` says at least one check hit the decision-depth limit;
/// other checks may have been cut otherwise, so a deadline or node-cap remedy is still
/// named. Nothing is advised after a likely-bug `NoVerdict` (#449's note follows) or when
/// the checks already ran deadline-free.
fn warn_direct_types_unverified(depth_capped: bool, saturation_only: bool, no_verdict: bool) {
    let deadline_free = std::env::var("RUSTDL_REALIZE_PAIR_TIMEOUT_MS").is_ok_and(|v| v == "0");
    let budget = "For a deadline or node-cap cut, a larger RUSTDL_REALIZE_PAIR_TIMEOUT_MS or \
                  RUSTDL_MAX_NODES may decide it.";
    let remedy = if saturation_only {
        " --saturation-only runs no check; plain realize checks such pairs.".to_owned()
    } else if !owl_dl_reasoner::realize_verify_direct_enabled() {
        " The check is off (RUSTDL_REALIZE_VERIFY_DIRECT=0); without that setting it runs."
            .to_owned()
    } else if no_verdict || deadline_free {
        String::new()
    } else if depth_capped {
        format!(
            " At least one check hit the tableau's decision-depth limit, where a larger \
             budget does not help; RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0 (no deadline, a far \
             larger depth limit) may decide it, but can take much longer. {budget}"
        )
    } else {
        format!(" {budget}")
    };
    eprintln!(
        "warning: realize: some individual has two direct types whose subsumption was left \
         undecided, so a listed direct type may be a superclass of another; every listed type \
         is a genuine type.{remedy}"
    );
}

/// #594: a source-only justification of `sub ⊑ sup` next to a step proof a source-only
/// consumer cannot show (the same search `justify` runs, under `prove`'s query node
/// cap). A failure, give-up or empty result leaves the proof as it is, with a note: it
/// never changes the proof, `incomplete` or the exit code.
fn add_source_fallback(
    prove_json: &mut json_out::ProveJson,
    onto: &SetOntology<RcStr>,
    sub: &str,
    sup: &str,
    pm: &PrefixMapping,
) {
    let q = owl_dl_reasoner::justify::Entailment::SubClassOf {
        sub: sub.to_owned(),
        sup: sup.to_owned(),
    };
    match owl_dl_reasoner::justify::find_one_justification_reporting(onto, &q) {
        Ok(o) if o.status == Verdict::Entailed && !o.justifications.is_empty() => {
            let j = &o.justifications[0];
            prove_json.justification_fallback = Some(json_out::justification_doc(&j.axioms, pm));
            prove_json.justification_minimal = Some(j.minimal_guaranteed && !o.incomplete);
        }
        Ok(o) if o.status == Verdict::NotEntailed => eprintln!(
            "note: --source-fallback: the justification search refuted the entailment the \
             step proof shows; this is likely a reasoner bug, please report the input. The \
             step proof is shown as it is."
        ),
        Ok(_) => eprintln!(
            "note: --source-fallback: no source-only justification was found (the search \
             gave up or found none); the step proof is shown as it is."
        ),
        Err(e) => eprintln!(
            "note: --source-fallback: the justification search failed ({e:#}); the step \
             proof is shown as it is."
        ),
    }
}

/// #214: say why completeness is not guaranteed when nothing was cut.
fn warn_if_hierarchy_blind(stats: &owl_dl_reasoner::ClassificationStats) {
    if stats.wedge_hierarchy_blind {
        let timing = if stats.recovered_wedge_timeouts > 0 {
            " The main tableau decided pairs after the wedge ran out of time. The result can vary between runs."
        } else {
            ""
        };
        eprintln!(
            "\n⚠  NOT GUARANTEED COMPLETE: the wedge ran without its role-hierarchy \
             matching (Layer A is off: RUSTDL_CLASSIFY_ROLE_HIERARCHY=0, or the \
             role closure exceeded RUSTDL_CLASSIFY_ROLE_HIERARCHY_MAX_CLOSURE), so \
             entailments that need sub-role, inverse or symmetric reasoning may be \
             missing. Raising the cap trades time for them.{timing}"
        );
    }
}

fn warn_if_abox_blind(blind: bool) {
    if blind {
        eprintln!(
            "\n⚠  NOT GUARANTEED COMPLETE: some classify wedge models touch a nominal \
             while an ABox fact did not apply in them, so a subsumption or an \
             unsatisfiable class that depends on an individual's facts may be missing \
             (#533). RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE=1 decides those classes on the \
             main tableau, at a time cost."
        );
    }
}

/// #896: how many models were trusted because the block check could not judge them
/// (`unvalidatable` in the JSON output). Said only where the check found an invalid model, or
/// a setting stricter than the default asks for more: 22% of the ORE ontologies have such a model,
/// and nearly all of them are right.
fn warn_if_models_unchecked() {
    let v = owl_dl_reasoner::wedge_block_validation();
    // What `RUSTDL_WEDGE_DISTRUST_GAPS=3` dropped and left undecided is reported as cut.
    // The consistency check's models are not dropped by it.
    let unchecked = v.unvalidatable.saturating_sub(v.unvalidatable_dropped);
    let stricter = owl_dl_reasoner::wedge_distrust_stricter_enabled();
    if owl_dl_reasoner::wedge_distrust_invalid_enabled()
        && mention_unchecked_models(unchecked, v.invalid, stricter)
    {
        eprintln!(
            "\n⚠  NOT GUARANTEED COMPLETE: the block check could not judge {unchecked} \
             wedge model(s), which were trusted, so a subsumption or an unsatisfiable \
             class may be missing (#896)."
        );
    }
}

/// #896, for `diagnose` and `report`: the classes and pairs that classify left undecided because
/// their wedge model is wrong. Another cause than the node cap, and more nodes do not help.
fn warn_if_invalid_models_undecided(undecided: usize) {
    if undecided > 0 {
        eprintln!("warning: {}", invalid_models_undecided_text(undecided));
    }
}

pub(crate) fn invalid_models_undecided_text(undecided: usize) -> String {
    format!(
        "{undecided} class(es) or class pair(s) stay undecided: the hypertableau's model of them \
         is wrong, and the main tableau did not decide them within the limit on such retries \
         (#896). They were treated as satisfiable or not subsumed, so unsatisfiable classes may \
         be missing."
    )
}

/// When [`warn_if_models_unchecked`] says it.
fn mention_unchecked_models(unchecked: u64, invalid: u64, stricter: bool) -> bool {
    unchecked > 0 && (invalid > 0 || stricter)
}

fn warn_if_tbox_individuals_unseeded(unseeded: u64) {
    if unseeded > 0 {
        eprintln!(
            "\n⚠  NOT GUARANTEED COMPLETE: classify's probes were not seeded with \
             {unseeded} individual(s) named in TBox nominals, so a subsumption or an \
             unsatisfiable class that follows from what the TBox says about them may be \
             missing (#608). RUSTDL_CLASSIFY_TBOX_INDIVIDUALS=1 seeds them, at a time cost."
        );
    }
}

/// `off_flag` is the setting that decides without the wedge in question:
/// `RUSTDL_HYPERTABLEAU=0` for classify, `RUSTDL_WEDGE_CONSISTENCY=0` for consistency.
fn warn_if_clauses_refused(refused: usize, off_flag: &str) {
    if refused > 0 {
        eprintln!(
            "\n⚠  NOT GUARANTEED COMPLETE: the wedge cannot match the body of {refused} \
             clause(s), so they never fire and entailments that need them may be \
             missing (#353). {off_flag} decides without the wedge, at a time cost."
        );
    }
}

/// #600 review: the classify wedge's clausifier deferred clause encodings (a
/// trigger-less disjointness fallback past its cap, the antecedent DNF cap, …), so
/// its trusted `Sat` can miss what they entail, as with refused clauses.
/// #613: verdicts resting on the clause set without #600's complex-disjointness
/// fallback, because the run with it was cut or skipped.
fn warn_if_complex_disjoint_unverified(unverified: usize, surface: &str) {
    if unverified > 0 {
        eprintln!(
            "\n⚠  NOT GUARANTEED COMPLETE: {surface} answered {unverified} verdict(s) without \
             the complex DisjointClasses / DisjointUnion encodings, because the run with \
             them was cut (#613), so an entailment they cause may be missing (never a false \
             one). A larger RUSTDL_COMPLEX_DISJOINT_VERIFY_MS (default 30000) may decide it."
        );
    }
}

/// #752: `diagnose`'s unsatisfiable-class list is not guaranteed complete (`report` shows the
/// same caveat in its HTML):
/// the classification under it trusts the wedge's `Sat`, which is not validated as a model
/// (#661, #674), or the input is outside the fragment where rustdl's answer is proven
/// complete. Every class listed is unsatisfiable; one not listed may be too. Before #752
/// `diagnose` said nothing, and `report` said "No problems found".
fn warn_if_unsat_list_incomplete(d: &owl_dl_reasoner::Diagnosis, surface: &str) {
    let why = report::unsat_list_reasons(d);
    if why.is_empty() {
        return;
    }
    eprintln!(
        "\n⚠  NOT GUARANTEED COMPLETE: {surface}'s list of unsatisfiable classes may be \
         missing some (#752): {}. Every class listed is unsatisfiable; a class not listed may \
         be unsatisfiable too. `rustdl classify --json` reports the same signals \
         (completeness_guaranteed, trusted_sat_refutations).",
        why.join("; ")
    );
}

/// #722 stage 3b: the string-language check budget cut some products (a datatype clash
/// may be missing; never a false one).
fn warn_if_string_check_incomplete(cut: u64, surface: &str) {
    if cut > 0 {
        eprintln!(
            "\n⚠  NOT GUARANTEED COMPLETE: {surface} cut {cut} string-language check(s) at \
             the RUSTDL_STRING_CHECK_WORK budget (#722), so a datatype clash may be missing \
             (never a false one). A larger RUSTDL_STRING_CHECK_WORK may decide it."
        );
    }
}

fn warn_if_clauses_deferred(deferred: usize) {
    if deferred > 0 {
        eprintln!(
            "\n⚠  NOT GUARANTEED COMPLETE: the wedge's clausifier skipped {deferred} \
             encoding(s) of the input's axioms (deferrals; one axiom can count more than \
             once), so entailments that need them may be missing (#600). \
             RUSTDL_HYPERTABLEAU=0 decides without the wedge, at a time cost."
        );
    }
}

/// #558: a trusted consistency-wedge `Sat` whose clausifier deferred clause encodings
/// is a model of a weaker KB, as with refused clauses. The count is of deferral events
/// (one axiom can count more than once), and 0 is not proof of a full KB.
fn warn_if_consistency_deferred(stats: &owl_dl_reasoner::QueryStats) {
    if stats.relies_on_trusted_consistency && stats.wedge_clauses_deferred > 0 {
        eprintln!(
            "\n⚠  NOT GUARANTEED COMPLETE: the consistency wedge's clausifier skipped {} \
             encoding(s) of the input's axioms (deferrals; one axiom can count more than \
             once), so its model may violate them and a clash they cause may be missed \
             (#558). RUSTDL_WEDGE_CONSISTENCY=0 decides on the main tableau (no deadline).",
            stats.wedge_clauses_deferred
        );
    }
}

/// `warn_if_incomplete` for a classification, with a cut PREPARATION reported as
/// what it is. `classify_prep_timeout` counts the cut as one timed-out "pair" so
/// `incomplete` fires; without this split the warning blamed one class pair for
/// what was the whole saturation or preparation being abandoned (#228 review).
fn warn_classify_incomplete(
    stats: &owl_dl_reasoner::ClassificationStats,
    pair_timeout_ms: u64,
    global_timeout_ms: u64,
) {
    if stats.wedge_refire_cut {
        eprintln!("INCOMPLETE: a wedge probe returned Sat after a parent check or replay was cut.");
    }
    if stats.saturation_inverse_late {
        let flag = if owl_dl_reasoner::sat_union_enabled() {
            "RUSTDL_SAT_UNION"
        } else {
            "RUSTDL_SAT_INVERSE"
        };
        eprintln!("INCOMPLETE: {flag} was cut by the time limit.");
    }
    let prep_cut = usize::from(stats.prep_timed_out);
    if stats.conversion_timed_out {
        eprintln!(
            "\n⚠  INCOMPLETE: the {global_timeout_ms} ms global budget ran out during \
             conversion (RUSTDL_HARD_GLOBAL_DEADLINE=1), so only part of the ontology was \
             read. Axioms past the cut were neither reasoned over nor listed as dropped, \
             and consistency was not checked."
        );
    } else if stats.prep_timed_out {
        eprintln!(
            "\n⚠  INCOMPLETE: the {global_timeout_ms} ms global budget ran out during \
             preparation, so only a partial saturation closure is reported (it may be \
             empty) and consistency was not checked."
        );
    }
    // #462: probes with no deadline that ended in `NoVerdict` are timed-out pairs too,
    // but no budget cut them: they get their own line (and #449's note at exit).
    if stats.no_verdict_pairs > 0 {
        eprintln!(
            "\n⚠  INCOMPLETE: {} probe(s) with no deadline ended without a verdict \
             (NoVerdict) and were left undecided ('satisfiable' / 'not subsumed').",
            stats.no_verdict_pairs
        );
    }
    warn_if_incomplete(
        stats
            .timed_out_pairs
            .saturating_sub(prep_cut)
            .saturating_sub(stats.no_verdict_pairs),
        stats.stall_tail_skips + stats.diverged_tail_skips,
        stats.depth_capped_pairs,
        stats.wedge_invalid_refused,
        pair_timeout_ms,
        global_timeout_ms,
    );
    // #448: the closure can turn some of those 'not subsumed' pairs back into
    // subsumptions that recorded ones imply; say so rather than leave the line above
    // claiming every cut pair reads 'not subsumed'.
    if stats.timed_out_pairs > 0 && stats.matrix_closure_added_pairs > 0 {
        eprintln!(
            "   The transitive closure then added {} pair(s) implied by recorded \
             subsumptions (#448); cut pairs among them now read 'subsumed'.",
            stats.matrix_closure_added_pairs
        );
    }
}

fn warn_if_incomplete(
    timed_out_pairs: usize,
    tail_bound_skips: usize,
    depth_capped: usize,
    refused: usize,
    pair_timeout_ms: u64,
    global_timeout_ms: u64,
) {
    if timed_out_pairs == 0 {
        return;
    }
    // #139: pairs skipped by a tail bound (`RUSTDL_BOUND_STALL_TAIL` /
    // `RUSTDL_BOUND_DIVERGED_TAIL`) are counted in `timed_out_pairs` so the
    // INCOMPLETE signal fires, but they did NOT hit a timeout — they were
    // policy-skipped after the wedge stalled. Two consequences for this message:
    // the "hit the N ms timeout" wording would be false for them, and the
    // "re-run with --pair-timeout-ms 0" advice would be WRONG — the wedge can
    // stall on depth-schedule exhaustion with no deadline at all, so an
    // unbounded re-run with the flag still set skips the same pairs and the
    // caption would claim they "hit the 0 ms timeout".
    // #288: probes cut by the tableau's decision-depth limit did not hit a
    // timeout either, and no larger per-pair budget recovers them. They are
    // reported on their own line; with none, the output is unchanged.
    let timed_out = timed_out_pairs
        .saturating_sub(tail_bound_skips)
        .saturating_sub(depth_capped)
        .saturating_sub(refused);
    let bound = match (pair_timeout_ms, global_timeout_ms) {
        (0, 0) => "node cap or another internal limit".to_string(),
        (p, 0) => format!("{p} ms per-pair timeout"),
        (0, g) => format!("{g} ms global timeout"),
        (p, g) => format!("{p} ms per-pair / {g} ms global timeout"),
    };
    match (timed_out, tail_bound_skips) {
        (0, 0) => {}
        (t, 0) => eprintln!(
            "\n⚠  INCOMPLETE: {t} class pair(s) hit the {bound} and were recorded as \
             'not subsumed'."
        ),
        (0, k) => eprintln!(
            "\n⚠  INCOMPLETE: {k} class pair(s) were skipped by a tail bound \
             (RUSTDL_BOUND_STALL_TAIL / RUSTDL_BOUND_DIVERGED_TAIL) after the wedge \
             stalled, and were recorded as 'not subsumed'."
        ),
        (t, k) => eprintln!(
            "\n⚠  INCOMPLETE: {t} class pair(s) hit the {bound}, and {k} more were \
             skipped by a tail bound after the wedge stalled; all were recorded as \
             'not subsumed'."
        ),
    }
    if refused > 0 {
        eprintln!(
            "\n⚠  INCOMPLETE: {refused} class(es) or class pair(s) were not decided again on \
             the main tableau, although the wedge's model of them is not trusted (#896): \
             such retries had used up their time or number. They were recorded as \
             'satisfiable' or 'not subsumed'."
        );
    }
    if depth_capped > 0 {
        let lead = if timed_out == 0 && tail_bound_skips == 0 {
            "\n⚠  INCOMPLETE:"
        } else {
            "  "
        };
        eprintln!(
            "{lead} {depth_capped} probe(s) hit the tableau's search-depth limit ({} decision \
             levels) and were left undecided. A larger --pair-timeout-ms does not recover \
             these; the unbounded search has a far larger limit, but it may not terminate.",
            owl_dl_reasoner::MAX_SEARCH_DEPTH
        );
    }
    if refused > 0 && refused == timed_out_pairs {
        // No time limit of the caller's cut anything.
        eprintln!(
            "   The classification is SOUND (no false subsumptions) but may be missing real ones."
        );
    } else if tail_bound_skips == 0 && pair_timeout_ms == 0 && global_timeout_ms == 0 {
        eprintln!(
            "   The classification is SOUND (no false subsumptions) but may be missing real \
             ones. No pair or global timeout was set, so removing timeouts will not recover \
             them."
        );
    } else if tail_bound_skips == 0 && timed_out == 0 {
        // Every cut is a depth-limit cut (#288): the unbounded run is not promised
        // to complete, as the line above says.
        eprintln!(
            "   The classification is SOUND (no false subsumptions) but may be missing real \
             ones. Re-run with `--pair-timeout-ms 0 --global-timeout-ms 0` for the unbounded \
             result."
        );
    } else if tail_bound_skips == 0 {
        eprintln!(
            "   The classification is SOUND (no false subsumptions) but may be missing real \
             ones. Re-run with `--pair-timeout-ms 0 --global-timeout-ms 0` to remove both time \
             limits."
        );
    } else {
        eprintln!(
            "   The classification is SOUND (no false subsumptions) but may be missing real \
             ones. To remove the limits, re-run with `--pair-timeout-ms 0 \
             --global-timeout-ms 0` AND the tail bounds disabled \
             (RUSTDL_BOUND_STALL_TAIL=0 RUSTDL_BOUND_DIVERGED_TAIL=0) — an unbounded run \
             with a tail bound still set skips the same pairs."
        );
    }
    if refused > 0 {
        eprintln!(
            "   The limits on those retries hold without any timeout too. \
             RUSTDL_WEDGE_DISTRUST_INVALID=0 makes none and trusts the models, as before 0.9.0."
        );
    }
}

/// #401: the verdict was reached with the `ABox` seed dropped, on the strength of
/// a trusted wedge `Sat` for consistency. Not a give-up: the answer stands and the
/// exit code is unchanged; this only says what it rests on.
fn note_trusted_consistency(stats: &owl_dl_reasoner::QueryStats) {
    note_trusted_consistency_flag(
        stats.relies_on_trusted_consistency,
        stats.rules_checked_on_model,
    );
    // #613: that consistency is the weaker tier's wedge `Sat` (the full tier was cut).
    warn_if_complex_disjoint_unverified(stats.complex_disjoint_unverified, "the query");
    warn_if_string_check_incomplete(stats.string_check_incomplete, "the query");
}

/// `rules_checked`: the answer is a counter-model on which the SWRL rules were checked, `ABox`
/// and all.
fn note_trusted_consistency_flag(relies: bool, rules_checked: bool) {
    if relies && rules_checked {
        eprintln!(
            "note: answered by a model that the wedge found without the SWRL rules and that \
             satisfies them; the wedge is not proven complete and no main-tableau model was \
             built. RUSTDL_RULES_LAST=0 reasons with the rules from the start instead."
        );
    } else if relies {
        eprintln!(
            "note: answered without the ABox, which cannot affect it here (no nominals); \
             that relies on the KB being consistent, which the wedge found but did not \
             prove (as `rustdl consistent` does). RUSTDL_QUERY_TBOX_ONLY=0 seeds the ABox."
        );
    }
}

/// #392: `consistent`'s verdict is the consistency wedge's `Sat`, which nothing
/// verified. A trust decision, not a give-up: stdout and the exit code are
/// unchanged. #918: with `data_case_split_risk` the main tableau's model proves no more.
fn note_trusted_wedge_sat(trusted: bool, data_case_split_risk: bool) {
    if trusted && data_case_split_risk {
        eprintln!(
            "note: consistent on a model that is not proven: a data range may need reasoning by \
             cases, which neither the consistency wedge nor the main tableau does."
        );
    } else if trusted {
        eprintln!(
            "note: consistent on the consistency wedge's model alone; the wedge is not \
             proven complete and no main-tableau model was built. RUSTDL_WEDGE_CONSISTENCY=0 \
             decides on the main tableau instead, with no deadline; on a hard ontology it may \
             not finish (wine does not, #490)."
        );
    }
}

/// #429: a surface took the ontology as consistent on the consistency wedge's
/// model alone (the #392 fact, reached by classify's pre-check or probe). Not a
/// give-up: stdout and the exit code are unchanged.
fn note_trusted_wedge_consistency(surface: &str, trusted: bool) {
    if trusted {
        eprintln!(
            "note: {surface} took the ontology as consistent on the consistency wedge's \
             model alone, or on a main-tableau model where data values may need reasoning by \
             cases (data_case_split_risk); neither is proven. If that model is wrong the ontology is inconsistent and every class is \
             unsatisfiable (`rustdl consistent` reports the same trust)."
        );
    }
}

/// #539: `--saturation-only` is a sound under-approximation, so its answer must
/// say so: a JSON consumer reads `saturation_only` (realize) or
/// `completeness_guaranteed` / `consistency_undetermined` (classify), and a text
/// consumer reads this note. Callers pass `false` for an answer the closure proves.
fn note_saturation_only(command: &str, show: bool) {
    if show {
        eprintln!(
            "note: {command} --saturation-only answers from the EL saturation closure alone, \
             with no tableau probe. Every positive answer is entailed, but a \"no\", or a \
             type, member or subsumption left out, may be wrong, and an inconsistency the \
             closure does not derive goes undetected (an inconsistent ontology entails \
             everything). Run without --saturation-only for the full answer."
        );
    }
}

/// #369: a positive answer whose KB consistency stayed undetermined. Not a
/// give-up: stdout and the exit code are unchanged.
/// #732/#739: a property surface's own give-up (`property-hierarchy`, `disjoint`'s
/// property half, `realize --properties`), which has its own budget and exits 0. With an
/// unbounded budget (`_MS=0`) the give-up is a stall, not the budget (Fable's #740
/// review, F2).
fn warn_property_consistency_undetermined(command: &str, undetermined: bool) {
    if !undetermined {
        return;
    }
    if owl_dl_reasoner::property_consistency_ms() == 0 {
        eprintln!(
            "warning: {command}: the ontology's consistency decision stopped without a \
             verdict (an internal limit, not the budget: RUSTDL_PROPERTY_CONSISTENCY_MS=0 is \
             unbounded), so this answer may be that of an inconsistent ontology, where \
             every property pair is entailed. `rustdl consistent` decides it directly, but \
             can take much longer."
        );
    } else {
        eprintln!(
            "warning: {command}: the ontology's consistency could not be decided within \
             RUSTDL_PROPERTY_CONSISTENCY_MS (or its old name \
             RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS; default 2000 ms, 0 is unbounded), so \
             this answer may be that of an inconsistent ontology, where every property \
             pair is entailed. `rustdl consistent` decides it directly, but can take much \
             longer."
        );
    }
}

fn warn_consistency_undetermined(command: &str, undetermined: bool) {
    if undetermined {
        eprintln!(
            "warning: {command}: the KB's consistency could not be determined (the \
             consistency wedge or the bounded main-tableau check stalled or was cut), so \
             this answer may be wrong or vacuous: an inconsistent KB entails everything. \
             `rustdl consistent` decides it directly, but can take much longer (on a KB \
             with no individual it runs the main tableau with no deadline). On a KB with \
             individuals, RUSTDL_QUERY_LAZY_CONSISTENCY_TAIL=1 also runs a bounded \
             main-tableau check. If that check's own probe stalled, the NoVerdict note \
             follows and the command exits 3 (#493)."
        );
    }
}

/// A `sat` / `subclass` probe tripped the live-node cap: there is no verdict.
/// Print `unknown`, explain on stderr and exit 3, the convention `consistent`
/// uses for a give-up (#363 A2).
fn exit_unknown_node_cap() -> ! {
    println!("unknown");
    eprintln!(
        "warning: the tableau probe hit the live-node cap and reached no verdict. \
         Raise RUSTDL_QUERY_MAX_NODES (default 500000; 0 disables the cap) for more room."
    );
    exit_undecided();
}

/// #497: what bounds a consistency give-up, by route. With the consistency wedge (an
/// ontology with individuals) the main-tableau fall-through has
/// `RUSTDL_CONSISTENCY_FALLBACK_MS`; with no individual, or with
/// `RUSTDL_WEDGE_CONSISTENCY=0`, the main tableau runs with no deadline and gives up only
/// on its node cap (or on the tableau's internal limit, `NoVerdict`: a stalled saturation
/// or the depth cap, with the #449 note). The node cap applies on either route. The stats
/// cannot tell the route apart, so the advice names both. `node_cap` is the cap that
/// applied: `RUSTDL_MAX_NODES` for `consistent`; for a single query
/// `RUSTDL_QUERY_MAX_NODES`, unless `RUSTDL_MAX_NODES` is set explicitly (it wins).
fn consistency_budget_advice(node_cap: &str) -> String {
    format!(
        "With the consistency wedge (an ontology with individuals), raise \
         RUSTDL_CONSISTENCY_FALLBACK_MS (default 10000) or, for ontologies that count data \
         values, RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS (default 1000). With no \
         individual, or with RUSTDL_WEDGE_CONSISTENCY=0, the main tableau has no deadline. On \
         either route the main tableau also gives up on its node cap: raise {node_cap}."
    )
}

/// #427: a query that IS the consistency check (`sat owl:Thing`,
/// `subclass owl:Thing owl:Nothing`) gave up: print `unknown` and exit 3, naming
/// the consistency budgets as `consistent` does.
fn exit_unknown_consistency_gave_up() -> ! {
    println!("unknown");
    eprintln!(
        "warning: this query is the consistency check, and no inconsistency was found \
         within budget; that is not a verdict. {}",
        consistency_budget_advice("RUSTDL_QUERY_MAX_NODES (or RUSTDL_MAX_NODES, if set)")
    );
    exit_undecided();
}

/// #510: the advice for a probe cut by the tableau's decision-depth limit (directly or
/// through early abandon). A larger budget does not help there: the bounded probe
/// searches to the same depth whatever its deadline or node cap.
const DEPTH_CUT_ADVICE: &str = "A longer RUSTDL_REALIZE_PAIR_TIMEOUT_MS or a larger node \
     cap does not help with that; RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0 runs the deadline-free \
     probe, which searches much deeper (with no time limit).";

/// #510 (C): what to add to a deadline or node-cap cut whose probe had hit the
/// decision-depth limit before the budget ran out (`InstanceFlags::depth_cap_hit`).
/// Both remedies may help there, so neither is ruled out.
const DEPTH_HIT_ADVICE: &str = "It had hit the tableau's decision-depth limit before that, \
     so RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0 (the deadline-free probe, which searches much \
     deeper, with no time limit) may help as well as a larger budget.";

/// An `instance` probe was cut: print `unknown` and exit 3, as for
/// [`exit_unknown_node_cap`] (#363 A2). #510: the message names the limit that fired,
/// since only a deadline or node-cap cut is recovered by a larger budget. #510 (C):
/// `depth_cap_hit` adds that the probe had hit the depth limit before its budget cut it.
/// #510 (2b): after a depth cut or a hit, the query retried on the deep path
/// (`depth_fallback`); a cut retry is a budget cut, which its own budget or the node cap
/// can recover. The three are exclusive in this order: a cut retry, a depth cut, a hit.
fn exit_unknown_probe_cut(
    depth_capped: bool,
    depth_cap_hit: bool,
    depth_fallback: owl_dl_reasoner::InstanceDepthFallback,
) -> ! {
    println!("unknown");
    if depth_fallback == owl_dl_reasoner::InstanceDepthFallback::Cut {
        eprintln!(
            "warning: the instance probe hit the tableau's decision-depth limit, and its \
             deeper retry was cut by its budget or the node cap, reaching no verdict. Raise \
             RUSTDL_INSTANCE_DEPTH_FALLBACK_MS (default {} ms; 0 turns the retry off) or \
             RUSTDL_QUERY_MAX_NODES (RUSTDL_MAX_NODES, if set, wins); \
             RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0 runs the deep probe with no time limit.",
            owl_dl_reasoner::INSTANCE_DEPTH_FALLBACK_DEFAULT_MS
        );
    } else if depth_capped {
        eprintln!(
            "warning: the instance probe hit the tableau's decision-depth limit and \
             reached no verdict. {DEPTH_CUT_ADVICE}"
        );
    } else {
        let hit = if depth_cap_hit {
            format!(" {DEPTH_HIT_ADVICE}")
        } else {
            String::new()
        };
        eprintln!(
            "warning: the instance probe was cut (deadline or node cap) and reached no \
             verdict. Raise RUSTDL_REALIZE_PAIR_TIMEOUT_MS (default 750; 0 = unbounded), \
             RUSTDL_MAX_NODES, or with no probe deadline RUSTDL_QUERY_MAX_NODES.{hit}"
        );
    }
    exit_undecided();
}

/// A list-valued answer (`instances`, `realize`) had at least one probe cut, so
/// members may be missing. The members printed are sound (#363 A2).
/// `node_cap_var`: the variable that governs the node cap on this command —
/// `RUSTDL_QUERY_MAX_NODES` under [`owl_dl_reasoner::single_query_node_cap`],
/// else `RUSTDL_MAX_NODES`.
/// #510: `depth_capped` is `true` when at least one cut probe hit the decision-depth
/// limit (`InstanceFlags::depth_capped`, `CeInstances::depth_capped`,
/// `Realization::depth_capped`).
/// #510 (C): `depth_cap_hit` is `true` when at least one probe hit that limit before a
/// deadline or the node cap cut it (`InstanceFlags::depth_cap_hit`; `instances` only so
/// far, the other callers pass `false`).
fn warn_probes_cut(what: &str, node_cap_var: &str, depth_capped: bool, depth_cap_hit: bool) {
    let budget = format!(
        "Raise RUSTDL_REALIZE_PAIR_TIMEOUT_MS (default 750; 0 = unbounded) or {node_cap_var}."
    );
    if depth_capped {
        // `realize` classifies under the same deadline, so `=0` unbounds that too.
        let realize_note = if what == "realize" {
            " On realize it also takes the deadline off the classification step, which \
             can then run much longer."
        } else {
            ""
        };
        eprintln!(
            "warning: {what}: at least one instance probe hit the tableau's decision-depth \
             limit, so entries may be missing; those printed are sound. {DEPTH_CUT_ADVICE}\
             {realize_note} For a deadline or node-cap cut: {budget}"
        );
    } else {
        let hit = if depth_cap_hit {
            " At least one of those probes had hit the tableau's decision-depth limit \
             before it was cut, so RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0 (the deadline-free \
             probe, which searches much deeper, with no time limit) may help as well."
        } else {
            ""
        };
        eprintln!(
            "warning: {what}: at least one instance probe was cut (deadline or node cap), \
             so entries may be missing; those printed are sound. {budget}{hit}"
        );
    }
}

/// #389/#390: one stderr line naming the constructs a structural surface ignored.
fn warn_structural_gaps(what: &str, gaps: &[String]) {
    if !gaps.is_empty() {
        eprintln!(
            "warning: {what} is structural; this ontology has constructs it does not reason with, so relations may be missing: {}",
            gaps.join(", ")
        );
    }
}

// Unmapped triples and parser structures are not one-to-one with OWL axioms.
fn warn_rdf_json(dropped: &std::collections::BTreeMap<String, u64>) {
    if dropped.keys().any(|k| k.starts_with("RDF/XML:")) {
        warn_if_dropped(dropped);
    }
}

fn drop_unit(dropped: &std::collections::BTreeMap<String, u64>) -> &'static str {
    if dropped.keys().any(|k| k.starts_with("RDF/XML:")) {
        "item(s)"
    } else {
        "axiom(s)"
    }
}

/// Print a stderr warning if any axioms were dropped during conversion
/// (unsupported constructs — see `owl_dl_reasoner::dropped_axioms`). Those
/// axioms are simply absent from reasoning, so the result is a sound
/// under-approximation: nothing false is reported, but something may be
/// missing.
///
/// Called from every command that ANSWERS an entailment question. It used to
/// be called from three (`consistent`, `classify`, `realize`) out of 27, which
/// is how issue #72 could happen: `instances-expr` on an ontology whose only
/// two axioms were dropped printed NOTHING — no answer and no warning — while
/// `classify` on the same file reported the drop. `CLAUDE.md`'s own rule is
/// that a sound under-approximation the caller cannot detect is the defect.
///
/// Pure diagnostics (`tbox-stats`, `clause-stats`, `locality-stats`,
/// `residual-*`, `hyper-*`) are deliberately NOT included: they report on the
/// conversion itself rather than answering a question about the ontology, and
/// `dropped_block` costs one extra `convert_ontology` per call.
///
/// Goes to stderr, so it is emitted on the `--json` paths too: stdout stays a
/// single JSON object, and for the commands whose JSON carries no `dropped`
/// block this is the only signal available.
fn warn_if_dropped(dropped: &std::collections::BTreeMap<String, u64>) {
    let total: u64 = dropped.values().sum();
    if total == 0 {
        return;
    }
    let kinds: Vec<String> = dropped
        .iter()
        .map(|(kind, count)| format!("{kind} ×{count}"))
        .collect();
    let unit = drop_unit(dropped);
    eprintln!(
        "warning: {total} {unit} not understood and dropped ({}); results are a sound \
         under-approximation",
        kinds.join(", ")
    );
}

/// #619: [`warn_if_dropped`] for the explanation surfaces (`justify`, `prove`,
/// `repair`, `diagnose`, `report`), where "a sound under-approximation" is false: a
/// repair found over the weaker ontology may not break the entailment in the full one.
/// `consequence` says what the drop can cost on that surface.
fn warn_if_dropped_explaining(
    dropped: &std::collections::BTreeMap<String, u64>,
    consequence: &str,
) {
    let total: u64 = dropped.values().sum();
    if total == 0 {
        return;
    }
    let kinds: Vec<String> = dropped
        .iter()
        .map(|(kind, count)| format!("{kind} ×{count}"))
        .collect();
    let unit = drop_unit(dropped);
    eprintln!(
        "warning: {total} {unit} not understood and dropped ({}); the explanation is computed \
         over a weaker ontology, so {consequence}",
        kinds.join(", ")
    );
}

/// #619: the qualifier diagnose adds to a claim that holds over the converted ontology
/// only ("consistent", "coherent").
fn over_converted(dropped: &std::collections::BTreeMap<String, u64>) -> &'static str {
    if dropped.values().sum::<u64>() > 0 {
        " (over the converted ontology: axioms were dropped, see the warning)"
    } else {
        ""
    }
}

/// #619: what a drop can cost each explanation surface.
const DROPPED_JUSTIFY: &str = "a justification that needs a dropped axiom is missing, and \
     \"not entailed\" may be wrong.";
const DROPPED_PROVE: &str = "a proof that needs a dropped axiom is missing, and \"not entailed\" \
     may be wrong.";
const DROPPED_REPAIR: &str = "a repair may not break the entailment in the full ontology (a \
     dropped axiom can also support it) and may not be minimal, and \"not entailed\" may be wrong.";
const DROPPED_DIAGNOSE: &str = "an unsatisfiable class or an inconsistency that needs a dropped \
     axiom goes undetected, a class shown as a root may derive from another root through a \
     dropped axiom (and the reverse), and a repair may not break it in the full ontology.";

/// #543: the ontology uses a universal role where its semantics could change the
/// answer, and rustdl reads it as an ordinary property (see
/// `owl_dl_core::top_bottom_roles::universal_role_ordinary`). Beside every
/// `warn_if_dropped`: the same kind of declared under-approximation. Not a give-up,
/// so stdout and the exit code are unchanged.
fn note_universal_role(flagged: bool) {
    if flagged {
        eprintln!(
            "note: owl:topObjectProperty or owl:topDataProperty is used here as the universal \
             role, which rustdl treats as an ordinary property. Positive answers are sound; a negative answer \
             or a missing entailment may be wrong."
        );
    }
}

/// #589: the stderr note beside `data_case_split_risk`, on the same arms as
/// [`note_universal_role`].
fn note_data_case_split(flagged: bool) {
    if flagged {
        eprintln!(
            "note: a data range here may need reasoning by cases (a range that is not a \
             single value meets another of its datatype), which rustdl does not do. Positive \
             answers are sound; a negative answer or a missing entailment may be wrong (#589)."
        );
    }
}

/// #692: the stderr note beside `nonsimple_out_of_profile`: `n` source axioms restrict a
/// non-simple property outside OWL 2 DL. rustdl reasons with them, but the saturator does
/// not merge on such a functional property (and `RUSTDL_NONSIMPLE_DROP=1` drops them), so
/// an entailment may be missing. Not a give-up: stdout and the exit code are unchanged.
fn note_nonsimple_out_of_profile(n: usize) {
    if n > 0 {
        eprintln!(
            "note: {n} axiom(s) restrict a non-simple (transitive or chain-derived) property \
             outside OWL 2 DL. Positive answers are sound; a negative answer or a missing \
             entailment may be wrong (#692)."
        );
    }
}

/// #540: run an expression query whose result names the probed conversion's drops
/// (the input's and the query expression's), which the caller warns from. When the
/// query errors there is no result, so warn from the input's own drops instead (the
/// warning the command printed before #540), then propagate the error.
fn expr_query<T>(
    onto: &SetOntology<RcStr>,
    query: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    query().inspect_err(|_| warn_if_dropped(&json_out::dropped_block(onto)))
}

/// One justification for `q` (laconic or regular), with the give-up signal (#396).
fn find_one_justification_outcome(
    onto: &SetOntology<RcStr>,
    q: &Entailment,
    laconic: bool,
) -> Result<JustifyOutcome<RcStr>> {
    Ok(if laconic {
        owl_dl_reasoner::find_laconic_justification_reporting(onto, q)
            .context("find_laconic_justification")?
    } else {
        owl_dl_reasoner::justify::find_one_justification_reporting(onto, q)
            .context("find_one_justification")?
    })
}

/// Up to `max` justifications for `q` (laconic or regular), with the give-up
/// signal (#396).
fn find_all_justifications_outcome(
    onto: &SetOntology<RcStr>,
    q: &Entailment,
    max: usize,
    laconic: bool,
) -> Result<JustifyOutcome<RcStr>> {
    Ok(if laconic {
        owl_dl_reasoner::find_all_laconic_justifications_reporting(onto, q, max)
            .context("find_all_laconic_justifications")?
    } else {
        owl_dl_reasoner::justify::find_all_justifications_reporting(onto, q, max)
            .context("find_all_justifications")?
    })
}

/// #396: explain on stderr when a reasoner check under a justification search
/// gave up. Returns `true` iff the TOP-LEVEL check did (the status is unknown),
/// which callers turn into exit 3; a give-up inside the search leaves a sound
/// result, so it only warns.
fn warn_if_justify_gave_up(outcome: &JustifyOutcome<RcStr>) -> bool {
    note_oracle_trusted_wedge(outcome.status, outcome.relies_on_trusted_consistency);
    // #462: a deadline-free probe ended in `NoVerdict`: #449's note, not the node-cap
    // warning, and exit 3 whatever the status.
    if outcome.no_verdict {
        eprintln!("{NO_VERDICT_NOTE}");
        return true;
    }
    if !outcome.probe_dropped.is_empty() {
        note_probe_dropped(&outcome.probe_dropped);
        return outcome.status == Verdict::Unknown;
    }
    if outcome.data_values_undecided {
        eprintln!("{DATA_VALUES_NOTE}");
        return outcome.status == Verdict::Unknown;
    }
    if outcome.status == Verdict::Unknown {
        warn_top_level_gave_up(outcome.depth_capped);
        return true;
    }
    if outcome.incomplete {
        warn_search_gave_up(outcome.depth_capped);
    }
    false
}

/// #917: a data property query stayed open; no larger budget decides it. #918: or a check
/// whether some of the axioms are consistent did, where a larger one can help.
pub(crate) const DATA_VALUES_NOTE: &str = "warning: a reasoner check could not be decided: data values \
     may need reasoning by cases, which rustdl does only in part (where the check is whether \
     axioms are consistent, a larger RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS can help). \
     This is not a non-entailment. A justification that is shown still holds, but it or a \
     repair may not be minimal, and some may be missing.";

/// Beside a repair that leaves such data ranges (`Repair::certain`).
pub(crate) const UNCERTAIN_REPAIR: &str =
    " — not certain: what is left may still entail the query by reasoning over data values";

/// A check stayed open because conversion drops an axiom beside the axioms that ask the
/// query (`JustifyOutcome::probe_dropped`). Not a budget either.
fn note_probe_dropped(dropped: &std::collections::BTreeMap<String, u64>) {
    let kinds: Vec<String> = dropped
        .iter()
        .map(|(kind, count)| format!("{kind} ×{count}"))
        .collect();
    eprintln!(
        "warning: a reasoner check could not use every axiom ({}): beside the axioms that rustdl \
         adds to ask the query, it reads fewer of the ontology's own. The check stayed open, which is not a non-entailment. A justification or repair that is shown still \
         holds, but may not be minimal, and some may be missing.",
        kinds.join(", ")
    );
}

/// #396: the top-level check of a justification or repair search gave up. #510:
/// `depth_capped` when an instance check hit the decision-depth limit
/// (`JustifyOutcome::depth_capped`), where a larger budget does not help.
fn warn_top_level_gave_up(depth_capped: bool) {
    if depth_capped {
        eprintln!(
            "warning: a reasoner check (an instance check) hit the tableau's decision-depth \
             limit before deciding whether the query is entailed — this is not a \
             non-entailment. {DEPTH_CUT_ADVICE}"
        );
    } else {
        eprintln!(
            "warning: a reasoner check gave up (node cap, RUSTDL_MAX_NODES) before deciding \
             whether the query is entailed — this is not a non-entailment. {CHECK_DEADLINE_NOTE}"
        );
    }
}

/// #510: the instance check is the one oracle check with a deadline, so its give-up
/// may be that deadline rather than the node cap.
const CHECK_DEADLINE_NOTE: &str = "An instance check can also give up on its \
     RUSTDL_REALIZE_PAIR_TIMEOUT_MS deadline (default 750; 0 = unbounded).";

/// #429: a justify / repair oracle call answered "not entailed" on the
/// consistency wedge's model alone. Not a give-up: stdout and the exit code are
/// unchanged.
fn note_oracle_trusted_wedge(status: Verdict, trusted: bool) {
    if !trusted {
        return;
    }
    let what = match status {
        Verdict::NotEntailed => "\"not entailed\" rests on it",
        Verdict::Entailed => "every result shown still holds, but its minimality may rest on it",
        Verdict::Unknown => "the give-up aside, a check below the top level rested on it",
    };
    eprintln!(
        "note: a reasoner check answered \"not entailed\" because the consistency wedge \
         found a model, which is not proven complete and no main-tableau run verified; \
         {what}."
    );
}

/// #396: the warning for a give-up inside a justification or repair search. #510:
/// `depth_capped` when an instance check hit the decision-depth limit.
fn warn_search_gave_up(depth_capped: bool) {
    const SHOWN: &str = "every justification shown still entails the query, but may not be \
         minimal, and some justifications or repairs may be missing.";
    if depth_capped {
        eprintln!(
            "warning: a reasoner check gave up during the search; at least one instance \
             check hit the tableau's decision-depth limit: {SHOWN} {DEPTH_CUT_ADVICE} \
             Other give-ups: the node cap (RUSTDL_MAX_NODES)."
        );
    } else {
        eprintln!(
            "warning: a reasoner check gave up during the search (node cap, RUSTDL_MAX_NODES): \
             {SHOWN} {CHECK_DEADLINE_NOTE}"
        );
    }
}

/// Renders every `owl_dl_verify::UnresolvedReason` (or `Violation`) in `it`
/// via `Debug`, then SORTS the result.
///
/// This is the byte-identity fix for `verify-el --json`/text run twice on
/// the same file: several of `owl_dl_verify::UnresolvedReason`'s producers
/// (`expand`/`expand_from_axioms`/`close_chains_and_transitivity` inside
/// `build_model`) walk data derived from `owl_dl_saturation`'s internal hash
/// maps, whose iteration order is not guaranteed stable ACROSS PROCESSES —
/// rustdl shipped exactly this class of bug before (`justify`/`report`,
/// issue #59: `SetOntology` is hash-backed and std seeds `RandomState` per
/// process, so five runs of one binary produced five different reports).
/// `UnresolvedReason` has no derived `Ord` (it is not meant to be a sorted
/// domain type), so the SET is rendered to its `Debug` string first and
/// sorted lexicographically — a canonical order that does not depend on
/// which internal structure happened to discover which reason first.
fn sorted_debug_strings<T: std::fmt::Debug>(it: impl Iterator<Item = T>) -> Vec<String> {
    let mut v: Vec<String> = it.map(|r| format!("{r:?}")).collect();
    v.sort();
    v
}

/// Sorts `verify-el`'s violations by `(axiom_index, note)` — belt-and-braces
/// determinism alongside `sorted_debug_strings`: `verify`'s own check loop
/// already visits `internal.axioms` in a plain `Vec`'s deterministic order
/// (never a hash map), so `violations` should already arrive in ascending
/// `axiom_index` order, but sorting explicitly costs nothing and removes the
/// need to trust that invariant across a future refactor of `verify`.
fn sorted_verify_el_violations(
    violations: &[owl_dl_verify::Violation],
) -> Vec<json_out::VerifyElViolationJson> {
    let mut rows: Vec<(usize, String)> = violations
        .iter()
        .map(|v| (v.axiom_index, v.note.clone()))
        .collect();
    rows.sort();
    rows.into_iter()
        .map(|(axiom_index, note)| json_out::VerifyElViolationJson { axiom_index, note })
        .collect()
}

/// Folds `dropped`-axiom counts (content the CONVERTER, not this checker, refused to represent —
/// see `warn_if_dropped`) into a `verify-el` verdict, mirroring the verifier’s handling of construction gaps.
///
/// Before this existed, `verify-el` could exit **0** `Verified` on an ontology whose reported
/// closure was checked against a strictly weaker TBox/ABox than the one shipped: `HasKey` and
/// other unrepresentable content axioms degrade gracefully at conversion (`CLAUDE.md`'s
/// "Graceful degradation + surfaced drops" entry), so `warn_if_dropped` printed a stderr warning
/// but the exit code — the whole point of which is that a corpus sweep need not parse stdout —
/// still said "no defect found." A `Violated` result is unaffected: it already means a genuine
/// disagreement was found against whatever (possibly weaker) closure was checked, and the
/// dropped-axiom count is folded in as an additional `unresolved` row rather than displacing it,
/// same as the verifier does for build-time reasons.
fn fold_dropped_axioms(
    verdict: owl_dl_verify::Verdict,
    dropped: &std::collections::BTreeMap<String, u64>,
) -> owl_dl_verify::Verdict {
    let count: u64 = dropped.values().sum();
    if count == 0 {
        return verdict;
    }
    fold_unresolved(
        verdict,
        owl_dl_verify::UnresolvedReason::AxiomsDroppedAtConversion { count },
    )
}

/// #543: as [`fold_dropped_axioms`], for a universal role read as an ordinary one.
fn fold_universal_role(verdict: owl_dl_verify::Verdict, flagged: bool) -> owl_dl_verify::Verdict {
    if !flagged {
        return verdict;
    }
    fold_unresolved(
        verdict,
        owl_dl_verify::UnresolvedReason::UniversalRoleReadAsOrdinary,
    )
}

/// #589: as [`fold_universal_role`], for a data range that may need a case split.
fn fold_data_case_split(verdict: owl_dl_verify::Verdict, flagged: bool) -> owl_dl_verify::Verdict {
    if !flagged {
        return verdict;
    }
    fold_unresolved(
        verdict,
        owl_dl_verify::UnresolvedReason::DataKeyNeedsCaseSplit,
    )
}

/// Add `reason` to a verdict: a `Verified` becomes `Unresolved`. A reason the verdict
/// already carries is not added again: since #744 `owl_dl_verify::verify` records the
/// conversion gaps itself, and this fold (fed by the CLI's own conversion) keeps them
/// even if the two conversions ever disagreed.
fn fold_unresolved(
    verdict: owl_dl_verify::Verdict,
    reason: owl_dl_verify::UnresolvedReason,
) -> owl_dl_verify::Verdict {
    use owl_dl_verify::Verdict;
    match verdict {
        Verdict::Verified { domain_size, .. } => Verdict::Unresolved {
            domain_size,
            reasons: vec![reason],
        },
        Verdict::Violated {
            domain_size,
            violations,
            mut unresolved,
        } => {
            if !unresolved.contains(&reason) {
                unresolved.push(reason);
            }
            Verdict::Violated {
                domain_size,
                violations,
                unresolved,
            }
        }
        Verdict::Unresolved {
            domain_size,
            mut reasons,
        } => {
            if !reasons.contains(&reason) {
                reasons.push(reason);
            }
            Verdict::Unresolved {
                domain_size,
                reasons,
            }
        }
    }
}

/// Process exit code for a `verify-el` verdict — distinct per variant so a
/// corpus sweep can bucket outcomes from the exit code alone, without
/// parsing stdout: **0** `Verified`, **2** `Violated`, **3** `Unresolved`.
/// (**1**, for I/O/parse errors, is `anyhow`'s ordinary default and is never
/// produced here — this function only ever sees a verdict that was
/// successfully computed.)
fn verify_el_exit_code(verdict: &owl_dl_verify::Verdict) -> i32 {
    match verdict {
        owl_dl_verify::Verdict::Verified { .. } => 0,
        owl_dl_verify::Verdict::Violated { .. } => 2,
        owl_dl_verify::Verdict::Unresolved { .. } => 3,
    }
}

fn verify_el_verdict_str(verdict: &owl_dl_verify::Verdict) -> &'static str {
    match verdict {
        owl_dl_verify::Verdict::Verified { .. } => "verified",
        owl_dl_verify::Verdict::Violated { .. } => "violated",
        owl_dl_verify::Verdict::Unresolved { .. } => "unresolved",
    }
}

/// Text-mode rendering of a `verify-el` verdict. Sorted via
/// `sorted_debug_strings`/`sorted_verify_el_violations` for the same
/// byte-identity reason `--json` is sorted — see those functions' docs.
fn print_verify_el_text(verdict: &owl_dl_verify::Verdict) {
    use owl_dl_verify::Verdict;
    match verdict {
        Verdict::Verified {
            axioms_checked,
            domain_size,
        } => {
            println!(
                "verified: {axioms_checked} axiom(s) checked over a domain of \
                 {domain_size} element(s)"
            );
        }
        Verdict::Violated {
            domain_size,
            violations,
            unresolved,
        } => {
            println!(
                "violated: {} violation(s) over a domain of {domain_size} element(s) \
                 ({} unresolved)",
                violations.len(),
                unresolved.len()
            );
            for row in sorted_verify_el_violations(violations) {
                println!("  [axiom {}] {}", row.axiom_index, row.note);
            }
            for r in sorted_debug_strings(unresolved.iter()) {
                println!("  unresolved: {r}");
            }
        }
        Verdict::Unresolved {
            domain_size,
            reasons,
        } => {
            println!(
                "unresolved: {} reason(s) over a domain of {domain_size} element(s)",
                reasons.len()
            );
            for r in sorted_debug_strings(reasons.iter()) {
                println!("  {r}");
            }
        }
    }
}

fn write_classification<W: Write>(out: &mut W, h: &Classification) -> std::io::Result<()> {
    let classes = h.classes();
    let stats = h.stats();
    writeln!(out, "# classes: {}", classes.len())?;
    writeln!(
        out,
        "# mode: {}",
        if stats.pure_el_mode {
            "pure EL (saturation-only)"
        } else {
            "hybrid (saturation + tableau)"
        }
    )?;
    writeln!(out, "# fragment: {}", stats.fragment)?;
    writeln!(
        out,
        "# abox_check: {}",
        if !owl_dl_reasoner::abox_check_enabled() {
            "skipped"
        } else if stats.inconsistent {
            "inconsistent"
        } else {
            "unknown"
        }
    )?;
    if stats.consistency_undetermined && !stats.inconsistent {
        writeln!(
            out,
            "# consistency: undetermined (inconsistency pre-check gave up or was skipped)"
        )?;
    }
    writeln!(
        out,
        "# subsumption: saturation={} tableau={}",
        stats.saturation_subsumption_hits, stats.tableau_subsumption_calls
    )?;
    writeln!(
        out,
        "# satisfiability probes: saturation={} wedge_unsat={} wedge_sat={} tableau={}",
        stats.saturation_unsat_hits,
        stats.wedge_unsat_probe_hits,
        stats.wedge_sat_probe_hits,
        stats.tableau_unsat_calls
    )?;
    writeln!(
        out,
        "# label heuristic: pruned={} pass_through={} misses={} prunes_verified={}",
        stats.label_cache_pruned,
        stats.label_cache_pass_through,
        stats.label_cache_misses,
        stats.label_cache_prunes_verified,
    )?;
    if stats.tableau_model_pruned > 0 {
        writeln!(
            out,
            "# main-tableau models in place of invalid ones: pruned={}",
            stats.tableau_model_pruned
        )?;
    }
    if !stats.proven_rows.is_empty() {
        writeln!(
            out,
            "# proven rows: classes={} class_sat={} pruned={}",
            stats.proven_rows.len(),
            stats.proven_row_sat_hits,
            stats.proven_row_pruned,
        )?;
    }
    if let Some(model) = &stats.shared_model {
        writeln!(
            out,
            "# shared model: classes={} class_sat={} pruned={} open_pairs={} proved_empty={} clash_candidates={} \
             wall_ms={}{}",
            model.certified,
            stats.shared_model_sat_hits,
            stats.shared_model_pruned,
            model.open_pairs,
            model.proved_empty,
            model.clash_candidates,
            model.wall_ms,
            model
                .not_used
                .as_ref()
                .map(|why| format!(" (not used: {why})"))
                .unwrap_or_default()
        )?;
    }
    if let Some(unread) = &stats.unread {
        writeln!(
            out,
            "# unread existentials: left_out={} fillers_undecided={} full_run={} scan_ms={}{}",
            unread.left_out,
            stats.unread_fillers_undecided,
            unread.full_run,
            unread.scan_ms,
            unread
                .not_used
                .as_ref()
                .map(|why| format!(" (not used: {why})"))
                .unwrap_or_default()
        )?;
    }
    // Phase line items, in execution order, each MEASURED DIRECTLY. These eight
    // plus `unattributed` sum to the classify wall — no residual absorbs the
    // difference. Before 2026-08-01 `tier_walk` was that residual and every
    // unbudgeted prep second was charged to it (`ore_ont_1028`: 7198 ms reported
    // for an 80 ms tier walk), which falsified a taxonomy of the DNF corpus.
    writeln!(
        out,
        "# wall breakdown ms: saturate={} precheck={} prepare={} label_cache_build={} \
         unsat_probe={} tier_walk={} sweeps={} matrix={} unattributed={}",
        stats.saturate_wall_ms,
        stats.precheck_wall_ms,
        stats.prepare_wall_ms,
        stats.label_cache_build_wall_ms,
        stats.unsat_probe_wall_ms,
        stats.tier_walk_wall_ms,
        stats.sweep_wall_ms,
        stats.matrix_wall_ms,
        stats.unattributed_wall_ms,
    )?;
    // #162: the monotonicity fallback is OBSERVABLE, per the soundness-contract
    // rule that a caller must be able to tell a fallback happened. `true` means a
    // bounded saturation aborted with an EMPTY closure and prep was re-run
    // unbounded rather than returning 0 rows — the dead-zone rescue. Printed only
    // when it fired, like the tail-bound line.
    if stats.prep_empty_retry {
        writeln!(
            out,
            "# prep: bounded saturation aborted EMPTY; re-ran unbounded (#162 monotonicity fallback)"
        )?;
    }
    // NESTED sub-timers of the label-cache / tier-walk phases above — reported on
    // their own line precisely so they are not mistaken for members of that sum.
    writeln!(
        out,
        "# wall breakdown ms (nested): snapshot_cache_build={} snapshot_replay={}",
        stats.snapshot_cache_build_wall_ms, stats.snapshot_replay_wall_ms,
    )?;
    writeln!(
        out,
        "# per-class BackPropRisk: safe={} unsafe={} (Phase 3a recon)",
        stats.per_class_safe_count, stats.per_class_unsafe_count,
    )?;
    let p = &stats.pairs_per_sub;
    if !p.is_empty() {
        let mut counts: Vec<u32> = p.values().copied().collect();
        counts.sort_unstable();
        let n = counts.len();
        let total: u64 = counts.iter().map(|&c| u64::from(c)).sum();
        let median = counts[n / 2];
        let p90 = counts[(n * 90) / 100];
        let p99 = counts[((n * 99) / 100).min(n - 1)];
        let max = counts[n - 1];
        writeln!(
            out,
            "# pairs-per-sub: n_subs={n} total={total} median={median} p90={p90} p99={p99} max={max}"
        )?;
        let h = &stats.wedge_cost_histogram_ms;
        writeln!(
            out,
            "# wedge-cost-histogram ms (0|1|2-4|5-9|10-19|20-49|50-99|100-999|≥1000):"
        )?;
        writeln!(
            out,
            "#   {} | {} | {} | {} | {} | {} | {} | {} | {}",
            h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], h[8]
        )?;
    }
    if stats.timed_out_pairs > 0 {
        writeln!(
            out,
            "# timed-out pairs: {} (defaulted to not-subsumed)",
            stats.timed_out_pairs
        )?;
    }
    if stats.matrix_closure_runs > 0 {
        writeln!(
            out,
            "# matrix closure: {} pair(s) added, implied by recorded subsumptions (sound; #448); \
             {} us over {} pass(es)",
            stats.matrix_closure_added_pairs, stats.matrix_closure_us, stats.matrix_closure_runs
        )?;
    }
    if stats.wedge_hierarchy_blind {
        writeln!(
            out,
            "# wedge ran without the role hierarchy (Layer A off): completeness not guaranteed"
        )?;
    }
    if stats.wedge_abox_blind {
        writeln!(
            out,
            "# wedge models blind to ABox facts: {}: completeness not guaranteed",
            stats.wedge_abox_blind_models
        )?;
    }
    if stats.tbox_individuals_unseeded {
        writeln!(
            out,
            "# TBox-only individuals not seeded in classify's probes: {}: \
             completeness not guaranteed",
            stats.tbox_individuals_unseeded_count
        )?;
    }
    if stats.wedge_abox_demoted > 0 {
        writeln!(
            out,
            "# wedge models demoted (RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE): {}",
            stats.wedge_abox_demoted
        )?;
    }
    if stats.wedge_clauses_refused > 0 {
        writeln!(
            out,
            "# wedge clauses refused: {} (never fire): completeness not guaranteed",
            stats.wedge_clauses_refused
        )?;
    }
    if stats.wedge_clauses_deferred > 0 {
        writeln!(
            out,
            "# wedge clauses deferred: {} (never seen): completeness not guaranteed",
            stats.wedge_clauses_deferred
        )?;
    }
    if stats.complex_disjoint_unverified > 0 {
        writeln!(
            out,
            "# complex-disjointness unverified: {} (#613): completeness not guaranteed",
            stats.complex_disjoint_unverified
        )?;
    }
    if stats.derived_same_candidates > 0 {
        writeln!(
            out,
            "# derived individual equalities: {} used, {} undecided ({} candidates, {} probes){}",
            stats.derived_same,
            stats.derived_same_undecided,
            stats.derived_same_candidates,
            stats.derived_same_probes,
            if stats.derived_same_undecided > 0 {
                ": completeness not guaranteed"
            } else {
                ""
            }
        )?;
    }
    let tsr = json_out::trusted_sat_risk(&stats);
    if tsr > 0 {
        writeln!(
            out,
            "# trusted-Sat refutations: {tsr} (decided on a wedge Sat without the tableau: \
             per-pair={} label-pruned={} snapshot={} class-sat={}; see issues #66, #568 — \
             NOT an error signal, this is 0 MISSED on ro/sio/pizza)",
            stats.hyper_refuted_pairs,
            stats.label_cache_pruned,
            stats.snapshot_replay_not_subsumed,
            stats.wedge_sat_probe_hits,
        )?;
    }
    if stats.hyper_proven_pairs > 0 {
        writeln!(
            out,
            "# hyper-proven pairs: {} (sound, skipped tableau)",
            stats.hyper_proven_pairs
        )?;
    }
    // #139: tail-bound skips. Printed unconditionally when non-zero so the
    // non-vacuity signal is actually OBSERVABLE — the counter was merged but
    // invisible on first write, which is how it read 0 after firing 69 892 times.
    if stats.stall_tail_skips > 0 || stats.diverged_tail_skips > 0 {
        writeln!(
            out,
            "# tail-bound skips: stall={} diverged={} (fallthrough skipped; each is a MISS, never an FP)",
            stats.stall_tail_skips, stats.diverged_tail_skips
        )?;
    }
    if stats.fallthrough_ran > 0 {
        writeln!(
            out,
            "# fallthrough (wedge-stall→tableau): ran={} rescued={} (of which diverged-stall={}) notsub={} noverdict={} from_diverged={}",
            stats.fallthrough_ran,
            stats.fallthrough_subsumed,
            stats.fallthrough_subsumed_diverged,
            stats.fallthrough_notsubsumed,
            stats.fallthrough_noverdict,
            stats.fallthrough_from_diverged
        )?;
    }
    let unsat = h.unsatisfiable_classes();
    if !unsat.is_empty() {
        writeln!(out, "# unsatisfiable: {}", unsat.len())?;
        for iri in unsat {
            writeln!(out, "unsat\t{iri}")?;
        }
    }
    // Equivalence groups: print each non-trivial group once.
    let mut printed: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for c in classes {
        if printed.contains(c.as_str()) {
            continue;
        }
        let equivs = h.equivalent_classes(c);
        if equivs.len() > 1 {
            writeln!(out, "equiv\t{}", equivs.join("\t"))?;
            for iri in &equivs {
                printed.insert(iri);
            }
        }
    }
    // Direct edges. `taxonomy_direct_subsumers` skips UNSATISFIABLE subjects,
    // which are already reported on their own `unsat` lines — see its doc
    // comment for why (and for the 758-million-row ontology that made it
    // obvious).
    for c in classes {
        for sup in h.taxonomy_direct_subsumers(c) {
            writeln!(out, "direct\t{c}\t{sup}")?;
        }
    }
    Ok(())
}

/// `realize --properties`' two sections. #462: an error is propagated, not printed as a
/// "# … unavailable" comment with exit 0, which bypassed `main`'s #449 net for a
/// `NoVerdict` and hid every other error too. The object section is written before the
/// data half runs, as before.
fn write_materialized_properties(
    out: &mut impl std::io::Write,
    object: Result<Vec<(String, String, String)>, owl_dl_reasoner::ReasonError>,
    data: impl FnOnce() -> Result<
        Vec<(String, String, String, String, String)>,
        owl_dl_reasoner::ReasonError,
    >,
) -> Result<()> {
    let object = object.context("materialize_object_property_assertions")?;
    writeln!(out, "# inferred object property assertions")?;
    for (s, p, o) in object {
        writeln!(out, "{s}\t{p}\t{o}")?;
    }
    let data = data().context("materialize_data_property_assertions")?;
    writeln!(out, "# inferred data property assertions")?;
    for (s, p, lex, dt, lang) in data {
        writeln!(out, "{s}\t{p}\t{lex}\t{dt}\t{lang}")?;
    }
    Ok(())
}

/// #449: a tableau `NoVerdict` (an internal limit: the deterministic saturation ran out of
/// iterations, or the search hit its depth cap with time left) is a give-up, like the node
/// cap's, not a crash. Every command that lets it reach `main` prints `unknown` and exits
/// 3; `consistent --json` and `explain` handle it at their own sites to keep their formats.
fn main() -> Result<()> {
    let r = run_on_sized_stack();
    note_unencoded_chain_block_sats();
    note_inverse_cuts();
    if std::env::var_os("RUSTDL_DPRIME_STATS").is_some() {
        let c: Vec<u64> = owl_dl_reasoner::DPRIME_COUNTERS
            .iter()
            .map(|a| a.load(std::sync::atomic::Ordering::Relaxed))
            .collect();
        eprintln!(
            "DPRIME_STATS built={} too_big={} base_sat={} base_bad={} probes={} pair_subsumed={} \
             pair_kept={} gated_out={} probe_sat={} probe_unsat={} probe_stalled={}",
            c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7], c[8], c[9], c[10]
        );
    }
    match r {
        Err(e) if is_no_verdict(&e) => exit_unknown_no_verdict(),
        r => r,
    }
}

/// Exit without a verdict. `main` does not get to print its notes then.
fn exit_undecided() -> ! {
    note_inverse_cuts();
    std::process::exit(3)
}

/// `RUSTDL_SAT_INVERSE` or `RUSTDL_SAT_UNION` stopped early, in any saturation of this run. Printed as the note below,
/// once.
fn note_inverse_cuts() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(print_inverse_cuts);
}

fn print_inverse_cuts() {
    let (bound, deadline) = owl_dl_reasoner::saturation_inverse_cuts();
    if bound > 0 {
        eprintln!(
            "note: RUSTDL_SAT_INVERSE stopped at a bound (RUSTDL_SAT_INVERSE_MAX contexts, what \
             they store, or the size of the role chains): what it found is entailed, but it may \
             have missed some."
        );
    }
    if deadline > 0 {
        eprintln!(
            "note: RUSTDL_SAT_INVERSE ran out of time: what it found is entailed, but it may \
             have missed some. A larger time limit gives it more."
        );
    }
    if owl_dl_reasoner::saturation_count_cuts() > 0 {
        eprintln!(
            "note: the saturation stopped at a bound while it counted distinct successors: what \
             it found is entailed, but it may have missed what follows from a cardinality."
        );
    }
    let unions = owl_dl_reasoner::saturation_union_cuts();
    if unions.bound > 0 {
        eprintln!(
            "note: RUSTDL_SAT_UNION stopped at a bound (RUSTDL_SAT_INVERSE_MAX contexts, what \
             they store, or the size of what it writes for unions): what it found is entailed, \
             but it may have missed some."
        );
    }
    if unions.deadline > 0 {
        eprintln!(
            "note: RUSTDL_SAT_UNION ran out of time: what it found is entailed, but it may have \
             missed some. A larger time limit gives it more."
        );
    }
    if unions.classes_only > 0 {
        eprintln!(
            "note: RUSTDL_SAT_UNION split unions only for the classes themselves, not for their \
             successors: the ontology is too large for that. It may have missed some."
        );
    }
}

/// #712: some main-tableau `Sat` of this run rested on a pair block in a context with role
/// chains the #671 encoding did not cover. Printed once, after the command; stdout and the exit code are unchanged.
/// Commands that exit early (a give-up's exit 3) skip it; their JSON still carries
/// `unencoded_chain_block_sats`.
fn note_unencoded_chain_block_sats() {
    let n = owl_dl_reasoner::unencoded_chain_block_sats();
    if n > 0 {
        eprintln!(
            "note: {n} main-tableau model(s) here rested on a pair block in a context whose \
             role chains the #671 encoding did not cover (#712). Such a model is not proven: \
             a \"satisfiable\" or \"not entailed\" may be a miss, and a \
             \"consistent\" is not proven (see \
             docs/known-limitations/tableau-blocking-outside-regime.md)."
        );
    }
}

/// #698/#699: run the command on a spawned thread whose stack grows with the input, instead
/// of the main thread's (`owl_dl_core::nesting::parse_stack_bytes`). The main thread's stack is whatever the platform gives (1 MiB on
/// Windows, `ulimit -s` elsewhere), and a deeply nested class expression overflows it in a
/// reader or in conversion, which aborts the process (on Windows a debug build already did at
/// 129 levels). The size is `clamp(64 MiB, 64 × the input files' bytes, 1 GiB)`; it is
/// reserved, not committed. If the thread cannot be created at that size it tries 64 MiB, then
/// runs on the main thread as before.
fn run_on_sized_stack() -> Result<()> {
    let input_bytes: u64 = std::env::args_os()
        .skip(1)
        .filter_map(|a| std::fs::metadata(a).ok())
        .filter(std::fs::Metadata::is_file)
        .map(|m| m.len())
        .sum();
    let want = owl_dl_core::nesting::parse_stack_bytes(input_bytes);
    for size in [want, owl_dl_core::nesting::MIN_PARSE_STACK] {
        let spawned = std::thread::Builder::new()
            .name("rustdl-main".into())
            .stack_size(size)
            .spawn(run);
        if let Ok(handle) = spawned {
            return handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        }
    }
    run()
}

/// Whether `e` is, or wraps, `ReasonError::NoVerdict`.
fn is_no_verdict(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<owl_dl_reasoner::ReasonError>()
            .is_some_and(|r| matches!(r, owl_dl_reasoner::ReasonError::NoVerdict))
    })
}

/// The stderr line for a `NoVerdict` give-up (#449). It keeps the error's "bug indicator"
/// meaning: no input in the implemented fragment should reach it.
const NO_VERDICT_NOTE: &str = "warning: the tableau reached an internal limit without a verdict \
     (NoVerdict). This is likely a reasoner bug; please report the input.";

/// #449: print `unknown`, explain on stderr and exit 3.
fn exit_unknown_no_verdict() -> ! {
    println!("unknown");
    eprintln!("{NO_VERDICT_NOTE}");
    exit_undecided();
}

/// #462: the command's output is printed; if a deadline-free probe under it ended in
/// `NoVerdict` (its result's `no_verdict` / `no_verdict_pairs`), add #449's note and exit
/// 3, before any generic give-up warning (those name budgets, which do not apply).
fn exit_if_no_verdict(no_verdict: bool) {
    if no_verdict {
        eprintln!("{NO_VERDICT_NOTE}");
        exit_undecided();
    }
}

#[allow(clippy::too_many_lines)]
fn run() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();
    if cli.info {
        println!("rustdl {}", env!("CARGO_PKG_VERSION"));
        println!("OWL 2 DL reasoner; SROIQ surface implemented, EL saturation pending.");
        return Ok(());
    }

    let Some(command) = cli.command else {
        println!("rustdl — use --help to see commands, or --info for build info.");
        return Ok(());
    };

    match command {
        Command::FiniteModel(args) => finite::run(&args)?,
        Command::Incremental { reuse_syntax, .. } => incremental::run(reuse_syntax)?,
        Command::Unlowered { file } => {
            let onto = parse_ofn(&file)?;
            let found =
                owl_dl_reasoner::certified_unlowered(&onto).context("certified_unlowered")?;
            let rows = |v: &[owl_dl_reasoner::UnloweredReport]| {
                v.iter()
                    .map(|u| serde_json::json!({"axiom": u.axiom, "site": u.site, "concept": u.concept}))
                    .collect::<Vec<_>>()
            };
            // #589: one conversion for both flags (a second one cost a third more CPU on
            // large inputs).
            let (_, uro, dcs) = json_out::conversion_block(&onto);
            let oop = json_out::nonsimple_out_of_profile(&onto);
            note_nonsimple_out_of_profile(oop);
            // #543: `classify_certified` / `realize_certified` say only that the fast-path
            // gate admits the ontology (its lowering is checked below). They are not
            // completeness claims: with `universal_role_ordinary` set the admitted
            // closure is complete for the ORDINARY reading of the universal role only,
            // which is why the flag sits beside them.
            println!(
                "{}",
                serde_json::json!({
                    "schema_version": 1,
                    "classify_certified": found.classify_certified,
                    "realize_certified": found.realize_certified,
                    "universal_role_ordinary": uro,
                    "data_case_split_risk": dcs,
                    "nonsimple_out_of_profile": oop,
                    "universal_role_folds": owl_dl_reasoner::universal_role_folds(&onto).unwrap_or(0),
                    "classify": rows(&found.classify),
                    "realize": rows(&found.realize),
                })
            );
        }
        Command::Consistent {
            file,
            json,
            require_regular,
        } => {
            let onto = parse_ofn(&file)?;
            if require_regular {
                let report =
                    owl_dl_reasoner::nonsimple_report(&onto).context("nonsimple_report")?;
                anyhow::ensure!(
                    !report.aux_chain,
                    "cannot reconstruct the role chains for regularity checking"
                );
                anyhow::ensure!(
                    report.regular,
                    "non-regular role hierarchy (HKS component check)"
                );
            }
            // #674: as `sat owl:Thing` (#427), the same retry of a `state_cap` fallback.
            let _pq = owl_dl_core::nonsimple::per_query_scope();
            // #182: the stats-bearing form, so a GIVE-UP (fall-through
            // deadline / node cap) is distinguishable from a verdict. The
            // bare `is_consistent` folded both into `true`, and the CLI
            // printed a definitive-looking `consistent` for an answer the
            // engine never actually reached.
            let (verdict, stats) = match owl_dl_reasoner::is_consistent_with_stats(&onto) {
                // #449: a give-up in its sound direction, as for the fall-through
                // deadline and the node cap; no stats exist on this path.
                Err(owl_dl_reasoner::ReasonError::NoVerdict) if json => {
                    let (dropped, uro, dcs) = json_out::conversion_block(&onto);
                    let oop = json_out::nonsimple_out_of_profile(&onto);
                    warn_rdf_json(&dropped);
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json_out::build_consistent_json(
                            true,
                            true,
                            false,
                            0,
                            0,
                            0,
                            0,
                            true,
                            dropped,
                            owl_dl_core::set_operands::count(&onto).into(),
                            uro,
                            dcs,
                            oop,
                        ))?
                    );
                    note_nonsimple_out_of_profile(oop);
                    eprintln!("{NO_VERDICT_NOTE}");
                    exit_undecided();
                }
                r => r.context("is_consistent")?,
            };
            let incomplete = verdict && stats.incomplete;
            // NOTE: `dropped_block` re-runs `convert_ontology` (see its doc
            // comment) — one extra conversion per invocation, negligible
            // vs. reasoning; accepted trade-off.
            let (dropped, uro, dcs) = json_out::conversion_block(&onto);
            if json {
                warn_rdf_json(&dropped);
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json_out::build_consistent_json(
                        verdict,
                        incomplete,
                        stats.relies_on_trusted_consistency,
                        stats.wedge_clauses_refused,
                        stats.wedge_clauses_deferred,
                        stats.complex_disjoint_unverified,
                        stats.string_check_incomplete,
                        false,
                        dropped,
                        owl_dl_core::set_operands::count(&onto).into(),
                        // A proved inconsistency is not hidden by the universal role.
                        uro && verdict,
                        dcs && verdict,
                        stats.nonsimple_out_of_profile,
                    ))?
                );
                note_nonsimple_out_of_profile(stats.nonsimple_out_of_profile);
                note_trusted_wedge_sat(
                    stats.relies_on_trusted_consistency,
                    stats.data_case_split_risk,
                );
                warn_if_complex_disjoint_unverified(stats.complex_disjoint_unverified, "the query");
                warn_if_string_check_incomplete(stats.string_check_incomplete, "the query");
                // A proved inconsistency is not an answer the universal role can hide.
                note_universal_role(uro && verdict);
                note_data_case_split(dcs && verdict);
                if verdict {
                    warn_if_clauses_refused(
                        stats.wedge_clauses_refused,
                        "RUSTDL_WEDGE_CONSISTENCY=0 (main tableau, no deadline)",
                    );
                    warn_if_consistency_deferred(&stats);
                }
                if incomplete {
                    exit_undecided();
                }
                return Ok(());
            }
            if incomplete {
                // A give-up is not a verdict. Print a distinct token (so
                // scripts grepping for exactly `consistent` do not read it as
                // one), explain on stderr, and exit 3 — the `verify-el`
                // "Unresolved" convention.
                println!("unknown");
                eprintln!(
                    "warning: no inconsistency found within budget — this is a sound \
                     under-approximation, not a verdict. {}",
                    consistency_budget_advice("RUSTDL_MAX_NODES")
                );
                warn_if_dropped(&dropped);
                note_universal_role(uro);
                note_data_case_split(dcs);
                note_nonsimple_out_of_profile(stats.nonsimple_out_of_profile);
                exit_undecided();
            }
            println!(
                "{}",
                if verdict {
                    "consistent"
                } else {
                    "inconsistent"
                }
            );
            note_trusted_wedge_sat(
                stats.relies_on_trusted_consistency,
                stats.data_case_split_risk,
            );
            warn_if_complex_disjoint_unverified(stats.complex_disjoint_unverified, "the query");
            warn_if_string_check_incomplete(stats.string_check_incomplete, "the query");
            if verdict {
                warn_if_clauses_refused(
                    stats.wedge_clauses_refused,
                    "RUSTDL_WEDGE_CONSISTENCY=0 (main tableau, no deadline)",
                );
                warn_if_consistency_deferred(&stats);
            }
            warn_if_dropped(&dropped);
            note_universal_role(uro && verdict);
            note_data_case_split(dcs && verdict);
            note_nonsimple_out_of_profile(stats.nonsimple_out_of_profile);
        }
        Command::Disjoint {
            file,
            pair_timeout_ms,
            json,
        } => {
            let onto = parse_ofn(&file)?;
            // #619: one conversion for the drops and the role-level flag.
            let (dropped, _, uro, dcs) = json_out::conversion_block_for_roles(&onto);
            warn_if_dropped(&dropped);
            // #543: role-level surface; a folded property disjointness or a role above
            // top still counts here (see `universal_role_ordinary_for_roles`).
            note_universal_role(uro);
            note_data_case_split(dcs);
            let deadline =
                (pair_timeout_ms > 0).then(|| std::time::Duration::from_millis(pair_timeout_ms));
            let classes =
                owl_dl_reasoner::disjoint_classes(&onto, deadline).context("disjoint_classes")?;
            // #739: both kinds on one consistency decision.
            let (obj, data, signals) = owl_dl_reasoner::disjoint_properties_reporting(&onto)
                .context("disjoint_properties")?;
            let undetermined = signals.consistency_undetermined;
            let trusted = signals.relies_on_trusted_consistency;
            let string_cut = signals.string_check_incomplete;
            warn_if_string_check_incomplete(string_cut, "disjoint (properties)");
            // #739: on stderr in both modes, as `property-hierarchy`. Under
            // `RUSTDL_PROPERTY_CONSISTENCY=0` (or `=report`) the property half takes 0.6's
            // light route, and its give-up prints 0.6's warning, on the text path only.
            if owl_dl_reasoner::property_consistency_enabled() {
                warn_property_consistency_undetermined("disjoint (properties)", undetermined);
            }
            note_trusted_wedge_consistency("disjoint (properties)", trusted);
            let gaps = owl_dl_reasoner::property_structural_gaps(&onto)
                .context("property_structural_gaps")?
                .disjoint();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json_out::build_disjoint_json(
                        &classes,
                        obj,
                        data,
                        undetermined,
                        trusted,
                        string_cut,
                        gaps,
                        dropped,
                        uro,
                        dcs,
                    ))?
                );
                exit_if_no_verdict(classes.no_verdict());
                return Ok(());
            }
            println!("# disjoint classes");
            for (a, b) in classes.pairs() {
                println!("{a}\t{b}");
            }
            if classes.incomplete() {
                eprintln!(
                    "warning: disjointness incomplete (budget, fragment or dropped axioms) — sound \
                     under-approximation"
                );
            }
            println!("# disjoint object properties");
            for (a, b) in &obj {
                println!("{a}\t{b}");
            }
            println!("# disjoint data properties");
            for (a, b) in &data {
                println!("{a}\t{b}");
            }
            warn_structural_gaps("property disjointness", &gaps);
            if !owl_dl_reasoner::property_consistency_enabled() {
                warn_consistency_undetermined("disjoint (properties)", undetermined);
            }
            exit_if_no_verdict(classes.no_verdict());
        }
        Command::Individuals {
            file,
            pair_timeout_ms,
            json,
        } => {
            let onto = parse_ofn(&file)?;
            // #619: one conversion for the drops and the role-level flag.
            let (dropped, _, uro, dcs) = json_out::conversion_block_for_roles(&onto);
            warn_if_dropped(&dropped);
            // #543: role-level surface; a folded property disjointness or a role above
            // top still counts here (see `universal_role_ordinary_for_roles`).
            note_universal_role(uro);
            note_data_case_split(dcs);
            let deadline =
                (pair_timeout_ms > 0).then(|| std::time::Duration::from_millis(pair_timeout_ms));
            let same =
                owl_dl_reasoner::same_individuals(&onto, deadline).context("same_individuals")?;
            let different = owl_dl_reasoner::different_individuals(&onto, deadline)
                .context("different_individuals")?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json_out::build_individuals_json(
                        &same, &different, dropped, uro, dcs,
                    ))?
                );
                exit_if_no_verdict(same.no_verdict() || different.no_verdict());
                return Ok(());
            }
            println!("# same individuals");
            for group in same.groups() {
                println!("{}", group.join("\t"));
            }
            println!("# different individuals");
            for (a, b) in different.pairs() {
                println!("{a}\t{b}");
            }
            if same.incomplete() || different.incomplete() {
                eprintln!(
                    "warning: individuals incomplete (budget, fragment or dropped axioms) — sound \
                     under-approximation"
                );
            }
            warn_consistency_undetermined(
                "individuals",
                same.consistency_undetermined() || different.consistency_undetermined(),
            );
            exit_if_no_verdict(same.no_verdict() || different.no_verdict());
        }
        Command::PropertyValues {
            file,
            pair_timeout_ms,
            json,
        } => {
            let onto = parse_ofn(&file)?;
            // #619: one conversion for the drops and the role-level flag.
            let (dropped, _, uro, dcs) = json_out::conversion_block_for_roles(&onto);
            warn_if_dropped(&dropped);
            // #543: role-level, so a role above top counts even where no class-level
            // answer changes.
            note_universal_role(uro);
            note_data_case_split(dcs);
            let deadline =
                (pair_timeout_ms > 0).then(|| std::time::Duration::from_millis(pair_timeout_ms));
            let obj = inferred_object_property_values(&onto, deadline)
                .context("inferred_object_property_values")?;
            let data =
                inferred_data_property_values(&onto).context("inferred_data_property_values")?;
            let gaps = owl_dl_reasoner::property_structural_gaps(&onto)
                .context("property_structural_gaps")?
                .data_values()
                .to_vec();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json_out::build_property_values_json(
                        &obj, &data, gaps, dropped, uro, dcs,
                    ))?
                );
                exit_if_no_verdict(obj.no_verdict());
                return Ok(());
            }
            println!("# object property values");
            for (s, p, o) in obj.triples() {
                println!("{s}\t{p}\t{o}");
            }
            println!("# data property values");
            // The lang tag is part of the literal's IDENTITY (issue #72), so it
            // is printed as a fifth column rather than dropped: `"bonjour"@fr`
            // and `"bonjour"@de` are distinct literals and must not render
            // identically. Empty for every non-`rdf:langString` value.
            for (s, p, lex, dt, lang) in data.quints() {
                println!("{s}\t{p}\t{lex}\t{dt}\t{lang}");
            }
            if obj.incomplete() || data.incomplete() {
                eprintln!(
                    "warning: property values incomplete (budget, fragment or dropped axioms) — \
                     sound under-approximation"
                );
            }
            warn_structural_gaps("data property values", &gaps);
            warn_consistency_undetermined(
                "property-values",
                obj.consistency_undetermined() || data.consistency_undetermined(),
            );
            exit_if_no_verdict(obj.no_verdict());
        }
        Command::PropertyHierarchy { file, json } => {
            let onto = parse_ofn(&file)?;
            // #732: as `consistent` holds it, for the same consistency decision (#674).
            let _pq = owl_dl_core::nonsimple::per_query_scope();
            // #619: one conversion for the drops and the role-level flag.
            let (dropped, _, uro, dcs) = json_out::conversion_block_for_roles(&onto);
            warn_if_dropped(&dropped);
            // #543: role-level surface; a folded property disjointness or a role above
            // top still counts here (see `universal_role_ordinary_for_roles`).
            note_universal_role(uro);
            note_data_case_split(dcs);
            let h = owl_dl_reasoner::classify_property_hierarchies(&onto)
                .context("classify_property_hierarchies")?;
            let (obj, data, gaps) = (h.object, h.data, h.gaps.hierarchy());
            let undetermined = h.consistency_undetermined;
            let trusted = h.relies_on_trusted_consistency;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json_out::build_prophier_json(
                        &obj,
                        &data,
                        gaps,
                        dropped,
                        uro,
                        dcs,
                        undetermined,
                        trusted,
                    ))?
                );
                warn_property_consistency_undetermined("property-hierarchy", undetermined);
                note_trusted_wedge_consistency("property-hierarchy", trusted);
                warn_if_string_check_incomplete(h.string_check_incomplete, "property-hierarchy");
                return Ok(());
            }
            println!("# object property hierarchy");
            for (a, b) in obj.direct_subsumptions() {
                println!("{a}\t{b}");
            }
            println!("# data property hierarchy");
            for (a, b) in data.direct_subsumptions() {
                println!("{a}\t{b}");
            }
            warn_structural_gaps("property hierarchy", &gaps);
            warn_property_consistency_undetermined("property-hierarchy", undetermined);
            note_trusted_wedge_consistency("property-hierarchy", trusted);
            warn_if_string_check_incomplete(h.string_check_incomplete, "property-hierarchy");
        }
        Command::Sat { file, class_iri } => {
            let onto = parse_ofn(&file)?;
            let (dropped_kinds, uro, dcs) = json_out::conversion_block(&onto);
            warn_if_dropped(&dropped_kinds);
            note_universal_role(uro);
            note_data_case_split(dcs);
            let _cap = owl_dl_reasoner::single_query_node_cap();
            // #674: a `state_cap` fallback retries with minimised automata for this one query.
            let _pq = owl_dl_core::nonsimple::per_query_scope();
            let (verdict, stats) = is_class_satisfiable_with_stats(&onto, &class_iri)
                .context("is_class_satisfiable_with_stats")?;
            note_nonsimple_out_of_profile(stats.nonsimple_out_of_profile);
            if stats.incomplete {
                // #427: `sat owl:Thing` is the consistency check, whose give-up is
                // not the node cap's.
                if class_iri == owl_dl_core::OWL_THING_IRI {
                    exit_unknown_consistency_gave_up();
                }
                exit_unknown_node_cap();
            }
            if class_iri == owl_dl_core::OWL_THING_IRI {
                // #427: the verdict IS `consistent`'s, with its #392 note.
                note_trusted_wedge_sat(
                    stats.relies_on_trusted_consistency,
                    stats.data_case_split_risk,
                );
                warn_if_complex_disjoint_unverified(stats.complex_disjoint_unverified, "the query");
            } else {
                note_trusted_consistency(&stats);
            }
            println!("{}", if verdict { "sat" } else { "unsat" });
            warn_consistency_undetermined("sat", stats.consistency_undetermined);
            // #493: the lazy check's own probe stalled (a likely bug); the answer stands.
            exit_if_no_verdict(stats.no_verdict);
        }
        Command::Subclass {
            file,
            sub,
            sup,
            saturation_only,
        } => {
            let onto = parse_ofn(&file)?;
            let (dropped_kinds, uro, dcs) = json_out::conversion_block(&onto);
            warn_if_dropped(&dropped_kinds);
            note_universal_role(uro);
            note_data_case_split(dcs);
            let (verdict, no_verdict) = if saturation_only {
                (
                    is_subclass_of_saturation_only(&onto, &sub, &sup)
                        .context("is_subclass_of_saturation_only")?,
                    false,
                )
            } else {
                let _cap = owl_dl_reasoner::single_query_node_cap();
                // #674: a `state_cap` fallback retries with minimised automata for this one query.
                let _pq = owl_dl_core::nonsimple::per_query_scope();
                let (verdict, stats) = is_subclass_of_with_stats(&onto, &sub, &sup)
                    .context("is_subclass_of_with_stats")?;
                note_nonsimple_out_of_profile(stats.nonsimple_out_of_profile);
                let is_consistency_query =
                    sub == owl_dl_core::OWL_THING_IRI && sup == owl_dl_core::OWL_NOTHING_IRI;
                if stats.incomplete {
                    if is_consistency_query {
                        exit_unknown_consistency_gave_up();
                    }
                    exit_unknown_node_cap();
                }
                if is_consistency_query {
                    // #427: `⊤ ⊑ ⊥` IS the consistency check, with its #392 note.
                    note_trusted_wedge_sat(
                        stats.relies_on_trusted_consistency,
                        stats.data_case_split_risk,
                    );
                    warn_if_complex_disjoint_unverified(
                        stats.complex_disjoint_unverified,
                        "the query",
                    );
                } else {
                    note_trusted_consistency(&stats);
                }
                warn_consistency_undetermined("subclass", stats.consistency_undetermined);
                (verdict, stats.no_verdict)
            };
            println!("{}", if verdict { "yes" } else { "no" });
            // A "yes" from the closure is entailed; only a "no" is in doubt.
            note_saturation_only("subclass", saturation_only && !verdict);
            // #493: as `sat`.
            exit_if_no_verdict(no_verdict);
        }
        Command::Classify {
            file,
            pair_timeout_ms,
            global_timeout_ms,
            top_down: _,
            n2_classify,
            saturation_only,
            json,
        } => {
            let args = ClassifyArgs {
                file,
                pair_timeout_ms,
                global_timeout_ms,
                n2_classify,
                saturation_only,
                json,
            };
            if global_timeout_ms != 0
                && owl_dl_reasoner::hard_global_deadline_enabled()
                && owl_dl_reasoner::parse_deadline_enabled()
            {
                classify_with_parse_deadline(args)?;
            } else {
                run_classify(&args, || true)?;
            }
        }
        Command::Instance {
            file,
            class_iri,
            individual_iri,
            saturation_only,
        } => {
            let onto = parse_ofn(&file)?;
            let (dropped_kinds, uro, dcs) = json_out::conversion_block(&onto);
            warn_if_dropped(&dropped_kinds);
            note_universal_role(uro);
            note_data_case_split(dcs);
            let mut undetermined = false;
            let mut instance_no_verdict = false;
            let verdict = if saturation_only {
                is_instance_of_saturation_only(&onto, &class_iri, &individual_iri)
                    .context("is_instance_of_saturation_only")?
            } else {
                let _cap = owl_dl_reasoner::single_query_node_cap();
                // #674: a `state_cap` fallback retries with minimised automata for this one query.
                let _pq = owl_dl_core::nonsimple::per_query_scope();
                let (verdict, flags) = is_instance_of_reporting(&onto, &class_iri, &individual_iri)
                    .context("is_instance_of_reporting")?;
                // `(true, cut)` is a proved membership; only a "no" is in doubt.
                // #493: a likely-bug `NoVerdict` is `unknown` with #449's note, the shape
                // a deadline-free one always had (it used to reach the top-level net).
                if flags.no_verdict && !verdict {
                    // #510 (2b): the probe that ended without a verdict was the deep
                    // retry of a depth cut; say so, or the retry would not show at all.
                    if flags.depth_fallback == owl_dl_reasoner::InstanceDepthFallback::Cut {
                        eprintln!(
                            "note: the instance probe hit the tableau's decision-depth limit; \
                             its deeper retry (RUSTDL_INSTANCE_DEPTH_FALLBACK_MS) ended \
                             without a verdict."
                        );
                    }
                    exit_unknown_no_verdict();
                }
                if flags.incomplete && !verdict {
                    exit_unknown_probe_cut(
                        flags.depth_capped,
                        flags.depth_cap_hit,
                        flags.depth_fallback,
                    );
                }
                // #510: say why a depth-bound query took longer than the probe budget.
                if flags.depth_fallback == owl_dl_reasoner::InstanceDepthFallback::Decided {
                    eprintln!(
                        "note: the instance probe hit the tableau's decision-depth limit; \
                         a deeper retry (RUSTDL_INSTANCE_DEPTH_FALLBACK_MS, default {} ms; \
                         0 turns it off) decided it.",
                        owl_dl_reasoner::INSTANCE_DEPTH_FALLBACK_DEFAULT_MS
                    );
                }
                undetermined = flags.consistency_undetermined;
                warn_if_complex_disjoint_unverified(
                    usize::from(flags.complex_disjoint_unverified),
                    "instance",
                );
                warn_if_string_check_incomplete(flags.string_check_incomplete, "the query");
                instance_no_verdict = flags.no_verdict;
                verdict
            };
            println!("{}", if verdict { "yes" } else { "no" });
            note_saturation_only("instance", saturation_only && !verdict);
            warn_consistency_undetermined("instance", undetermined);
            // #493: a "yes" whose lazy check's own probe stalled (a likely bug): the
            // answer stands, then #449's note, exit 3. (A likely-bug "no" exited above.)
            exit_if_no_verdict(instance_no_verdict);
        }
        Command::Instances {
            file,
            class_iri,
            saturation_only,
        } => {
            let onto = parse_ofn(&file)?;
            let (dropped_kinds, uro, dcs) = json_out::conversion_block(&onto);
            warn_if_dropped(&dropped_kinds);
            note_universal_role(uro);
            note_data_case_split(dcs);
            // One query, like `instance`: the single-query node cap (package 2),
            // so `instance C a` and `instances C` cannot disagree on the cap.
            let _cap = owl_dl_reasoner::single_query_node_cap();
            // #674: a `state_cap` fallback retries with minimised automata for this one query.
            let _pq = owl_dl_core::nonsimple::per_query_scope();
            let (members, flags) = if saturation_only {
                (
                    instances_of_saturation_only(&onto, &class_iri)
                        .context("instances_of_saturation_only")?,
                    owl_dl_reasoner::InstanceFlags::default(),
                )
            } else {
                instances_of_reporting(&onto, &class_iri).context("instances_of_reporting")?
            };
            for iri in members {
                println!("{iri}");
            }
            note_saturation_only("instances", saturation_only);
            // #493: a likely-bug cut gets #449's note and exit 3, after the list.
            if flags.incomplete && !flags.no_verdict {
                warn_probes_cut(
                    "instances",
                    "RUSTDL_QUERY_MAX_NODES",
                    flags.depth_capped,
                    flags.depth_cap_hit,
                );
            }
            warn_consistency_undetermined("instances", flags.consistency_undetermined);
            warn_if_complex_disjoint_unverified(
                usize::from(flags.complex_disjoint_unverified),
                "instances",
            );
            warn_if_string_check_incomplete(flags.string_check_incomplete, "the query");
            exit_if_no_verdict(flags.no_verdict);
        }
        Command::SatExpr { file, ce, json } => {
            let (onto, pm) = parse_ofn_with_pm(&file)?;
            let ce = parse_ce(&pm, &ce)?;
            // One query, like `sat`: the single-query node cap (package 2).
            let _cap = owl_dl_reasoner::single_query_node_cap();
            // #674: a `state_cap` fallback retries with minimised automata for this one query.
            let _pq = owl_dl_core::nonsimple::per_query_scope();
            let v = expr_query(&onto, || {
                owl_dl_reasoner::class_expression_satisfiable(&onto, &ce)
                    .context("class_expression_satisfiable")
            })?;
            // #540: the probed conversion's drops, the query expression's included.
            warn_if_dropped(v.dropped().by_kind());
            note_universal_role(v.universal_role_ordinary());
            note_data_case_split(v.data_case_split_risk());
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json_out::build_sat_expr_json(&v))?
                );
                note_trusted_consistency_flag(
                    v.relies_on_trusted_consistency(),
                    v.rules_checked_on_model(),
                );
                warn_if_string_check_incomplete(v.string_check_incomplete(), "sat-expr");
                exit_if_no_verdict(v.no_verdict());
                if v.incomplete() {
                    exit_undecided();
                }
                return Ok(());
            }
            // A give-up is `unknown`, exit 3, as on `sat` (#363 A2), and a
            // deadline-free `NoVerdict` exactly as on `sat` (#449, #462): the probe's own
            // `NoVerdict` always sets `incomplete` (`CeVerdict::from_no_verdict`). #493: a
            // stall of the lazy check after a decided answer does not; the answer stands
            // and the note follows it below.
            if v.no_verdict() && v.incomplete() {
                exit_unknown_no_verdict();
            }
            if v.incomplete() {
                exit_unknown_node_cap();
            }
            println!(
                "{}",
                if v.holds() {
                    "satisfiable"
                } else {
                    "unsatisfiable"
                }
            );
            note_trusted_consistency_flag(
                v.relies_on_trusted_consistency(),
                v.rules_checked_on_model(),
            );
            warn_consistency_undetermined("sat-expr", v.consistency_undetermined());
            warn_if_complex_disjoint_unverified(v.complex_disjoint_unverified(), "sat-expr");
            warn_if_string_check_incomplete(v.string_check_incomplete(), "sat-expr");
            // #493: the lazy check's own probe stalled; the answer stands.
            exit_if_no_verdict(v.no_verdict());
        }
        Command::SubclassExpr {
            file,
            sub_ce,
            sup_ce,
            json,
        } => {
            let (onto, pm) = parse_ofn_with_pm(&file)?;
            let sub_ce = parse_ce(&pm, &sub_ce)?;
            let sup_ce = parse_ce(&pm, &sup_ce)?;
            // One query, like `subclass`: the single-query node cap (package 2).
            let _cap = owl_dl_reasoner::single_query_node_cap();
            // #674: a `state_cap` fallback retries with minimised automata for this one query.
            let _pq = owl_dl_core::nonsimple::per_query_scope();
            let v = expr_query(&onto, || {
                owl_dl_reasoner::class_expression_entailed_subclass(&onto, &sub_ce, &sup_ce)
                    .context("class_expression_entailed_subclass")
            })?;
            // #540: as in `sat-expr`.
            warn_if_dropped(v.dropped().by_kind());
            note_universal_role(v.universal_role_ordinary());
            note_data_case_split(v.data_case_split_risk());
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json_out::build_subclass_expr_json(&v))?
                );
                note_trusted_consistency_flag(
                    v.relies_on_trusted_consistency(),
                    v.rules_checked_on_model(),
                );
                warn_if_string_check_incomplete(v.string_check_incomplete(), "subclass-expr");
                exit_if_no_verdict(v.no_verdict());
                if v.incomplete() {
                    exit_undecided();
                }
                return Ok(());
            }
            // A give-up is `unknown`, exit 3, as on `subclass` (#363 A2), and a
            // deadline-free `NoVerdict` exactly as on `subclass` (#449, #462). #493: as in
            // `sat-expr`, only the probe's own `NoVerdict` (it sets `incomplete`).
            if v.no_verdict() && v.incomplete() {
                exit_unknown_no_verdict();
            }
            if v.incomplete() {
                exit_unknown_node_cap();
            }
            println!("{}", if v.holds() { "yes" } else { "no" });
            note_trusted_consistency_flag(
                v.relies_on_trusted_consistency(),
                v.rules_checked_on_model(),
            );
            warn_consistency_undetermined("subclass-expr", v.consistency_undetermined());
            warn_if_complex_disjoint_unverified(v.complex_disjoint_unverified(), "subclass-expr");
            warn_if_string_check_incomplete(v.string_check_incomplete(), "subclass-expr");
            // #493: as in `sat-expr`.
            exit_if_no_verdict(v.no_verdict());
        }
        Command::InstancesExpr { file, ce, json } => {
            let (onto, pm) = parse_ofn_with_pm(&file)?;
            let ce = parse_ce(&pm, &ce)?;
            // One query, like `instances`: the single-query node cap (package 2).
            let _cap = owl_dl_reasoner::single_query_node_cap();
            // #674: a `state_cap` fallback retries with minimised automata for this one query.
            let _pq = owl_dl_core::nonsimple::per_query_scope();
            let r = expr_query(&onto, || {
                owl_dl_reasoner::class_expression_instances(&onto, &ce)
                    .context("class_expression_instances")
            })?;
            // #540: as in `sat-expr`.
            warn_if_dropped(r.dropped().by_kind());
            note_universal_role(r.universal_role_ordinary());
            note_data_case_split(r.data_case_split_risk());
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json_out::build_instances_expr_json(&r))?
                );
                warn_if_string_check_incomplete(r.string_check_incomplete(), "instances-expr");
                // #574: the cut warning on stderr too, as `justify --json` prints its own;
                // stdout stays one JSON object. Same guard as the text branch (#493).
                if r.incomplete() && !r.no_verdict() {
                    warn_probes_cut(
                        "instances-expr",
                        "RUSTDL_QUERY_MAX_NODES",
                        r.depth_capped(),
                        false,
                    );
                }
                // #493: last, after the JSON.
                exit_if_no_verdict(r.no_verdict());
                return Ok(());
            }
            for iri in r.individuals() {
                println!("{iri}");
            }
            warn_if_string_check_incomplete(r.string_check_incomplete(), "instances-expr");
            // A list answer, as `instances`: sound members, a warning, exit 0. #493: a
            // likely-bug cut gets #449's note and exit 3 instead of the budget advice.
            if r.incomplete() && !r.no_verdict() {
                // #510 C2: `CeInstances` has no `depth_cap_hit` yet.
                warn_probes_cut(
                    "instances-expr",
                    "RUSTDL_QUERY_MAX_NODES",
                    r.depth_capped(),
                    false,
                );
            }
            warn_consistency_undetermined("instances-expr", r.consistency_undetermined());
            warn_if_complex_disjoint_unverified(
                usize::from(r.complex_disjoint_unverified()),
                "instances-expr",
            );
            exit_if_no_verdict(r.no_verdict());
        }
        Command::Realize {
            file,
            saturation_only,
            properties,
            json,
        } => {
            let onto = parse_ofn(&file)?;
            let r = if saturation_only {
                realize_saturation_only(&onto).context("realize_saturation_only")?
            } else {
                realize(&onto).context("realize")?
            };
            // NOTE: one extra conversion per invocation, negligible vs. reasoning;
            // accepted trade-off. #619: it gives the role-level flag for
            // `--properties` too.
            let (dropped, uro, uro_for_roles, dcs) = json_out::conversion_block_for_roles(&onto);
            if json {
                if properties {
                    // stderr, so stdout stays a single JSON object.
                    eprintln!(
                        "note: --properties has no effect under --json in schema v1 (see issue #45)"
                    );
                }
                warn_rdf_json(&dropped);
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json_out::build_realize_json(
                        &r,
                        dropped,
                        saturation_only,
                        uro,
                        dcs,
                    ))?
                );
                note_trusted_wedge_consistency("realize", r.relies_on_trusted_consistency());
                warn_if_complex_disjoint_unverified(r.complex_disjoint_unverified(), "realize");
                warn_if_string_check_incomplete(r.string_check_incomplete(), "realize");
                note_universal_role(uro);
                note_data_case_split(dcs);
                // #574: the cut warning on stderr too (same guard as the text branch).
                if r.incomplete() && !r.no_verdict() {
                    warn_probes_cut("realize", "RUSTDL_MAX_NODES", r.depth_capped(), false);
                }
                note_saturation_only("realize", saturation_only);
                // #493: last, after the JSON.
                exit_if_no_verdict(r.no_verdict());
                return Ok(());
            }
            print_realization(&r);
            note_trusted_wedge_consistency("realize", r.relies_on_trusted_consistency());
            warn_if_complex_disjoint_unverified(r.complex_disjoint_unverified(), "realize");
            warn_if_string_check_incomplete(r.string_check_incomplete(), "realize");
            note_universal_role(uro);
            note_data_case_split(dcs);
            note_saturation_only("realize", saturation_only);
            // #493: a likely-bug cut gets #449's note at the end, not the budget advice.
            if r.incomplete() && !r.no_verdict() {
                // #510 C2: `Realization` has no `depth_cap_hit` yet.
                warn_probes_cut("realize", "RUSTDL_MAX_NODES", r.depth_capped(), false);
            }
            if r.direct_types_unverified() {
                warn_direct_types_unverified(
                    r.direct_types_depth_capped(),
                    saturation_only,
                    r.no_verdict(),
                );
            }
            if r.witness_prune_may_drop() {
                // #387: no probe was cut, so `incomplete` stays false; the
                // prune answered "not a type" from a witness with a known
                // reason to lack an entailed type.
                eprintln!(
                    "warning: realize: the pseudo-model prune answered \"not a type\" from a \
                     witness model with a known reason to lack an entailed type ({}), so an \
                     entailed type may be missing; RUSTDL_PSEUDO_MODEL=0 probes every pair \
                     instead (slower).",
                    r.witness_prune_reasons().names().join(", ")
                );
            }
            warn_if_dropped(&dropped);
            if properties {
                // #543: the property section is role-level; a role above top relates
                // every pair, which it does not list.
                if !uro && uro_for_roles {
                    note_universal_role(true);
                }
                // #739: one conversion and one consistency decision for both sections.
                let (object, data, signals) =
                    match owl_dl_reasoner::materialize_property_assertions_reporting(&onto) {
                        Ok((object, data, signals)) => (Ok(object), data, signals),
                        Err(e) => (Err(e), Vec::new(), ConsistencySignals::default()),
                    };
                write_materialized_properties(&mut std::io::stdout().lock(), object, || Ok(data))?;
                // Under `RUSTDL_PROPERTY_CONSISTENCY=0` (or `=report`), 0.6's light route,
                // whose give-up 0.6 did not print here: nothing, as 0.6.
                if owl_dl_reasoner::property_consistency_enabled() {
                    warn_property_consistency_undetermined(
                        "realize --properties",
                        signals.consistency_undetermined,
                    );
                }
                note_trusted_wedge_consistency(
                    "realize --properties",
                    signals.relies_on_trusted_consistency,
                );
                warn_if_string_check_incomplete(
                    signals.string_check_incomplete,
                    "realize --properties",
                );
                if signals.rule_values_may_be_missing {
                    eprintln!(
                        "note: realize --properties: the ontology has SWRL rules, and the property \
                         section does not list what they derive; `property-values` looks for that too, \
                         and `justify` answers for one assertion."
                    );
                }
            }
            // #493: last, so every section and warning above is printed first.
            exit_if_no_verdict(r.no_verdict());
        }
        Command::Explain { file, sub, sup } => {
            let onto = parse_ofn(&file)?;
            // #540: the pure-EL closure is complete only for the converted
            // ontology; a dropped axiom voids the "closure is complete" claim.
            let (dropped, uro, dcs) = json_out::conversion_block(&onto);
            warn_if_dropped(&dropped);
            note_universal_role(uro);
            note_data_case_split(dcs);
            let _cap = owl_dl_reasoner::single_query_node_cap();
            // #674: a `state_cap` fallback retries with minimised automata for this one query.
            let _pq = owl_dl_core::nonsimple::per_query_scope();
            let (verdict, stats) = match is_subclass_of_with_stats(&onto, &sub, &sup) {
                // #449: `explain`'s own give-up format.
                Err(owl_dl_reasoner::ReasonError::NoVerdict) => {
                    println!("{sub} ⊑ {sup} : unknown — the tableau reached an internal limit");
                    eprintln!("{NO_VERDICT_NOTE}");
                    exit_undecided();
                }
                r => r.context("is_subclass_of_with_stats")?,
            };
            note_nonsimple_out_of_profile(stats.nonsimple_out_of_profile);
            // #427: `C ⊑ owl:Thing` / `owl:Nothing ⊑ C` are answered without reasoning.
            let structural = owl_dl_reasoner::is_builtin_tautology(&sub, &sup);
            let answered_by = if structural {
                "structure"
            } else if stats.answered_by_saturation {
                "saturation"
            } else if stats.rules_checked_on_model {
                "the wedge"
            } else {
                "tableau"
            };
            // #427: `owl:Thing ⊑ owl:Nothing` IS the consistency check.
            let is_consistency_query =
                sub == owl_dl_core::OWL_THING_IRI && sup == owl_dl_core::OWL_NOTHING_IRI;
            let completeness = if structural {
                " (owl:Thing / owl:Nothing: holds in every ontology)"
            } else if is_consistency_query {
                // #552 review: the consistency query's `pure_el_mode` follows the wider
                // `saturation_fast_path_admits` gate, so `completeness_guaranteed()` (a
                // sat/subclass predicate) and "input is pure EL" do not apply here.
                if stats.pure_el_mode
                    && stats.dropped_axioms == 0
                    && !stats.universal_role_ordinary
                    && !stats.data_case_split_risk
                    && stats.nonsimple_out_of_profile == 0
                {
                    " (decided by saturation on a fragment where it is complete)"
                } else if stats.answered_by_saturation {
                    " (closure produced a positive witness)"
                } else {
                    " (closure didn't witness it; tableau adjudicated)"
                }
            } else if stats.rules_checked_on_model {
                if verdict {
                    " (holds already without the SWRL rules)"
                } else {
                    " (a counter-model found without the SWRL rules satisfies them)"
                }
            } else if stats.completeness_guaranteed() {
                // #552: the shared predicate (`dropped` empty, no give-up, consistency
                // decided and not trusted), as the expression queries read it.
                " (input is pure EL; closure is complete)"
            } else if stats.pure_el_mode && !verdict && stats.universal_role_ordinary {
                // #543: complete for the ordinary reading of the universal role only.
                " (pure EL, but owl:topObjectProperty is read as an ordinary property; \
                 closure is NOT complete for the input)"
            } else if stats.pure_el_mode && !verdict && stats.data_case_split_risk {
                // #589: complete for data ranges read as atoms only.
                " (pure EL, but a data range may need reasoning by cases, which rustdl does \
                 not do; closure is NOT complete for the input)"
            } else if stats.pure_el_mode && !verdict && stats.dropped_axioms > 0 {
                // #540: the closure is complete for what conversion kept, not
                // for the input; a "no" may miss an entailment of a dropped axiom.
                " (pure EL after dropping axioms it could not convert; closure is NOT \
                 complete for the input)"
            } else {
                // #552 review: a pure-EL "no" with nothing dropped is always guaranteed
                // (the pure-EL path neither gives up nor trusts a wedge, and the lazy
                // check flags only positive answers), so it never reaches here.
                debug_assert!(
                    !(stats.pure_el_mode && !verdict && !stats.incomplete),
                    "a pure-EL no that is not guaranteed: {stats:?}"
                );
                if stats.answered_by_saturation {
                    " (closure produced a positive witness)"
                } else {
                    " (closure didn't witness it; tableau adjudicated)"
                }
            };
            if stats.incomplete {
                if is_consistency_query {
                    println!("{sub} ⊑ {sup} : unknown — the consistency check gave up");
                    eprintln!(
                        "warning: no inconsistency was found within budget; that is not a \
                         verdict. {}",
                        consistency_budget_advice(
                            "RUSTDL_QUERY_MAX_NODES (or RUSTDL_MAX_NODES, if set)"
                        )
                    );
                    exit_undecided();
                }
                println!(
                    "{sub} ⊑ {sup} : unknown — tableau gave up (node cap, RUSTDL_QUERY_MAX_NODES)"
                );
                exit_undecided();
            }
            if is_consistency_query {
                note_trusted_wedge_sat(
                    stats.relies_on_trusted_consistency,
                    stats.data_case_split_risk,
                );
                warn_if_complex_disjoint_unverified(stats.complex_disjoint_unverified, "the query");
            } else {
                note_trusted_consistency(&stats);
            }
            println!(
                "{sub} ⊑ {sup} : {answer} — answered by {answered_by}{completeness}",
                answer = if verdict { "yes" } else { "no" },
            );
            warn_consistency_undetermined("explain", stats.consistency_undetermined);
            // #493: as `sat`.
            exit_if_no_verdict(stats.no_verdict);
        }
        Command::Justify {
            file,
            query,
            all,
            max,
            labels,
            laconic,
            json,
        } => {
            let (onto, pm) = parse_ofn_with_pm(&file)?;
            // #619 / #543: one conversion for the dropped axioms and the universal role (a
            // superset of the byte-prefiltered flag, which a prefix cut inside the name hides).
            let (dropped, uro, dcs) = json_out::conversion_block(&onto);
            warn_if_dropped_explaining(&dropped, DROPPED_JUSTIFY);
            note_universal_role(uro);
            note_data_case_split(dcs);
            let q =
                owl_dl_reasoner::justify::parse_query(&query).map_err(|e| anyhow::anyhow!(e))?;
            if json {
                let (outcome, enumeration_complete) = if all {
                    // Probe with `max + 1`: `find_all_*` stops as soon as
                    // `found.len() >= max`, so a returned count of exactly
                    // `max` is ambiguous (genuinely capped, or coincidentally
                    // exhausted). Asking for one more disambiguates: if the
                    // probe still returns `<= max`, the true set is that
                    // small and enumeration is complete; if it returns
                    // `max + 1`, the true set has more and we were capped.
                    // `saturating_add` guards a `max` already at `usize::MAX`
                    // — in that degenerate (effectively-unbounded) case the
                    // probe can't add headroom, so whatever comes back is,
                    // by construction, the full set.
                    let probe_max = max.saturating_add(1);
                    let mut outcome =
                        find_all_justifications_outcome(&onto, &q, probe_max, laconic)?;
                    let js = &mut outcome.justifications;
                    // A probe that gave up during the search may have pruned a
                    // branch, so the set is not known to be full (#396).
                    let enumeration_complete = if outcome.incomplete {
                        js.truncate(max);
                        false
                    } else if !js.iter().all(|j| j.minimal_guaranteed) {
                        // #625: a justification not guaranteed minimal marks a search whose
                        // "not entailed" may have pruned a branch (out of fragment, or the
                        // saturation-only oracle), as `repair`'s `complete` reads it.
                        js.truncate(max);
                        false
                    } else if outcome.saturation_oracle {
                        // #584: a branch probe on the saturation-only oracle prunes
                        // on "not refuted", so a justification may be missing.
                        js.truncate(max);
                        false
                    } else if max == usize::MAX {
                        true
                    } else if js.len() > max {
                        js.truncate(max);
                        false
                    } else {
                        true
                    };
                    (outcome, enumeration_complete)
                } else {
                    (find_one_justification_outcome(&onto, &q, laconic)?, true)
                };
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json_out::build_justify_json(
                        &outcome,
                        &pm,
                        laconic,
                        // #619: complete over the converted ontology only.
                        enumeration_complete && dropped.is_empty(),
                        uro,
                        dcs,
                        dropped.clone(),
                    ))?
                );
                if warn_if_justify_gave_up(&outcome) {
                    exit_undecided();
                }
                return Ok(());
            }
            let label_map = labels.then(|| build_label_map(&onto));
            let render = |j: &owl_dl_reasoner::justify::Justification<RcStr>| {
                let note = if j.minimal_guaranteed {
                    format!("minimal ({})", j.fragment)
                } else {
                    format!("entailing; minimality NOT guaranteed ({})", j.fragment)
                };
                let note = if laconic {
                    format!(
                        "fragments sound; minimal among supported weakenings ({})",
                        j.fragment
                    )
                } else {
                    note
                };
                let kind = if laconic {
                    "laconic justification (structural)"
                } else {
                    "justification"
                };
                println!("# {kind} ({} axioms) — {note}", j.axioms.len());
                for ax in &j.axioms {
                    println!("  {}", ax.as_manchester_with_prefixes(&pm));
                    if let Some(lm) = &label_map {
                        let glosses: Vec<String> = owl_dl_reasoner::justify::component_entities(ax)
                            .into_iter()
                            .filter_map(|iri| {
                                lm.get(&iri)
                                    .map(|l| format!("{} = \"{l}\"", local_name(&iri)))
                            })
                            .collect();
                        if !glosses.is_empty() {
                            println!("      label: {}", glosses.join("; "));
                        }
                    }
                }
            };
            let outcome = if all {
                find_all_justifications_outcome(&onto, &q, max, laconic)?
            } else {
                find_one_justification_outcome(&onto, &q, laconic)?
            };
            let js = &outcome.justifications;
            if outcome.status == Verdict::Unknown {
                println!("unknown (a reasoner check gave up before deciding)");
            } else if js.is_empty() {
                println!("not entailed (no justification)");
            } else if all {
                println!("# {} justification(s)", js.len());
                for j in js {
                    render(j);
                }
            } else {
                render(&js[0]);
            }
            if warn_if_justify_gave_up(&outcome) {
                exit_undecided();
            }
        }
        Command::Repair {
            file,
            query,
            max,
            labels,
        } => {
            use owl_dl_reasoner::justify::component_entities;
            let (onto, pm) = parse_ofn_with_pm(&file)?;
            // #619 / #543: one conversion for the dropped axioms and the universal role (a
            // superset of the byte-prefiltered flag, which a prefix cut inside the name hides).
            let (dropped, uro, dcs) = json_out::conversion_block(&onto);
            warn_if_dropped_explaining(&dropped, DROPPED_REPAIR);
            note_universal_role(uro);
            note_data_case_split(dcs);
            let q =
                owl_dl_reasoner::justify::parse_query(&query).map_err(|e| anyhow::anyhow!(e))?;
            let label_map = labels.then(|| build_label_map(&onto));
            let r = owl_dl_reasoner::find_repairs(&onto, &q, max).context("find_repairs")?;
            // #429: for repair, a trusted "not entailed" in a verification means
            // that repair breaks the query only if the wedge is right.
            if r.relies_on_trusted_consistency {
                eprintln!(
                    "note: a reasoner check answered \"not entailed\" because the consistency \
                     wedge found a model, which is not proven complete and no main-tableau run \
                     verified; {}.",
                    if r.entailed {
                        "a repair shown may break the query only if that model is right, \
                         and may not be minimal"
                    } else {
                        "\"not entailed\" rests on it"
                    }
                );
            }

            if !r.entailed && r.incomplete {
                // #396: the top-level check gave up — not a non-entailment.
                println!("unknown (a reasoner check gave up before deciding)");
                if r.no_verdict {
                    // #462: an internal limit, not the node cap.
                    eprintln!("{NO_VERDICT_NOTE}");
                } else if !r.probe_dropped.is_empty() {
                    note_probe_dropped(&r.probe_dropped);
                } else if r.data_values_undecided {
                    eprintln!("{DATA_VALUES_NOTE}");
                } else {
                    warn_top_level_gave_up(r.depth_capped);
                }
                exit_undecided();
            }
            if !r.entailed {
                println!("not entailed; nothing to repair");
                return Ok(());
            }
            if !r.probe_dropped.is_empty() {
                note_probe_dropped(&r.probe_dropped);
            } else if r.data_values_undecided {
                eprintln!("{DATA_VALUES_NOTE}");
            } else if r.incomplete {
                warn_search_gave_up(r.depth_capped);
            }
            // #396: candidates whose verification gave up are not repairs.
            let note_gave_up = || {
                if r.unverified_gave_up > 0 {
                    println!(
                        "# note: {} candidate(s) dropped (verification gave up — not shown to break the entailment)",
                        r.unverified_gave_up
                    );
                }
            };
            let note_dropped_unverified = || {
                if r.dropped_unverified > 0 {
                    println!(
                        "# note: {} candidate(s) dropped (failed verification — justification set may be incomplete)",
                        r.dropped_unverified
                    );
                }
            };
            if r.repairs.is_empty() {
                println!("entailed, but no verifiable axiom removal found");
                // #584 review: say whether "none found" is complete, as the
                // non-empty path does.
                if !r.complete || !dropped.is_empty() {
                    println!("# (completeness not guaranteed)");
                }
                note_dropped_unverified();
                note_gave_up();
                exit_if_no_verdict(r.no_verdict);
                return Ok(());
            }

            let completeness = if r.complete && !dropped.is_empty() {
                // #619: complete over the converted ontology, not the input.
                "complete w.r.t. the converted ontology (axioms were dropped; see the warning)"
            } else if r.complete {
                "complete"
            } else {
                "w.r.t. found justifications (completeness not guaranteed)"
            };
            println!("# {} minimal repair(s) — {completeness}", r.repairs.len());
            for (i, rep) in r.repairs.iter().enumerate() {
                println!(
                    "repair {} (remove {} axiom(s)){}:",
                    i + 1,
                    rep.remove.len(),
                    if rep.certain { "" } else { UNCERTAIN_REPAIR }
                );
                for ax in &rep.remove {
                    println!("  {}", ax.as_manchester_with_prefixes(&pm));
                    if let Some(lm) = &label_map {
                        let glosses: Vec<String> = component_entities(ax)
                            .into_iter()
                            .filter_map(|iri| {
                                lm.get(&iri)
                                    .map(|l| format!("{} = \"{l}\"", local_name(&iri)))
                            })
                            .collect();
                        if !glosses.is_empty() {
                            println!("      label: {}", glosses.join("; "));
                        }
                    }
                }
            }
            note_dropped_unverified();
            note_gave_up();
            exit_if_no_verdict(r.no_verdict);
        }
        Command::Prove {
            file,
            sub,
            sup,
            verify_proof,
            json,
            source_fallback,
        } => {
            let (onto, pm) = parse_ofn_with_pm(&file)?;
            // #619 / #543: the one conversion the stderr notes and `--json` share (the
            // prover converts again internally).
            let internal = owl_dl_core::convert::convert_ontology(&onto).context("convert")?;
            let dropped = internal.dropped.by_kind().clone();
            let uro = owl_dl_core::top_bottom_roles::universal_role_ordinary(&internal);
            let dcs = owl_dl_core::convert::data_case_split_risk(&internal);
            warn_if_dropped_explaining(&dropped, DROPPED_PROVE);
            note_universal_role(uro);
            note_data_case_split(dcs);
            note_nonsimple_out_of_profile(internal.nonsimple_out_of_profile);
            // A single query, like `subclass` / `explain`: the 500k query cap
            // (#402). It covers the justification fallback too (thread-local).
            let _cap = owl_dl_reasoner::single_query_node_cap();
            // #674: a `state_cap` fallback retries with minimised automata for this one query.
            let _pq = owl_dl_core::nonsimple::per_query_scope();
            let (result, flags) =
                prove_entailment_rcstr_reporting(&onto, &sub, &sup).context("prove_entailment")?;
            let incomplete = flags.incomplete;
            let unknown = matches!(result, ProveEntailmentResult::Unknown);
            // #402: a give-up is never "NOT entailed".
            let warn_gave_up = || {
                if flags.no_verdict {
                    // #462: an internal limit, not the node cap; exit 3 below.
                    eprintln!("{NO_VERDICT_NOTE}");
                } else if unknown {
                    eprintln!(
                        "warning: the reasoner check gave up (node cap: RUSTDL_QUERY_MAX_NODES, or \
                         RUSTDL_MAX_NODES if set) \
                         before deciding whether {sub} ⊑ {sup} holds — this is not a \
                         non-entailment."
                    );
                } else if incomplete {
                    eprintln!(
                        "warning: a reasoner check gave up in the justification fallback (node \
                         cap or deadline), or found no justification: the entailment holds, but \
                         the justification shown may not be minimal, or none was found."
                    );
                }
                note_trusted_consistency_flag(
                    flags.relies_on_trusted_consistency,
                    flags.rules_checked_on_model,
                );
                if flags.kb_inconsistent {
                    eprintln!(
                        "note: the ontology is inconsistent, so {sub} ⊑ {sup} holds vacuously; \
                         the justification shown, if any, is an inconsistency core, as \
                         `rustdl justify <file> inconsistent` searches for."
                    );
                }
            };
            if json {
                let mut prove_json =
                    json_out::build_prove_json(&result, flags, &onto, &internal, &pm)
                        .context("rendering prove --json proof tree")?;
                // Only for a proof a source-only consumer would refuse anyway, so the extra
                // search (unbounded in time; the node cap bounds each probe) never delays a
                // proof that could be shown. An incomplete source-only proof is not covered.
                if source_fallback && prove_json.proof_uses_non_source_axioms == Some(true) {
                    add_source_fallback(&mut prove_json, &onto, &sub, &sup, &pm);
                }
                println!("{}", serde_json::to_string_pretty(&prove_json)?);
                warn_gave_up();
                if unknown || flags.no_verdict {
                    exit_undecided();
                }
                return Ok(());
            }
            match result {
                ProveEntailmentResult::SaturatorProof(data) => {
                    let root = &data.root;
                    // Render using the internal vocabulary and synthetic defs.
                    // The internal ontology converted above (rendering + content check).
                    if verify_proof {
                        // Use content-checking variant: validates axiom-ref content, not just range.
                        match owl_dl_reasoner::check_proof_with_content(root, &internal) {
                            Ok(()) => eprintln!("# proof verified OK (content-validated)"),
                            Err(e) => eprintln!("# proof check FAILED: {e}"),
                        }
                    }
                    let proof_text = render_proof_with_defs(
                        root,
                        Some(&internal.vocabulary),
                        Some(&data.trace.synthetic_defs),
                        0,
                    );
                    fn count_proof_nodes(node: &owl_dl_reasoner::ProofNode) -> usize {
                        1 + node.premises.iter().map(count_proof_nodes).sum::<usize>()
                    }
                    println!("# step proof ({} steps):", count_proof_nodes(root));
                    print!("{proof_text}");
                    // Collect all axiom refs across the whole proof tree.
                    fn collect_axiom_refs(node: &owl_dl_reasoner::ProofNode, out: &mut Vec<usize>) {
                        for ax in &node.axiom_refs {
                            if !out.contains(&ax.0) {
                                out.push(ax.0);
                            }
                        }
                        for premise in &node.premises {
                            collect_axiom_refs(premise, out);
                        }
                    }
                    let gaps = owl_dl_reasoner::proof_gaps(root);
                    if !gaps.is_empty() {
                        println!(
                            "# WARNING: proof incomplete: {} gap(s) where the cited axioms do \
                             not complete the derivation (marked above); the entailment holds \
                             but this proof does not show every axiom it rests on",
                            gaps.len()
                        );
                    }
                    let mut all_refs: Vec<usize> = Vec::new();
                    collect_axiom_refs(root, &mut all_refs);
                    all_refs.sort_unstable();
                    if !all_refs.is_empty() {
                        // #539: the axioms conversion added from the OWL semantics
                        // (`InternalOntology::builtin`) are not the source's: they are
                        // left out of the count and cited as built-in facts.
                        println!(
                            "# axiom provenance ({} axioms in ontology):",
                            internal.axioms.len().saturating_sub(internal.builtin.len())
                        );
                        for idx in all_refs {
                            if let Some(ax) = internal.axioms.get(idx) {
                                if let Some((_, lics)) =
                                    internal.builtin_licenses.iter().find(|(b, _)| b == ax)
                                {
                                    // #543 part 2: it holds given source axioms; name them.
                                    let at: Vec<String> = lics
                                        .iter()
                                        .map(|lic| {
                                            internal
                                                .axioms
                                                .iter()
                                                .position(|a| a == lic)
                                                .map_or_else(
                                                    || "?".to_owned(),
                                                    |i| format!("axiom[{i}]"),
                                                )
                                        })
                                        .collect();
                                    println!(
                                        "  axiom[{idx}] (built-in, licensed by source {}): {ax:?}",
                                        at.join(", ")
                                    );
                                } else if internal.builtin.contains(ax) {
                                    println!(
                                        "  axiom[{idx}] (built-in: OWL semantics, not in the \
                                         source): {ax:?}"
                                    );
                                } else {
                                    println!("  axiom[{idx}]: {ax:?}");
                                }
                            }
                        }
                    }
                }
                // #427: a tautology (`C ⊑ owl:Thing`, `owl:Nothing ⊑ C`) needs no axioms.
                ProveEntailmentResult::JustificationFallback(j)
                    if j.axioms.is_empty() && j.minimal_guaranteed =>
                {
                    println!(
                        "# {sub} SubClassOf {sup} holds in every ontology \
                         (owl:Thing / owl:Nothing): no axioms needed"
                    );
                }
                ProveEntailmentResult::JustificationFallback(j) => {
                    println!(
                        "# step proof unavailable (out of EL saturation fragment); \
                         axiom justification:"
                    );
                    if j.axioms.is_empty() {
                        println!("  (no justification available)");
                    } else {
                        for ax in &j.axioms {
                            println!("  {}", ax.as_manchester_with_prefixes(&pm));
                        }
                        if !j.minimal_guaranteed {
                            println!("  (entailing; minimality NOT guaranteed)");
                        }
                    }
                }
                ProveEntailmentResult::NotEntailed => {
                    println!("NOT entailed: {sub} SubClassOf {sup} does not hold in this ontology");
                }
                ProveEntailmentResult::Unknown => {
                    println!(
                        "unknown: {sub} SubClassOf {sup} was not decided (a reasoner check gave up)"
                    );
                }
            }
            warn_gave_up();
            if unknown || flags.no_verdict {
                exit_undecided();
            }
        }
        Command::Diagnose {
            file,
            all,
            max,
            labels,
        } => {
            use owl_dl_reasoner::justify::{
                component_entities, find_all_justifications_reporting,
                find_one_justification_reporting,
            };
            let (onto, pm) = parse_ofn_with_pm(&file)?;
            // #619 / #543: one conversion for the dropped axioms and the universal role (a
            // superset of the byte-prefiltered flag, which a prefix cut inside the name hides).
            let (dropped, uro, dcs) = json_out::conversion_block(&onto);
            warn_if_dropped_explaining(&dropped, DROPPED_DIAGNOSE);
            note_universal_role(uro);
            note_data_case_split(dcs);
            let label_map = labels.then(|| build_label_map(&onto));

            // Shared renderer for a justification (mirrors the `justify` handler).
            let render = |j: &owl_dl_reasoner::justify::Justification<RcStr>, indent: &str| {
                let note = if j.minimal_guaranteed {
                    format!("minimal ({})", j.fragment)
                } else {
                    format!("entailing; minimality NOT guaranteed ({})", j.fragment)
                };
                println!("{indent}justification ({} axioms) — {note}", j.axioms.len());
                for ax in &j.axioms {
                    println!("{indent}  {}", ax.as_manchester_with_prefixes(&pm));
                    if let Some(lm) = &label_map {
                        let glosses: Vec<String> = component_entities(ax)
                            .into_iter()
                            .filter_map(|iri| {
                                lm.get(&iri)
                                    .map(|l| format!("{} = \"{l}\"", local_name(&iri)))
                            })
                            .collect();
                        if !glosses.is_empty() {
                            println!("{indent}      label: {}", glosses.join("; "));
                        }
                    }
                }
            };

            // #462: a justification search's deadline-free `NoVerdict`. Its note is
            // printed by `warn_if_justify_gave_up`; the command exits 3 at the end.
            let justify_no_verdict = std::cell::Cell::new(false);
            // Render either one or all justifications for an entailment.
            let render_q = |q: &Entailment, indent: &str| -> anyhow::Result<()> {
                let outcome = if all {
                    find_all_justifications_reporting(&onto, q, max)
                        .context("find_all_justifications")?
                } else {
                    find_one_justification_reporting(&onto, q).context("find_one_justification")?
                };
                if outcome.status == Verdict::Unknown {
                    println!("{indent}(unknown: a reasoner check gave up before deciding)");
                } else if outcome.justifications.is_empty() {
                    println!("{indent}(no justification found)");
                }
                for j in &outcome.justifications {
                    render(j, indent);
                }
                // #396: the stderr warning, once per justified entailment.
                warn_if_justify_gave_up(&outcome);
                if outcome.no_verdict {
                    justify_no_verdict.set(true);
                }
                Ok(())
            };

            let _limit = owl_dl_reasoner::one_check_limit();
            let d = owl_dl_reasoner::diagnose(&onto).context("diagnose")?;
            // #462: exit 3 if any deadline-free probe ended in `NoVerdict`; #449's note
            // once (a justification search already printed its own).
            let exit_if_diagnose_no_verdict = || {
                if justify_no_verdict.get() {
                    exit_undecided();
                }
                exit_if_no_verdict(d.no_verdict);
            };
            println!("# diagnose: {}", file.display());
            if d.consistency_gave_up {
                eprintln!(
                    "warning: every class is unsatisfiable and the consistency check gave up \
                     (#396): `consistent` below is not witnessed, and the ontology may be \
                     inconsistent."
                );
            }
            warn_if_invalid_models_undecided(d.invalid_models_undecided);
            let other_cuts = d.unsat_probes_cut - d.invalid_models_undecided;
            if other_cuts > 0 {
                eprintln!(
                    "warning: {} class(es) hit the node cap (RUSTDL_MAX_NODES){} in their \
                     unsatisfiability check and were treated as satisfiable (#396): \
                     unsatisfiable classes may be missing below.",
                    other_cuts,
                    if d.no_verdict {
                        " or ended without a verdict (NoVerdict)"
                    } else {
                        ""
                    }
                );
            }

            if !d.consistent {
                println!("# consistency: INCONSISTENT");
                println!("## responsible axioms:");
                render_q(&Entailment::Inconsistent, "  ")?;
                exit_if_diagnose_no_verdict();
                return Ok(());
            }

            if d.consistency_gave_up {
                println!("# consistency: consistent (NOT witnessed: the check gave up)");
            } else {
                println!("# consistency: consistent{}", over_converted(&dropped));
            }
            // #752: classify's completeness signals, which the unsat list inherits.
            if d.unsat_list_may_be_incomplete() {
                println!(
                    "# completeness: NOT guaranteed, unsatisfiable classes may be missing \
                     (trusted-Sat refutations: {}, unencoded-chain block Sats: {})",
                    d.trusted_sat_refutations, d.unencoded_chain_block_sats
                );
            }
            warn_if_unsat_list_incomplete(&d, "diagnose");
            note_trusted_wedge_consistency("diagnose", d.relies_on_trusted_consistency);
            warn_if_complex_disjoint_unverified(d.complex_disjoint_unverified, "diagnose");
            if d.all_unsat.is_empty() {
                if d.unsat_probes_cut > 0 {
                    println!(
                        "# coherent: no unsatisfiable class found ({} check(s) gave up)",
                        d.unsat_probes_cut
                    );
                } else if d.unsat_list_may_be_incomplete() {
                    // #752: not a coherence claim; the list is not guaranteed complete.
                    println!(
                        "# no unsatisfiable class found (not guaranteed complete){}",
                        over_converted(&dropped)
                    );
                } else {
                    println!(
                        "# coherent: no unsatisfiable classes{}",
                        over_converted(&dropped)
                    );
                }
                exit_if_diagnose_no_verdict();
                return Ok(());
            }
            println!(
                "# unsatisfiable: {}  ({} root, {} derived)",
                d.all_unsat.len(),
                d.roots.len(),
                d.derived.len()
            );

            println!("\n## ROOT unsatisfiable classes (fix these first)");
            for r in &d.roots {
                println!("ROOT  {r}");
                render_q(&Entailment::Unsatisfiable { class: r.clone() }, "  ")?;
                if let Some(deps) = d.root_derives.get(r)
                    && !deps.is_empty()
                {
                    println!("  derives: {}", deps.join(", "));
                }
            }

            if !d.derived.is_empty() {
                println!(
                    "\n## DERIVED unsatisfiable classes (likely resolve once roots are fixed)"
                );
                for dc in &d.derived {
                    println!("DERIVED {}   <= {}", dc.iri, dc.roots.join(", "));
                }
            }
            exit_if_diagnose_no_verdict();
        }
        Command::Report {
            file,
            output,
            labels,
            max_roots,
        } => {
            let (onto, pm) = parse_ofn_with_pm(&file)?;
            // #619 / #543: one conversion for the dropped axioms and the universal role (a
            // superset of the byte-prefiltered flag, which a prefix cut inside the name hides).
            let (dropped, uro, dcs) = json_out::conversion_block(&onto);
            warn_if_dropped_explaining(&dropped, DROPPED_DIAGNOSE);
            note_universal_role(uro);
            note_data_case_split(dcs);
            let label_map = labels.then(|| build_label_map(&onto));
            let report = report::build_report(&onto, file.display().to_string(), max_roots)?;
            warn_if_invalid_models_undecided(report.invalid_models_undecided);
            // #462: a `NoVerdict` gets #449's note at exit instead of the node-cap warning.
            if report.incomplete && !report.no_verdict {
                // The report justifies unsatisfiable classes only: no instance check, so
                // no depth cut (#510).
                warn_search_gave_up(false);
            }
            if report.data_values_undecided {
                eprintln!("{DATA_VALUES_NOTE}");
            }
            let html = report::render_html(&report, &pm, label_map.as_ref());
            match output {
                Some(path) => {
                    std::fs::write(&path, html)
                        .with_context(|| format!("writing report to {}", path.display()))?;
                    eprintln!("report written to {}", path.display());
                }
                None => println!("{html}"),
            }
            exit_if_no_verdict(report.no_verdict);
        }
        Command::TboxStats { file } => {
            let onto = parse_ofn(&file)?;
            // Timed so a volume scan can see a conversion that grows in WALL without
            // growing in rule count — the v0.3.27/v0.3.29 conversion-DNF signature.
            // Covers convert + NNF + absorb + told-table build, i.e. everything
            // `tbox_stats` does; parsing is deliberately outside.
            let t0 = std::time::Instant::now();
            let stats = owl_dl_reasoner::tbox_stats(&onto).context("tbox_stats")?;
            let convert_ms = t0.elapsed().as_millis();
            println!("# convert_ms:           {convert_ms}");
            println!("# concept_rules:        {}", stats.concept_rules);
            println!("# told_super_edges:     {}", stats.told_super_edges);
            println!("# told_disjoint_pairs:  {}", stats.told_disjoint_pairs);
            println!("# tbox_only_individuals:{}", stats.tbox_only_individuals);
            // MEASUREMENT (RUSTDL_DKEY_SPLIT_STATS=1): how many DKey-disjointness
            // pairs the proposed collapse/broadcast split would drop. Report-only.
            if std::env::var("RUSTDL_DKEY_SPLIT_STATS").is_ok_and(|v| v != "0") {
                use std::sync::atomic::Ordering;
                let total = owl_dl_core::convert::DKEY_SPLIT_TOTAL.load(Ordering::Relaxed);
                let drop = owl_dl_core::convert::DKEY_SPLIT_WOULD_DROP.load(Ordering::Relaxed);
                println!("# dkey_pairs_total:     {total}");
                println!("# dkey_pairs_would_drop:{drop}");
            }
            println!("# nominal_rules:        {}", stats.nominal_rules);
            println!("# role_rules_guarded:   {}", stats.role_rules_guarded);
            println!("# role_rules_unguarded: {}", stats.role_rules_unguarded);
            println!("# residual_gcis:        {}", stats.residual_gcis);
            println!("#   residual_or:        {}", stats.residual_or_count);
            println!("#   residual_atomic:    {}", stats.residual_atomic_count);
            println!("#   residual_other:     {}", stats.residual_other_count);
            println!("# concept_rule_or:      {}", stats.concept_rule_or_count);
        }
        Command::ResidualTriggers { file } => {
            let onto = parse_ofn(&file)?;
            let stats =
                owl_dl_reasoner::residual_trigger_stats(&onto).context("residual_trigger_stats")?;
            println!("# residuals_total:    {}", stats.total);
            println!("# eager:              {}", stats.eager);
            println!("# defer_or:           {}", stats.defer_or);
            println!("# defer_not:          {}", stats.defer_not);
            println!("# defer_all:          {}", stats.defer_all);
            println!(
                "# eager_∃_cardinal:   {}",
                stats.eager_exists_or_cardinality
            );
            println!("# deferred_total:     {}", stats.deferred());
            #[allow(clippy::cast_precision_loss)]
            let frac = if stats.total == 0 {
                0.0
            } else {
                stats.deferred() as f64 / stats.total as f64
            };
            println!("# deferred_fraction:  {:.1}%", frac * 100.0);
        }
        Command::ResidualAbsorbability { file, tsv } => {
            let onto = parse_ofn(&file)?;
            let s = owl_dl_reasoner::residual_absorbability_stats(&onto)
                .context("residual_absorbability_stats")?;
            if tsv {
                // name residual_gcis domain binary nominal card_n_gt_1
                // qualified genuinely concept_rules concept_rule_or
                // concept_rule_or_with_extra_not_atomic
                println!(
                    "tsv:\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    file.file_stem().unwrap_or_default().to_string_lossy(),
                    s.residual_gcis,
                    s.domain_absorbable,
                    s.binary_absorbable,
                    s.nominal_absorbable,
                    s.card_antecedent_n_gt_1,
                    s.qualified_exists_antecedent,
                    s.genuinely_disjunctive,
                    s.concept_rules,
                    s.concept_rule_or,
                    s.concept_rule_or_with_extra_not_atomic,
                    s.concept_rule_or_guard_manufacturable,
                    s.concept_rule_or_guard_manufacturable_card_ge2_only,
                    s.concept_rule_or_guard_manufacturable_complex_only,
                    s.concept_rule_or_guard_manufacturable_synthetic_only,
                    s.distinct_shared_triggers,
                    s.shared_triggers_ge5,
                    s.max_disjunctive_rules_per_trigger,
                );
            } else {
                println!("# residual_gcis:                {}", s.residual_gcis);
                println!("#   domain_absorbable:          {}", s.domain_absorbable);
                println!("#   binary_absorbable:          {}", s.binary_absorbable);
                println!("#   nominal_absorbable:         {}", s.nominal_absorbable);
                println!(
                    "#   card_antecedent_n_gt_1:     {}  (UNSOUND to absorb as domain)",
                    s.card_antecedent_n_gt_1
                );
                println!(
                    "#   qualified_exists_antecedent:{}  (needs a filler check)",
                    s.qualified_exists_antecedent
                );
                println!(
                    "#   genuinely_disjunctive:      {}",
                    s.genuinely_disjunctive
                );
                println!("# removed_by_domain:            {}", s.removed_by_domain());
                println!(
                    "# removed_by_domain_and_binary: {}",
                    s.removed_by_domain_and_binary()
                );
                println!(
                    "# zero_residuals_under_domain:  {}",
                    s.zero_residuals_under_domain()
                );
                println!("# concept_rules:                {}", s.concept_rules);
                println!("#   conclusion_is_or:           {}", s.concept_rule_or);
                println!(
                    "#   ..with extra ¬Atomic:       {}  (binary-absorption candidates)",
                    s.concept_rule_or_with_extra_not_atomic
                );
                println!(
                    "#   ..guard_mfg tierA:          {}  (∃r.F / ≥1 r.F, F named atomic)",
                    s.concept_rule_or_guard_manufacturable
                );
                println!(
                    "#   ..guard_mfg tierB only:     {}  (≥k r.F, k≥2, F named atomic)",
                    s.concept_rule_or_guard_manufacturable_card_ge2_only
                );
                println!(
                    "#   ..guard_mfg tierC only:     {}  (complex filler — recursive minting)",
                    s.concept_rule_or_guard_manufacturable_complex_only
                );
                println!(
                    "#   ..synthetic filler only:    {}",
                    s.concept_rule_or_guard_manufacturable_synthetic_only
                );
                println!(
                    "#   ..guard_mfg any tier:       {}",
                    s.guard_manufacturable_any_tier()
                );
                println!(
                    "# all_or_manufacturable tierA:  {}",
                    s.all_or_rules_guard_manufacturable()
                );
                println!(
                    "# all_or_manufacturable any:    {}",
                    s.all_or_rules_guard_manufacturable_any_tier()
                );
                println!(
                    "# distinct_shared_triggers:     {}  (≥2 disjunctive rules)",
                    s.distinct_shared_triggers
                );
                println!("#   ..with ≥5:                  {}", s.shared_triggers_ge5);
                println!(
                    "# max_rules_per_trigger:        {}",
                    s.max_disjunctive_rules_per_trigger
                );
            }
        }
        Command::NonsimpleReport { file } => {
            let onto = parse_ofn(&file)?;
            let report = owl_dl_reasoner::nonsimple_report(&onto).context("nonsimple_report")?;
            println!("{report}");
        }
        Command::NonsimpleEncode {
            file,
            out,
            raw,
            drop_chains,
        } => {
            let onto = parse_ofn(&file)?;
            let (doc, marker) = owl_dl_reasoner::nonsimple_encode_ofn(&onto, raw, drop_chains)
                .context("nonsimple_encode")?;
            std::fs::write(&out, doc).with_context(|| format!("writing {}", out.display()))?;
            println!("{marker}");
        }
        Command::ClauseStats { file } => {
            let onto = parse_ofn(&file)?;
            let stats = owl_dl_reasoner::clause_stats(&onto).context("clause_stats")?;
            println!("# clauses_total:    {}", stats.total);
            println!("# horn:             {}", stats.horn);
            println!("# disjunctive:      {}", stats.disjunctive);
            println!("# bottom_headed:    {}", stats.bottom_headed);
            println!("# with_exists_head: {}", stats.with_exists_head);
            println!("# deferred:         {}", stats.deferred);
            println!("# decomposed:       {}", stats.decomposed);
            println!("# refused:          {}", stats.refused);
            let census =
                owl_dl_reasoner::clause_deferred_census(&onto).context("deferred_census")?;
            for (kind, count) in census {
                println!("#   deferred[{kind}]: {count}");
            }
        }
        Command::HyperSat {
            file,
            depth,
            per_class_timeout_ms,
        } => {
            use owl_dl_reasoner::HyperResult;
            let onto = parse_ofn(&file)?;
            // Coarse syntactic feature scan — adequate for the SP2-soundness
            // gate question "are inverse/nominal present?"; do not
            // over-engineer beyond a `Debug`-string substring check.
            let mut has_inverse = false;
            let mut has_nominal = false;
            let mut has_card = false;
            for ac in &onto {
                let s = format!("{:?}", ac.component);
                if s.contains("InverseObjectProperties") || s.contains("ObjectInverseOf") {
                    has_inverse = true;
                }
                if s.contains("ObjectOneOf") || s.contains("ObjectHasValue") {
                    has_nominal = true;
                }
                if s.contains("ObjectMinCardinality")
                    || s.contains("ObjectMaxCardinality")
                    || s.contains("ObjectExactCardinality")
                {
                    has_card = true;
                }
            }
            println!("# features: inverse={has_inverse} nominal={has_nominal} card={has_card}");
            let timeout = (per_class_timeout_ms > 0)
                .then(|| std::time::Duration::from_millis(per_class_timeout_ms));
            let probe = owl_dl_reasoner::hyper_sat_probe(&onto, depth, timeout)
                .context("hyper_sat_probe")?;
            let cs = &probe.clause_stats;
            println!("# PERFORMANCE PROBE (not a soundness claim):");
            println!(
                "#   clausifier defers {} axiom(s); dropping them only",
                cs.deferred
            );
            println!("#   removes constraints, so Unsat is sound for the full");
            println!("#   ontology but Sat is NOT. See hypertableau-scoping.md §H2b.");
            println!("# clauses_total:    {}", cs.total);
            println!("# disjunctive:      {}", cs.disjunctive);
            println!("# deferred:         {}", cs.deferred);
            println!("# depth_cap:        {depth}");
            println!(
                "# per_class_timeout: {}",
                if per_class_timeout_ms == 0 {
                    "none".to_string()
                } else {
                    format!("{per_class_timeout_ms}ms")
                }
            );

            let n = probe.results.len();
            let (mut sat, mut unsat, mut stalled) = (0u64, 0u64, 0u64);
            // "branched" = a class whose decision actually exercised
            // hypertableau branching (the only ones that say anything
            // about the engine vs. the default's per-class sat).
            let mut branched = 0u64;
            let mut branched_walls: Vec<f64> = Vec::new();
            let mut total_wall = 0.0f64;
            let mut max_depth_reached = 0u32;
            let mut total_branches = 0u64;
            let mut total_match_attempts = 0u64;
            let mut total_node_clones = 0u64;
            let mut total_fixpoint_passes = 0u64;
            let mut total_is_blocked_calls = 0u64;
            let mut total_blocks_fired = 0u64;
            let mut total_block_eligible = 0u64;
            for r in &probe.results {
                match r.result {
                    HyperResult::Sat => sat += 1,
                    HyperResult::Unsat => unsat += 1,
                    HyperResult::Stalled => stalled += 1,
                }
                total_wall += r.wall_ms;
                total_branches += r.stats.branches_taken;
                total_match_attempts += r.stats.match_attempts;
                total_node_clones += r.stats.node_clones;
                total_fixpoint_passes += r.stats.fixpoint_passes;
                total_is_blocked_calls += r.stats.is_blocked_calls;
                total_blocks_fired += r.stats.blocks_fired;
                total_block_eligible += r.stats.block_eligible;
                max_depth_reached = max_depth_reached.max(r.stats.max_branch_depth);
                if r.stats.branches_taken > 0 {
                    branched += 1;
                    branched_walls.push(r.wall_ms);
                }
            }
            println!("# classes:          {n}");
            println!("# sat:              {sat}");
            println!("# unsat:            {unsat}");
            println!("# stalled:          {stalled}");
            println!("# total_wall_ms:    {total_wall:.1}");
            println!("# total_branches:   {total_branches}");
            println!("# max_depth_reached:{max_depth_reached}");
            println!("# --- profiling counters (search-quality work) ---");
            println!("# match_attempts:   {total_match_attempts}  (clause×node Horn match tries)");
            println!("# node_clones:      {total_node_clones}  (save/restore — trail target)");
            println!("# fixpoint_passes:  {total_fixpoint_passes}");
            println!("# total_is_blocked_calls: {total_is_blocked_calls}");
            println!("# total_blocks_fired:    {total_blocks_fired}");
            println!("# total_block_eligible:  {total_block_eligible}");
            println!("# classes_branched: {branched}   <-- HEADLINE: only these probe the engine");
            if branched > 0 {
                branched_walls
                    .sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let max = branched_walls.last().copied().unwrap_or(0.0);
                let sum: f64 = branched_walls.iter().sum();
                #[allow(clippy::cast_precision_loss)]
                let mean = sum / branched_walls.len() as f64;
                println!("# branched_wall_ms_mean: {mean:.2}");
                println!("# branched_wall_ms_max:  {max:.2}");
            }
            // The slowest / branchiest classes — the interesting tail.
            let mut by_interest: Vec<&owl_dl_reasoner::HyperSatClassResult> =
                probe.results.iter().collect();
            by_interest.sort_by(|a, b| {
                (b.stats.branches_taken, b.wall_ms.to_bits())
                    .cmp(&(a.stats.branches_taken, a.wall_ms.to_bits()))
            });
            println!("# --- top classes by branching ---");
            for r in by_interest
                .iter()
                .take(15)
                .filter(|r| r.stats.branches_taken > 0)
            {
                println!(
                    "#   {:?} wall={:.2}ms branches={} (disj={} merge={}) restores={} depth={} blk={}/{}  {}",
                    r.result,
                    r.wall_ms,
                    r.stats.branches_taken,
                    r.stats.disj_branches,
                    r.stats.merge_branches,
                    r.stats.restores,
                    r.stats.max_branch_depth,
                    r.stats.blocks_fired,
                    r.stats.block_eligible,
                    r.iri,
                );
            }
        }
        Command::HyperClassifyProbe {
            file,
            depth,
            per_pair_timeout_ms,
            dump_subsumptions,
        } => {
            let onto = parse_ofn(&file)?;
            let timeout = (per_pair_timeout_ms > 0)
                .then(|| std::time::Duration::from_millis(per_pair_timeout_ms));
            let probe = owl_dl_reasoner::hyper_subsumption_probe(&onto, depth, timeout)
                .context("hyper_subsumption_probe")?;
            let cs = &probe.clause_stats;
            println!("# PERFORMANCE PROBE (not a complete classifier):");
            println!(
                "#   clausifier defers {} axiom(s); Unsat (subsumption",
                cs.deferred
            );
            println!("#   holds) is sound for the full ontology, 'not subsumed'");
            println!("#   is NOT. subsumptions is a sound LOWER BOUND on the");
            println!("#   true hierarchy. See hypertableau-scoping.md §H2c.");
            println!("# clauses_total:    {}", cs.total);
            println!("# disjunctive:      {}", cs.disjunctive);
            println!("# deferred:         {}", cs.deferred);
            println!("# depth_cap:        {depth}");
            println!(
                "# per_pair_timeout: {}",
                if per_pair_timeout_ms == 0 {
                    "none".to_string()
                } else {
                    format!("{per_pair_timeout_ms}ms")
                }
            );
            println!("# complements:      {}", probe.complements_introduced);
            println!("# pairs_tested:     {}", probe.pairs_tested);
            println!(
                "# pairs_via_expansion: {}   (H3b ¬sup; rest used bare-complement fallback)",
                probe.pairs_via_expansion
            );
            println!(
                "# subsumptions:     {}   (sound lower bound)",
                probe.subsumptions
            );
            println!(
                "# pairs_branched:   {}   <-- HEADLINE: only these probe the engine",
                probe.pairs_branched
            );
            println!("# stalled:          {}", probe.stalled);
            println!("# max_depth_reached:{}", probe.max_branch_depth);
            println!("# total_wall_ms:    {:.1}", probe.total_wall_ms);
            // Sum profiling counters across retained pairs — diff
            // between blocking modes localises the perf bottleneck.
            {
                let mut tot_blocked = 0_u64;
                let mut tot_compares = 0_u64;
                let mut tot_matches = 0_u64;
                let mut tot_fired = 0_u64;
                let mut tot_eligible = 0_u64;
                for r in &probe.results {
                    tot_blocked += r.stats.is_blocked_calls;
                    tot_compares += r.stats.block_compares;
                    tot_matches += r.stats.match_attempts;
                    tot_fired += r.stats.blocks_fired;
                    tot_eligible += r.stats.block_eligible;
                }
                println!("# is_blocked_calls (sum retained):  {tot_blocked}");
                println!("# block_eligible  (sum retained):  {tot_eligible}");
                println!(
                    "# blocks_fired    (sum retained):  {tot_fired}  <-- blocking that actually caps the model"
                );
                println!("# block_compares  (sum retained):  {tot_compares}");
                println!("# match_attempts  (sum retained):  {tot_matches}");
            }
            // Wall-distribution histogram over branched pairs — answers
            // "how many pairs are slow?" for the HF5 wiring decision.
            {
                let bins = [10.0_f64, 100.0, 500.0, 1000.0, 2000.0, 5000.0];
                let labels = [
                    "<10ms",
                    "<100ms",
                    "<500ms",
                    "<1s",
                    "<2s",
                    "<5s",
                    ">=5s/stall",
                ];
                let mut counts = [0usize; 7];
                for r in probe.results.iter().filter(|r| r.stats.branches_taken > 0) {
                    let idx = bins.iter().position(|&b| r.wall_ms < b).unwrap_or(6);
                    counts[idx] += 1;
                }
                println!("# --- branched-pair wall histogram ---");
                for (lab, c) in labels.iter().zip(counts.iter()) {
                    println!("#   {lab:>11}: {c}");
                }
            }
            // Slowest / branchiest pairs — the interesting tail.
            let mut by_interest: Vec<&owl_dl_reasoner::HyperSubResult> = probe
                .results
                .iter()
                .filter(|r| r.stats.branches_taken > 0)
                .collect();
            by_interest.sort_by(|a, b| {
                (b.stats.branches_taken, b.wall_ms.to_bits())
                    .cmp(&(a.stats.branches_taken, a.wall_ms.to_bits()))
            });
            if dump_subsumptions {
                for r in &probe.results {
                    if r.result == owl_dl_reasoner::HyperResult::Unsat {
                        println!("S\t{}\t{}", r.sub, r.sup);
                    }
                }
            }
            println!("# --- top pairs by branching ---");
            for r in by_interest.iter().take(15) {
                println!(
                    "#   {:?} wall={:.2}ms branches={} (disj={} merge={}) restores={} depth={}  {} <= {}",
                    r.result,
                    r.wall_ms,
                    r.stats.branches_taken,
                    r.stats.disj_branches,
                    r.stats.merge_branches,
                    r.stats.restores,
                    r.stats.max_branch_depth,
                    r.sub,
                    r.sup,
                );
            }
        }
        Command::LocalityStats { file } => {
            let onto = parse_ofn(&file)?;
            let stats = owl_dl_reasoner::locality_stats(&onto).context("locality_stats")?;
            println!("# classes:    {}", stats.num_classes);
            println!("# components: {}", stats.num_components);
            println!("# largest:    {}", stats.largest_component);
            println!("# singletons: {}", stats.singleton_components);
            // Class counts fit comfortably in f64 mantissa (52 bits)
            // for any realistic ontology; the cast is fine here.
            #[allow(clippy::cast_precision_loss)]
            let dominance = if stats.num_classes == 0 {
                0.0
            } else {
                stats.largest_component as f64 / stats.num_classes as f64
            };
            println!("# dominance:  {:.1}%", dominance * 100.0);
        }
        Command::SharedModel(args) => {
            let onto = parse_ofn(&args.file)?;
            if !shared_model::execute(&args, &onto)? {
                exit_undecided();
            }
        }
        Command::VerifyEl {
            file,
            json,
            max_rounds,
        } => {
            let onto = parse_ofn(&file)?;
            let (dropped, uro, dcs) = json_out::conversion_block(&onto);
            warn_if_dropped(&dropped);
            note_universal_role(uro);
            note_data_case_split(dcs);
            let internal =
                owl_dl_core::convert::convert_ontology(&onto).context("convert_ontology")?;
            let fragment = owl_dl_reasoner::analyze_fragment(&internal);
            if fragment != owl_dl_reasoner::FragmentClassification::PureEl {
                let reason = format!(
                    "out of scope for this checker: not pure-EL (analyze_fragment = {fragment:?})"
                );
                if json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json_out::build_verify_el_json(
                            "unresolved",
                            0,
                            0,
                            Vec::new(),
                            vec![reason],
                            dropped,
                            uro,
                            dcs,
                        ))?
                    );
                } else {
                    println!("unresolved: {reason}");
                }
                std::io::stdout().flush().ok();
                exit_undecided();
            }
            let mut bounds = owl_dl_verify::Bounds::default();
            if let Some(limit) = max_rounds {
                bounds.max_rounds = limit;
            }
            let verdict = match owl_dl_verify::build_model(&internal, &bounds) {
                Err(reason) => owl_dl_verify::Verdict::Unresolved {
                    domain_size: 0,
                    reasons: vec![reason],
                },
                Ok((model, _)) => owl_dl_verify::verify(model, &internal, None).0,
            };
            let verdict = fold_dropped_axioms(verdict, &dropped);
            let verdict = fold_universal_role(verdict, uro);
            let verdict = fold_data_case_split(verdict, dcs);
            let code = verify_el_exit_code(&verdict);
            if json {
                let (violations, unresolved, axioms_checked, domain_size) = match &verdict {
                    owl_dl_verify::Verdict::Verified {
                        axioms_checked,
                        domain_size,
                    } => (Vec::new(), Vec::new(), *axioms_checked, *domain_size),
                    owl_dl_verify::Verdict::Violated {
                        domain_size,
                        violations,
                        unresolved,
                    } => (
                        sorted_verify_el_violations(violations),
                        sorted_debug_strings(unresolved.iter()),
                        0,
                        *domain_size,
                    ),
                    owl_dl_verify::Verdict::Unresolved {
                        domain_size,
                        reasons,
                    } => (
                        Vec::new(),
                        sorted_debug_strings(reasons.iter()),
                        0,
                        *domain_size,
                    ),
                };
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json_out::build_verify_el_json(
                        verify_el_verdict_str(&verdict),
                        domain_size,
                        axioms_checked,
                        violations,
                        unresolved,
                        dropped,
                        uro,
                        dcs,
                    ))?
                );
            } else {
                print_verify_el_text(&verdict);
            }
            std::io::stdout().flush().ok();
            std::process::exit(code);
        }
    }
    Ok(())
}

fn print_realization(r: &Realization) {
    for individual in r.individuals() {
        let leaves = r.most_specific_types(individual);
        if leaves.is_empty() {
            continue;
        }
        println!("{individual}\t{}", leaves.join("\t"));
    }
}

#[cfg(test)]
mod unchecked_models_tests {
    use super::mention_unchecked_models;

    #[test]
    fn unchecked_models_are_mentioned_beside_a_wrong_one_or_when_asked() {
        for (unchecked, invalid, stricter, said) in [
            (3, 0, false, false),
            (3, 1, false, true),
            (3, 0, true, true),
            (0, 1, false, false),
            (0, 1, true, false),
        ] {
            let got = mention_unchecked_models(unchecked, invalid, stricter);
            assert_eq!(got, said, "{unchecked} {invalid} {stricter}");
        }
    }
}

#[cfg(test)]
mod format_detect_tests {
    use super::{OntFormat, detect_format};

    #[test]
    fn ofn_content_with_owl_extension_is_ofn() {
        // The reported bug: ORE 2015 ships OWL-functional syntax with a
        // `.owl` extension. Content must win → OFN, not RDF/XML (which
        // panics on this input).
        let src = "Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\nOntology(<urn:o>)";
        assert_eq!(detect_format(src, Some("owl")), OntFormat::Ofn);
    }

    #[test]
    fn ofn_content_after_comments_and_bom() {
        let src = "\u{feff}# a comment\n\n  Ontology(<urn:o>)\n";
        assert_eq!(detect_format(src, Some("owl")), OntFormat::Ofn);
    }

    #[test]
    fn ofn_extension_still_ofn() {
        let src = "Prefix(:=<urn:#>)\nOntology()";
        assert_eq!(detect_format(src, Some("ofn")), OntFormat::Ofn);
    }

    #[test]
    fn rdf_xml_content_is_rdfxml() {
        let src = "<?xml version=\"1.0\"?>\n<rdf:RDF xmlns:rdf=\"...\">\n</rdf:RDF>";
        assert_eq!(detect_format(src, Some("owl")), OntFormat::RdfXml);
        // even with a misleading .ofn extension, the content wins
        assert_eq!(detect_format(src, Some("ofn")), OntFormat::RdfXml);
    }

    #[test]
    fn owl_xml_root_is_owx_even_with_owl_extension() {
        let src = "<?xml version=\"1.0\"?>\n<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\"/>";
        assert_eq!(detect_format(src, Some("owl")), OntFormat::Owx);
    }

    #[test]
    fn ambiguous_xml_falls_back_to_extension() {
        let src = "<?xml version=\"1.0\"?>\n<something/>";
        assert_eq!(detect_format(src, Some("owx")), OntFormat::Owx);
        assert_eq!(detect_format(src, Some("owl")), OntFormat::RdfXml);
    }

    #[test]
    fn inconclusive_content_trusts_extension() {
        let src = "garbage that is neither";
        assert_eq!(detect_format(src, Some("owx")), OntFormat::Owx);
        assert_eq!(detect_format(src, Some("rdf")), OntFormat::RdfXml);
        assert_eq!(detect_format(src, Some("omn")), OntFormat::Omn);
        assert_eq!(detect_format(src, None), OntFormat::Ofn);
    }

    #[test]
    fn manchester_prefix_header_is_omn() {
        // Manchester uses the colon form `Prefix:` — distinct from OFN's
        // paren form `Prefix(` — so content wins even with a misleading ext.
        let src = "Prefix: : <urn:pizza#>\nOntology: <urn:pizza>\nClass: Pizza";
        assert_eq!(detect_format(src, Some("omn")), OntFormat::Omn);
        assert_eq!(detect_format(src, Some("ofn")), OntFormat::Omn);
    }

    #[test]
    fn manchester_bare_class_frame_is_omn() {
        // A Manchester document may open directly on a frame keyword.
        let src = "# header\n\nClass: Pizza\n    SubClassOf: Food";
        assert_eq!(detect_format(src, Some("omn")), OntFormat::Omn);
    }

    #[test]
    fn ofn_paren_prefix_not_confused_with_manchester() {
        // Regression: the OFN paren form must still win over the Manchester
        // colon sniff (the OFN check runs first and the forms don't collide).
        let src = "Prefix(:=<urn:#>)\nOntology()";
        assert_eq!(detect_format(src, Some("omn")), OntFormat::Ofn);
    }
}

#[cfg(test)]
mod manchester_parse_tests {
    use super::parse_ofn;
    use horned_owl::model::Component;
    use std::io::Write;

    /// The Manchester reader (wired via `OntFormat::Omn`) actually parses a
    /// `.omn` file end-to-end through `parse_ofn` — a content-sniffed
    /// Manchester source yields the expected `SubClassOf` axiom.
    #[test]
    fn parses_manchester_subclass_axiom() {
        let path = std::env::temp_dir().join("rustdl_omn_parse_subclass_test.omn");
        let mut f = std::fs::File::create(&path).expect("create temp .omn");
        write!(
            f,
            "Prefix: : <urn:p#>\nOntology: <urn:p>\nClass: Food\nClass: Pizza\n    SubClassOf: Food\n"
        )
        .expect("write temp .omn");
        drop(f);
        let onto = parse_ofn(&path).expect("parse Manchester ontology");
        let has_subclass = onto
            .iter()
            .any(|ac| matches!(ac.component, Component::SubClassOf(_)));
        std::fs::remove_file(&path).ok();
        assert!(
            has_subclass,
            "expected a SubClassOf axiom parsed from the Manchester source"
        );
    }
}

#[cfg(test)]
mod literal_parse_tests {
    use owl_dl_reasoner::justify::parse_literal_arg;

    #[test]
    fn parse_typed_integer() {
        let (lex, dt) = parse_literal_arg("\"5\"^^xsd:integer");
        assert_eq!(lex, "5");
        assert_eq!(dt, "http://www.w3.org/2001/XMLSchema#integer");
    }

    #[test]
    fn parse_bare_string_defaults_to_xsd_string() {
        let (lex, dt) = parse_literal_arg("\"hi\"");
        assert_eq!(lex, "hi");
        assert_eq!(dt, "http://www.w3.org/2001/XMLSchema#string");
    }

    #[test]
    fn parse_full_iri_datatype() {
        let (lex, dt) = parse_literal_arg("\"2.0\"^^<http://www.w3.org/2001/XMLSchema#double>");
        assert_eq!(lex, "2.0");
        assert_eq!(dt, "http://www.w3.org/2001/XMLSchema#double");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod label_tests {
    use super::{build_label_map, local_name};
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;

    #[test]
    fn local_name_splits_on_hash_and_slash() {
        assert_eq!(local_name("http://x.org/foo#Bar"), "Bar");
        assert_eq!(local_name("http://x.org/path/Baz"), "Baz");
        assert_eq!(local_name("nocolon"), "nocolon");
    }

    #[test]
    fn label_map_picks_up_rdfs_labels_only() {
        let src = "\
Prefix(:=<http://t/>)\n\
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)\n\
Ontology(<http://t/o>\n\
Declaration(Class(:A)) Declaration(Class(:B))\n\
AnnotationAssertion(rdfs:label :A \"Alpha\")\n\
AnnotationAssertion(rdfs:comment :B \"a comment, not a label\")\n\
SubClassOf(:A :B))\n";
        let (o, _): (SetOntology<RcStr>, _) = read_ofn(
            &mut std::io::Cursor::new(src),
            ParserConfiguration::default(),
        )
        .unwrap();
        let m = build_label_map(&o);
        assert_eq!(m.get("http://t/A").map(String::as_str), Some("Alpha"));
        // rdfs:comment is not a label, and B has no label
        assert_eq!(m.get("http://t/B"), None);
    }
}

#[cfg(test)]
mod global_budget_tests {
    use super::global_budget_after_parse;
    use std::time::Duration;

    /// `0` means unbounded, and stays unbounded no matter how long parsing took.
    #[test]
    fn zero_stays_unbounded() {
        assert_eq!(global_budget_after_parse(0, Duration::from_secs(30)), None);
    }

    /// The point of the change: parse time is CHARGED against the budget, so a
    /// 55 s budget after an 11 s parse leaves 44 s — not 55. Deleting the
    /// `saturating_sub` fails here.
    #[test]
    fn parse_time_is_charged_against_the_budget() {
        let budget = Duration::from_secs(55);
        let parse = Duration::from_millis(10_800);
        let left = global_budget_after_parse(55_000, parse).expect("a non-zero budget is bounded");
        assert_eq!(left, Duration::from_millis(44_200));
        assert!(
            left < budget,
            "budget must shrink by the parse, else the flag means 'N ms of reasoning'"
        );
    }

    /// A parse that outspends the whole budget floors at zero rather than
    /// underflowing (a `Duration` subtraction below zero panics) or wrapping to a
    /// huge budget — which would be an unbounded run wearing a deadline.
    #[test]
    fn parse_longer_than_budget_floors_at_zero() {
        assert_eq!(
            global_budget_after_parse(1_000, Duration::from_secs(9)),
            Some(Duration::ZERO)
        );
    }

    /// An instant parse leaves the budget intact — the change must not tax runs
    /// whose input is cheap to read, which is every in-tree fixture.
    #[test]
    fn negligible_parse_leaves_the_budget_intact() {
        let parse = Duration::from_micros(50);
        assert_eq!(
            global_budget_after_parse(30_000, parse),
            Duration::from_secs(30).checked_sub(parse)
        );
    }
}

#[cfg(test)]
mod conversion_fold_tests {
    use owl_dl_verify::{UnresolvedReason, Verdict};

    /// #744: `owl_dl_verify::verify` now records the conversion gaps itself, so the
    /// CLI's folds must not list one twice; a reason it lacks is still added.
    #[test]
    fn a_conversion_fold_does_not_duplicate_a_reason_verify_recorded() {
        let gap = UnresolvedReason::DataKeyNeedsCaseSplit;
        let from_verify = Verdict::Unresolved {
            domain_size: 5,
            reasons: vec![gap.clone()],
        };
        match super::fold_data_case_split(from_verify, true) {
            Verdict::Unresolved { reasons, .. } => assert_eq!(reasons, vec![gap.clone()]),
            other => panic!("{other:?}"),
        }
        match super::fold_data_case_split(
            Verdict::Violated {
                domain_size: 1,
                violations: vec![],
                unresolved: vec![],
            },
            true,
        ) {
            Verdict::Violated { unresolved, .. } => assert_eq!(unresolved, vec![gap.clone()]),
            other => panic!("{other:?}"),
        }
        match super::fold_data_case_split(
            Verdict::Verified {
                axioms_checked: 3,
                domain_size: 5,
            },
            true,
        ) {
            Verdict::Unresolved { reasons, .. } => assert_eq!(reasons, vec![gap]),
            other => panic!("{other:?}"),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod materialized_properties_tests {
    use super::{is_no_verdict, write_materialized_properties};
    use owl_dl_reasoner::ReasonError;

    #[test]
    fn both_sections_are_written() {
        let mut out = Vec::new();
        write_materialized_properties(
            &mut out,
            Ok(vec![("a".into(), "r".into(), "b".into())]),
            || {
                Ok(vec![(
                    "a".into(),
                    "p".into(),
                    "1".into(),
                    "int".into(),
                    String::new(),
                )])
            },
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "# inferred object property assertions\na\tr\tb\n\
             # inferred data property assertions\na\tp\t1\tint\t\n"
        );
    }

    /// #462: an error is the command's error, not an "unavailable" comment with exit 0;
    /// a `NoVerdict` reaches `main`'s #449 net.
    #[test]
    fn an_error_propagates() {
        let mut out = Vec::new();
        let e = write_materialized_properties(&mut out, Err(ReasonError::NoVerdict), || {
            panic!("the data half must not run after the object half failed")
        })
        .unwrap_err();
        assert!(is_no_verdict(&e), "{e:#}");
        assert!(out.is_empty());
        let mut out = Vec::new();
        let e = write_materialized_properties(&mut out, Ok(Vec::new()), || {
            Err(ReasonError::Inconsistent)
        })
        .unwrap_err();
        assert!(!is_no_verdict(&e));
        assert!(
            format!("{e:#}").contains("materialize_data_property_assertions"),
            "{e:#}"
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "# inferred object property assertions\n"
        );
    }
}

#[cfg(test)]
mod top_down_pair_limit_tests {
    use super::top_down_pair_limit;

    #[test]
    fn zero_is_explicitly_unbounded() {
        assert_eq!(
            top_down_pair_limit(0),
            Some(owl_dl_reasoner::UNBOUNDED_PAIR_TIMEOUT)
        );
        assert_eq!(
            top_down_pair_limit(5),
            Some(std::time::Duration::from_millis(5))
        );
    }
}
