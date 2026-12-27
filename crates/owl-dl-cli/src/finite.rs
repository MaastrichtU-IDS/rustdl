//! Standalone bounded search. Only the original parsed components cross into
//! both implementations. Core conversion is used solely as a veto.
use anyhow::Context;
use horned_owl::{
    io::ofn::reader::read_in_memory,
    model::{
        AnnotationProperty, Build, Class, ClassExpression, Component, IRI, Individual, Kinded,
        NamedIndividual, ObjectProperty, ObjectPropertyExpression, RcStr,
        SubObjectPropertyExpression as SP,
    },
    ontology::set::SetOntology,
    visitor::immutable::{Visit, Walk},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::{Duration, Instant},
};
mod certificate;
#[cfg(test)]
mod certificate_tests;
#[cfg(test)]
mod direct;
#[cfg(test)]
mod direct_tests;
mod plan;
mod search;
#[cfg(test)]
mod search_direct;
#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod tests;
mod verify;

type Ontology = SetOntology<RcStr>;
type C = Component<RcStr>;
type CE = ClassExpression<RcStr>;
type OP = ObjectPropertyExpression<RcStr>;
type Person = Individual<RcStr>;
type Iri = IRI<RcStr>;
const TOP: &str = "http://www.w3.org/2002/07/owl#Thing";
const BOTTOM: &str = "http://www.w3.org/2002/07/owl#Nothing";
const ALL: &str = "http://www.w3.org/2002/07/owl#topObjectProperty";
const EMPTY: &str = "http://www.w3.org/2002/07/owl#bottomObjectProperty";

#[derive(Debug, clap::Args)]
pub(super) struct Args {
    file: PathBuf,
    /// Full class IRIs. Omit for consistency, give C for satisfiability or C D to refute C subclass of D.
    #[arg(value_name = "IRI", num_args = 0..=2, value_parser = iri)]
    query: Vec<String>,
    /// Largest domain to try (1 through 16).
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=16), required_unless_present = "check_certificate")]
    max_size: Option<u8>,
    /// Search budget across sizes, after input validation.
    #[arg(long, required_unless_present = "check_certificate")]
    timeout_ms: Option<u32>,
    /// Save a checked model as a certificate, replacing any existing file.
    #[arg(long, value_name = "OUT")]
    write_certificate: Option<PathBuf>,
    /// Check a saved certificate against this ontology and query. Does not search.
    #[arg(long, value_name = "IN", conflicts_with_all = ["max_size", "timeout_ms", "write_certificate"])]
    check_certificate: Option<PathBuf>,
    #[arg(long)]
    json: bool,
    /// Include the checked interpretation in the output.
    #[arg(long)]
    model: bool,
}
fn iri(s: &str) -> Result<String, oxiri::IriParseError> {
    oxiri::Iri::parse(s).map(|iri| iri.into_inner().to_owned())
}

#[derive(Default, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Model {
    size: usize,
    #[serde(deserialize_with = "certificate::unique")]
    classes: BTreeMap<String, BTreeSet<usize>>,
    #[serde(deserialize_with = "certificate::unique")]
    properties: BTreeMap<String, BTreeSet<(usize, usize)>>,
    #[serde(deserialize_with = "certificate::unique")]
    individuals: BTreeMap<String, usize>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
enum Outcome {
    Checked {
        proof: &'static str,
        size: usize,
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<Model>,
    },
    NoModelUpTo {
        max_size: u8,
    },
    Limit,
    Unsupported {
        reasons: Vec<String>,
    },
    InvalidCertificate {
        reason: String,
    },
}

// Report all unsupported syntax before the search clock starts, even at
// zero budget. The encoder and evaluator also reject unknown variants.
// Also collect the names a model must interpret, without the built-ins.
#[derive(Default)]
struct Screen {
    reasons: BTreeSet<String>,
    classes: BTreeSet<Iri>,
    properties: BTreeSet<Iri>,
    individuals: BTreeSet<Iri>,
    minimum: usize,
}

impl Screen {
    fn entity(&mut self, iri: &str, kind: &str, builtin: bool) {
        const RESERVED: [&str; 4] = [
            "http://www.w3.org/2002/07/owl#",
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#",
            "http://www.w3.org/2000/01/rdf-schema#",
            "http://www.w3.org/2001/XMLSchema#",
        ];
        if !builtin && RESERVED.iter().any(|ns| iri.starts_with(ns)) {
            self.reasons
                .insert(format!("reserved IRI used as {kind}: {iri}"));
        }
    }
}

impl Visit<RcStr> for Screen {
    fn visit_class(&mut self, class: &Class<RcStr>) {
        let iri = class.0.as_ref();
        let builtin = matches!(iri, TOP | BOTTOM);
        self.entity(iri, "class", builtin);
        if !builtin {
            self.classes.insert(class.0.clone());
        }
    }
    fn visit_object_property(&mut self, property: &ObjectProperty<RcStr>) {
        let iri = property.0.as_ref();
        let builtin = matches!(iri, ALL | EMPTY);
        self.entity(iri, "object property", builtin);
        if !builtin {
            self.properties.insert(property.0.clone());
        }
    }
    fn visit_named_individual(&mut self, individual: &NamedIndividual<RcStr>) {
        self.entity(individual.0.as_ref(), "individual", false);
        self.individuals.insert(individual.0.clone());
    }
    fn visit_annotation_property(&mut self, property: &AnnotationProperty<RcStr>) {
        let iri = property.0.as_ref();
        self.entity(
            iri,
            "annotation property",
            horned_owl::vocab::is_annotation_builtin(iri),
        );
    }
    fn visit_component(&mut self, c: &C) {
        match c {
            C::OntologyID(_)
            | C::DocIRI(_)
            | C::OntologyAnnotation(_)
            | C::DeclareAnnotationProperty(_)
            | C::AnnotationAssertion(_)
            | C::SubAnnotationPropertyOf(_)
            | C::AnnotationPropertyDomain(_)
            | C::AnnotationPropertyRange(_)
            | C::DeclareClass(_)
            | C::DeclareObjectProperty(_)
            | C::DeclareNamedIndividual(_)
            | C::SubClassOf(_)
            | C::EquivalentClasses(_)
            | C::ClassAssertion(_)
            | C::SameIndividual(_)
            | C::ObjectPropertyAssertion(_)
            | C::NegativeObjectPropertyAssertion(_)
            | C::ObjectPropertyDomain(_)
            | C::ObjectPropertyRange(_)
            | C::IrreflexiveObjectProperty(_)
            | C::SymmetricObjectProperty(_)
            | C::TransitiveObjectProperty(_)
            | C::InverseObjectProperties(_) => (),
            C::DifferentIndividuals(x) => self.minimum = self.minimum.max(x.0.len()),
            // Conversion and grounding can expand a single wide axiom quadratically.
            C::DisjointClasses(x) => {
                if x.0.len() > 1024 {
                    self.reasons
                        .insert("DisjointClasses exceeds 1024 operands".into());
                }
            }
            C::EquivalentObjectProperties(x) if x.0.len() == 2 => (),
            C::SubObjectPropertyOf(x) if !matches!(&x.sub, SP::ObjectPropertyChain(v) if v.len() != 2) =>
                {}
            _ => {
                self.reasons.insert(kind(c));
            }
        }
    }
    fn visit_individual(&mut self, person: &Person) {
        if matches!(person, Person::Anonymous(_)) {
            self.reasons.insert("anonymous individual".into());
        }
    }
    fn visit_class_expression(&mut self, expr: &CE) {
        if matches!(
            expr,
            CE::DataSomeValuesFrom { .. }
                | CE::DataAllValuesFrom { .. }
                | CE::DataHasValue { .. }
                | CE::DataMinCardinality { .. }
                | CE::DataMaxCardinality { .. }
                | CE::DataExactCardinality { .. }
        ) {
            self.reasons.insert("data restriction".into());
        }
    }
}
fn kind(c: &C) -> String {
    format!("{:?}", c.kind())
        .trim_start_matches("ComponentKind::")
        .to_owned()
}
fn screen(onto: &Ontology) -> Screen {
    let mut walk = Walk::new(Screen {
        minimum: 1,
        ..Screen::default()
    });
    for ac in onto {
        walk.annotated_component(ac);
    }
    walk.into_visit()
}

impl Model {
    /// List every name, so an empty extension is stated and not implied.
    fn complete(&mut self, screen: &Screen) {
        for name in &screen.classes {
            self.classes.entry(name.to_string()).or_default();
        }
        for name in &screen.properties {
            self.properties.entry(name.to_string()).or_default();
        }
        // The search leaves out an individual only if its place is irrelevant.
        for name in &screen.individuals {
            self.individuals.entry(name.to_string()).or_default();
        }
    }
}

/// Search for a model, or check `certificate` when there is one. A partial or
/// unsupported read of `bytes` returns before either.
fn diagnose(args: &Args, bytes: &[u8], certificate: Option<&[u8]>) -> anyhow::Result<Outcome> {
    let unsupported = |reason: String| {
        Ok(Outcome::Unsupported {
            reasons: vec![reason],
        })
    };
    // Require a complete document. In particular never use the permissive
    // RDF/XML reader, which can return a prefix of the triples.
    let parsed: Result<(Ontology, _), _> =
        read_in_memory(&mut &bytes[..], super::ParserConfiguration::default());
    let (onto, _) = match parsed {
        Ok(v) => v,
        Err(e) => return unsupported(format!("expected complete OWL Functional Syntax: {e}")),
    };
    if owl_dl_core::nesting::nesting_depth(&onto) > 64 {
        return unsupported("nesting exceeds 64".into());
    }
    let screen = screen(&onto);
    if let Some(iri) = args
        .query
        .iter()
        .find(|iri| !matches!(iri.as_str(), TOP | BOTTOM) && !screen.classes.contains(iri.as_str()))
    {
        return Err(owl_dl_reasoner::ReasonError::UnknownClass(iri.clone()).into());
    }
    if !screen.reasons.is_empty() {
        return Ok(Outcome::Unsupported {
            reasons: screen.reasons.into_iter().collect(),
        });
    }
    if !owl_dl_core::set_operands::count(&onto).is_empty() {
        return unsupported("repeated operands".into());
    }
    match owl_dl_core::convert::convert_ontology(&onto) {
        Err(e) => return unsupported(e.to_string()),
        Ok(ir) if !ir.dropped.is_empty() => {
            return Ok(Outcome::Unsupported {
                reasons: ir.dropped.by_kind().keys().cloned().collect(),
            });
        }
        Ok(_) => {}
    }
    let checked = |model: Model| Outcome::Checked {
        proof: match args.query.len() {
            0 => "consistent",
            1 => "satisfiable",
            _ => "not_subsumed",
        },
        size: model.size,
        model: Some(model),
    };
    if let Some(certificate) = certificate {
        let result = certificate::check(certificate, bytes, &onto, &screen, &args.query);
        return Ok(result.map_or_else(|reason| Outcome::InvalidCertificate { reason }, checked));
    }
    let max_size = args.max_size.context("--max-size is required")?;
    let timeout_ms = args.timeout_ms.context("--timeout-ms is required")?;
    let end = Instant::now() + Duration::from_millis(timeout_ms.into());
    // Every member of a duplicate-free DifferentIndividuals list needs a
    // distinct element. Separate lists can overlap, so use only the longest.
    let sizes = screen.minimum..=usize::from(max_size);
    if sizes.is_empty() {
        return Ok(Outcome::NoModelUpTo { max_size });
    }
    let found = plan::plan(&onto, &args.query, end)
        .and_then(|plan| search::run(&plan, sizes, search::CONFLICTS, end));
    match found {
        Ok(None) => Ok(Outcome::NoModelUpTo { max_size }),
        Ok(Some(mut model)) => {
            model.complete(&screen);
            if let Err(reason) = model.check(&onto, &args.query) {
                anyhow::bail!(
                    "internal error: finite model rejected by independent checker: {reason}"
                );
            }
            Ok(checked(model))
        }
        Err(search::Stop::Limit | search::Stop::Open) => Ok(Outcome::Limit),
        Err(search::Stop::Unsupported(reason)) => unsupported(reason),
    }
}

pub(super) fn run(args: &Args) -> anyhow::Result<()> {
    let bytes = std::fs::read(&args.file)?;
    let certificate = match &args.check_certificate {
        Some(path) => {
            Some(std::fs::read(path).with_context(|| format!("reading {}", path.display()))?)
        }
        None => None,
    };
    let mut result = diagnose(args, &bytes, certificate.as_deref())?;
    if let Outcome::Checked { model, .. } = &mut result {
        if let (Some(path), Some(model)) = (&args.write_certificate, &model) {
            std::fs::write(path, certificate::encode(model, &bytes, &args.query)?)
                .with_context(|| format!("writing {}", path.display()))?;
        }
        if !args.model {
            *model = None;
        }
    }
    if args.json {
        println!("{}", serde_json::to_string(&result)?);
    } else {
        match &result {
            Outcome::Checked { proof, size, model } => {
                println!(
                    "checked model of size {size} proves {}",
                    proof.replace('_', " ")
                );
                if let Some(m) = model {
                    println!("{}", serde_json::to_string_pretty(m)?);
                }
            }
            Outcome::NoModelUpTo { max_size } => {
                println!("no model up to size {max_size}. This proves nothing about the query.");
            }
            Outcome::Limit => {
                println!("stopped at search limit. This proves nothing about the query.");
            }
            Outcome::Unsupported { reasons } => println!("unsupported: {}", reasons.join(", ")),
            Outcome::InvalidCertificate { reason } => {
                println!("invalid certificate: {reason}. This proves nothing about the query.");
            }
        }
    }
    if !matches!(result, Outcome::Checked { .. }) {
        std::process::exit(3);
    }
    Ok(())
}
