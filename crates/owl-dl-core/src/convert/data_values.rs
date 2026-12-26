//! Additional literal points and datatype relations for #769.
use super::{
    Axiom, ClassId, DKEY_IRI_PREFIX, DkeyComponents, ForIRI, InternalOntology, Literal, hex_encode,
};
use std::fmt::Write;

pub(super) const REAL: &str = "urn:rustdl-dkey:real";
const XML: &str = "urn:rustdl-dkey:xml:";
const INF: &str = "urn:rustdl-dkey:infinity:";

pub(super) fn infinity(l: &Literal<impl ForIRI>) -> Option<String> {
    let Literal::Datatype {
        literal,
        datatype_iri,
    } = l
    else {
        return None;
    };
    let ty = match datatype_iri.as_ref() {
        "http://www.w3.org/2001/XMLSchema#float" => "float",
        "http://www.w3.org/2001/XMLSchema#double" => "double",
        _ => return None,
    };
    let sign = match literal.as_str() {
        "-INF" => "negative",
        "INF" | "+INF" => "positive",
        _ => return None,
    };
    Some(format!("{INF}{ty}:{sign}"))
}

/// Normalize an XML fragment with unqualified element/attribute names and
/// optional xml:* attributes. Preserve text (including surrounding whitespace)
/// and structure, ignoring attribute order and empty-element syntax. Reject
/// namespaces, comments and processing instructions outside this subset.
/// The parser disables DTDs by default. Traverse iteratively.
fn xml_key(s: &str) -> Option<String> {
    // roxmltree merges CDATA with adjacent text, losing DOM node identity.
    if s.contains("<![CDATA[") {
        return None;
    }
    let wrapped = format!("<root>{s}</root>");
    let doc = roxmltree::Document::parse_with_options(
        &wrapped,
        roxmltree::ParsingOptions {
            nodes_limit: 100_000,
            ..Default::default()
        },
    )
    .ok()?;
    let mut key = String::new();
    for node in doc.root_element().descendants() {
        if node.is_text() {
            write!(key, "T{};", hex_encode(node.text()?.as_bytes())).ok()?;
        } else if node.is_element() {
            if node.namespaces().next().is_some() {
                return None;
            }
            let mut attrs: Vec<_> = node
                .attributes()
                .map(|a| (a.namespace(), a.name(), a.value()))
                .collect();
            attrs.sort_unstable();
            write!(
                key,
                "E{}:{}:",
                node.children().count(),
                node.tag_name().name()
            )
            .ok()?;
            for (ns, name, value) in attrs {
                write!(
                    key,
                    "{}{}={},",
                    if ns.is_some() { "xml:" } else { "" },
                    name,
                    hex_encode(value.as_bytes())
                )
                .ok()?;
            }
            key.push(';');
        } else {
            return None;
        }
    }
    Some(format!("{XML}{}", hex_encode(key.as_bytes())))
}

pub(super) fn extra_point(l: &Literal<impl ForIRI>) -> Option<String> {
    match l {
        Literal::Datatype {
            literal,
            datatype_iri,
        } if datatype_iri.as_ref() == "http://www.w3.org/1999/02/22-rdf-syntax-ns#XMLLiteral" => {
            xml_key(literal)
        }
        _ => infinity(l),
    }
}

/// XML literals form a separate family. Integer and decimal keys are real;
/// IEEE values, including infinities, are disjoint from the reals.
pub(super) fn seed(
    out: &mut InternalOntology,
    comp: Option<&DkeyComponents>,
    exact: impl Iterator<Item = ClassId> + Clone,
    ieee: impl Iterator<Item = ClassId> + Clone,
) -> (Vec<ClassId>, Vec<ClassId>) {
    let mut xml = Vec::new();
    let mut infinities = Vec::new();
    let mut real = None;
    for (id, iri) in out.vocabulary.classes() {
        if !iri.starts_with(DKEY_IRI_PREFIX) {
            continue;
        }
        if iri.starts_with(XML) {
            xml.push((id, id));
        } else if iri.starts_with(INF) {
            infinities.push((id, id));
        } else if iri == REAL {
            real = Some(id);
        }
    }
    super::seed_disjoint_bucket_coded(out, &xml, ClassId::ne, comp, Some(|id| Some(*id)));
    super::seed_disjoint_bucket(out, &infinities, ClassId::ne, comp);
    let mut numeric: Vec<_> = infinities.into_iter().map(|(id, _)| id).collect();
    // A finite enumeration cannot contain an infinity. For intervals only
    // the matching IEEE datatype can contain the point, even when unbounded.
    for &point in &numeric {
        let Some((ty, sign)) = out
            .vocabulary
            .class_iri(point)
            .strip_prefix(INF)
            .and_then(|s| s.split_once(':'))
        else {
            continue;
        };
        let value = match sign {
            "negative" => f64::NEG_INFINITY,
            "positive" => f64::INFINITY,
            _ => continue,
        };
        let (decode, max): (fn(&str) -> Option<super::FloatRange>, f64) = match ty {
            "float" => (super::parse_float_dkey_iri, f64::from(f32::MAX)),
            "double" => (super::parse_double_dkey_iri, f64::MAX),
            _ => continue,
        };
        let sub = out.concepts.atomic(point);
        for id in exact.clone().chain(ieee.clone()) {
            let sup = out.concepts.atomic(id);
            if let Some(range) = decode(out.vocabulary.class_iri(id))
                && range.contains(value)
            {
                out.axioms.push(Axiom::SubClassOf { sub, sup });
                // An interval containing this infinity contains a finite value
                // iff it contains the adjacent finite endpoint of the same type.
                // Excluding that endpoint leaves only the infinity (no NaN
                // satisfies an ordered facet). An inclusive bound keeps both.
                if !range.contains(max.copysign(value)) {
                    out.axioms.push(Axiom::SubClassOf { sub: sup, sup: sub });
                }
            } else {
                out.axioms.push(Axiom::DisjointClasses(vec![sub, sup]));
            }
        }
    }
    if let Some(id) = real {
        let sup = out.concepts.atomic(id);
        for id in exact {
            let sub = out.concepts.atomic(id);
            out.axioms.push(Axiom::SubClassOf { sub, sup });
        }
        for id in ieee.chain(numeric.iter().copied()) {
            let other = out.concepts.atomic(id);
            out.axioms.push(Axiom::DisjointClasses(vec![sup, other]));
        }
        numeric.push(id);
    }
    (xml.into_iter().map(|(id, _)| id).collect(), numeric)
}
