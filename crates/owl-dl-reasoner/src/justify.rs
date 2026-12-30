//! Black-box justification: minimal responsible-axiom sets for an entailment,
//! found by re-checking subsets of the ontology's axioms via the public
//! reasoner API. No engine internals.

use owl_dl_core::nesting::nesting_depth;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use horned_owl::model::{
    AnonymousIndividual, Build, Class, ClassExpression, Component, DataProperty, DeclareClass,
    DeclareNamedIndividual, DifferentIndividuals, EquivalentClasses, ForIRI, Individual, Literal,
    MutableOntology, NegativeDataPropertyAssertion, NegativeObjectPropertyAssertion,
    ObjectProperty, ObjectPropertyAssertion, ObjectPropertyExpression, SameIndividual,
    SubObjectPropertyExpression,
};
use horned_owl::ontology::set::SetOntology;

use crate::ReasonError;
use crate::classify::{FragmentClassification, analyze_fragment};

/// An entailment to justify ("why does this hold?").
#[derive(Debug, Clone)]
pub enum Entailment {
    SubClassOf {
        sub: String,
        sup: String,
    },
    EquivalentClasses {
        a: String,
        b: String,
    },
    DisjointClasses {
        a: String,
        b: String,
    },
    Unsatisfiable {
        class: String,
    },
    InstanceOf {
        individual: String,
        class: String,
    },
    Inconsistent,
    SubObjectProperty {
        sub: String,
        sup: String,
    },
    EquivalentObjectProperties {
        a: String,
        b: String,
    },
    DisjointObjectProperties {
        a: String,
        b: String,
    },
    ObjectPropertyAssertion {
        source: String,
        prop: String,
        target: String,
    },
    SameIndividual {
        a: String,
        b: String,
    },
    DifferentIndividuals {
        a: String,
        b: String,
    },
    SubDataProperty {
        sub: String,
        sup: String,
    },
    EquivalentDataProperties {
        a: String,
        b: String,
    },
    DisjointDataProperties {
        a: String,
        b: String,
    },
    DataPropertyValue {
        source: String,
        prop: String,
        value_lexical: String,
        value_datatype: String,
    },
}

/// Parse a literal argument of the form `"lex"^^<dt>`, `"lex"^^xsd:type`, or
/// `"lex"` (bare string).
///
/// Returns `(lexical, datatype_iri)`.
#[must_use]
pub fn parse_literal_arg(s: &str) -> (String, String) {
    const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
    if let Some(pos) = s.find("^^") {
        let lex_raw = &s[..pos];
        let dt_raw = &s[pos + 2..];
        // Strip surrounding double-quotes from the lexical part.
        let lex = lex_raw.trim_matches('"').to_string();
        // Strip surrounding <> (IRI form) or expand xsd: prefix.
        let dt = if dt_raw.starts_with('<') && dt_raw.ends_with('>') {
            dt_raw[1..dt_raw.len() - 1].to_string()
        } else if let Some(local) = dt_raw.strip_prefix("xsd:") {
            format!("{XSD}{local}")
        } else {
            dt_raw.to_string()
        };
        (lex, dt)
    } else {
        // No datatype: strip surrounding double-quotes, default to xsd:string.
        let lex = s.trim_matches('"').to_string();
        (lex, format!("{XSD}string"))
    }
}

/// Parse a justify/repair query (the CLI's positional `<query…>` words) into an
/// [`Entailment`].
///
/// # Errors
/// Returns a human-readable usage/error string when the query form is not
/// recognized or has the wrong arity.
pub fn parse_query(parts: &[String]) -> Result<Entailment, String> {
    let kind = parts.first().map_or("", String::as_str);
    Ok(match (kind, parts.len()) {
        ("subclass", 3) => Entailment::SubClassOf {
            sub: parts[1].clone(),
            sup: parts[2].clone(),
        },
        ("equivalent", 3) => Entailment::EquivalentClasses {
            a: parts[1].clone(),
            b: parts[2].clone(),
        },
        ("disjoint", 3) => Entailment::DisjointClasses {
            a: parts[1].clone(),
            b: parts[2].clone(),
        },
        ("unsat", 2) => Entailment::Unsatisfiable {
            class: parts[1].clone(),
        },
        ("instance", 3) => Entailment::InstanceOf {
            individual: parts[1].clone(),
            class: parts[2].clone(),
        },
        ("inconsistent", 1) => Entailment::Inconsistent,
        ("subproperty", 3) => Entailment::SubObjectProperty {
            sub: parts[1].clone(),
            sup: parts[2].clone(),
        },
        ("equiv-property", 3) => Entailment::EquivalentObjectProperties {
            a: parts[1].clone(),
            b: parts[2].clone(),
        },
        ("disjoint-property", 3) => Entailment::DisjointObjectProperties {
            a: parts[1].clone(),
            b: parts[2].clone(),
        },
        ("property", 4) => Entailment::ObjectPropertyAssertion {
            source: parts[1].clone(),
            prop: parts[2].clone(),
            target: parts[3].clone(),
        },
        ("same", 3) => Entailment::SameIndividual {
            a: parts[1].clone(),
            b: parts[2].clone(),
        },
        ("different", 3) => Entailment::DifferentIndividuals {
            a: parts[1].clone(),
            b: parts[2].clone(),
        },
        ("subdata-property", 3) => Entailment::SubDataProperty {
            sub: parts[1].clone(),
            sup: parts[2].clone(),
        },
        ("equiv-data-property", 3) => Entailment::EquivalentDataProperties {
            a: parts[1].clone(),
            b: parts[2].clone(),
        },
        ("disjoint-data-property", 3) => Entailment::DisjointDataProperties {
            a: parts[1].clone(),
            b: parts[2].clone(),
        },
        ("data-value", 4) => {
            let (value_lexical, value_datatype) = parse_literal_arg(&parts[3]);
            Entailment::DataPropertyValue {
                source: parts[1].clone(),
                prop: parts[2].clone(),
                value_lexical,
                value_datatype,
            }
        }
        _ => {
            return Err(
                "usage: justify <file> (subclass S T | equivalent A B | disjoint A B | unsat C | \
                 instance I C | inconsistent | subproperty P Q | equiv-property P Q | \
                 disjoint-property P Q | property A P B | same A B | different A B | \
                 subdata-property DP DQ | equiv-data-property DP DQ | \
                 disjoint-data-property DP DQ | data-value A DP V)"
                    .to_string(),
            );
        }
    })
}

const PROBE_IRI: &str = "urn:rustdl-justify-probe";
/// Labels of anonymous individuals: a named one is a value of the variables of SWRL rules, so
/// that `r(x,y) → s(x,y)` would seem to entail `r ⊑ s`.
pub(crate) const PROBE_A: &str = "urn:rustdl-justify-probe-a";
const PROBE_B: &str = "urn:rustdl-justify-probe-b";

/// Diagnostic: count of oracle consistency checks issued this run (set
/// `RUSTDL_JUSTIFY_TRACE=1` to emit one stderr line per check: verdict,
/// wall-ms, and which engine answered).
static JUSTIFY_ORACLE_CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn justify_trace_enabled() -> bool {
    std::env::var_os("RUSTDL_JUSTIFY_TRACE").is_some_and(|v| v == "1")
}

thread_local! {
    /// When set, the [`Entailment::Inconsistent`] oracle uses a saturation-only
    /// consistency check — a SOUND refuter (clash ⇒ genuinely inconsistent;
    /// no-clash ⇒ treated "consistent", i.e. "not refuted") — instead of the
    /// full `is_consistent`, skipping the unbounded wedge/tableau. Enabled for an
    /// `Inconsistent` justification ONLY when the full ontology's inconsistency is
    /// itself saturation-detected, so QuickXplain converges on the (valid)
    /// saturation-conflict. Soundness: with a sound refuter as the oracle, a
    /// false-"consistent" can only cost *minimality* (QX keeps extra axioms),
    /// never validity — the returned set always carries a real clash. So (#584)
    /// a justification found in this mode reports `minimal_guaranteed: false`:
    /// the ABox saturator is incomplete even on EL (no anonymous witnesses, no
    /// `∀` rule), and `h2.ofn` returned 7 axioms where 5 are inconsistent. Set
    /// `RUSTDL_JUSTIFY_SAT_ORACLE=0` to force the full-`is_consistent` oracle.
    static SATURATION_ORACLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// RAII guard enabling [`SATURATION_ORACLE`] for its lifetime (restores prior).
struct SatOracleGuard(bool);
impl SatOracleGuard {
    fn enabled() -> Self {
        Self(SATURATION_ORACLE.with(|c| c.replace(true)))
    }
}
impl Drop for SatOracleGuard {
    fn drop(&mut self) {
        let prev = self.0;
        SATURATION_ORACLE.with(|c| c.set(prev));
    }
}

fn sat_oracle_opt_out() -> bool {
    std::env::var_os("RUSTDL_JUSTIFY_SAT_ORACLE").is_some_and(|v| v == "0")
}

/// `true` iff `onto` is inconsistent by the saturation refuter. SOUND but
/// under-approximate: a clash is a genuine inconsistency; `false` means only
/// "not refuted" (could be consistent, or inconsistent outside the saturation
/// fragment) — never a consistency proof.
fn saturation_inconsistent<A: ForIRI>(onto: &SetOntology<A>) -> bool {
    owl_dl_core::convert::convert_ontology(onto)
        .is_ok_and(|internal| crate::abox_saturation::saturate_abox_consistency(&internal).clash)
}

/// Enable the saturation-only oracle for an `Inconsistent` justification when the
/// full candidate set is saturation-inconsistent (one convert+saturate, ~1.6s).
/// Returns `None` (full-`is_consistent` oracle) otherwise — so non-saturation
/// inconsistencies keep the complete behavior.
fn maybe_saturation_oracle<A: ForIRI>(
    fixed: &[Component<A>],
    all_candidates: &[Component<A>],
    q: &Entailment,
) -> Option<SatOracleGuard> {
    if sat_oracle_opt_out() || !matches!(q, Entailment::Inconsistent) {
        return None;
    }
    if saturation_inconsistent(&ontology_from(fixed, all_candidates)) {
        if justify_trace_enabled() {
            eprintln!(
                "[justify-trace] saturation oracle ENABLED (full inconsistency is saturation-detected)"
            );
        }
        Some(SatOracleGuard::enabled())
    } else {
        None
    }
}

/// A three-valued entailment verdict (#396).
///
/// The reasoner checks under [`entails`] report a GIVE-UP (the live-node cap
/// `RUSTDL_MAX_NODES`, a cut instance probe, a consistency fallback deadline) in
/// its sound direction, which for every [`Entailment`] kind is "not entailed".
/// `Unknown` is that give-up made visible: no entailment was witnessed, but none
/// was refuted either. `Entailed` and `NotEntailed` are definite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The entailment holds (witnessed).
    Entailed,
    /// The entailment does not hold (refuted, with no give-up).
    NotEntailed,
    /// A check gave up before deciding.
    Unknown,
}

impl Verdict {
    /// The verdict of a check answering `holds`, with `gave_up` its give-up flag.
    /// A positive is a witness even when part of the check was cut, so only a
    /// negative is called into question.
    fn from_check(holds: bool, gave_up: bool) -> Self {
        match (holds, gave_up) {
            (true, _) => Self::Entailed,
            (false, false) => Self::NotEntailed,
            (false, true) => Self::Unknown,
        }
    }

    /// The verdict of `self AND second()`: a definite `NotEntailed` on either side
    /// decides, `Entailed` needs both. `second` still runs when `self` is
    /// `Unknown`, since it may be a definite no.
    fn and(self, second: impl FnOnce() -> Result<Self, ReasonError>) -> Result<Self, ReasonError> {
        if self == Self::NotEntailed {
            return Ok(self);
        }
        Ok(match (self, second()?) {
            (_, Self::NotEntailed) => Self::NotEntailed,
            (Self::Entailed, Self::Entailed) => Self::Entailed,
            _ => Self::Unknown,
        })
    }
}

/// Does `onto` entail `q`? `true` only for [`Verdict::Entailed`]: a give-up
/// reads as "not entailed", in its sound direction. Callers that present the
/// answer as a non-entailment should use [`entails_reporting`] instead.
///
/// # Errors
/// Propagates [`ReasonError`] from the underlying reasoner.
/// #427: the class queries whose goal is `⊥`, restated as the dedicated forms,
/// so they get those forms' oracle (the `Inconsistent` arm's saturation mode and
/// #401 consistency inheritance): `C ⊑ owl:Nothing` is `Unsatisfiable(C)`, and
/// `owl:Thing ⊑ owl:Nothing` / `Unsatisfiable(owl:Thing)` are `Inconsistent`.
/// `None` when `q` is already canonical. A named argument is kept as given, so an
/// unknown IRI still errors (in the search's #520 pre-check, or in the oracle).
fn canonical_builtin_query(q: &Entailment) -> Option<Entailment> {
    match q {
        Entailment::SubClassOf { sub, sup } if sup == OWL_NOTHING => Some(if sub == OWL_THING {
            Entailment::Inconsistent
        } else {
            Entailment::Unsatisfiable { class: sub.clone() }
        }),
        Entailment::Unsatisfiable { class } if class == OWL_THING => Some(Entailment::Inconsistent),
        _ => None,
    }
}

thread_local! {
    /// #429: an oracle call answered "not entailed" on a consistency-wedge `Sat`
    /// that no main-tableau run verified (`QueryStats::relies_on_trusted_consistency`
    /// on a not-entailed verdict). Read only through [`with_oracle_trust`], which
    /// clears it on entry; a direct [`entails_reporting`] call outside one (laconic
    /// weakening checks, tests) leaves it set, harmlessly, for the next scope to
    /// clear. Justify is single-threaded, so a thread-local is exact here.
    static ORACLE_TRUSTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Mark the current [`with_oracle_trust`] scope when an oracle verdict is "not
/// entailed" and rests on a trusted wedge `Sat` (#429). An entailed verdict never
/// marks: #401's lent consistency reports the trust whatever the verdict, but only
/// a "not entailed" can be wrong because of it.
fn note_oracle_trust(not_entailed: bool, stats: &crate::QueryStats) {
    if not_entailed && stats.relies_on_trusted_consistency {
        ORACLE_TRUSTED.with(|c| c.set(true));
    }
}

/// Run `f` and report whether any oracle call inside it answered "not entailed"
/// on a trusted wedge `Sat` (#429). Scopes nest: an inner scope's mark also
/// reaches the enclosing one.
pub(crate) fn with_oracle_trust<T>(f: impl FnOnce() -> T) -> (T, bool) {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            ORACLE_TRUSTED.with(|c| c.set(self.0));
        }
    }
    // Also after a panic, as in `with_trusted_cases`.
    let restore = Restore(ORACLE_TRUSTED.with(|c| c.replace(false)));
    let r = f();
    let inner = ORACLE_TRUSTED.with(std::cell::Cell::get);
    drop(restore);
    if inner {
        ORACLE_TRUSTED.with(|c| c.set(true));
    }
    (r, inner)
}

/// Why oracle calls inside a [`with_oracle_cuts`] scope gave up, beyond the plain
/// `Unknown` verdict every give-up answers.
#[allow(clippy::struct_excessive_bools)] // as `JustifyOutcome`
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OracleCuts {
    /// #462: a deadline-free probe ended in `NoVerdict` (an internal limit, likely a
    /// reasoner bug, #449).
    pub(crate) no_verdict: bool,
    /// #510: an instance check's probe hit the tableau's decision-depth limit
    /// ([`crate::InstanceFlags::depth_capped`]), which a larger budget does not recover.
    /// Only the instance check runs under a deadline here; the other oracle checks are
    /// deadline-free, so their depth limit is `no_verdict`.
    pub(crate) depth_capped: bool,
    /// #917: a data property query stayed open because its values may need reasoning by
    /// cases (see `crate::data_probe`).
    pub(crate) data_values: bool,
    /// #918: a "consistent" that needs reasoning by cases over data values was not checked
    /// to the end ([`crate::case_split_limit`]).
    pub(crate) cases: bool,
    /// A "not entailed" is that of an ontology which, with the axioms that ask the query, has a
    /// data range that may need reasoning by cases. No give-up: only `repair` reads it.
    pub(crate) case_risk: bool,
    /// The axioms that conversion dropped only because of a check's own probe axioms
    /// (see `without_probe_drops`), by kind.
    pub(crate) probe_dropped: BTreeMap<String, u64>,
}

/// The larger count of each kind: checks of one search meet the same axioms again.
pub(crate) fn merge_drops(into: &mut BTreeMap<String, u64>, from: &BTreeMap<String, u64>) {
    for (kind, &n) in from {
        let count = into.entry(kind.clone()).or_default();
        *count = n.max(*count);
    }
}

impl OracleCuts {
    fn or(mut self, other: &Self) -> Self {
        merge_drops(&mut self.probe_dropped, &other.probe_dropped);
        Self {
            no_verdict: self.no_verdict || other.no_verdict,
            depth_capped: self.depth_capped || other.depth_capped,
            data_values: self.data_values || other.data_values,
            cases: self.cases || other.cases,
            case_risk: self.case_risk || other.case_risk,
            probe_dropped: self.probe_dropped,
        }
    }
}

thread_local! {
    /// The [`OracleCuts`] of the oracle calls inside the current [`with_oracle_cuts`]
    /// scope. Read only through that scope, which clears it on entry, so one query's
    /// mark never reaches another. Justify is single-threaded, so a thread-local is
    /// exact here.
    static ORACLE_CUTS: std::cell::RefCell<OracleCuts> =
        const {
            std::cell::RefCell::new(OracleCuts {
                no_verdict: false,
                depth_capped: false,
                data_values: false,
                cases: false,
                case_risk: false,
                probe_dropped: BTreeMap::new(),
            })
        };
}

/// Add `cut` to the current scope's.
fn mark_oracle_cut(cut: &OracleCuts) {
    ORACLE_CUTS.with(|c| {
        let merged = c.take().or(cut);
        c.replace(merged);
    });
}

#[cfg(test)]
thread_local! {
    /// Test seam for [`localized_candidates`]: its ⊥-module check behaves as a
    /// depth-cut instance probe. See `module_depth_cut_tests`.
    static TEST_MODULE_DEPTH_CUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// #462: an oracle's deadline-free probe ended in `NoVerdict` (an internal limit, likely
/// a reasoner bug, #449). Mark the current scope and answer `Unknown`, the oracle's
/// existing give-up.
fn oracle_no_verdict() -> Verdict {
    mark_oracle_cut(&OracleCuts {
        no_verdict: true,
        ..OracleCuts::default()
    });
    Verdict::Unknown
}

/// #510: an oracle's instance check was cut by the decision-depth limit. Mark the
/// current scope; the check's verdict is `Unknown` as before.
fn mark_oracle_depth_cut() {
    mark_oracle_cut(&OracleCuts {
        depth_capped: true,
        ..OracleCuts::default()
    });
}

/// #917: a data property query stayed open. Mark the current scope and answer `Unknown`.
pub(crate) fn data_values_undecided() -> Verdict {
    mark_oracle_cut(&OracleCuts {
        data_values: true,
        ..OracleCuts::default()
    });
    Verdict::Unknown
}

thread_local! {
    /// Set in [`with_trusted_cases`].
    static TRUST_CASES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `f`, whose "not entailed" may rest on a check for reasoning by cases that gave up. It
/// is marked as every other ([`OracleCuts::cases`]).
pub(crate) fn with_trusted_cases<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            TRUST_CASES.with(|c| c.set(self.0));
        }
    }
    // Also after a panic: the thread may be a pool's, and go on with another search.
    let _restore = Restore(TRUST_CASES.with(|c| c.replace(true)));
    f()
}

/// #918: the verdict of `check`, one question about consistency. A "not entailed" for which the
/// check for reasoning by cases gave up is marked, and no answer.
fn settled(check: impl FnOnce() -> Result<Verdict, ReasonError>) -> Result<Verdict, ReasonError> {
    let _limit = crate::case_split_limit::search();
    let (verdict, gave_up) = crate::case_split_limit::gives_up(check);
    match verdict? {
        Verdict::NotEntailed if gave_up => Ok(cases_undecided()),
        verdict => Ok(verdict),
    }
}

fn cases_undecided() -> Verdict {
    mark_oracle_cut(&OracleCuts {
        cases: true,
        ..OracleCuts::default()
    });
    if TRUST_CASES.with(std::cell::Cell::get) {
        Verdict::NotEntailed
    } else {
        Verdict::Unknown
    }
}

/// Run `f` and report why oracle calls inside it gave up ([`OracleCuts`]: #462's
/// `NoVerdict`, #510's depth cut). Scopes nest like [`with_oracle_trust`].
pub(crate) fn with_oracle_cuts<T>(f: impl FnOnce() -> T) -> (T, OracleCuts) {
    struct Restore(OracleCuts);
    impl Drop for Restore {
        fn drop(&mut self) {
            ORACLE_CUTS.with(|c| c.replace(std::mem::take(&mut self.0)));
        }
    }
    // Also after a panic, as in `with_trusted_cases`.
    let restore = Restore(ORACLE_CUTS.with(std::cell::RefCell::take));
    let r = f();
    let inner = ORACLE_CUTS.with(std::cell::RefCell::take);
    drop(restore);
    mark_oracle_cut(&inner);
    (r, inner)
}

pub fn entails<A: ForIRI>(onto: &SetOntology<A>, q: &Entailment) -> Result<bool, ReasonError> {
    Ok(entails_reporting(onto, q)? == Verdict::Entailed)
}

/// Does `onto` entail `q`, as a [`Verdict`]? Reduces to the reporting forms of
/// the public reasoner checks. The `DisjointClasses` case injects a fresh probe
/// class `X ≡ a ⊓ b` and checks `X` unsatisfiable (probe = query encoding; never
/// part of a justification).
///
/// # Errors
/// Propagates [`ReasonError`] from the underlying reasoner.
pub fn entails_reporting<A: ForIRI>(
    onto: &SetOntology<A>,
    q: &Entailment,
) -> Result<Verdict, ReasonError> {
    let canonical = canonical_builtin_query(q);
    let q = canonical.as_ref().unwrap_or(q);
    // #428: the class queries error `Inconsistent` on a KB their guard proves
    // inconsistent; there everything is entailed, as for the instance arm below.
    let subclass = |sub: &str, sup: &str| -> Result<Verdict, ReasonError> {
        settled(|| match crate::is_subclass_of_with_stats(onto, sub, sup) {
            Ok((holds, stats)) => {
                note_oracle_trust(!holds, &stats);
                let verdict = Verdict::from_check(holds, stats.incomplete);
                or_inconsistent_by_rule(onto, verdict, &stats)
            }
            Err(ReasonError::Inconsistent) => Ok(Verdict::Entailed),
            Err(ReasonError::NoVerdict) => Ok(oracle_no_verdict()),
            Err(e) => Err(e),
        })
    };
    // With the number of axioms that conversion dropped.
    let unsat = |o: &SetOntology<A>, class: &str| -> Result<(Verdict, u64), ReasonError> {
        let mut dropped = 0;
        let verdict = settled(|| match crate::is_class_satisfiable_with_stats(o, class) {
            Ok((sat, stats)) => {
                note_oracle_trust(sat, &stats);
                dropped = stats.dropped_axioms;
                let verdict = Verdict::from_check(!sat, stats.incomplete);
                or_inconsistent_by_rule(o, verdict, &stats)
            }
            Err(ReasonError::Inconsistent) => Ok(Verdict::Entailed),
            Err(ReasonError::NoVerdict) => Ok(oracle_no_verdict()),
            Err(e) => Err(e),
        })?;
        Ok((verdict, dropped))
    };
    match q {
        Entailment::SubClassOf { sub, sup } => subclass(sub, sup),
        Entailment::EquivalentClasses { a, b } => subclass(a, b)?.and(|| subclass(b, a)),
        // #699: the probe copies the input (derived `Clone`, recursive); sized, or refused.
        Entailment::DisjointClasses { a, b } => crate::on_input_stack(nesting_depth(onto), || {
            let mut probed = onto.clone();
            let build: Build<A> = Build::new();
            probed.insert(Component::EquivalentClasses(EquivalentClasses(vec![
                ClassExpression::Class(build.class(PROBE_IRI)),
                ClassExpression::ObjectIntersectionOf(vec![
                    ClassExpression::Class(build.class(a.as_str())),
                    ClassExpression::Class(build.class(b.as_str())),
                ]),
            ])));
            let (verdict, dropped) = unsat(&probed, PROBE_IRI)?;
            without_probe_drops(onto, &probed, verdict, dropped)
        }),
        Entailment::Unsatisfiable { class } => Ok(unsat(onto, class)?.0),
        // is_instance_of is (class, individual) — class first.
        Entailment::InstanceOf { individual, class } => {
            // #510: never the single query's deep retry: this oracle runs once per
            // QuickXplain step, so a retry budget here would multiply. A depth cut stays
            // `Unknown` plus `depth_capped`, as below.
            let ask = || {
                crate::realize::is_instance_of_reporting_no_depth_fallback(onto, class, individual)
            };
            settled(|| match ask() {
                // Inconsistent ⇒ everything is entailed, as for property assertions above;
                // QuickXplain then returns the inconsistency core (#313).
                Err(ReasonError::Inconsistent) => Ok(Verdict::Entailed),
                Err(ReasonError::NoVerdict) => Ok(oracle_no_verdict()),
                // #493: the instance probe now reports a likely-bug `NoVerdict` as a
                // flag (it used to be the error above); same oracle answer.
                Ok((false, flags)) if flags.no_verdict => Ok(oracle_no_verdict()),
                r => r.map(|(holds, flags)| {
                    // #510: the give-up below (`Unknown`) was the decision-depth limit.
                    if !holds && flags.depth_capped {
                        mark_oracle_depth_cut();
                    }
                    Verdict::from_check(holds, flags.incomplete)
                }),
            })
        }
        Entailment::Inconsistent => settled(|| {
            let sat_mode = SATURATION_ORACLE.with(std::cell::Cell::get);
            if justify_trace_enabled() {
                let n = JUSTIFY_ORACLE_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                let t = std::time::Instant::now();
                // The saturation-only oracle is a sound refuter by design (see
                // [`SATURATION_ORACLE`]), not a give-up: its "not refuted" can cost
                // minimality only, so it is not reported as `Unknown`.
                let (inconsistent, gave_up, engine) = if sat_mode {
                    (saturation_inconsistent(onto), false, "saturation-only")
                } else {
                    let (consistent, stats) = match crate::is_consistent_with_stats(onto) {
                        Err(ReasonError::NoVerdict) => return Ok(oracle_no_verdict()),
                        r => r?,
                    };
                    note_oracle_trust(consistent, &stats);
                    let engine = if stats.answered_by_saturation {
                        "saturation"
                    } else {
                        "wedge/tableau"
                    };
                    (!consistent, stats.incomplete, engine)
                };
                eprintln!(
                    "[justify-trace] call#{n} verdict={} {}ms engine={engine} axioms={}",
                    if inconsistent {
                        "INCONSISTENT"
                    } else {
                        "consistent"
                    },
                    t.elapsed().as_millis(),
                    onto.iter().count()
                );
                Ok(Verdict::from_check(inconsistent, gave_up))
            } else if sat_mode {
                Ok(Verdict::from_check(saturation_inconsistent(onto), false))
            } else {
                let (consistent, stats) = match crate::is_consistent_with_stats(onto) {
                    Err(ReasonError::NoVerdict) => return Ok(oracle_no_verdict()),
                    r => r?,
                };
                note_oracle_trust(consistent, &stats);
                Ok(Verdict::from_check(!consistent, stats.incomplete))
            }
        }),
        Entailment::SubObjectProperty { sub, sup } => {
            let b: Build<A> = Build::new();
            inconsistent_with(
                onto,
                vec![
                    Component::ObjectPropertyAssertion(ObjectPropertyAssertion {
                        ope: ope(&b, sub),
                        from: unnamed(&b, PROBE_A),
                        to: unnamed(&b, PROBE_B),
                    }),
                    Component::NegativeObjectPropertyAssertion(NegativeObjectPropertyAssertion {
                        ope: ope(&b, sup),
                        from: unnamed(&b, PROBE_A),
                        to: unnamed(&b, PROBE_B),
                    }),
                ],
            )
        }
        Entailment::EquivalentObjectProperties { a, b } => entails_reporting(
            onto,
            &Entailment::SubObjectProperty {
                sub: a.clone(),
                sup: b.clone(),
            },
        )?
        .and(|| {
            entails_reporting(
                onto,
                &Entailment::SubObjectProperty {
                    sub: b.clone(),
                    sup: a.clone(),
                },
            )
        }),
        Entailment::DisjointObjectProperties { a, b } => {
            let bld: Build<A> = Build::new();
            inconsistent_with(
                onto,
                vec![
                    Component::ObjectPropertyAssertion(ObjectPropertyAssertion {
                        ope: ope(&bld, a),
                        from: unnamed(&bld, PROBE_A),
                        to: unnamed(&bld, PROBE_B),
                    }),
                    Component::ObjectPropertyAssertion(ObjectPropertyAssertion {
                        ope: ope(&bld, b),
                        from: unnamed(&bld, PROBE_A),
                        to: unnamed(&bld, PROBE_B),
                    }),
                ],
            )
        }
        Entailment::ObjectPropertyAssertion {
            source,
            prop,
            target,
        } => {
            // Union of two sound, monotone oracles (soundness by composition):
            //   (1) the RBox-complete named-individual edge set from
            //       `materialize_object_property_assertions` (transitivity /
            //       symmetry / inverse / SameIndividual folding / ObjectHasValue),
            //       validated FP-free against the HermiT oracle in #26; and
            //   (2) the NegOPA inconsistency probe, which still covers edges
            //       outside that fragment (class-axiom / tableau-derived).
            // The NegOPA probe alone was incomplete for (1) — see issue #28.
            // #739: unchecked (no consistency decision per oracle call); this arm and
            // the probe below decide consistency themselves.
            match crate::materialize_object_property_assertions_unchecked(onto) {
                Ok(edges) => {
                    if edges
                        .iter()
                        .any(|(s, p, t)| s == source && p == prop && t == target)
                    {
                        return Ok(Verdict::Entailed);
                    }
                }
                // Inconsistent ⇒ everything is entailed (matches the probe below).
                Err(ReasonError::Inconsistent) => return Ok(Verdict::Entailed),
                Err(e) => return Err(e),
            }
            let b: Build<A> = Build::new();
            inconsistent_with(
                onto,
                vec![Component::NegativeObjectPropertyAssertion(
                    NegativeObjectPropertyAssertion {
                        ope: ope(&b, prop),
                        from: named(&b, source),
                        to: named(&b, target),
                    },
                )],
            )
        }
        // #538: `a = a` always holds. The probe below cannot show it: its
        // `DifferentIndividuals(a a)` is read as the set `{a}`, which says nothing.
        // Queries keep their pairwise reading (`different a a` asks `a ≠ a`;
        // `disjoint C C` asks whether `C` is unsat); only this probe repeats an operand.
        Entailment::SameIndividual { a, b } if a == b => Ok(Verdict::Entailed),
        Entailment::SameIndividual { a, b } => {
            let bld: Build<A> = Build::new();
            inconsistent_with(
                onto,
                vec![Component::DifferentIndividuals(DifferentIndividuals(vec![
                    named(&bld, a),
                    named(&bld, b),
                ]))],
            )
        }
        Entailment::DifferentIndividuals { a, b } => {
            let bld: Build<A> = Build::new();
            inconsistent_with(
                onto,
                vec![Component::SameIndividual(SameIndividual(vec![
                    named(&bld, a),
                    named(&bld, b),
                ]))],
            )
        }
        Entailment::SubDataProperty { sub, sup } => {
            crate::data_probe::decide(onto, q, crate::data_probe::Pair::Sub { sub, sup })
        }
        Entailment::EquivalentDataProperties { a, b } => entails_reporting(
            onto,
            &Entailment::SubDataProperty {
                sub: a.clone(),
                sup: b.clone(),
            },
        )?
        .and(|| {
            entails_reporting(
                onto,
                &Entailment::SubDataProperty {
                    sub: b.clone(),
                    sup: a.clone(),
                },
            )
        }),
        Entailment::DisjointDataProperties { a, b } => {
            crate::data_probe::decide(onto, q, crate::data_probe::Pair::Disjoint { a, b })
        }
        Entailment::DataPropertyValue {
            source,
            prop,
            value_lexical,
            value_datatype,
        } => {
            let b: Build<A> = Build::new();
            let lit = Literal::Datatype {
                literal: value_lexical.clone(),
                datatype_iri: b.iri(value_datatype.as_str()),
            };
            inconsistent_with(
                onto,
                vec![Component::NegativeDataPropertyAssertion(
                    NegativeDataPropertyAssertion {
                        dp: b.data_property(prop.as_str()),
                        from: named(&b, source),
                        to: lit,
                    },
                )],
            )
        }
    }
}

/// The verdict of a class query on `onto`, corrected for an inconsistency that needs a SWRL rule.
/// Where the rules can change a class query only by an inconsistency, the query is asked of the
/// ontology without them (`crate::beside_rules`), and its "no" says nothing about the rest. The
/// lazy check that settles it for `sat` and `subclass` does not run in a search
/// (`crate::skip_lazy_query_consistency`), so the check of `consistent` does here, unless a
/// lent verdict of the whole ontology has the answer.
fn or_inconsistent_by_rule<A: ForIRI>(
    onto: &SetOntology<A>,
    verdict: Verdict,
    stats: &crate::QueryStats,
) -> Result<Verdict, ReasonError> {
    if verdict == Verdict::Entailed || stats.rules_checked_on_model || !has_rule(onto) {
        return Ok(verdict);
    }
    if let Some(trusted) = crate::lent_consistency() {
        if trusted {
            ORACLE_TRUSTED.with(|c| c.set(true));
        }
        return Ok(verdict);
    }
    match entails_reporting(onto, &Entailment::Inconsistent)? {
        Verdict::NotEntailed => Ok(verdict),
        other => Ok(other),
    }
}

fn has_rule<A: ForIRI>(onto: &SetOntology<A>) -> bool {
    onto.iter()
        .any(|c| matches!(c.component, Component::Rule(_)))
}

/// Is `onto ∪ extra` inconsistent? `Entailed` iff it is; `Unknown` when the
/// consistency check gave up (reported "consistent" without a model at the usual
/// trust level). The `extra` axioms are query-encoding probes (fresh `PROBE_*`
/// symbols), never candidate axioms — they appear in every tested subset and
/// never in a justification.
fn inconsistent_with<A: ForIRI>(
    onto: &SetOntology<A>,
    extra: Vec<Component<A>>,
) -> Result<Verdict, ReasonError> {
    settled(|| {
        let (verdict, doubt) = inconsistent_with_doubt(onto, extra)?;
        if verdict == Verdict::NotEntailed && doubt.cases {
            mark_oracle_cut(&OracleCuts {
                case_risk: true,
                ..OracleCuts::default()
            });
        }
        Ok(verdict)
    })
}

/// Why a "no" of [`inconsistent_with_doubt`] may be wrong.
#[derive(Clone, Copy, Default)]
pub(crate) struct Doubt {
    /// The probed ontology has a data range that may need reasoning by cases
    /// (`QueryStats::data_case_split_risk`).
    pub(crate) cases: bool,
    /// Conversion dropped some axiom of it.
    pub(crate) dropped: bool,
}

/// [`inconsistent_with`], and what puts a "no" in doubt. That a check for
/// reasoning by cases gave up is not marked here; it has `cases`.
pub(crate) fn inconsistent_with_doubt<A: ForIRI>(
    onto: &SetOntology<A>,
    extra: Vec<Component<A>>,
) -> Result<(Verdict, Doubt), ReasonError> {
    let mut probed = onto.clone();
    for c in extra {
        probed.insert(c);
    }
    let (consistent, stats) = match crate::is_consistent_with_stats(&probed) {
        Err(ReasonError::NoVerdict) => return Ok((oracle_no_verdict(), Doubt::default())),
        r => r?,
    };
    note_oracle_trust(consistent, &stats);
    let verdict = Verdict::from_check(!consistent, stats.incomplete);
    Ok((
        without_probe_drops(onto, &probed, verdict, stats.dropped_axioms)?,
        Doubt {
            cases: stats.data_case_split_risk,
            dropped: stats.dropped_axioms > 0,
        },
    ))
}

/// The verdict of a check on `probed` (`onto` and the query's probe axioms), corrected
/// for what conversion drops only because the probe is there. How an axiom is converted can
/// depend on the others: a `HasKey` is used only beside assertions, so a probe of another
/// kind turns it off, and the KB can lose its inconsistency. Then `onto` alone is checked;
/// if that is not inconsistent the query stays open, with the drops marked in the scope.
/// Which rules are dropped for `RUSTDL_RULE_GROUNDING_MAX` can change with their number the
/// same, so with rules `onto` is always checked.
/// Costs a conversion of `onto` where `probed` has drops, and nothing elsewhere.
fn without_probe_drops<A: ForIRI>(
    onto: &SetOntology<A>,
    probed: &SetOntology<A>,
    verdict: Verdict,
    probed_drops: u64,
) -> Result<Verdict, ReasonError> {
    if verdict == Verdict::Entailed || probed_drops == 0 {
        return Ok(verdict);
    }
    let before = owl_dl_core::convert::convert_ontology(onto)?.dropped;
    if before.total() >= probed_drops && !has_rule(onto) {
        return Ok(verdict);
    }
    match crate::is_consistent_with_stats(onto) {
        Ok((false, _)) => return Ok(Verdict::Entailed),
        Ok((true, _)) | Err(ReasonError::NoVerdict) => {}
        Err(e) => return Err(e),
    }
    let after = owl_dl_core::convert::convert_ontology(probed)?.dropped;
    let probe_dropped: BTreeMap<String, u64> = after
        .by_kind()
        .iter()
        .filter(|&(kind, n)| before.by_kind().get(kind).is_none_or(|b| b < n))
        .map(|(kind, &n)| (kind.clone(), n))
        .collect();
    if probe_dropped.is_empty() {
        return Ok(verdict);
    }
    mark_oracle_cut(&OracleCuts {
        probe_dropped,
        ..OracleCuts::default()
    });
    Ok(Verdict::Unknown)
}

fn named<A: ForIRI>(b: &Build<A>, iri: &str) -> Individual<A> {
    Individual::Named(b.named_individual(iri))
}

pub(crate) fn unnamed<A: ForIRI>(_: &Build<A>, label: &str) -> Individual<A> {
    Individual::Anonymous(AnonymousIndividual(label.to_owned().into()))
}

fn ope<A: ForIRI>(b: &Build<A>, iri: &str) -> ObjectPropertyExpression<A> {
    ObjectPropertyExpression::ObjectProperty(b.object_property(iri))
}

/// Split `onto` into (`fixed`, `candidates`): `fixed` = non-logical axioms
/// (declarations / annotations / metadata) retained in every tested ontology;
/// `candidates` = logical axioms, the only possible justification members.
#[must_use]
pub fn logical_axioms<A: ForIRI>(onto: &SetOntology<A>) -> (Vec<Component<A>>, Vec<Component<A>>) {
    let mut fixed = Vec::new();
    let mut candidates = Vec::new();
    for ac in onto {
        let c = ac.component.clone();
        if is_logical(&c) {
            candidates.push(c);
        } else {
            fixed.push(c);
        }
    }
    (fixed, candidates)
}

/// A logical axiom can affect entailment and may appear in a justification;
/// declarations / annotations / ontology metadata cannot.
pub(crate) fn is_logical<A: ForIRI>(c: &Component<A>) -> bool {
    !matches!(
        c,
        Component::OntologyID(_)
            | Component::DocIRI(_)
            | Component::Import(_)
            | Component::OntologyAnnotation(_)
            | Component::DeclareClass(_)
            | Component::DeclareObjectProperty(_)
            | Component::DeclareAnnotationProperty(_)
            | Component::DeclareDataProperty(_)
            | Component::DeclareNamedIndividual(_)
            | Component::DeclareDatatype(_)
            | Component::AnnotationAssertion(_)
            | Component::SubAnnotationPropertyOf(_)
            | Component::AnnotationPropertyDomain(_)
            | Component::AnnotationPropertyRange(_)
    )
}

/// Build a `SetOntology` from `fixed` + the candidate `subset`.
#[must_use]
pub fn ontology_from<A: ForIRI>(fixed: &[Component<A>], subset: &[Component<A>]) -> SetOntology<A> {
    let mut o = SetOntology::new();
    for c in fixed.iter().chain(subset.iter()) {
        o.insert(c.clone());
    }
    o
}

/// #520: the kind of entity a query looks up by IRI in each probed ontology.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LookedUp {
    Class,
    Individual,
}

/// #520: the query's entities that the oracle looks up by IRI, in the order main
/// reports a missing one (an instance query resolves its class first; a subclass
/// query its sub first, #409). Only these positions can fail a lookup: the other
/// kinds probe through axioms that mention their entities.
fn looked_up_entities(q: &Entailment) -> Vec<(LookedUp, &str)> {
    use LookedUp::{Class, Individual};
    match q {
        Entailment::InstanceOf { individual, class } => {
            vec![(Class, class.as_str()), (Individual, individual.as_str())]
        }
        Entailment::SubClassOf { sub, sup } => vec![(Class, sub.as_str()), (Class, sup.as_str())],
        Entailment::EquivalentClasses { a, b } => vec![(Class, a.as_str()), (Class, b.as_str())],
        Entailment::Unsatisfiable { class } => vec![(Class, class.as_str())],
        // These probe through axioms that mention their entities, so no lookup fails
        // (measured on main, #520). Exhaustive on purpose: a new kind must decide.
        Entailment::DisjointClasses { .. }
        | Entailment::Inconsistent
        | Entailment::SubObjectProperty { .. }
        | Entailment::EquivalentObjectProperties { .. }
        | Entailment::DisjointObjectProperties { .. }
        | Entailment::ObjectPropertyAssertion { .. }
        | Entailment::SameIndividual { .. }
        | Entailment::DifferentIndividuals { .. }
        | Entailment::SubDataProperty { .. }
        | Entailment::EquivalentDataProperties { .. }
        | Entailment::DisjointDataProperties { .. }
        | Entailment::DataPropertyValue { .. } => Vec::new(),
    }
}

/// #520: the looked-up entities that `fixed` does not declare (built-in classes
/// never need one: they resolve to `⊤`/`⊥`, #427).
fn undeclared_lookups<'q, A: ForIRI>(
    fixed: &[Component<A>],
    q: &'q Entailment,
) -> Vec<(LookedUp, &'q str)> {
    looked_up_entities(q)
        .into_iter()
        .filter(|&(kind, iri)| {
            !(kind == LookedUp::Class && owl_dl_core::convert::is_builtin_class_iri(iri))
        })
        .filter(|&(kind, iri)| {
            !fixed.iter().any(|c| match (kind, c) {
                (LookedUp::Class, Component::DeclareClass(d)) => d.0.0.as_ref() == iri,
                (LookedUp::Individual, Component::DeclareNamedIndividual(d)) => {
                    d.0.0.as_ref() == iri
                }
                _ => false,
            })
        })
        .collect()
}

/// #520: declarations for the undeclared looked-up entities, so that every subset
/// the search builds still has them. Declarations are non-logical: a subset then
/// treats a missing entity as the fresh symbol it is, by the reasoner's own
/// semantics, instead of failing the lookup. An entity the full ontology does not
/// have, by kind, is main's error (`UnknownClass` / `UnknownIndividual`), in main's
/// order. With no vocabulary (the full ontology did not convert) nothing is added,
/// as on main.
fn declarations_for<A: ForIRI>(
    missing: &[(LookedUp, &str)],
    vocabulary: Option<&owl_dl_core::Vocabulary>,
) -> Result<Vec<Component<A>>, ReasonError> {
    let Some(vocabulary) = vocabulary else {
        return Ok(Vec::new());
    };
    let build: Build<A> = Build::new();
    let mut out = Vec::with_capacity(missing.len());
    for &(kind, iri) in missing {
        match kind {
            LookedUp::Class => {
                if vocabulary.class_id(iri).is_none() {
                    return Err(ReasonError::UnknownClass(iri.to_owned()));
                }
                out.push(Component::DeclareClass(DeclareClass(build.class(iri))));
            }
            LookedUp::Individual => {
                if vocabulary.individual_id(iri).is_none() {
                    return Err(ReasonError::UnknownIndividual(iri.to_owned()));
                }
                out.push(Component::DeclareNamedIndividual(DeclareNamedIndividual(
                    build.named_individual(iri),
                )));
            }
        }
    }
    Ok(out)
}

/// `fixed` plus `declarations`, borrowed when there are none.
fn with_declarations<A: ForIRI>(
    fixed: &[Component<A>],
    declarations: Vec<Component<A>>,
) -> Cow<'_, [Component<A>]> {
    if declarations.is_empty() {
        Cow::Borrowed(fixed)
    } else {
        let mut v = fixed.to_vec();
        v.extend(declarations);
        Cow::Owned(v)
    }
}

/// #520: the background a one-shot query searches with. The full ontology is
/// converted only when a looked-up entity is undeclared, so a fully declared
/// ontology takes exactly main's path.
fn query_background<'f, A: ForIRI>(
    fixed: &'f [Component<A>],
    all_candidates: &[Component<A>],
    q: &Entailment,
) -> Result<Cow<'f, [Component<A>]>, ReasonError> {
    let missing = undeclared_lookups(fixed, q);
    if missing.is_empty() {
        return Ok(Cow::Borrowed(fixed));
    }
    let vocabulary = owl_dl_core::convert::convert_ontology(&ontology_from(fixed, all_candidates))
        .ok()
        .map(|internal| internal.vocabulary);
    Ok(with_declarations(
        fixed,
        declarations_for(&missing, vocabulary.as_ref())?,
    ))
}

const OWL_THING: &str = "http://www.w3.org/2002/07/owl#Thing";
const OWL_NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";

fn op_iri<A: ForIRI>(p: &ObjectProperty<A>) -> &str {
    p.0.as_ref()
}
fn dp_iri<A: ForIRI>(p: &DataProperty<A>) -> &str {
    p.0.as_ref()
}
fn cls_iri<A: ForIRI>(c: &Class<A>) -> &str {
    c.0.as_ref()
}

/// The underlying property IRI of an object-property expression. `Inv(R)` is
/// keyed by `R` — for ⊥-locality, `Inv(R)` is the empty role iff `R` is.
fn ope_iri<A: ForIRI>(ope: &ObjectPropertyExpression<A>) -> &str {
    match ope {
        ObjectPropertyExpression::ObjectProperty(p)
        | ObjectPropertyExpression::InverseObjectProperty(p) => p.0.as_ref(),
    }
}

fn ind_iri<A: ForIRI>(i: &Individual<A>) -> Option<&str> {
    match i {
        Individual::Named(n) => Some(n.0.as_ref()),
        Individual::Anonymous(_) => None,
    }
}

/// The universal role and its inverse keep their fixed interpretation
/// even outside the seed signature. The caller passes the underlying property IRI.
fn role_is_bot(iri: &str, sig: &HashSet<String>) -> bool {
    iri != owl_dl_core::top_bottom_roles::OWL_TOP_OBJECT_PROPERTY && !sig.contains(iri)
}

/// Data-side twin of [`role_is_bot`]: `owl:topDataProperty` is the universal
/// data role, so it stays non-empty outside the seed signature too.
fn data_role_is_bot(iri: &str, sig: &HashSet<String>) -> bool {
    iri != owl_dl_core::top_bottom_roles::OWL_TOP_DATA_PROPERTY && !sig.contains(iri)
}

/// Is `ce` provably ⊥ ("equivalent to owl:Nothing") under ⊥-locality w.r.t.
/// `sig`? External class names (∉ `sig`) and external user-defined roles map to ⊥/empty.
/// Returns `true` only when provably ⊥; unknown constructs return `false`.
fn ce_is_bot<A: ForIRI>(ce: &ClassExpression<A>, sig: &HashSet<String>) -> bool {
    owl_dl_core::nesting::deep(|| {
        use ClassExpression as CE;
        match ce {
            CE::Class(c) => {
                let iri = c.0.as_ref();
                iri == OWL_NOTHING || (iri != OWL_THING && !sig.contains(iri))
            }
            CE::ObjectComplementOf(c) => ce_is_top(c, sig),
            CE::ObjectIntersectionOf(cs) => cs.iter().any(|c| ce_is_bot(c, sig)),
            CE::ObjectUnionOf(cs) => !cs.is_empty() && cs.iter().all(|c| ce_is_bot(c, sig)),
            CE::ObjectSomeValuesFrom { ope, bce } => {
                role_is_bot(ope_iri(ope), sig) || ce_is_bot(bce, sig)
            }
            CE::ObjectHasValue { ope, .. } | CE::ObjectHasSelf(ope) => {
                role_is_bot(ope_iri(ope), sig)
            }
            CE::ObjectMinCardinality { n, ope, bce }
            | CE::ObjectExactCardinality { n, ope, bce } => {
                *n >= 1 && (role_is_bot(ope_iri(ope), sig) || ce_is_bot(bce, sig))
            }
            CE::ObjectOneOf(inds) => inds.is_empty(),
            CE::DataSomeValuesFrom { dp, .. } | CE::DataHasValue { dp, .. } => {
                data_role_is_bot(dp.0.as_ref(), sig)
            }
            CE::DataMinCardinality { n, dp, .. } | CE::DataExactCardinality { n, dp, .. } => {
                *n >= 1 && data_role_is_bot(dp.0.as_ref(), sig)
            }
            _ => false,
        }
    })
}

/// Is `ce` provably ⊤ ("equivalent to owl:Thing") under ⊥-locality w.r.t.
/// `sig`? Returns `true` only when provably ⊤; unknown constructs return
/// `false`.
fn ce_is_top<A: ForIRI>(ce: &ClassExpression<A>, sig: &HashSet<String>) -> bool {
    owl_dl_core::nesting::deep(|| {
        use ClassExpression as CE;
        match ce {
            CE::Class(c) => c.0.as_ref() == OWL_THING,
            CE::ObjectComplementOf(c) => ce_is_bot(c, sig),
            CE::ObjectIntersectionOf(cs) => cs.iter().all(|c| ce_is_top(c, sig)),
            CE::ObjectUnionOf(cs) => cs.iter().any(|c| ce_is_top(c, sig)),
            CE::ObjectAllValuesFrom { ope, bce } => {
                role_is_bot(ope_iri(ope), sig) || ce_is_top(bce, sig)
            }
            CE::ObjectMaxCardinality { ope, bce, .. } => {
                role_is_bot(ope_iri(ope), sig) || ce_is_bot(bce, sig)
            }
            CE::ObjectMinCardinality { n, .. } | CE::DataMinCardinality { n, .. } => *n == 0,
            CE::ObjectExactCardinality { n, ope, bce } => {
                *n == 0 && (role_is_bot(ope_iri(ope), sig) || ce_is_bot(bce, sig))
            }
            CE::DataAllValuesFrom { dp, .. } | CE::DataMaxCardinality { dp, .. } => {
                data_role_is_bot(dp.0.as_ref(), sig)
            }
            _ => false,
        }
    })
}

/// Is the sub-side of a property inclusion provably the empty role under
/// ⊥-locality? An empty component makes a chain empty.
fn sub_ope_is_bot<A: ForIRI>(sub: &SubObjectPropertyExpression<A>, sig: &HashSet<String>) -> bool {
    match sub {
        SubObjectPropertyExpression::ObjectPropertyExpression(ope) => {
            role_is_bot(ope_iri(ope), sig)
        }
        SubObjectPropertyExpression::ObjectPropertyChain(chain) => {
            !chain.is_empty() && chain.iter().any(|ope| role_is_bot(ope_iri(ope), sig))
        }
    }
}

/// Is `c` ⊥-local w.r.t. `sig`? A ⊥-local axiom becomes a tautology when every
/// user-defined class or property outside `sig` is replaced by ⊥/empty, so it cannot belong to any
/// justification over `sig`. **Conservative: returns `true` only when provably
/// local; every unhandled construct returns `false` (non-local ⇒ kept).** This
/// under-approximates locality, so [`extract_bot_module`] yields a *superset*
/// of the true ⊥-module and never drops a justification axiom.
// Arms share bodies but cannot be merged: each `Component` variant wraps a
// distinct newtype, so an or-pattern binding `a` would fail to typecheck.
#[allow(clippy::match_same_arms)]
fn is_bot_local<A: ForIRI>(c: &Component<A>, sig: &HashSet<String>) -> bool {
    use Component as C;
    match c {
        C::SubClassOf(a) => ce_is_bot(&a.sub, sig) || ce_is_top(&a.sup, sig),
        C::EquivalentClasses(a) => {
            a.0.iter().all(|c| ce_is_bot(c, sig)) || a.0.iter().all(|c| ce_is_top(c, sig))
        }
        // Disjoint holds vacuously once at most one disjunct is non-empty.
        C::DisjointClasses(a) => a.0.iter().filter(|c| !ce_is_bot(c, sig)).count() <= 1,
        C::SubObjectPropertyOf(a) => sub_ope_is_bot(&a.sub, sig),
        C::ObjectPropertyDomain(a) => role_is_bot(ope_iri(&a.ope), sig) || ce_is_top(&a.ce, sig),
        C::ObjectPropertyRange(a) => role_is_bot(ope_iri(&a.ope), sig) || ce_is_top(&a.ce, sig),
        C::DataPropertyDomain(a) => data_role_is_bot(dp_iri(&a.dp), sig) || ce_is_top(&a.ce, sig),
        C::FunctionalObjectProperty(a) => role_is_bot(ope_iri(&a.0), sig),
        C::InverseFunctionalObjectProperty(a) => role_is_bot(ope_iri(&a.0), sig),
        C::TransitiveObjectProperty(a) => role_is_bot(ope_iri(&a.0), sig),
        C::SymmetricObjectProperty(a) => role_is_bot(ope_iri(&a.0), sig),
        C::AsymmetricObjectProperty(a) => role_is_bot(ope_iri(&a.0), sig),
        C::IrreflexiveObjectProperty(a) => role_is_bot(ope_iri(&a.0), sig),
        C::FunctionalDataProperty(a) => data_role_is_bot(dp_iri(&a.0), sig),
        C::DataPropertyRange(a) => data_role_is_bot(dp_iri(&a.dp), sig),
        C::SubDataPropertyOf(a) => data_role_is_bot(dp_iri(&a.sub), sig),
        C::InverseObjectProperties(a) => {
            role_is_bot(op_iri(&a.0), sig) && role_is_bot(op_iri(&a.1), sig)
        }
        C::EquivalentObjectProperties(a) => a.0.iter().all(|p| role_is_bot(ope_iri(p), sig)),
        C::DisjointObjectProperties(a) => {
            a.0.iter().filter(|p| !role_is_bot(ope_iri(p), sig)).count() <= 1
        }
        C::EquivalentDataProperties(a) => a.0.iter().all(|p| data_role_is_bot(dp_iri(p), sig)),
        C::DisjointDataProperties(a) => {
            a.0.iter()
                .filter(|p| !data_role_is_bot(dp_iri(p), sig))
                .count()
                <= 1
        }
        // ReflexiveObjectProperty (⊤ ⊑ ∃R.Self), ABox assertions, HasKey,
        // DisjointUnion, datatype defs, and anything else: NOT provably local.
        _ => false,
    }
}

/// Add every named-entity IRI occurring in `ce` to `out`.
fn collect_ce_entities<A: ForIRI>(ce: &ClassExpression<A>, out: &mut HashSet<String>) {
    owl_dl_core::nesting::deep(|| {
        use ClassExpression as CE;
        match ce {
            CE::Class(c) => {
                out.insert(c.0.as_ref().to_string());
            }
            CE::ObjectComplementOf(c) => collect_ce_entities(c, out),
            CE::ObjectIntersectionOf(cs) | CE::ObjectUnionOf(cs) => {
                for c in cs {
                    collect_ce_entities(c, out);
                }
            }
            CE::ObjectSomeValuesFrom { ope, bce }
            | CE::ObjectAllValuesFrom { ope, bce }
            | CE::ObjectMinCardinality { ope, bce, .. }
            | CE::ObjectMaxCardinality { ope, bce, .. }
            | CE::ObjectExactCardinality { ope, bce, .. } => {
                out.insert(ope_iri(ope).to_string());
                collect_ce_entities(bce, out);
            }
            CE::ObjectHasValue { ope, i } => {
                out.insert(ope_iri(ope).to_string());
                if let Some(s) = ind_iri(i) {
                    out.insert(s.to_string());
                }
            }
            CE::ObjectHasSelf(ope) => {
                out.insert(ope_iri(ope).to_string());
            }
            CE::ObjectOneOf(inds) => {
                for i in inds {
                    if let Some(s) = ind_iri(i) {
                        out.insert(s.to_string());
                    }
                }
            }
            CE::DataSomeValuesFrom { dp, .. }
            | CE::DataAllValuesFrom { dp, .. }
            | CE::DataHasValue { dp, .. }
            | CE::DataMinCardinality { dp, .. }
            | CE::DataMaxCardinality { dp, .. }
            | CE::DataExactCardinality { dp, .. } => {
                out.insert(dp.0.as_ref().to_string());
            }
        }
    });
}

/// Add every named-entity IRI occurring in `c` to `out`. Covers all logical
/// axiom shapes; unhandled shapes contribute nothing (safe — the axiom is still
/// kept, only the signature does not grow from it).
// Arms share bodies but cannot be merged (distinct per-variant newtypes).
#[allow(clippy::match_same_arms)]
fn collect_component_entities<A: ForIRI>(c: &Component<A>, out: &mut HashSet<String>) {
    use Component as C;
    macro_rules! add {
        ($iri:expr) => {{
            out.insert(($iri).to_string());
        }};
    }
    match c {
        C::SubClassOf(a) => {
            collect_ce_entities(&a.sub, out);
            collect_ce_entities(&a.sup, out);
        }
        C::EquivalentClasses(a) => {
            for x in &a.0 {
                collect_ce_entities(x, out);
            }
        }
        C::DisjointClasses(a) => {
            for x in &a.0 {
                collect_ce_entities(x, out);
            }
        }
        C::DisjointUnion(a) => {
            add!(cls_iri(&a.0));
            for x in &a.1 {
                collect_ce_entities(x, out);
            }
        }
        C::SubObjectPropertyOf(a) => {
            add!(ope_iri(&a.sup));
            match &a.sub {
                SubObjectPropertyExpression::ObjectPropertyExpression(ope) => add!(ope_iri(ope)),
                SubObjectPropertyExpression::ObjectPropertyChain(chain) => {
                    for ope in chain {
                        add!(ope_iri(ope));
                    }
                }
            }
        }
        C::EquivalentObjectProperties(a) => {
            for p in &a.0 {
                add!(ope_iri(p));
            }
        }
        C::DisjointObjectProperties(a) => {
            for p in &a.0 {
                add!(ope_iri(p));
            }
        }
        C::InverseObjectProperties(a) => {
            add!(op_iri(&a.0));
            add!(op_iri(&a.1));
        }
        C::ObjectPropertyDomain(a) => {
            add!(ope_iri(&a.ope));
            collect_ce_entities(&a.ce, out);
        }
        C::ObjectPropertyRange(a) => {
            add!(ope_iri(&a.ope));
            collect_ce_entities(&a.ce, out);
        }
        C::FunctionalObjectProperty(a) => add!(ope_iri(&a.0)),
        C::InverseFunctionalObjectProperty(a) => add!(ope_iri(&a.0)),
        C::TransitiveObjectProperty(a) => add!(ope_iri(&a.0)),
        C::SymmetricObjectProperty(a) => add!(ope_iri(&a.0)),
        C::AsymmetricObjectProperty(a) => add!(ope_iri(&a.0)),
        C::ReflexiveObjectProperty(a) => add!(ope_iri(&a.0)),
        C::IrreflexiveObjectProperty(a) => add!(ope_iri(&a.0)),
        C::SubDataPropertyOf(a) => {
            add!(dp_iri(&a.sup));
            add!(dp_iri(&a.sub));
        }
        C::EquivalentDataProperties(a) => {
            for p in &a.0 {
                add!(dp_iri(p));
            }
        }
        C::DisjointDataProperties(a) => {
            for p in &a.0 {
                add!(dp_iri(p));
            }
        }
        C::DataPropertyDomain(a) => {
            add!(dp_iri(&a.dp));
            collect_ce_entities(&a.ce, out);
        }
        C::DataPropertyRange(a) => add!(dp_iri(&a.dp)),
        C::FunctionalDataProperty(a) => add!(dp_iri(&a.0)),
        C::HasKey(a) => collect_ce_entities(&a.ce, out),
        C::ClassAssertion(a) => {
            collect_ce_entities(&a.ce, out);
            if let Some(s) = ind_iri(&a.i) {
                add!(s);
            }
        }
        C::ObjectPropertyAssertion(a) => {
            add!(ope_iri(&a.ope));
            for i in [&a.from, &a.to] {
                if let Some(s) = ind_iri(i) {
                    add!(s);
                }
            }
        }
        C::NegativeObjectPropertyAssertion(a) => {
            add!(ope_iri(&a.ope));
            for i in [&a.from, &a.to] {
                if let Some(s) = ind_iri(i) {
                    add!(s);
                }
            }
        }
        C::DataPropertyAssertion(a) => {
            add!(dp_iri(&a.dp));
            if let Some(s) = ind_iri(&a.from) {
                add!(s);
            }
        }
        C::NegativeDataPropertyAssertion(a) => {
            add!(dp_iri(&a.dp));
            if let Some(s) = ind_iri(&a.from) {
                add!(s);
            }
        }
        C::SameIndividual(a) => {
            for i in &a.0 {
                if let Some(s) = ind_iri(i) {
                    add!(s);
                }
            }
        }
        C::DifferentIndividuals(a) => {
            for i in &a.0 {
                if let Some(s) = ind_iri(i) {
                    add!(s);
                }
            }
        }
        C::Rule(r) => out.extend(owl_dl_core::rules::rule_entities(r)),
        _ => {}
    }
}

/// All named-entity IRIs (classes, object/data properties, named individuals)
/// occurring in `c`. Exposed for callers that gloss an axiom by entity — e.g.
/// the CLI's `--labels` rendering. Deterministic order.
#[must_use]
pub fn component_entities<A: ForIRI>(c: &Component<A>) -> BTreeSet<String> {
    let mut s = HashSet::new();
    collect_component_entities(c, &mut s);
    s.into_iter().collect()
}

/// The seed signature of a query: the entity IRIs the justification is "about".
/// `None` ⇒ the query is not localizable (e.g. global inconsistency); the
/// caller keeps the full axiom set.
pub(crate) fn query_seed_signature(q: &Entailment) -> Option<HashSet<String>> {
    let mut s = HashSet::new();
    match q {
        Entailment::SubClassOf { sub, sup }
        | Entailment::SubObjectProperty { sub, sup }
        | Entailment::SubDataProperty { sub, sup } => {
            s.insert(sub.clone());
            s.insert(sup.clone());
        }
        Entailment::EquivalentClasses { a, b }
        | Entailment::DisjointClasses { a, b }
        | Entailment::EquivalentObjectProperties { a, b }
        | Entailment::DisjointObjectProperties { a, b }
        | Entailment::SameIndividual { a, b }
        | Entailment::DifferentIndividuals { a, b }
        | Entailment::EquivalentDataProperties { a, b }
        | Entailment::DisjointDataProperties { a, b } => {
            s.insert(a.clone());
            s.insert(b.clone());
        }
        Entailment::Unsatisfiable { class } => {
            s.insert(class.clone());
        }
        Entailment::InstanceOf { individual, class } => {
            s.insert(individual.clone());
            s.insert(class.clone());
        }
        Entailment::ObjectPropertyAssertion {
            source,
            prop,
            target,
        } => {
            s.insert(source.clone());
            s.insert(prop.clone());
            s.insert(target.clone());
        }
        Entailment::DataPropertyValue { source, prop, .. } => {
            s.insert(source.clone());
            s.insert(prop.clone());
        }
        Entailment::Inconsistent => return None,
    }
    Some(s)
}

/// Extract the syntactic ⊥-locality module of `candidates` for seed signature
/// `seed`: the fixpoint of "keep every axiom that is not ⊥-local w.r.t. the
/// signature accumulated so far, then grow the signature by that axiom's
/// terms." Justification-preserving — every justification of an entailment over
/// `seed` lies within the returned module.
#[must_use]
#[allow(clippy::implicit_hasher)] // seed is always a default-hasher HashSet here
pub fn extract_bot_module<A: ForIRI>(
    candidates: &[Component<A>],
    seed: &HashSet<String>,
) -> Vec<Component<A>> {
    let mut sig = seed.clone();
    // The variables of a SWRL rule range over every individual the ontology names, so an axiom
    // that names one is never local beside a rule.
    let rules = candidates.iter().any(|c| matches!(c, Component::Rule(_)));
    let mut in_module = vec![false; candidates.len()];
    let mut changed = true;
    while changed {
        changed = false;
        for (i, ax) in candidates.iter().enumerate() {
            if in_module[i]
                || (is_bot_local(ax, &sig) && !(rules && owl_dl_core::rules::names_individual(ax)))
            {
                continue;
            }
            in_module[i] = true;
            collect_component_entities(ax, &mut sig);
            changed = true;
        }
    }
    candidates
        .iter()
        .zip(&in_module)
        .filter(|(_, keep)| **keep)
        .map(|(ax, _)| ax.clone())
        .collect()
}

/// Decide entailment and pick the candidate set to search, reasoning over the
/// query's ⊥-module instead of the whole ontology whenever possible.
///
/// Returns `Ok(None)` when `q` is not entailed, else `Ok(Some(candidates))`.
/// The ⊥-module is extracted *syntactically* (no reasoning) and is both
/// justification- and entailment-preserving for the seed signature, so the
/// entailment check runs on the small module — never on full wine/sio. If the
/// module unexpectedly fails to entail (a locality-classifier bug dropping a
/// needed axiom), we re-check the full set and fall back to it: this keeps
/// find-one sound and find-all complete even if `is_bot_local` is wrong, paying
/// the full-ontology cost only on that (rare) negative.
///
/// The top-level verdict (#396): the full set decides whenever the module does
/// not entail, so a module give-up followed by a definite full-set "no" is a
/// definite `NotEntailed`, and a full-set give-up is `Unknown` even after a
/// definite module "no" (the module is only trusted to entail).
fn localized_candidates<A: ForIRI>(
    fixed: &[Component<A>],
    all_candidates: &[Component<A>],
    q: &Entailment,
) -> Result<Result<Vec<Component<A>>, Verdict>, ReasonError> {
    let full = || -> Result<Result<Vec<Component<A>>, Verdict>, ReasonError> {
        Ok(
            match entails_reporting(&ontology_from(fixed, all_candidates), q)? {
                Verdict::Entailed => Ok(canonical_order(all_candidates.to_vec())),
                v => Err(v),
            },
        )
    };
    // Escape hatch / differential-test gate: skip module extraction entirely.
    let no_module = std::env::var_os("RUSTDL_JUSTIFY_NO_MODULE").is_some();
    let Some(seed) = (if no_module {
        None
    } else {
        query_seed_signature(q)
    }) else {
        // Not localizable (or disabled): decide on the full set.
        return full();
    };
    let module = extract_bot_module(all_candidates, &seed);
    if std::env::var_os("RUSTDL_JUSTIFY_DEBUG").is_some() {
        eprintln!(
            "# justify ⊥-module: {} of {} logical axioms",
            module.len(),
            all_candidates.len()
        );
    }
    let module_verdict = entails_reporting(&ontology_from(fixed, &module), q)?;
    // Test seam (#510 review): the module check acts as a depth-cut instance probe
    // does (marks the scope, answers `Unknown`), so a test reaches the full-set
    // fallback with a definite answer and a discarded cut.
    #[cfg(test)]
    let module_verdict = if TEST_MODULE_DEPTH_CUT.with(std::cell::Cell::get) {
        mark_oracle_depth_cut();
        Verdict::Unknown
    } else {
        module_verdict
    };
    if module_verdict == Verdict::Entailed {
        Ok(Ok(canonical_order(module)))
    } else {
        // Entailed here is a locality bug — safe fallback; otherwise genuinely not
        // entailed, or a give-up.
        full()
    }
}

/// Put the search input in a canonical, content-derived order.
///
/// [`SetOntology`] is backed by a `HashSet`, and std's `RandomState` is seeded
/// per PROCESS — so [`logical_axioms`] hands back the ontology's axioms in a
/// different order on every run. `QuickXplain` and the HST both follow their
/// input order, so without this the same query reports the same justification's
/// axioms in a different order each run, and where several minimal
/// justifications exist it can return a *different* (equally valid) one, or a
/// different subset of them under a `max` cap. Sorting the (usually small)
/// ⊥-module makes justify/justify-all/repair/report byte-reproducible.
fn canonical_order<A: ForIRI>(mut axioms: Vec<Component<A>>) -> Vec<Component<A>> {
    axioms.sort();
    axioms
}

/// A minimal (on EL/Horn) responsible-axiom set for an entailment.
#[derive(Debug, Clone)]
pub struct Justification<A: ForIRI> {
    pub axioms: Vec<Component<A>>,
    pub fragment: FragmentClassification,
    /// `true` iff minimality is guaranteed: the fragment is EL/Horn, no subset
    /// probe of this justification's search gave up (#396), AND (#584) the search
    /// did not run on the saturation-only `Inconsistent` oracle, whose "not
    /// refuted" is not a consistency proof. Otherwise the set still entails, but
    /// may not be minimal. On EL/Horn the claim rests on the subset probes'
    /// "not entailed" being decided by the deadline-free main tableau (see the
    /// justify section of `docs/assurance/completeness-guarantee-ledger.md`).
    pub minimal_guaranteed: bool,
}

/// The outcome of a justification query with its give-up signal (#396).
// `struct_excessive_bools`: each bool is an independent signal of the public result
// (#510 added the depth cut); they are not states of one machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
pub struct JustifyOutcome<A: ForIRI> {
    /// Whether the query is entailed. `Unknown`: the top-level check gave up, so
    /// there are no justifications and no non-entailment either.
    pub status: Verdict,
    /// The justifications found (empty unless `status` is `Entailed`).
    pub justifications: Vec<Justification<A>>,
    /// `true` iff any probe gave up: the top-level one (`status` is `Unknown`), a
    /// `QuickXplain` subset probe (that justification's `minimal_guaranteed` is
    /// cleared), or an enumeration branch probe (a justification may be missing).
    /// Every justification returned still entails the query.
    pub incomplete: bool,
    /// #429: some oracle call answered "not entailed" on a consistency-wedge `Sat`
    /// that no main-tableau run verified (the #392/#401 name). What rests on it
    /// depends on `status`: on `NotEntailed` the verdict itself ("not entailed if
    /// the wedge is right"); on `Entailed` only minimality, since a subset probe
    /// that trusted a wrong `Sat` can only have kept an axiom (every justification
    /// returned still entails; `minimal_guaranteed` is not cleared, as it is a
    /// fragment-and-give-up claim). A trust decision, not a give-up: separate from
    /// `incomplete`.
    pub relies_on_trusted_consistency: bool,
    /// #462: some oracle call's deadline-free probe ended in `NoVerdict` (an internal
    /// limit, likely a reasoner bug, #449) and answered `Unknown`. `incomplete` is set
    /// too; this is its own signal so a caller can tell it from a node-cap give-up.
    pub no_verdict: bool,
    /// #510: some oracle call's instance check was cut by the tableau's decision-depth
    /// limit ([`crate::InstanceFlags::depth_capped`]) and answered `Unknown`. A larger
    /// `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or node cap does not recover such a cut; the
    /// deadline-free probe (`RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`) searches much deeper.
    /// `incomplete` is set too. Only `InstanceOf` checks run under a deadline, so only
    /// an instance query (or a search whose checks are instance checks) sets it.
    ///
    /// Report-only: set only when the outcome is `incomplete` for its own reasons (an
    /// `Unknown` verdict, a give-up, `no_verdict`). A cut ⊥-module check is discarded
    /// (the full set decides), so it leaves a definite answer complete and unflagged.
    pub depth_capped: bool,
    /// #917: whether a data property inclusion or disjointness holds stayed open, because its
    /// values may need reasoning by cases (`data_case_split_risk`) and no single value decided
    /// it: a larger budget does not help. #918: or a check whether some of the axioms are
    /// consistent did, for the same reason, within
    /// `RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS`. `incomplete` is set too.
    pub data_values_undecided: bool,
    /// The kinds of axioms of which conversion dropped more in some check, because of the
    /// axioms that the check adds to ask the query (a `HasKey` is used only beside
    /// assertions), each with the most that a check dropped. That includes what is dropped
    /// from the input anyway ([`crate::dropped_axioms`]). The check stayed open, so
    /// `incomplete` is set too; empty if it is not.
    pub probe_dropped: BTreeMap<String, u64>,
    /// #584: the search ran on the saturation-only `Inconsistent` oracle (an
    /// `inconsistent` query, or `subclass owl:Thing owl:Nothing`, whose clash the
    /// `ABox` saturator detects; `RUSTDL_JUSTIFY_SAT_ORACLE=0` turns it off). Its "not
    /// refuted" is no consistency proof, so each justification's
    /// `minimal_guaranteed` is `false`, and an `--all` enumeration may have pruned a
    /// branch that holds another justification: it is not known to be complete.
    /// Every justification returned is still valid. Not a give-up: separate from
    /// `incomplete`.
    pub saturation_oracle: bool,
}

impl<A: ForIRI> JustifyOutcome<A> {
    /// The first justification, or `None` (not entailed, or unknown).
    fn into_first(self) -> Option<Justification<A>> {
        self.justifications.into_iter().next()
    }
}

/// Records whether any probe below the top-level one gave up (#396). Such a
/// probe answers in its sound direction ("not entailed"), so the search stays
/// sound, but a justification may be non-minimal or missing.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct GiveUps {
    pub(crate) gave_up: bool,
}

impl GiveUps {
    /// `entails`, recording a give-up.
    pub(crate) fn entails<A: ForIRI>(
        &mut self,
        onto: &SetOntology<A>,
        q: &Entailment,
    ) -> Result<bool, ReasonError> {
        match entails_reporting(onto, q)? {
            Verdict::Entailed => {
                crate::case_split_limit::progress();
                Ok(true)
            }
            Verdict::NotEntailed => Ok(false),
            Verdict::Unknown => {
                self.gave_up = true;
                Ok(false)
            }
        }
    }
}

/// A search's raw result: the top-level verdict, the justifications (each with
/// whether its own `QuickXplain` gave up), and whether any probe gave up.
#[allow(clippy::struct_excessive_bools)] // as `JustifyOutcome`
struct Search<A: ForIRI> {
    status: Verdict,
    found: Vec<(Vec<Component<A>>, bool)>,
    gave_up: bool,
    /// #429: see [`JustifyOutcome::relies_on_trusted_consistency`].
    trusted: bool,
    /// #462: see [`JustifyOutcome::no_verdict`].
    no_verdict: bool,
    /// #510: see [`JustifyOutcome::depth_capped`].
    depth_capped: bool,
    /// #917: see [`JustifyOutcome::data_values_undecided`].
    data_values_undecided: bool,
    /// See [`JustifyOutcome::probe_dropped`].
    probe_dropped: BTreeMap<String, u64>,
    /// #584: see [`JustifyOutcome::saturation_oracle`].
    saturation_oracle: bool,
}

impl<A: ForIRI> Search<A> {
    fn top_level(status: Verdict) -> Self {
        Self {
            status,
            found: Vec::new(),
            gave_up: false,
            trusted: false,
            no_verdict: false,
            depth_capped: false,
            data_values_undecided: false,
            probe_dropped: BTreeMap::new(),
            saturation_oracle: false,
        }
    }

    fn into_outcome(self, fragment: impl FnOnce() -> FragmentClassification) -> JustifyOutcome<A> {
        // Classify the fragment only once there is a justification to label: on the
        // not-entailed path that convert+analyze would be pure waste.
        let justifications = if self.found.is_empty() {
            Vec::new()
        } else {
            let fragment = fragment();
            self.found
                .into_iter()
                .map(|(axioms, gave_up)| justification(axioms, fragment, gave_up))
                .collect()
        };
        // #510 review: a depth cut is only reported, never a cause of `incomplete`. A
        // cut ⊥-module check is discarded (`localized_candidates` re-decides on the full
        // set), so a scope can carry a depth mark under a definite, complete answer;
        // OR-ing it in would turn repair's "not entailed" into "unknown" (exit 3).
        let incomplete = self.status == Verdict::Unknown || self.gave_up || self.no_verdict;
        JustifyOutcome {
            status: self.status,
            justifications,
            incomplete,
            relies_on_trusted_consistency: self.trusted,
            no_verdict: self.no_verdict,
            depth_capped: self.depth_capped && incomplete,
            // As `depth_capped`: a module check that stayed open is re-decided on the full set.
            data_values_undecided: self.data_values_undecided && incomplete,
            probe_dropped: if incomplete {
                self.probe_dropped
            } else {
                BTreeMap::new()
            },
            saturation_oracle: self.saturation_oracle,
        }
    }
}

/// Per-ontology state precomputed once and reused across justification queries.
///
/// [`find_one_justification`]/[`find_all_justifications`] redo the full-ontology
/// work — the logical-axiom split, the fragment `convert`+classification and (#520,
/// only for an undeclared query entity) the vocabulary — on
/// every call. Preparing once with [`PreparedJustifier::prepare`] and then
/// calling [`PreparedJustifier::find_one`]/[`PreparedJustifier::find_all`] per
/// query amortizes that across many justifications of the same ontology.
pub struct PreparedJustifier<A: ForIRI> {
    fixed: Vec<Component<A>>,
    all_candidates: Vec<Component<A>>,
    fragment: FragmentClassification,
    /// #520: the full ontology's vocabulary (`None` if it did not convert), for the
    /// typed check of a query's undeclared entities ([`Self::background_for`]).
    vocabulary: Option<owl_dl_core::Vocabulary>,
    /// #597: the axioms conversion dropped (empty if it did not convert), for a
    /// caller that reports them beside each justification.
    dropped: owl_dl_core::DroppedAxioms,
    /// #589: a data range may need reasoning by cases (`false` if it did not convert).
    pub(crate) data_case_split_risk: bool,
    /// #699: the input's nesting depth. Every use of the copied axioms runs on a stack sized
    /// for it (`crate::on_input_stack`); past the limit nothing was copied and every query
    /// returns `TooDeep`.
    depth: usize,
}

impl<A: ForIRI> Drop for PreparedJustifier<A> {
    /// #699: the copied axioms nest as deep as the input, and dropping them recurses.
    fn drop(&mut self) {
        let fixed = std::mem::take(&mut self.fixed);
        let all = std::mem::take(&mut self.all_candidates);
        owl_dl_core::nesting::with_stack_for_depth(self.depth, move || drop((fixed, all)));
    }
}

impl<A: ForIRI> PreparedJustifier<A> {
    /// Precompute the reusable per-ontology state (logical-axiom split + fragment).
    /// An input nested deeper than the limit (#699) is not copied: every query on it
    /// returns [`owl_dl_core::convert::ConversionError::TooDeep`].
    #[must_use]
    pub fn prepare(onto: &SetOntology<A>) -> Self {
        let depth = nesting_depth(onto);
        if depth > owl_dl_core::nesting::max_nesting() {
            return Self {
                fixed: Vec::new(),
                all_candidates: Vec::new(),
                fragment: FragmentClassification::OutOfFragment,
                vocabulary: None,
                dropped: owl_dl_core::DroppedAxioms::default(),
                data_case_split_risk: false,
                depth,
            };
        }
        let (fixed, all_candidates) =
            owl_dl_core::nesting::with_stack_for_depth(depth, || logical_axioms(onto));
        // One conversion for both the fragment and #520's vocabulary.
        let internal = owl_dl_core::convert::convert_ontology(onto).ok();
        let fragment = internal
            .as_ref()
            .map_or(FragmentClassification::OutOfFragment, analyze_fragment);
        let data_case_split_risk = internal
            .as_ref()
            .is_some_and(owl_dl_core::convert::data_case_split_risk);
        let (vocabulary, dropped) = internal
            .map_or((None, owl_dl_core::DroppedAxioms::default()), |internal| {
                (Some(internal.vocabulary), internal.dropped)
            });
        Self {
            fixed,
            all_candidates,
            fragment,
            vocabulary,
            dropped,
            data_case_split_risk,
            depth,
        }
    }

    /// #699: the prepared input's nesting depth. A caller that keeps, renders or drops the
    /// axioms of a justification (which nest as deep) can size its stack with it
    /// (`owl_dl_core::nesting::with_stack_for_depth`).
    #[must_use]
    pub fn nesting_depth(&self) -> usize {
        self.depth
    }

    /// #699: run `f`, which uses the copied axioms, on a stack sized for them; or refuse
    /// an input that was too deep to copy. #918: one search, so one [`crate::case_split_limit`].
    pub(crate) fn on_stack<R>(
        &self,
        f: impl FnOnce() -> Result<R, ReasonError>,
    ) -> Result<R, ReasonError> {
        let _limit = crate::case_split_limit::search();
        crate::on_input_stack(self.depth, f)
    }

    /// #597: the axioms conversion dropped from the prepared ontology. A
    /// justification is computed over the weaker ontology, so one may be missing.
    #[must_use]
    pub fn dropped(&self) -> &owl_dl_core::DroppedAxioms {
        &self.dropped
    }

    /// The non-logical background (declarations, imports, ontology metadata) for
    /// `q`: never part of a justification, always part of the reasoned-over
    /// ontology. #520: plus a declaration for each of `q`'s looked-up entities the
    /// ontology uses but does not declare, so that no subset loses one. Every subset
    /// builder (the searches, repair verification, laconic weakening) takes this.
    ///
    /// # Errors
    /// `UnknownClass` / `UnknownIndividual` for an entity the ontology does not have.
    pub(crate) fn background_for(
        &self,
        q: &Entailment,
    ) -> Result<Cow<'_, [Component<A>]>, ReasonError> {
        let missing = undeclared_lookups(&self.fixed, q);
        if missing.is_empty() {
            return Ok(Cow::Borrowed(&self.fixed));
        }
        Ok(with_declarations(
            &self.fixed,
            declarations_for(&missing, self.vocabulary.as_ref())?,
        ))
    }

    /// Every logical axiom: the candidate pool a justification is drawn from.
    pub(crate) fn logical(&self) -> &[Component<A>] {
        &self.all_candidates
    }

    /// One minimal justification for `q` (`None` if not entailed, or if a probe
    /// gave up before deciding — use [`Self::find_one_reporting`] to tell those
    /// apart), reusing the prepared state.
    ///
    /// # Errors
    /// Propagates [`ReasonError`].
    pub fn find_one(&self, q: &Entailment) -> Result<Option<Justification<A>>, ReasonError> {
        Ok(self.find_one_reporting(q)?.into_first())
    }

    /// [`Self::find_one`] with the give-up signal (#396).
    ///
    /// # Errors
    /// Propagates [`ReasonError`].
    pub fn find_one_reporting(&self, q: &Entailment) -> Result<JustifyOutcome<A>, ReasonError> {
        self.on_stack(|| {
            let fixed = self.background_for(q)?;
            Ok(search_one(&fixed, &self.all_candidates, q)?.into_outcome(|| self.fragment))
        })
    }

    /// Up to `max` minimal justifications for `q`, reusing the prepared state.
    /// Empty if not entailed, or if a probe gave up before deciding — use
    /// [`Self::find_all_reporting`] to tell those apart.
    ///
    /// # Errors
    /// Propagates [`ReasonError`].
    pub fn find_all(
        &self,
        q: &Entailment,
        max: usize,
    ) -> Result<Vec<Justification<A>>, ReasonError> {
        Ok(self.find_all_reporting(q, max)?.justifications)
    }

    /// [`Self::find_all`] with the give-up signal (#396).
    ///
    /// # Errors
    /// Propagates [`ReasonError`].
    pub fn find_all_reporting(
        &self,
        q: &Entailment,
        max: usize,
    ) -> Result<JustifyOutcome<A>, ReasonError> {
        self.on_stack(|| {
            let fixed = self.background_for(q)?;
            Ok(search_all(&fixed, &self.all_candidates, q, max)?.into_outcome(|| self.fragment))
        })
    }
}

fn justification<A: ForIRI>(
    axioms: Vec<Component<A>>,
    fragment: FragmentClassification,
    gave_up: bool,
) -> Justification<A> {
    // The empty set is minimal whatever the fragment (#427: the justification of
    // a tautology such as `C ⊑ owl:Thing`).
    let empty = axioms.is_empty();
    Justification {
        axioms,
        fragment,
        minimal_guaranteed: empty
            || (!gave_up
                && matches!(
                    fragment,
                    FragmentClassification::PureEl | FragmentClassification::Horn
                )),
    }
}

/// #401: settle the parent ontology's single-query consistency once, and let
/// every subset probe of this search inherit it. Consistency is monotone, so a
/// subset of a consistent KB is consistent; without this each probe would settle
/// it again (up to the wedge's 10 s budget). An undetermined parent is lent too:
/// its probes then take the seeded path directly, as before #401. `None` when
/// there is nothing to inherit (an `ABox`-free, nominal-bearing or inconsistent
/// parent), and the probes then decide for themselves. An error settling it also
/// means "nothing to inherit": the probes report their own errors as they always
/// did.
pub(crate) fn inherited_query_consistency<A: ForIRI>(
    fixed: &[Component<A>],
    all_candidates: &[Component<A>],
    q: &Entailment,
) -> Option<crate::AssumedQueryConsistency> {
    // Only these entailments probe through the single class queries; settling
    // a verdict for the others (instance, property, inconsistency) is wasted.
    if !matches!(
        q,
        Entailment::SubClassOf { .. }
            | Entailment::EquivalentClasses { .. }
            | Entailment::DisjointClasses { .. }
            | Entailment::Unsatisfiable { .. }
    ) {
        return None;
    }
    // Lend "consistent" and "undetermined"; an inconsistent parent lends
    // nothing, since a subset of it may be consistent. An error settling the
    // parent also lends nothing: each probe then decides for itself.
    let parent = ontology_from(fixed, all_candidates);
    match crate::query_consistency_of(&parent) {
        Ok(Some(v)) if v != crate::QueryConsistency::Inconsistent => {
            Some(crate::inherit_query_consistency(v))
        }
        // With rules a "no" needs the verdict (`or_inconsistent_by_rule`) whether or not the
        // queries can do without the `ABox`.
        Ok(None) if has_rule(&parent) => match crate::is_consistent_with_stats(&parent) {
            Ok((true, stats)) if !stats.incomplete => Some(crate::inherit_query_consistency(
                crate::QueryConsistency::Consistent {
                    trusted: stats.relies_on_trusted_consistency,
                },
            )),
            _ => None,
        },
        _ => None,
    }
}

/// The status of a class query that is not entailed by an ontology whose own consistency was
/// `open` ([`inherited_query_consistency`]): every class query holds if it is inconsistent.
fn on_open(status: Verdict, open: bool) -> Verdict {
    if open && status == Verdict::NotEntailed {
        cases_undecided()
    } else {
        status
    }
}

/// The `QuickXplain` search over an already-split ontology: axioms only, no
/// fragment classification, so callers that don't have one yet can stay lazy.
fn search_one<A: ForIRI>(
    fixed: &[Component<A>],
    all_candidates: &[Component<A>],
    q: &Entailment,
) -> Result<Search<A>, ReasonError> {
    let ((search, trusted), cuts) =
        with_oracle_cuts(|| with_oracle_trust(|| search_one_inner(fixed, all_candidates, q)));
    search.map(|s| Search {
        trusted,
        no_verdict: cuts.no_verdict,
        depth_capped: cuts.depth_capped,
        data_values_undecided: cuts.data_values || cuts.cases,
        probe_dropped: cuts.probe_dropped,
        ..s
    })
}

fn search_one_inner<A: ForIRI>(
    fixed: &[Component<A>],
    all_candidates: &[Component<A>],
    q: &Entailment,
) -> Result<Search<A>, ReasonError> {
    let canonical = canonical_builtin_query(q);
    let q = canonical.as_ref().unwrap_or(q);
    let sat_guard = maybe_saturation_oracle(fixed, all_candidates, q);
    // #584: the saturation-only oracle's "not refuted" is no proof of consistency,
    // so a QuickXplain run on it can keep an axiom a smaller subset does without:
    // its justifications are valid but their minimality is not guaranteed.
    let minimality_unproven = sat_guard.is_some();
    let (_consistency, consistency_open) =
        crate::case_split_limit::gives_up(|| inherited_query_consistency(fixed, all_candidates, q));
    // #369: this oracle maps `Err(Inconsistent)` to the vacuous answer's verdict.
    let _no_lazy = crate::skip_lazy_query_consistency();
    let candidates = match localized_candidates(fixed, all_candidates, q)? {
        Ok(candidates) => candidates,
        // Not entailed (or unknown) — nothing to justify.
        Err(status) => return Ok(Search::top_level(on_open(status, consistency_open))),
    };
    if consistency_open {
        cases_undecided();
    }
    let mut give_ups = GiveUps {
        gave_up: consistency_open,
    };
    let j = quickxplain(fixed, &candidates, q, &mut give_ups)?;
    Ok(Search {
        status: Verdict::Entailed,
        found: vec![(j, give_ups.gave_up || minimality_unproven)],
        gave_up: give_ups.gave_up,
        trusted: false,                 // set by `search_one`
        no_verdict: false,              // set by `search_one`
        depth_capped: false,            // set by `search_one`
        data_values_undecided: false,   // set by `search_one`
        probe_dropped: BTreeMap::new(), // set by `search_one`
        saturation_oracle: minimality_unproven,
    })
}

/// The HST search over an already-split ontology; see [`search_one`].
fn search_all<A: ForIRI>(
    fixed: &[Component<A>],
    all_candidates: &[Component<A>],
    q: &Entailment,
    max: usize,
) -> Result<Search<A>, ReasonError> {
    let ((search, trusted), cuts) =
        with_oracle_cuts(|| with_oracle_trust(|| search_all_inner(fixed, all_candidates, q, max)));
    search.map(|s| Search {
        trusted,
        no_verdict: cuts.no_verdict,
        depth_capped: cuts.depth_capped,
        data_values_undecided: cuts.data_values || cuts.cases,
        probe_dropped: cuts.probe_dropped,
        ..s
    })
}

fn search_all_inner<A: ForIRI>(
    fixed: &[Component<A>],
    all_candidates: &[Component<A>],
    q: &Entailment,
    max: usize,
) -> Result<Search<A>, ReasonError> {
    let canonical = canonical_builtin_query(q);
    let q = canonical.as_ref().unwrap_or(q);
    let sat_guard = maybe_saturation_oracle(fixed, all_candidates, q);
    // #584: the saturation-only oracle's "not refuted" is no proof of consistency,
    // so a QuickXplain run on it can keep an axiom a smaller subset does without:
    // its justifications are valid but their minimality is not guaranteed.
    let minimality_unproven = sat_guard.is_some();
    let (_consistency, consistency_open) =
        crate::case_split_limit::gives_up(|| inherited_query_consistency(fixed, all_candidates, q));
    // #369: this oracle maps `Err(Inconsistent)` to the vacuous answer's verdict.
    let _no_lazy = crate::skip_lazy_query_consistency();
    // Narrow to the query's ⊥-module up front: justification-preserving, so the
    // HST below still discovers *every* justification — over a far smaller set.
    let candidates = match localized_candidates(fixed, all_candidates, q)? {
        Ok(candidates) => candidates,
        // Not entailed (or unknown).
        Err(status) => return Ok(Search::top_level(on_open(status, consistency_open))),
    };
    if consistency_open {
        cases_undecided();
    }
    // A branch probe that gives up prunes its branch, so a justification may be
    // missing; that is recorded in `branch_give_ups`, separately from each
    // justification's own `QuickXplain`.
    let mut branch_give_ups = GiveUps {
        gave_up: consistency_open,
    };
    let mut found: Vec<(Vec<Component<A>>, bool)> = Vec::new();
    let mut seen: std::collections::HashSet<BTreeSet<Component<A>>> =
        std::collections::HashSet::new();
    // HST worklist: each node is a set of candidate-INDICES removed on the path.
    let mut worklist: Vec<BTreeSet<usize>> = vec![BTreeSet::new()];
    let mut explored: BTreeSet<BTreeSet<usize>> = BTreeSet::new();
    while let Some(removed) = worklist.pop() {
        if found.len() >= max {
            break;
        }
        if !explored.insert(removed.clone()) {
            continue;
        }
        // Its branch may hold another justification.
        if crate::case_split_limit::stuck() && !found.is_empty() {
            branch_give_ups.gave_up = true;
            break;
        }
        let subset: Vec<Component<A>> = candidates
            .iter()
            .enumerate()
            .filter(|(i, _)| !removed.contains(i))
            .map(|(_, c)| c.clone())
            .collect();
        // Without anything removed, `candidates` entail `q`: just decided.
        if !removed.is_empty() && !branch_give_ups.entails(&ontology_from(fixed, &subset), q)? {
            continue; // this branch cannot yield a justification
        }
        let mut give_ups = GiveUps {
            gave_up: consistency_open,
        };
        let j = quickxplain(fixed, &subset, q, &mut give_ups)?;
        branch_give_ups.gave_up |= give_ups.gave_up;
        // Record if this justification (as an axiom SET) is new.
        let key: BTreeSet<Component<A>> = j.iter().cloned().collect();
        if seen.insert(key) {
            found.push((j.clone(), give_ups.gave_up || minimality_unproven));
        }
        // Branch: remove each justification axiom (by its candidate index).
        for c in &j {
            if let Some(idx) = candidates.iter().position(|x| x == c) {
                let mut next = removed.clone();
                next.insert(idx);
                worklist.push(next);
            }
        }
    }
    Ok(Search {
        status: Verdict::Entailed,
        found,
        gave_up: branch_give_ups.gave_up,
        trusted: false,                 // set by `search_all`
        no_verdict: false,              // set by `search_all`
        depth_capped: false,            // set by `search_all`
        data_values_undecided: false,   // set by `search_all`
        probe_dropped: BTreeMap::new(), // set by `search_all`
        saturation_oracle: minimality_unproven,
    })
}

/// Find ONE justification for `q` in `onto`, or `Ok(None)` if `onto` does not
/// entail `q`. `QuickXplain` over the logical axioms; minimal on EL/Horn
/// (rustdl complete), guaranteed-entailing on SROIQ.
///
/// # Errors
/// Propagates [`ReasonError`].
///
/// A probe that gives up before deciding also yields `Ok(None)`; use
/// [`find_one_justification_reporting`] to tell that apart from a non-entailment.
pub fn find_one_justification<A: ForIRI>(
    onto: &SetOntology<A>,
    q: &Entailment,
) -> Result<Option<Justification<A>>, ReasonError> {
    Ok(find_one_justification_reporting(onto, q)?.into_first())
}

/// [`find_one_justification`] with the give-up signal (#396).
///
/// # Errors
/// Propagates [`ReasonError`].
pub fn find_one_justification_reporting<A: ForIRI>(
    onto: &SetOntology<A>,
    q: &Entailment,
) -> Result<JustifyOutcome<A>, ReasonError> {
    let _limit = crate::case_split_limit::search();
    // #699: the search copies and rebuilds the input's axioms; sized, or refused.
    crate::on_input_stack(nesting_depth(onto), || {
        let (fixed, all_candidates) = logical_axioms(onto);
        let fixed = query_background(&fixed, &all_candidates, q)?;
        // The fragment is classified only if there is a justification to label. (A
        // [`PreparedJustifier`] amortizes it instead — a single query cannot.)
        Ok(search_one(&fixed, &all_candidates, q)?.into_outcome(|| fragment_of(onto)))
    })
}

fn fragment_of<A: ForIRI>(onto: &SetOntology<A>) -> FragmentClassification {
    owl_dl_core::convert::convert_ontology(onto)
        .map_or(FragmentClassification::OutOfFragment, |internal| {
            analyze_fragment(&internal)
        })
}

/// `QuickXplain` (Junker 2004): minimal `C' ⊆ candidates` with
/// `fixed ∪ C' ⊨ q`. Precondition: `fixed ∪ candidates ⊨ q`.
///
/// A subset probe that gives up reads as "not entailed", which only keeps more
/// axioms: the result still entails, but may not be minimal. Such a give-up is
/// recorded in `give_ups` (#396), unless the result is minimal all the same
/// ([`proven_minimal`]). After many in a row ([`crate::case_split_limit::stuck`])
/// what is left of `candidates` is kept without more probes.
pub(crate) fn quickxplain<A: ForIRI>(
    fixed: &[Component<A>],
    candidates: &[Component<A>],
    q: &Entailment,
    give_ups: &mut GiveUps,
) -> Result<Vec<Component<A>>, ReasonError> {
    if keep_all(give_ups) {
        return Ok(candidates.to_vec());
    }
    if give_ups.entails(&ontology_from(fixed, &[]), q)? {
        return Ok(Vec::new()); // background alone entails ⇒ no candidate needed
    }
    let j = if candidates.len() <= 1 {
        candidates.to_vec()
    } else {
        qx(fixed, true, candidates, q, give_ups)?
    };
    if give_ups.gave_up && crate::case_split_limit::gave_up() && proven_minimal(fixed, &j, q)? {
        give_ups.gave_up = false;
    }
    Ok(j)
}

/// Whether `q` needs every axiom of `j`: then no smaller subset entails it either, whatever
/// the search did not decide (#918). Each check decides for itself, without a consistency
/// lent by the whole ontology, which may be what stayed open.
fn proven_minimal<A: ForIRI>(
    fixed: &[Component<A>],
    j: &[Component<A>],
    q: &Entailment,
) -> Result<bool, ReasonError> {
    let _alone = crate::lend_no_consistency();
    for i in 0..j.len() {
        if crate::case_split_limit::stuck() {
            return Ok(false);
        }
        let rest: Vec<Component<A>> = [&j[..i], &j[i + 1..]].concat();
        if entails_reporting(&ontology_from(fixed, &rest), q)? != Verdict::NotEntailed {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Find up to `max` minimal justifications for `q` via a Reiter Hitting-Set
/// Tree over [`quickxplain`] (`QuickXplain`). Returns `[]` if `q` is not entailed.
///
/// When capped, the returned justifications are the first `max` found in the
/// HST's DFS traversal order — no particular preference (e.g. smallest) among
/// them is guaranteed.
///
/// A probe that gives up before deciding also yields `[]`; use
/// [`find_all_justifications_reporting`] to tell that apart from a
/// non-entailment, and to learn whether the enumeration lost a branch.
///
/// # Errors
/// Propagates [`ReasonError`].
pub fn find_all_justifications<A: ForIRI>(
    onto: &SetOntology<A>,
    q: &Entailment,
    max: usize,
) -> Result<Vec<Justification<A>>, ReasonError> {
    Ok(find_all_justifications_reporting(onto, q, max)?.justifications)
}

/// [`find_all_justifications`] with the give-up signal (#396).
///
/// # Errors
/// Propagates [`ReasonError`].
pub fn find_all_justifications_reporting<A: ForIRI>(
    onto: &SetOntology<A>,
    q: &Entailment,
    max: usize,
) -> Result<JustifyOutcome<A>, ReasonError> {
    let _limit = crate::case_split_limit::search();
    // #699: the search copies and rebuilds the input's axioms; sized, or refused.
    crate::on_input_stack(nesting_depth(onto), || {
        let (fixed, all_candidates) = logical_axioms(onto);
        let fixed = query_background(&fixed, &all_candidates, q)?;
        Ok(search_all(&fixed, &all_candidates, q, max)?.into_outcome(|| fragment_of(onto)))
    })
}

fn keep_all(give_ups: &mut GiveUps) -> bool {
    let stuck = crate::case_split_limit::stuck();
    give_ups.gave_up |= stuck;
    stuck
}

/// Precondition: `fixed ∪ candidates ⊨ q`, so that `candidates` is always an answer.
/// `delta_nonempty`: whether the most recent addition to `fixed` was non-empty
/// (if empty, skip the redundant entailment check at this node).
fn qx<A: ForIRI>(
    fixed: &[Component<A>],
    delta_nonempty: bool,
    candidates: &[Component<A>],
    q: &Entailment,
    give_ups: &mut GiveUps,
) -> Result<Vec<Component<A>>, ReasonError> {
    if keep_all(give_ups) {
        return Ok(candidates.to_vec());
    }
    if delta_nonempty && give_ups.entails(&ontology_from(fixed, &[]), q)? {
        return Ok(Vec::new());
    }
    if candidates.len() == 1 {
        return Ok(candidates.to_vec());
    }
    let mid = candidates.len() / 2;
    let (c1, c2) = candidates.split_at(mid);
    let fixed_c1: Vec<Component<A>> = fixed.iter().chain(c1.iter()).cloned().collect();
    let d2 = qx(&fixed_c1, !c1.is_empty(), c2, q, give_ups)?;
    let fixed_d2: Vec<Component<A>> = fixed.iter().chain(d2.iter()).cloned().collect();
    let d1 = qx(&fixed_d2, !d2.is_empty(), c1, q, give_ups)?;
    let mut out = d1;
    out.extend(d2);
    Ok(out)
}

#[cfg(test)]
mod trusted_cases_tests {
    use super::{
        ORACLE_TRUSTED, OracleCuts, Verdict, cases_undecided, with_oracle_cuts, with_oracle_trust,
        with_trusted_cases,
    };

    /// A pool's thread that caught a panic goes on with other searches.
    #[test]
    fn a_panic_inside_does_not_leave_the_trust() {
        let _ = std::panic::catch_unwind(|| {
            with_trusted_cases(|| {
                assert_eq!(cases_undecided(), Verdict::NotEntailed);
                panic!("inside");
            })
        });
        assert_eq!(cases_undecided(), Verdict::Unknown);
    }

    #[test]
    fn a_panic_inside_does_not_leave_its_marks() {
        let ((), cuts) = with_oracle_cuts(|| {
            let _ = std::panic::catch_unwind(|| {
                with_oracle_cuts(|| {
                    cases_undecided();
                    panic!("inside");
                })
            });
        });
        assert_eq!(cuts, OracleCuts::default());
        let ((), trusted) = with_oracle_trust(|| {
            let _ = std::panic::catch_unwind(|| {
                with_oracle_trust(|| {
                    ORACLE_TRUSTED.with(|c| c.set(true));
                    panic!("inside");
                })
            });
        });
        assert!(!trusted);
    }
}

#[cfg(test)]
mod verdict_tests {
    use super::Verdict;
    use Verdict::{Entailed, NotEntailed, Unknown};

    const ALL: [Verdict; 3] = [Entailed, NotEntailed, Unknown];

    #[test]
    fn a_give_up_is_only_a_negative_called_into_question() {
        assert_eq!(Verdict::from_check(true, false), Entailed);
        assert_eq!(Verdict::from_check(true, true), Entailed);
        assert_eq!(Verdict::from_check(false, false), NotEntailed);
        assert_eq!(Verdict::from_check(false, true), Unknown);
    }

    #[test]
    fn and_is_decided_by_a_definite_no_on_either_side() {
        for a in ALL {
            for b in ALL {
                let mut ran = false;
                let got = a
                    .and(|| {
                        ran = true;
                        Ok(b)
                    })
                    .expect("the closure returns Ok");
                let want = match (a, b) {
                    (NotEntailed, _) | (_, NotEntailed) => NotEntailed,
                    (Entailed, Entailed) => Entailed,
                    _ => Unknown,
                };
                assert_eq!(got, want, "{a:?} AND {b:?}");
                // The second half runs unless the first is a definite no: after a
                // give-up it may still decide.
                assert_eq!(ran, a != NotEntailed, "{a:?} AND {b:?}");
            }
        }
    }
}

#[cfg(test)]
mod oracle_trust_tests {
    use super::{Entailment, Verdict, entails_reporting, note_oracle_trust, with_oracle_trust};
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::io::Cursor;

    /// #392's fixture: the wedge decides it `Sat`.
    fn fixture() -> SetOntology<RcStr> {
        let src = "Prefix(:=<http://ex/#>) Ontology(<http://ex/o> \
             Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) \
             Declaration(Class(:D)) Declaration(ObjectProperty(:r)) \
             SubClassOf(:A ObjectUnionOf(:C :D)) SubClassOf(:C :B) SubClassOf(:D :B) \
             ClassAssertion(:A :a) ObjectPropertyAssertion(:r :a :b))";
        read(&mut Cursor::new(src), ParserConfiguration::default())
            .expect("parse")
            .0
    }

    fn sub(sub: &str, sup: &str) -> Entailment {
        Entailment::SubClassOf {
            sub: format!("http://ex/#{sub}"),
            sup: format!("http://ex/#{sup}"),
        }
    }

    /// #429: #401's lent consistency reports the trust on an entailed class check
    /// too (`decide_query_raw` returns `trusted` whatever the verdict), so the
    /// oracle masks it: only a "not entailed" verdict, the only one a wrong `Sat`
    /// could have produced, marks the scope.
    #[test]
    fn only_a_not_entailed_verdict_marks() {
        let trusted = crate::QueryStats {
            relies_on_trusted_consistency: true,
            ..crate::QueryStats::default()
        };
        let ((), marked) = with_oracle_trust(|| note_oracle_trust(false, &trusted));
        assert!(!marked, "an entailed verdict never rests on the trust");
        let ((), marked) = with_oracle_trust(|| note_oracle_trust(true, &trusted));
        assert!(marked);
        let ((), marked) =
            with_oracle_trust(|| note_oracle_trust(true, &crate::QueryStats::default()));
        assert!(!marked, "no trust, no mark");
        // End to end: `Inconsistent` on the consistent fixture is "not entailed"
        // on #392's trusted `Sat`.
        let o = fixture();
        let (v, marked) = with_oracle_trust(|| entails_reporting(&o, &Entailment::Inconsistent));
        assert_eq!(v.expect("oracle"), Verdict::NotEntailed);
        assert!(marked);
    }

    /// Scopes nest: an inner mark reaches the outer scope, and an outer scope
    /// keeps its own mark across an unmarked inner one. `Inconsistent` on the
    /// consistent fixture is "not entailed" on #392's trusted `Sat`.
    #[test]
    fn scopes_nest() {
        let o = fixture();
        let ((), outer) = with_oracle_trust(|| {
            let (_, inner) = with_oracle_trust(|| entails_reporting(&o, &Entailment::Inconsistent));
            assert!(inner);
        });
        assert!(outer);
        let ((), outer) = with_oracle_trust(|| {
            let _ = entails_reporting(&o, &Entailment::Inconsistent);
            let (_, inner) = with_oracle_trust(|| entails_reporting(&o, &sub("A", "B")));
            assert!(!inner);
        });
        assert!(outer, "the inner scope must restore the outer mark");
    }
}

/// #510 review: a depth cut on the ⊥-module check is discarded (the full set decides),
/// so it must not make a definite answer incomplete. With the depth mark OR-ed into
/// `incomplete`, `repair` printed "unknown" and exited 3 on a non-entailment the full
/// set decides, and `justify --all` truncated an entailed search. No natural fixture
/// pins this: the module is a subset of the full set, so a module that depth-cuts
/// while the full set decides depends on search order. The seam makes the module
/// check act as a depth-cut instance probe does (mark, `Unknown`).
#[cfg(test)]
mod module_depth_cut_tests {
    use super::{
        Entailment, TEST_MODULE_DEPTH_CUT, Verdict, find_all_justifications_reporting,
        find_one_justification_reporting, localized_candidates, logical_axioms, with_oracle_cuts,
    };
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::io::Cursor;

    fn fixture() -> SetOntology<RcStr> {
        let src = "Prefix(:=<http://ex/#>) Ontology(<http://ex/o> \
             Declaration(Class(:X)) Declaration(Class(:Y)) Declaration(Class(:Z)) \
             Declaration(NamedIndividual(:a)) \
             SubClassOf(:X :Y) ClassAssertion(:X :a))";
        read(&mut Cursor::new(src), ParserConfiguration::default())
            .expect("fixture parses")
            .0
    }

    fn instance(class: &str) -> Entailment {
        Entailment::InstanceOf {
            individual: "http://ex/#a".into(),
            class: format!("http://ex/#{class}"),
        }
    }

    /// Sets the seam on this test's thread for the guard's lifetime.
    struct Seam;
    impl Seam {
        fn on() -> Self {
            TEST_MODULE_DEPTH_CUT.with(|c| c.set(true));
            Seam
        }
    }
    impl Drop for Seam {
        fn drop(&mut self) {
            TEST_MODULE_DEPTH_CUT.with(|c| c.set(false));
        }
    }

    /// The instrument fires: under the seam the module check marks a depth cut and
    /// the full set still decides.
    #[test]
    fn the_seam_marks_a_depth_cut_on_the_module_check() {
        let o = fixture();
        let (fixed, all) = logical_axioms(&o);
        let _s = Seam::on();
        for (class, want) in [("Y", Ok(())), ("Z", Err(Verdict::NotEntailed))] {
            let (got, cuts) =
                with_oracle_cuts(|| localized_candidates(&fixed, &all, &instance(class)));
            assert!(cuts.depth_capped, "{class}: the seam did not mark");
            assert_eq!(got.expect("no error").map(|_| ()), want, "{class}");
        }
    }

    #[test]
    fn a_discarded_module_depth_cut_leaves_a_definite_answer_complete() {
        let o = fixture();
        let _s = Seam::on();
        for (class, status) in [("Y", Verdict::Entailed), ("Z", Verdict::NotEntailed)] {
            let q = instance(class);
            let outcomes = [
                (
                    "find_one",
                    find_one_justification_reporting(&o, &q).expect("ok"),
                ),
                (
                    "find_all",
                    find_all_justifications_reporting(&o, &q, 10).expect("ok"),
                ),
                (
                    "laconic",
                    crate::find_all_laconic_justifications_reporting(&o, &q, 10).expect("ok"),
                ),
            ];
            for (api, out) in outcomes {
                assert_eq!(out.status, status, "{api} {class}");
                assert!(
                    !out.incomplete,
                    "{api} {class}: a discarded cut made it incomplete"
                );
                assert!(!out.depth_capped && !out.no_verdict, "{api} {class}");
                assert_eq!(
                    out.justifications.len(),
                    usize::from(class == "Y"),
                    "{api} {class}"
                );
            }
            // `repair`'s exit code and "not entailed" line read these fields.
            let r = crate::find_repairs(&o, &q, 10).expect("ok");
            assert_eq!(r.entailed, class == "Y", "repair {class}");
            assert!(
                !r.incomplete && !r.depth_capped,
                "repair {class}: {}",
                r.incomplete
            );
            if class == "Y" {
                assert!(r.complete && !r.repairs.is_empty(), "repair {class}");
            }
        }
    }
}

#[test]
fn universal_role_survives_bottom_locality_substitution() {
    use horned_owl::io::{ParserConfiguration, ofn::reader::read};
    use horned_owl::model::RcStr;
    let local = |role: &str| {
        let src = format!(
            "Prefix(:=<http://ex/#>) Ontology(
            Declaration(Class(:C)) Declaration(Class(:D)) Declaration(ObjectProperty(:r))
            SubClassOf(ObjectSomeValuesFrom({role} :C) :D))"
        );
        let (ontology, _): (SetOntology<RcStr>, _) =
            read(&mut src.as_bytes(), ParserConfiguration::default()).expect("parse");
        let (_, axioms) = logical_axioms(&ontology);
        assert_eq!(axioms.len(), 1);
        let sig = HashSet::from(["http://ex/#C".to_owned(), "http://ex/#D".to_owned()]);
        is_bot_local(&axioms[0], &sig)
    };
    assert!(
        local(":r"),
        "an ordinary out-of-signature role becomes empty"
    );
    // On a one-element domain with C nonempty and D empty, ∃U.C is
    // the whole domain. The axiom can therefore be false after substitution.
    assert!(!local("owl:topObjectProperty"), "U remains universal");
    assert!(!local("ObjectInverseOf(owl:topObjectProperty)"));
}

#[test]
fn universal_role_module_controls() {
    use horned_owl::io::{ParserConfiguration, ofn::reader::read};
    use horned_owl::model::RcStr;
    let extract = |src: &str, seed: &[&str]| {
        let (ontology, _): (SetOntology<RcStr>, _) =
            read(&mut src.as_bytes(), ParserConfiguration::default()).expect("parse");
        let (_, axioms) = logical_axioms(&ontology);
        let sig = seed.iter().map(|s| (*s).to_owned()).collect();
        let module = extract_bot_module(&axioms, &sig);
        (axioms, module)
    };
    // These three modules contain exactly the logical axioms of the source.
    let hdr = "Prefix(:=<http://rustdl.test/>) Prefix(owl:=<http://www.w3.org/2002/07/owl#>)";
    for body in [
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:Test))
         DisjointClasses(:A :B)
         EquivalentClasses(:Test ObjectIntersectionOf(:A :B))",
        "Declaration(Class(:Veg)) Declaration(Class(:Meat)) Declaration(Class(:Test))
         Declaration(ObjectProperty(:hasTopping))
         DisjointClasses(:Veg :Meat)
         EquivalentClasses(:Test ObjectIntersectionOf(
             ObjectAllValuesFrom(:hasTopping :Veg) ObjectSomeValuesFrom(:hasTopping :Meat)))",
        "Declaration(Class(:Test)) Declaration(Class(:A)) Declaration(ObjectProperty(:r))
         Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
         Declaration(NamedIndividual(:c))
         TransitiveObjectProperty(:r)
         ObjectPropertyAssertion(:r :a :b) ObjectPropertyAssertion(:r :b :c)
         ClassAssertion(:A :c)
         ClassAssertion(ObjectAllValuesFrom(:r ObjectComplementOf(:A)) :a)
         EquivalentClasses(:Test ObjectOneOf(:a))",
    ] {
        let src = format!("{hdr} Ontology({body})");
        assert!(!src.contains("topObjectProperty"));
        let (axioms, module) = extract(&src, &["http://rustdl.test/Test"]);
        assert!(!axioms.is_empty());
        assert_eq!(module, axioms);
    }
    let seed = ["http://ex/#C", "http://ex/#D"];
    let src = "Prefix(:=<http://ex/#>) Ontology(
        Declaration(Class(:C)) Declaration(Class(:D))
        Declaration(Class(:X)) Declaration(Class(:Y))
        Declaration(ObjectProperty(:r))
        SubClassOf(:X :Y)
        SubClassOf(ObjectSomeValuesFrom(:r :C) :D))";
    let (axioms, module) = extract(src, &seed);
    assert_eq!(axioms.len(), 2);
    assert!(module.is_empty());
    let (_, module) = extract(&src.replace("(:r :C)", "(owl:topObjectProperty :C)"), &seed);
    // The unrelated X ⊑ Y must stay out even when the universal role is retained.
    assert!(!module.contains(&axioms[0]) && !module.contains(&axioms[1]));
    assert_eq!(module.len(), 1);
}

/// One row per `role_is_bot` / `data_role_is_bot` arm of `is_bot_local`. `{R}` is
/// replaced by `owl:topObjectProperty`, `ObjectInverseOf(owl:topObjectProperty)` (rows that allow
/// an expression) and an ordinary external role `:r`. Seed signature: C, D, s, p.
#[test]
fn universal_role_is_bot_local_per_arm() {
    use horned_owl::io::{ParserConfiguration, ofn::reader::read};
    use horned_owl::model::RcStr;
    let local = |axiom: &str| {
        let src = format!(
            "Prefix(:=<http://ex/#>) Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
             Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
             Ontology(Declaration(Class(:C)) Declaration(Class(:D)) Declaration(Class(:X))
             Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))
             Declaration(ObjectProperty(:t)) Declaration(DataProperty(:p))
             Declaration(DataProperty(:q)) {axiom})"
        );
        let (ontology, _): (SetOntology<RcStr>, _) =
            read(&mut src.as_bytes(), ParserConfiguration::default()).expect("parse");
        let (_, axioms) = logical_axioms(&ontology);
        assert_eq!(axioms.len(), 1, "{axiom}");
        let sig: HashSet<String> = ["C", "D", "s", "p"]
            .iter()
            .map(|n| format!("http://ex/#{n}"))
            .collect();
        is_bot_local(&axioms[0], &sig)
    };
    const U: &str = "owl:topObjectProperty";
    const INV_U: &str = "ObjectInverseOf(owl:topObjectProperty)";
    // (axiom template, U-shaped expected local, ordinary-external-role expected local,
    //  whether `{R}` may be an inverse expression)
    let obj: &[(&str, bool, bool, bool)] = &[
        (
            "SubClassOf(ObjectSomeValuesFrom({R} :X) :D)",
            true,
            true,
            true,
        ),
        (
            "SubClassOf(ObjectSomeValuesFrom({R} :C) :D)",
            false,
            true,
            true,
        ),
        (
            "SubClassOf(ObjectMinCardinality(1 {R} :C) :D)",
            false,
            true,
            true,
        ),
        (
            "SubClassOf(ObjectMinCardinality(1 {R} :X) :D)",
            true,
            true,
            true,
        ),
        (
            "SubClassOf(:C ObjectMaxCardinality(0 {R} :C))",
            false,
            true,
            true,
        ),
        (
            "SubClassOf(:C ObjectAllValuesFrom({R} :D))",
            false,
            true,
            true,
        ),
        ("SubClassOf(ObjectHasValue({R} :a) :D)", false, true, true),
        ("SubClassOf(ObjectHasSelf({R}) :D)", false, true, true),
        ("ObjectPropertyDomain({R} :C)", false, true, true),
        ("ObjectPropertyRange({R} :C)", false, true, true),
        ("SubObjectPropertyOf({R} :s)", false, true, true),
        (
            "SubObjectPropertyOf(ObjectPropertyChain({R} :s) :s)",
            false,
            true,
            true,
        ),
        (
            "SubObjectPropertyOf(ObjectPropertyChain({R} {R}) :s)",
            false,
            true,
            true,
        ),
        ("EquivalentObjectProperties({R} :t)", false, true, true),
        ("InverseObjectProperties({R} :t)", false, true, false),
        ("DisjointObjectProperties({R} :t)", true, true, true),
        ("DisjointObjectProperties({R} :s)", false, true, true),
        ("FunctionalObjectProperty({R})", false, true, true),
        ("InverseFunctionalObjectProperty({R})", false, true, true),
        ("TransitiveObjectProperty({R})", false, true, false),
        ("SymmetricObjectProperty({R})", false, true, false),
        ("IrreflexiveObjectProperty({R})", false, true, true),
        ("AsymmetricObjectProperty({R})", false, true, true),
    ];
    // Collect every mismatch so a failure names all the rows that broke.
    let mut bad = Vec::new();
    let mut check = |label: &str, tpl: &str, role: &str, want: bool| {
        if local(&tpl.replace("{R}", role)) != want {
            bad.push(format!("{label}: {tpl} (want local={want})"));
        }
    };
    for &(tpl, want_u, want_r, inv_ok) in obj {
        check("U", tpl, U, want_u);
        check("r", tpl, ":r", want_r);
        if inv_ok {
            check("Inv(U)", tpl, INV_U, want_u);
        }
    }
    // Data side: owl:topDataProperty is universal, owl:bottomDataProperty stays empty.
    const TOP_DP: &str = "owl:topDataProperty";
    let data: &[(&str, bool, bool)] = &[
        (
            "SubClassOf(DataSomeValuesFrom({R} rdfs:Literal) :D)",
            false,
            true,
        ),
        ("DataPropertyDomain({R} :C)", false, true),
        ("SubDataPropertyOf({R} :q)", false, true),
        ("FunctionalDataProperty({R})", false, true),
        ("DisjointDataProperties({R} :p)", false, true),
    ];
    for &(tpl, want_top, want_q) in data {
        check("topDP", tpl, TOP_DP, want_top);
        check("q", tpl, ":q", want_q);
    }
    assert!(bad.is_empty(), "mismatched rows:\n{}", bad.join("\n"));
    assert!(
        local("FunctionalDataProperty(owl:bottomDataProperty)"),
        "owl:bottomDataProperty stays empty"
    );
}
