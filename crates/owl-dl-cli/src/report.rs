//! `rustdl report`: a self-contained HTML debugging report (summary + diagnose
//! roots/derived + per-root justification + repairs). Presentation-only over the
//! shipped reasoner output; runs no new reasoning; read-only.

// Style-only; the `write!`-into-String alternative cascades into `unwrap_used`
// (warn→error here) at every site. PERMANENT — the verbatim renderer trips this
// regardless of wiring; do NOT remove in Task 5.
#![allow(clippy::format_push_string)]

use anyhow::Context;
use horned_owl::curie::PrefixMapping;
use horned_owl::io::omn::AsManchester;
use horned_owl::model::{Component, RcStr};
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::Repair;
use owl_dl_reasoner::justify::{Entailment, PreparedJustifier, component_entities};
use std::collections::HashMap;

/// One root unsatisfiable class with its explanation and fixes.
pub(crate) struct RootEntry {
    pub(crate) iri: String,
    pub(crate) justification: Vec<Component<RcStr>>,
    /// #625: `justification` is guaranteed minimal (`Justification::minimal_guaranteed`).
    pub(crate) minimal: bool,
    pub(crate) repairs: Vec<Repair<RcStr>>,
    pub(crate) derives: Vec<String>,
}

/// The inconsistency explanation (when the whole ontology is inconsistent).
pub(crate) struct Section {
    pub(crate) justification: Vec<Component<RcStr>>,
    /// #625: `justification` is guaranteed minimal; the inconsistency search may run on
    /// the saturation-only oracle (#584), which clears it.
    pub(crate) minimal: bool,
    pub(crate) repairs: Vec<Repair<RcStr>>,
}

/// Everything the HTML renderer needs — assembled by `build_report`.
// `struct_excessive_bools`: each bool is an independent signal the page renders.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct Report {
    pub(crate) ontology_path: String,
    pub(crate) class_count: usize,
    pub(crate) consistent: bool,
    /// The consistency check had no answer (`ClassificationStats::consistency_undetermined`), so
    /// `consistent` only says that no contradiction was found. Rendered as a banner.
    pub(crate) consistency_undetermined: bool,
    pub(crate) fragment: String,
    pub(crate) inconsistency: Option<Section>,
    pub(crate) roots: Vec<RootEntry>,
    pub(crate) derived: Vec<(String, Vec<String>)>,
    pub(crate) n_unsat: usize,
    pub(crate) n_root: usize,
    pub(crate) n_derived: usize,
    pub(crate) repairs_complete: bool,
    pub(crate) truncated_roots: usize,
    /// A reasoner check under the report gave up (#396): a justification or repair
    /// search, or diagnose's consistency check. Rendered as a warning banner. The give-ups of
    /// [`Self::data_values_undecided`] are not counted here.
    pub(crate) incomplete: bool,
    /// A check stayed open because data values may need reasoning by cases
    /// (`JustifyOutcome::data_values_undecided`). Its own banner, with `justify`'s text.
    pub(crate) data_values_undecided: bool,
    /// #896: the diagnosis's `invalid_models_undecided`. Not in `incomplete`, whose text names
    /// another cause.
    pub(crate) invalid_models_undecided: usize,
    /// #462: a deadline-free probe under the report ended in `NoVerdict` (an internal
    /// limit, likely a reasoner bug, #449). `incomplete` is set too; the CLI adds #449's
    /// note and exits 3.
    pub(crate) no_verdict: bool,
    /// #619: axioms conversion could not represent and dropped (kind → count), from the
    /// classification the report runs (the same conversion as its justifications and
    /// repairs). Rendered as a banner; the footer then claims repair completeness only
    /// w.r.t. the converted ontology.
    pub(crate) dropped: std::collections::BTreeMap<String, u64>,
    /// #619 / #543: a universal role read as an ordinary property. Not masked on an
    /// inconsistent ontology: the report's repairs are verified by negative answers,
    /// which the flag says may be wrong. Rendered as a banner.
    pub(crate) universal_role_ordinary: bool,
    /// #589: a data range may need reasoning by cases rustdl does not do. Not masked,
    /// for the same reason as `universal_role_ordinary`. Rendered as a banner.
    pub(crate) data_case_split_risk: bool,
    /// #613: the diagnosis's `complex_disjoint_unverified`. Rendered as a banner.
    pub(crate) complex_disjoint_unverified: usize,
    /// #752: the diagnosis's `unsat_list_may_be_incomplete()`: the ontology is consistent
    /// and its unsatisfiable-class list is not guaranteed complete. Rendered as a banner, and
    /// the "No problems found" heading and the footer carry the caveat.
    pub(crate) unsat_list_may_be_incomplete: bool,
    /// #752: why the unsat list is not guaranteed complete ([`unsat_list_reasons`]: the
    /// diagnosis's `trusted_sat_refutations`, `unencoded_chain_block_sats`, trusted consistency,
    /// give-ups and unverified complex disjointness, with their counts), named in the banner.
    /// Empty when it is.
    pub(crate) unsat_list_reasons: Vec<String>,
}

/// #752: the known reasons a diagnosis's unsatisfiable-class list is not guaranteed complete,
/// as plain text, shared by `diagnose`'s stderr warning and `report`'s banner. Falls back to
/// the generic reason (the input is outside the fragment where the answer is proven
/// complete) only when no specific signal is set. Empty when the list is guaranteed.
pub(crate) fn unsat_list_reasons(d: &owl_dl_reasoner::Diagnosis) -> Vec<String> {
    if !d.unsat_list_may_be_incomplete() {
        return Vec::new();
    }
    let mut why = Vec::new();
    if d.trusted_sat_refutations > 0 {
        why.push(format!(
            "{} verdict(s) rest on the hypertableau's Sat, which is not validated as a model \
             (trusted_sat_refutations, #661)",
            d.trusted_sat_refutations
        ));
    }
    if d.unencoded_chain_block_sats > 0 {
        why.push(format!(
            "{} main-tableau model(s) rested on a pair block where the role-chain encoding \
             fell back (unencoded_chain_block_sats, #712)",
            d.unencoded_chain_block_sats
        ));
    }
    if d.relies_on_trusted_consistency {
        why.push(
            "consistency rests on the consistency wedge's model alone, which is not proven \
             (relies_on_trusted_consistency, #429)"
                .to_string(),
        );
    }
    if d.consistency_gave_up {
        why.push("the consistency check gave up (#396)".to_string());
    }
    let other_cuts = d.unsat_probes_cut - d.invalid_models_undecided;
    if other_cuts > 0 {
        why.push(format!(
            "{other_cuts} unsatisfiability check(s) were cut (#396)"
        ));
    }
    if d.invalid_models_undecided > 0 {
        why.push(crate::invalid_models_undecided_text(
            d.invalid_models_undecided,
        ));
    }
    if d.complex_disjoint_unverified > 0 {
        why.push(format!(
            "{} verdict(s) rest on a run without the complex disjointness encodings \
             (complex_disjoint_unverified, #613)",
            d.complex_disjoint_unverified
        ));
    }
    if why.is_empty() {
        why.push(
            "the input is outside the fragment where rustdl's answer is proven complete \
             (pure EL, nothing cut, dropped or trusted)"
                .to_string(),
        );
    }
    why
}

/// #625: the justification heading claims minimality only when it is guaranteed.
fn justification_label(minimal: bool) -> &'static str {
    if minimal {
        "minimal justification"
    } else {
        "a justification; minimality not guaranteed"
    }
}

/// HTML-escape text for safe, faithful embedding as element content.
/// `&` first (so it doesn't double-escape the entities it introduces).
fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const REPORT_CSS: &str = r"
:root{--ink:#1a1a1a;--muted:#6b7280;--line:#e5e7eb;--root:#b91c1c;--derived:#b45309;--fix:#047857;--chip:#f3f4f6}
body{font:15px/1.55 -apple-system,system-ui,sans-serif;color:var(--ink);max-width:920px;margin:0 auto;padding:28px 20px 80px}
h1{font-size:22px;margin:0 0 2px}.path{color:var(--muted);font:13px ui-monospace,monospace;margin:0 0 18px}
.summary{display:grid;grid-template-columns:repeat(auto-fit,minmax(130px,1fr));gap:10px;margin:0 0 26px}
.stat{border:1px solid var(--line);border-radius:8px;padding:10px 12px}.stat .n{font-size:20px;font-weight:700}
.stat .l{font-size:12px;color:var(--muted);text-transform:uppercase;letter-spacing:.03em}
.ok{color:var(--fix)}.bad{color:var(--root)}
h2{font-size:15px;text-transform:uppercase;letter-spacing:.04em;color:var(--muted);border-bottom:1px solid var(--line);padding-bottom:6px;margin:30px 0 12px}
details{border:1px solid var(--line);border-left:3px solid var(--root);border-radius:0 6px 6px 0;margin:8px 0;padding:0 14px}
details[open]{padding-bottom:12px}summary{cursor:pointer;padding:11px 0;font-weight:600}
summary .tag{display:inline-block;font:11px/1 ui-monospace,monospace;background:var(--root);color:#fff;border-radius:4px;padding:3px 6px;margin-right:8px}
.cls{font:14px ui-monospace,monospace}.block .h{font-size:12px;font-weight:700;text-transform:uppercase;color:var(--muted);margin:10px 0 4px}
.why .h{color:var(--root)}.fix .h{color:var(--fix)}
.ax{font:13px ui-monospace,monospace;background:var(--chip);border-radius:5px;padding:5px 9px;margin:3px 0}
.ax .lbl{color:var(--muted);font-size:11.5px}
.repair{border:1px solid var(--line);border-radius:6px;padding:6px 10px;margin:6px 0}.repair .cap{font-size:12px;color:var(--fix);font-weight:600;margin-bottom:3px}
.derives{font-size:12.5px;color:var(--muted);margin-top:8px}
table{border-collapse:collapse;width:100%;font-size:13.5px}td,th{text-align:left;padding:6px 9px;border-bottom:1px solid var(--line)}
th{color:var(--muted);font-size:12px;text-transform:uppercase}.derived-cls{border-left:3px solid var(--derived)}
.foot{color:var(--muted);font-size:12px;margin-top:36px;border-top:1px solid var(--line);padding-top:10px}
";

fn ax_html(
    ax: &Component<RcStr>,
    pm: &PrefixMapping,
    labels: Option<&HashMap<String, String>>,
) -> String {
    let man = html_escape(&ax.as_manchester_with_prefixes(pm).to_string());
    let mut s = format!("<div class=\"ax\">{man}");
    if let Some(lm) = labels {
        let glosses: Vec<String> = component_entities(ax)
            .into_iter()
            .filter_map(|iri| {
                lm.get(&iri).map(|l| {
                    format!(
                        "{} = \"{}\"",
                        html_escape(crate::local_name(&iri)),
                        html_escape(l)
                    )
                })
            })
            .collect();
        if !glosses.is_empty() {
            s.push_str(&format!(
                "<span class=\"lbl\"> · {}</span>",
                glosses.join("; ")
            ));
        }
    }
    s.push_str("</div>");
    s
}

fn repairs_html(
    repairs: &[Repair<RcStr>],
    pm: &PrefixMapping,
    labels: Option<&HashMap<String, String>>,
) -> String {
    if repairs.is_empty() {
        return "<div class=\"derives\">no verifiable repair found</div>".to_string();
    }
    let mut s = String::new();
    for (i, rep) in repairs.iter().enumerate() {
        s.push_str(&format!(
            "<div class=\"repair\"><div class=\"cap\">repair {} — remove {} axiom(s){}</div>",
            i + 1,
            rep.remove.len(),
            if rep.certain {
                ""
            } else {
                crate::UNCERTAIN_REPAIR
            }
        ));
        for ax in &rep.remove {
            s.push_str(&ax_html(ax, pm, labels));
        }
        s.push_str("</div>");
    }
    s
}

/// Render the full self-contained HTML document for `report`.
pub(crate) fn render_html(
    report: &Report,
    pm: &PrefixMapping,
    labels: Option<&HashMap<String, String>>,
) -> String {
    let mut h = String::new();
    h.push_str("<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">");
    h.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">");
    h.push_str(&format!(
        "<title>rustdl report — {}</title>",
        html_escape(&report.ontology_path)
    ));
    h.push_str(&format!("<style>{REPORT_CSS}</style></head><body>"));

    h.push_str("<h1>rustdl debugging report</h1>");
    h.push_str(&format!(
        "<p class=\"path\">{} · generated by rustdl</p>",
        html_escape(&report.ontology_path)
    ));

    let consistency = if report.consistency_undetermined {
        "<span class=\"n\">undetermined</span>"
    } else if report.consistent {
        "<span class=\"n ok\">consistent</span>"
    } else {
        "<span class=\"n bad\">INCONSISTENT</span>"
    };
    h.push_str("<div class=\"summary\">");
    h.push_str(&format!(
        "<div class=\"stat\"><div class=\"n\">{}</div><div class=\"l\">classes</div></div>",
        report.class_count
    ));
    h.push_str(&format!(
        "<div class=\"stat\">{consistency}<div class=\"l\">consistency</div></div>"
    ));
    h.push_str(&format!(
        "<div class=\"stat\"><div class=\"n bad\">{}</div><div class=\"l\">unsatisfiable</div></div>",
        report.n_unsat
    ));
    h.push_str(&format!(
        "<div class=\"stat\"><div class=\"n\">{} / {}</div><div class=\"l\">root / derived</div></div>",
        report.n_root, report.n_derived
    ));
    h.push_str(&format!(
        "<div class=\"stat\"><div class=\"n\">{}</div><div class=\"l\">fragment</div></div>",
        html_escape(&report.fragment)
    ));
    h.push_str("</div>");
    if report.consistency_undetermined {
        h.push_str(
            "<p style=\"border:1px solid #b45309;padding:.6em\"><strong>Consistency \
             undetermined:</strong> the check for consistency ended without an answer. No \
             contradiction was found, but the ontology may still be inconsistent, and then every \
             class is unsatisfiable. <code>rustdl consistent</code> checks this alone.</p>",
        );
    }
    if report.incomplete {
        h.push_str(
            "<p style=\"border:1px solid #b45309;padding:.6em\"><strong>Incomplete:</strong> a \
             reasoner check gave up (node cap, RUSTDL_MAX_NODES) while building this report. \
             Every justification and repair shown is still sound, but a justification may not \
             be minimal, some may be missing, and an empty section means \"unknown\", not \
             \"none\".</p>",
        );
    }

    if report.invalid_models_undecided > 0 {
        h.push_str(&format!(
            "<p style=\"border:1px solid #b45309;padding:.6em\"><strong>Incomplete:</strong> {}</p>",
            html_escape(&crate::invalid_models_undecided_text(
                report.invalid_models_undecided
            ))
        ));
    }

    if report.data_values_undecided {
        h.push_str(&format!(
            "<p style=\"border:1px solid #b45309;padding:.6em\"><strong>Incomplete:</strong> {} \
             An empty section means \"unknown\", not \"none\".</p>",
            html_escape(crate::DATA_VALUES_NOTE.trim_start_matches("warning: "))
        ));
    }

    // #619: the two declared under-approximations, as on the CLI's stderr.
    let dropped_total: u64 = report.dropped.values().sum();
    if dropped_total > 0 {
        let kinds: Vec<String> = report
            .dropped
            .iter()
            .map(|(k, n)| format!("{} ×{n}", html_escape(k)))
            .collect();
        h.push_str(&format!(
            "<p style=\"border:1px solid #b45309;padding:.6em\"><strong>Axioms dropped:</strong> \
             {dropped_total} axiom(s) were not understood and left out ({}). This report is \
             computed over the weaker ontology: an unsatisfiable class or an inconsistency that \
             needs a dropped axiom is not shown, a root may derive from another root through \
             one, and a repair may not break the problem in the full ontology.</p>",
            kinds.join(", ")
        ));
    }
    if report.universal_role_ordinary {
        h.push_str(
            "<p style=\"border:1px solid #b45309;padding:.6em\"><strong>Universal role:</strong> \
             owl:topObjectProperty or owl:topDataProperty is used here as the universal role, \
             which rustdl treats as an ordinary property. Positive answers are sound; a negative answer, and so a repair \
             verified by one, may be wrong.</p>",
        );
    }
    if report.complex_disjoint_unverified > 0 {
        h.push_str(&format!(
            "<p style=\"border:1px solid #b45309;padding:.6em\"><strong>Complex disjointness \
             unverified:</strong> {} verdict(s) rest on a run without the complex \
             DisjointClasses / DisjointUnion encodings, because the run with them was cut \
             (#613). An unsatisfiable class or an inconsistency they cause may be missing; \
             everything shown is sound.</p>",
            report.complex_disjoint_unverified
        ));
    }
    if report.unsat_list_may_be_incomplete {
        h.push_str(&format!(
            "<p style=\"border:1px solid #b45309;padding:.6em\"><strong>Not guaranteed \
             complete:</strong> the list of unsatisfiable classes is not guaranteed complete \
             (#752): {}. An unsatisfiable class may be missing below; every class shown is \
             unsatisfiable.</p>",
            html_escape(&report.unsat_list_reasons.join("; "))
        ));
    }
    if report.data_case_split_risk {
        h.push_str(
            "<p style=\"border:1px solid #b45309;padding:.6em\"><strong>Data ranges:</strong> \
             a data range here may need reasoning by cases (a range that is not a single value \
             meets another of its datatype), which rustdl does not do. Positive answers are \
             sound; a negative answer, and so a repair verified by one, may be wrong.</p>",
        );
    }

    let found = if report.consistency_undetermined {
        "no contradiction was found"
    } else {
        "the ontology is consistent"
    };
    if let Some(sec) = &report.inconsistency {
        h.push_str("<h2>Inconsistent ontology — responsible axioms</h2>");
        h.push_str(&format!(
            "<div class=\"block why\"><div class=\"h\">Why it is inconsistent ({})</div>",
            justification_label(sec.minimal)
        ));
        for ax in &sec.justification {
            h.push_str(&ax_html(ax, pm, labels));
        }
        h.push_str("</div><div class=\"block fix\"><div class=\"h\">How to fix (minimal repairs — remove one set)</div>");
        h.push_str(&repairs_html(&sec.repairs, pm, labels));
        h.push_str("</div>");
    } else if report.n_unsat == 0 && report.unsat_list_may_be_incomplete {
        // #752: no "No problems found" over a list that may be missing classes.
        h.push_str(&format!(
            "<h2>No unsatisfiable class found</h2><p>None of the {} classes was found \
             unsatisfiable and {}, but this is not guaranteed complete \
             (see above): a class may still be unsatisfiable.</p>",
            report.class_count, found
        ));
    } else if report.n_unsat == 0 {
        h.push_str(&format!(
            "<h2>No problems found</h2><p>All {} classes are satisfiable and {found}.</p>",
            report.class_count
        ));
    } else {
        h.push_str("<h2>Root unsatisfiable classes — fix these first</h2>");
        for root in &report.roots {
            h.push_str(&format!(
                "<details><summary><span class=\"tag\">ROOT</span><span class=\"cls\">{}</span></summary>",
                html_escape(&root.iri)
            ));
            h.push_str(&format!(
                "<div class=\"block why\"><div class=\"h\">Why it's unsatisfiable ({})</div>",
                justification_label(root.minimal)
            ));
            for ax in &root.justification {
                h.push_str(&ax_html(ax, pm, labels));
            }
            h.push_str("</div><div class=\"block fix\"><div class=\"h\">How to fix (minimal repairs — remove one set)</div>");
            h.push_str(&repairs_html(&root.repairs, pm, labels));
            h.push_str("</div>");
            if !root.derives.is_empty() {
                let list: Vec<String> = root
                    .derives
                    .iter()
                    .map(|d| format!("<code>{}</code>", html_escape(d)))
                    .collect();
                h.push_str(&format!(
                    "<div class=\"derives\">Causes {} derived class(es): {}</div>",
                    root.derives.len(),
                    list.join(", ")
                ));
            }
            h.push_str("</details>");
        }
        if report.truncated_roots > 0 {
            h.push_str(&format!(
                "<p class=\"derives\">… and {} more root(s) not detailed (raise --max-roots).</p>",
                report.truncated_roots
            ));
        }
        if !report.derived.is_empty() {
            h.push_str(
                "<h2>Derived unsatisfiable classes — likely resolve once roots are fixed</h2>",
            );
            h.push_str("<table><tr><th>derived class</th><th>depends on root</th></tr>");
            for (d, roots) in &report.derived {
                let rs: Vec<String> = roots
                    .iter()
                    .map(|r| format!("<code>{}</code>", html_escape(r)))
                    .collect();
                h.push_str(&format!(
                    "<tr><td class=\"derived-cls cls\">{}</td><td>{}</td></tr>",
                    html_escape(d),
                    rs.join(", ")
                ));
            }
            h.push_str("</table>");
        }
    }

    let completeness = if report.repairs_complete && dropped_total > 0 {
        "minimal repairs complete w.r.t. the converted ontology (axioms were dropped, see above)"
    } else if report.repairs_complete {
        "minimal repairs complete"
    } else {
        "repairs w.r.t. found justifications (completeness not guaranteed)"
    };
    let over = if dropped_total > 0 {
        ", over the converted ontology"
    } else {
        ""
    };
    let unsat_list = if report.unsat_list_may_be_incomplete {
        " The list of unsatisfiable classes is not guaranteed complete (see above)."
    } else {
        ""
    };
    h.push_str(&format!(
        "<p class=\"foot\">Sound by construction: every justification and repair is verified against the reasoner{over}. {completeness}.{unsat_list} Self-contained HTML, no external resources. This report is read-only — it never modifies the ontology.</p>"
    ));
    h.push_str("</body></html>");
    h
}

/// The causes of the give-ups under a report.
struct GiveUps {
    data_values: bool,
    other: bool,
}

impl GiveUps {
    fn of(diag: &owl_dl_reasoner::Diagnosis) -> Self {
        Self {
            data_values: false,
            other: diag.consistency_gave_up
                || diag.unsat_probes_cut > diag.invalid_models_undecided,
        }
    }

    /// `data_values` is set only beside `incomplete`, and names its cause as `justify` does.
    fn add(&mut self, incomplete: bool, data_values: bool) {
        self.data_values |= data_values;
        self.other |= incomplete && !data_values;
    }
}

/// Assemble a [`Report`] by running diagnose + per-root justify + per-root repair.
/// Read-only; no new reasoning of its own.
pub(crate) fn build_report(
    onto: &SetOntology<RcStr>,
    ontology_path: String,
    max_roots: usize,
) -> anyhow::Result<Report> {
    let _limit = owl_dl_reasoner::one_check_limit();
    let (classification, diag) =
        owl_dl_reasoner::classify_and_diagnose(onto).context("diagnose")?;
    owl_dl_reasoner::take_back_discarded_counts();
    let class_count = classification.classes().len();
    let fragment = format!("{}", classification.stats().fragment);
    // #619: the classification's conversion is the one the justifier and repairs use.
    let dropped = classification.stats().dropped.by_kind().clone();
    let universal_role_ordinary = classification.stats().universal_role_ordinary;
    let data_case_split_risk = classification.stats().data_case_split_risk;

    // If every class is empty, the diagnosis checked consistency itself.
    let settled =
        diag.all_unsat.len() == class_count && class_count > 0 && !diag.consistency_gave_up;
    let consistency_undetermined = classification.stats().consistency_undetermined && !settled;

    // Inconsistent: one section (justify + repair the inconsistency).
    if !diag.consistent {
        let q = Entailment::Inconsistent;
        // Two queries, one ontology — prepare once.
        let prepared = PreparedJustifier::prepare(onto);
        let outcome = prepared
            .find_one_reporting(&q)
            .context("justify inconsistency")?;
        let rep = owl_dl_reasoner::find_repairs_prepared(&prepared, &q, 10)
            .context("repair inconsistency")?;
        let mut why = GiveUps::of(&diag);
        why.add(outcome.incomplete, outcome.data_values_undecided);
        why.add(rep.incomplete, rep.data_values_undecided);
        let no_verdict = diag.no_verdict || outcome.no_verdict || rep.no_verdict;
        let (justification, minimal) = outcome
            .justifications
            .into_iter()
            .next()
            // #625: nothing found (a give-up) claims no minimality.
            .map_or((Vec::new(), false), |j| (j.axioms, j.minimal_guaranteed));
        return Ok(Report {
            ontology_path,
            class_count,
            consistent: false,
            consistency_undetermined: false,
            fragment,
            inconsistency: Some(Section {
                justification,
                minimal,
                repairs: rep.repairs,
            }),
            roots: Vec::new(),
            derived: Vec::new(),
            n_unsat: class_count,
            n_root: 0,
            n_derived: 0,
            repairs_complete: rep.complete,
            truncated_roots: 0,
            incomplete: why.other,
            data_values_undecided: why.data_values,
            invalid_models_undecided: diag.invalid_models_undecided,
            no_verdict,
            dropped,
            universal_role_ordinary,
            data_case_split_risk,
            complex_disjoint_unverified: diag.complex_disjoint_unverified,
            unsat_list_may_be_incomplete: false,
            unsat_list_reasons: Vec::new(),
        });
    }

    // Consistent: per-root justify + repair (capped at max_roots).
    let n_root = diag.roots.len();
    let n_derived = diag.derived.len();
    let n_unsat = diag.all_unsat.len();
    let truncated_roots = n_root.saturating_sub(max_roots);
    let mut repairs_complete = true;
    let mut why = GiveUps::of(&diag);
    let mut no_verdict = diag.no_verdict;
    let mut roots = Vec::new();
    // Every root is justified AND repaired against the SAME ontology, so the
    // per-ontology state (axiom split + fragment) is derived once and reused by
    // both halves. Built lazily so a report with no roots pays nothing.
    let mut justifier: Option<PreparedJustifier<RcStr>> = None;
    for iri in diag.roots.iter().take(max_roots) {
        let q = Entailment::Unsatisfiable { class: iri.clone() };
        let prepared = justifier.get_or_insert_with(|| PreparedJustifier::prepare(onto));
        let outcome = prepared.find_one_reporting(&q).context("justify root")?;
        why.add(outcome.incomplete, outcome.data_values_undecided);
        no_verdict |= outcome.no_verdict;
        let (justification, minimal) = outcome
            .justifications
            .into_iter()
            .next()
            // #625: nothing found (a give-up) claims no minimality.
            .map_or((Vec::new(), false), |j| (j.axioms, j.minimal_guaranteed));
        let rep =
            owl_dl_reasoner::find_repairs_prepared(prepared, &q, 10).context("repair root")?;
        repairs_complete &= rep.complete;
        why.add(rep.incomplete, rep.data_values_undecided);
        no_verdict |= rep.no_verdict;
        let derives = diag.root_derives.get(iri).cloned().unwrap_or_default();
        roots.push(RootEntry {
            iri: iri.clone(),
            minimal,
            justification,
            repairs: rep.repairs,
            derives,
        });
    }
    let derived = diag
        .derived
        .iter()
        .map(|d| (d.iri.clone(), d.roots.clone()))
        .collect();

    Ok(Report {
        ontology_path,
        class_count,
        consistent: true,
        consistency_undetermined,
        fragment,
        inconsistency: None,
        roots,
        derived,
        n_unsat,
        n_root,
        n_derived,
        repairs_complete,
        truncated_roots,
        incomplete: why.other,
        data_values_undecided: why.data_values,
        invalid_models_undecided: diag.invalid_models_undecided,
        no_verdict,
        dropped,
        universal_role_ordinary,
        data_case_split_risk,
        complex_disjoint_unverified: diag.complex_disjoint_unverified,
        unsat_list_may_be_incomplete: diag.unsat_list_may_be_incomplete(),
        unsat_list_reasons: unsat_list_reasons(&diag),
    })
}

#[cfg(test)]
mod escape_tests {
    use super::*;

    #[test]
    fn escapes_markup_chars() {
        assert_eq!(
            html_escape(r#"a < b & "c" > d"#),
            "a &lt; b &amp; &quot;c&quot; &gt; d"
        );
    }

    #[test]
    fn plain_text_unchanged() {
        assert_eq!(html_escape("PolarBear ⊑ Animal"), "PolarBear ⊑ Animal");
    }
}

#[cfg(test)]
mod render_tests {
    use super::*;
    use horned_owl::model::{Build, ClassExpression as CE, SubClassOf};

    fn prefixes() -> horned_owl::curie::PrefixMapping {
        horned_owl::curie::PrefixMapping::default()
    }
    fn sc(b: &Build<RcStr>, s: &str, t: &str) -> Component<RcStr> {
        Component::SubClassOf(SubClassOf {
            sub: CE::Class(b.class(s)),
            sup: CE::Class(b.class(t)),
        })
    }
    fn coherent_report() -> Report {
        Report {
            ontology_path: "ex.ofn".into(),
            class_count: 12,
            consistent: true,
            consistency_undetermined: false,
            fragment: "EL".into(),
            inconsistency: None,
            roots: Vec::new(),
            derived: Vec::new(),
            n_unsat: 0,
            n_root: 0,
            n_derived: 0,
            repairs_complete: true,
            truncated_roots: 0,
            incomplete: false,
            data_values_undecided: false,
            invalid_models_undecided: 0,
            no_verdict: false,
            dropped: std::collections::BTreeMap::new(),
            universal_role_ordinary: false,
            data_case_split_risk: false,
            complex_disjoint_unverified: 0,
            unsat_list_may_be_incomplete: false,
            unsat_list_reasons: Vec::new(),
        }
    }

    #[test]
    fn coherent_says_no_problems_and_is_self_contained() {
        let html = render_html(&coherent_report(), &prefixes(), None);
        assert!(
            html.starts_with("<!doctype html"),
            "must be a full document"
        );
        assert!(html.contains("<head>") && html.contains("<body>"));
        assert!(html.to_lowercase().contains("no problems"));
        assert!(!html.contains("<script"), "no scripts");
        assert!(!html.contains("<link "), "no external stylesheets");
        assert!(!html.contains("src="), "no external src");
        assert!(
            !html.contains("http://") && !html.contains("https://"),
            "no external URLs"
        );
    }

    #[test]
    fn root_report_shows_why_and_fix() {
        let b = Build::new_rc();
        let report = Report {
            roots: vec![RootEntry {
                iri: "urn:Bad".into(),
                justification: vec![sc(&b, "urn:Bad", "urn:A")],
                minimal: true,
                repairs: vec![Repair {
                    remove: vec![sc(&b, "urn:Bad", "urn:A")],
                    certain: true,
                }],
                derives: vec!["urn:SubBad".into()],
            }],
            n_unsat: 2,
            n_root: 1,
            n_derived: 1,
            derived: vec![("urn:SubBad".into(), vec!["urn:Bad".into()])],
            ..coherent_report()
        };
        let html = render_html(&report, &prefixes(), None);
        assert!(html.contains("urn:Bad"), "names the root");
        assert!(html.to_lowercase().contains("root unsatisfiable"));
        assert!(html.to_lowercase().contains("repair"));
        assert!(html.contains("urn:SubBad"), "lists the derived class");
    }

    /// #625: the heading claims minimality only when it is guaranteed.
    #[test]
    fn the_justification_heading_follows_minimal_guaranteed() {
        let b = Build::new_rc();
        let root = |minimal| RootEntry {
            iri: "urn:Bad".into(),
            justification: vec![sc(&b, "urn:Bad", "urn:A")],
            minimal,
            repairs: Vec::new(),
            derives: Vec::new(),
        };
        let render = |minimal| {
            render_html(
                &Report {
                    roots: vec![root(minimal)],
                    n_unsat: 1,
                    n_root: 1,
                    ..coherent_report()
                },
                &prefixes(),
                None,
            )
        };
        let yes = render(true);
        assert!(yes.contains("(minimal justification)"), "{yes}");
        let no = render(false);
        assert!(!no.contains("(minimal justification)"), "{no}");
        assert!(
            no.contains("(a justification; minimality not guaranteed)"),
            "{no}"
        );
        let inconsistent = |minimal| {
            render_html(
                &Report {
                    consistent: false,
                    inconsistency: Some(Section {
                        justification: vec![sc(&b, "urn:Bad", "urn:A")],
                        minimal,
                        repairs: Vec::new(),
                    }),
                    ..coherent_report()
                },
                &prefixes(),
                None,
            )
        };
        assert!(inconsistent(true).contains("inconsistent (minimal justification)"));
        assert!(
            inconsistent(false)
                .contains("inconsistent (a justification; minimality not guaranteed)")
        );
    }

    #[test]
    fn incomplete_report_shows_a_warning_banner() {
        // #396: a give-up under the report must be visible in the page.
        let quiet = render_html(&coherent_report(), &prefixes(), None);
        assert!(
            !quiet.contains("Incomplete:"),
            "no banner without a give-up"
        );
        let report = Report {
            incomplete: true,
            ..coherent_report()
        };
        let html = render_html(&report, &prefixes(), None);
        assert!(html.contains("Incomplete:"), "banner on a give-up");
        assert!(html.contains("RUSTDL_MAX_NODES"));
        // #896: another cause, another text.
        let report = Report {
            invalid_models_undecided: 3,
            ..coherent_report()
        };
        let html = render_html(&report, &prefixes(), None);
        assert!(html.contains("Incomplete:") && !html.contains("RUSTDL_MAX_NODES"));
        assert!(html.contains("3 class(es) or class pair(s) stay undecided"));
        // #918: another cause, another text.
        let report = Report {
            data_values_undecided: true,
            ..coherent_report()
        };
        let html = render_html(&report, &prefixes(), None);
        assert!(html.contains("Incomplete:") && !html.contains("RUSTDL_MAX_NODES"));
        assert!(html.contains("data values may need reasoning by cases"));
    }

    /// #752: a consistent ontology whose unsat list is not guaranteed complete gets a
    /// banner, no "No problems found", and a footer caveat; a guaranteed one gets none.
    #[test]
    fn an_unsat_list_not_guaranteed_complete_carries_the_caveat() {
        let quiet = render_html(&coherent_report(), &prefixes(), None);
        assert!(quiet.contains("No problems found"));
        assert!(!quiet.contains("Not guaranteed"));
        assert!(!quiet.contains("not guaranteed complete"));
        let report = Report {
            unsat_list_may_be_incomplete: true,
            unsat_list_reasons: vec!["4 verdict(s) rest on <the> wedge".to_string()],
            ..coherent_report()
        };
        let html = render_html(&report, &prefixes(), None);
        assert!(!html.contains("No problems found"), "{html}");
        assert!(
            html.contains("<strong>Not guaranteed complete:</strong>"),
            "{html}"
        );
        assert!(
            html.contains("(#752): 4 verdict(s) rest on &lt;the&gt; wedge."),
            "the reasons, escaped: {html}"
        );
        assert!(
            html.contains(
                "Sound by construction: every justification and repair is verified against \
                 the reasoner. minimal repairs complete. The list of unsatisfiable classes is \
                 not guaranteed complete"
            ),
            "{html}"
        );
    }

    /// #752: the reasons name each signal that is set, and fall back to the generic one only
    /// when none is (a trusted consistency alone does not read "0 verdict(s)").
    #[test]
    fn the_unsat_list_reasons_name_each_signal() {
        let d = owl_dl_reasoner::Diagnosis {
            consistent: true,
            roots: Vec::new(),
            derived: Vec::new(),
            all_unsat: Vec::new(),
            root_derives: std::collections::BTreeMap::new(),
            incomplete: false,
            consistency_gave_up: false,
            unsat_probes_cut: 0,
            invalid_models_undecided: 0,
            relies_on_trusted_consistency: false,
            no_verdict: false,
            complex_disjoint_unverified: 0,
            completeness_guaranteed: true,
            trusted_sat_refutations: 0,
            unencoded_chain_block_sats: 0,
        };
        assert!(unsat_list_reasons(&d).is_empty());
        let generic = owl_dl_reasoner::Diagnosis {
            completeness_guaranteed: false,
            ..d.clone()
        };
        let r = unsat_list_reasons(&generic);
        assert_eq!(r.len(), 1);
        assert!(r[0].contains("outside the fragment"), "{r:?}");
        let all = owl_dl_reasoner::Diagnosis {
            completeness_guaranteed: false,
            relies_on_trusted_consistency: true,
            consistency_gave_up: true,
            unsat_probes_cut: 2,
            complex_disjoint_unverified: 3,
            unencoded_chain_block_sats: 4,
            ..d.clone()
        };
        let r = unsat_list_reasons(&all).join("; ");
        for want in [
            "relies_on_trusted_consistency",
            "consistency check gave up",
            "2 unsatisfiability check(s)",
            "3 verdict(s) rest on a run without the complex",
            "4 main-tableau model(s)",
        ] {
            assert!(r.contains(want), "{want}: {r}");
        }
        assert!(
            !r.contains("outside the fragment") && !r.contains("hypertableau"),
            "{r}"
        );
        let inconsistent = owl_dl_reasoner::Diagnosis {
            consistent: false,
            completeness_guaranteed: false,
            ..d
        };
        assert!(unsat_list_reasons(&inconsistent).is_empty());
    }

    #[test]
    fn escapes_dynamic_text() {
        let b = Build::new_rc();
        let report = Report {
            roots: vec![RootEntry {
                iri: "urn:a<b".into(),
                justification: vec![sc(&b, "urn:a<b", "urn:A")],
                minimal: true,
                repairs: Vec::new(),
                derives: Vec::new(),
            }],
            n_unsat: 1,
            n_root: 1,
            ..coherent_report()
        };
        let html = render_html(&report, &prefixes(), None);
        assert!(html.contains("urn:a&lt;b"), "root IRI must be escaped");
        assert!(!html.contains("urn:a<b"), "raw < must not leak into markup");
    }
}

#[cfg(test)]
mod build_tests {
    use super::*;
    use horned_owl::model::{
        Build, ClassExpression as CE, DeclareClass, MutableOntology, SubClassOf,
    };
    use horned_owl::ontology::set::SetOntology;

    // Bad ⊑ A ⊓ ¬A (root), SubBad ⊑ Bad (derived) → report names both.
    #[test]
    fn build_report_on_broken_ontology() {
        let b = Build::new_rc();
        let cls = |iri: &str| CE::Class(b.class(iri));
        let mut o = SetOntology::new();
        for c in ["urn:A", "urn:Bad", "urn:SubBad"] {
            o.insert(DeclareClass(b.class(c)));
        }
        o.insert(SubClassOf {
            sub: cls("urn:Bad"),
            sup: CE::ObjectIntersectionOf(vec![
                cls("urn:A"),
                CE::ObjectComplementOf(Box::new(cls("urn:A"))),
            ]),
        });
        o.insert(SubClassOf {
            sub: cls("urn:SubBad"),
            sup: cls("urn:Bad"),
        });

        let report = build_report(&o, "broken.ofn".into(), 50).expect("build_report");
        assert!(report.consistent);
        assert_eq!(report.n_root, 1);
        assert!(report.roots.iter().any(|r| r.iri == "urn:Bad"));
        assert!(
            !report.roots[0].justification.is_empty(),
            "root has a justification"
        );
        assert!(report.derived.iter().any(|(d, _)| d == "urn:SubBad"));
    }
}

#[cfg(test)]
mod corpus_tests {
    use super::*;

    #[test]
    #[ignore = "reads the curated corpus (ontologies/real/pizza.ofn)"]
    fn report_on_pizza() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read as read_ofn;
        let p = std::path::Path::new("../../ontologies/real/pizza.ofn");
        if !p.exists() {
            eprintln!("skip pizza.ofn (not present)");
            return;
        }
        let mut r = std::io::BufReader::new(std::fs::File::open(p).expect("open pizza.ofn"));
        let (onto, pm): (horned_owl::ontology::set::SetOntology<RcStr>, _) =
            read_ofn(&mut r, ParserConfiguration::default()).expect("parse");
        let report = build_report(&onto, "pizza.ofn".into(), 50).expect("build");
        let html = render_html(&report, &pm, None);
        assert!(html.starts_with("<!doctype html"));
        assert!(html.contains("IceCream") || html.contains("CheeseyVegetableTopping"));
        assert!(!html.contains("<script"));
        eprintln!(
            "pizza report: {} bytes, {} root(s)",
            html.len(),
            report.n_root
        );
    }
}
