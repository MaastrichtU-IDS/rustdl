//! Standalone bounded search. Only the original parsed components cross into
//! both implementations. Core conversion is used solely as a veto.
use horned_owl::{
    io::ofn::reader::read_in_memory,
    model::{
        ClassExpression, Component, Individual, ObjectPropertyExpression, RcStr,
        SubObjectPropertyExpression as SP,
    },
    ontology::set::SetOntology,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::{Duration, Instant},
};
mod search;
#[cfg(test)]
mod tests;
mod verify;

type Ontology = SetOntology<RcStr>;
type C = Component<RcStr>;
type CE = ClassExpression<RcStr>;
type OP = ObjectPropertyExpression<RcStr>;
type Person = Individual<RcStr>;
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
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=16))]
    max_size: u8,
    /// Search budget across sizes, after input validation.
    #[arg(long)]
    timeout_ms: u32,
    #[arg(long)]
    json: bool,
    /// Include the checked interpretation in the output.
    #[arg(long)]
    model: bool,
}
fn iri(s: &str) -> Result<String, oxiri::IriParseError> {
    oxiri::Iri::parse(s).map(|iri| iri.into_inner().to_owned())
}

#[derive(Default, Serialize, Debug)]
struct Model {
    size: usize,
    classes: BTreeMap<String, BTreeSet<usize>>,
    properties: BTreeMap<String, BTreeSet<(usize, usize)>>,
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
}

// Report all unsupported syntax before the search clock starts, even at
// zero budget. The encoder and evaluator also reject unknown variants.
fn unsupported_syntax(onto: &Ontology) -> Vec<String> {
    use horned_owl::{
        model::Kinded,
        visitor::immutable::{Visit, Walk},
    };
    struct Inspect(BTreeSet<String>);
    impl Visit<RcStr> for Inspect {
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
                | C::DisjointClasses(_)
                | C::ClassAssertion(_)
                | C::SameIndividual(_)
                | C::DifferentIndividuals(_)
                | C::ObjectPropertyAssertion(_)
                | C::NegativeObjectPropertyAssertion(_)
                | C::ObjectPropertyDomain(_)
                | C::ObjectPropertyRange(_)
                | C::IrreflexiveObjectProperty(_)
                | C::SymmetricObjectProperty(_)
                | C::TransitiveObjectProperty(_)
                | C::InverseObjectProperties(_) => (),
                C::EquivalentObjectProperties(x) if x.0.len() == 2 => (),
                C::SubObjectPropertyOf(x) if !matches!(&x.sub, SP::ObjectPropertyChain(v) if v.len() != 2) =>
                    {}
                _ => {
                    self.0.insert(
                        format!("{:?}", c.kind())
                            .trim_start_matches("ComponentKind::")
                            .to_owned(),
                    );
                }
            }
        }
        fn visit_individual(&mut self, person: &Person) {
            if matches!(person, Person::Anonymous(_)) {
                self.0.insert("anonymous individual".into());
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
                self.0.insert("data restriction".into());
            }
        }
    }
    let mut walk = Walk::new(Inspect(BTreeSet::new()));
    for ac in onto {
        walk.component(&ac.component);
    }
    walk.into_visit().0.into_iter().collect()
}

fn diagnose(args: &Args, bytes: &[u8]) -> anyhow::Result<Outcome> {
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
    let reasons = unsupported_syntax(&onto);
    if !reasons.is_empty() {
        return Ok(Outcome::Unsupported { reasons });
    }
    let end = Instant::now() + Duration::from_millis(args.timeout_ms.into());
    for size in 1..=args.max_size {
        match search::find(&onto, &args.query, size.into(), end) {
            Err(search::Stop::Limit) => return Ok(Outcome::Limit),
            Err(search::Stop::Unsupported(reason)) => return unsupported(reason),
            Ok(None) => (),
            Ok(Some(model)) => {
                anyhow::ensure!(
                    model.check(&onto, &args.query),
                    "internal error: finite model rejected by independent checker"
                );
                let proof = match args.query.len() {
                    0 => "consistent",
                    1 => "satisfiable",
                    _ => "not_subsumed",
                };
                return Ok(Outcome::Checked {
                    proof,
                    size: model.size,
                    model: args.model.then_some(model),
                });
            }
        }
    }
    Ok(Outcome::NoModelUpTo {
        max_size: args.max_size,
    })
}

pub(super) fn run(args: &Args) -> anyhow::Result<()> {
    let result = diagnose(args, &std::fs::read(&args.file)?)?;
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
            Outcome::NoModelUpTo { max_size } => println!("no model up to size {max_size}"),
            Outcome::Limit => println!("stopped at search limit"),
            Outcome::Unsupported { reasons } => println!("unsupported: {}", reasons.join(", ")),
        }
    }
    if !matches!(result, Outcome::Checked { .. }) {
        std::process::exit(3);
    }
    Ok(())
}
