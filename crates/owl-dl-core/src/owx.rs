//! OWL/XML reader shared by the CLI, Python, benchmark and oracle loaders.
use horned_owl::curie::PrefixMapping;
use horned_owl::error::HornedError;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use oxiri::Iri;
use std::borrow::Cow;

const XML_BASE: (&str, &str) = ("http://www.w3.org/XML/1998/namespace", "base");

/// Resolve relative namespace declarations before horned-owl 7 stores
/// their raw values in the prefix map (phillord/horned-owl#389).
pub fn read_owx(src: &str) -> Result<(SetOntology<RcStr>, PrefixMapping), HornedError> {
    let xml = resolve_namespaces(src)?;
    horned_owl::io::owx::reader::read(
        &mut xml.as_bytes(),
        horned_owl::io::ParserConfiguration::default(),
    )
}

fn invalid(error: impl std::fmt::Display) -> HornedError {
    HornedError::invalid(format!("OWL/XML prefix resolution: {error}"))
}

fn resolve_namespaces(src: &str) -> Result<Cow<'_, str>, HornedError> {
    if !src.contains("xml:base") || !src.contains("Prefix") {
        return Ok(Cow::Borrowed(src));
    }
    let doc = roxmltree::Document::parse_with_options(
        src,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..roxmltree::ParsingOptions::default()
        },
    )
    .map_err(invalid)?;
    let root = doc.root_element();
    let mut result = String::new();
    let mut cursor = 0;
    for node in root.children().filter(|n| n.has_tag_name("Prefix")) {
        let Some(attr) = node.attribute_node("IRI") else {
            continue;
        };
        if Iri::parse(attr.value()).is_ok() {
            continue;
        }
        // OWL/XML §3.1: Prefix/@IRI is an anyURI. Resolve it before
        // appending the local name, including for empty, ? and # references.
        let iri = match (root.attribute(XML_BASE), node.attribute(XML_BASE)) {
            (Some(parent), Some(local)) if Iri::parse(local).is_err() => Iri::parse(parent)
                .map_err(invalid)?
                .resolve(local)
                .map_err(invalid)?
                .resolve(attr.value()),
            (parent, local) => {
                let Some(base) = local.or(parent) else {
                    continue;
                };
                Iri::parse(base).map_err(invalid)?.resolve(attr.value())
            }
        }
        .map_err(invalid)?;
        // Preserve the rest of the source, including literal text and the
        // original quote style. XML attribute values have been unescaped.
        let range = attr.range_value();
        result.push_str(
            src.get(cursor..range.start)
                .ok_or_else(|| invalid("overlapping declaration ranges"))?,
        );
        result.push_str(&iri.as_str().replace('&', "&amp;").replace('\'', "&apos;"));
        cursor = range.end;
    }
    if cursor == 0 {
        return Ok(Cow::Borrowed(src));
    }
    result.push_str(
        src.get(cursor..)
            .ok_or_else(|| invalid("invalid prefix range"))?,
    );
    Ok(Cow::Owned(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_namespace_values_change() -> Result<(), HornedError> {
        let xml = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xml:base="https://ex.org/x/base">
            <Prefix name="p" IRI='../p/?a=1&amp;b=&apos;'/>
            <Prefix name="q" IRI="urn:q:"/>
            <Literal>IRI='../p/?a=1&amp;b=&apos;'</Literal>
        </Ontology>"#;
        assert_eq!(
            resolve_namespaces(xml)?,
            xml.replacen("../p/", "https://ex.org/p/", 1)
        );
        Ok(())
    }

    #[test]
    fn no_explicit_base_keeps_original_input() -> Result<(), HornedError> {
        let xml = r##"<Ontology ontologyIRI="urn:o"><Prefix name="p" IRI="#"/></Ontology>"##;
        assert!(matches!(resolve_namespaces(xml)?, Cow::Borrowed(_)));
        Ok(())
    }

    #[test]
    fn default_namespace_in_query_map() -> Result<(), HornedError> {
        let (_, map) = read_owx(
            r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xml:base="https://ex.org/x/base"><Prefix name="" IRI="../p/"/></Ontology>"#,
        )?;
        assert_eq!(
            map.expand_curie_string(":A").as_deref().ok(),
            Some("https://ex.org/p/A")
        );
        Ok(())
    }
}
