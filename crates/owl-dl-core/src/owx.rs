//! Keep OWL/XML full IRIs distinct from abbreviated IRIs.
use horned_owl::curie::PrefixMapping;
use horned_owl::error::HornedError;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::borrow::Cow;
use std::collections::HashSet;

/// horned-owl 7 expands a declared prefix even in an absolute IRI.
/// Give colliding prefixes a temporary name outside the IRI scheme
/// grammar, then return the original prefix map to query parsers.
pub fn read_owx(src: &str) -> Result<(SetOntology<RcStr>, PrefixMapping), HornedError> {
    let (xml, marker) = protect_schemes(src)?;
    let (ontology, mut mapping) = horned_owl::io::owx::reader::read(
        &mut xml.as_bytes(),
        horned_owl::io::ParserConfiguration::default(),
    )?;
    if let Some(marker) = marker {
        // Keep insertion order (used for shrinking IRIs) and the original
        // default namespace, which is tracked separately by PrefixMapping.
        let bindings: Vec<_> = mapping
            .mappings()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (name, _) in &bindings {
            mapping.remove_prefix(name);
        }
        for (name, value) in bindings {
            mapping
                .add_prefix(name.strip_prefix(&marker).unwrap_or(&name), &value)
                .map_err(|_| HornedError::invalid("invalid OWL/XML prefix"))?;
        }
    }
    Ok((ontology, mapping))
}

fn protect_schemes(src: &str) -> Result<(Cow<'_, str>, Option<String>), HornedError> {
    if !src.contains("Prefix") {
        return Ok((Cow::Borrowed(src), None));
    }
    let doc = roxmltree::Document::parse_with_options(
        src,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..roxmltree::ParsingOptions::default()
        },
    )
    .map_err(|e| HornedError::invalid(e.to_string()))?;
    let root = doc.root_element();
    let names: HashSet<_> = root
        .children()
        .filter(|n| n.has_tag_name("Prefix"))
        .filter_map(|n| n.attribute("name"))
        .collect();
    let mut collisions = HashSet::new();
    let mut check = |value: &str| {
        if let Some((scheme, _)) = value.split_once(':')
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
            && let Some(&name) = names.get(scheme)
        {
            collisions.insert(name);
        }
    };
    for n in root.descendants().filter(roxmltree::Node::is_element) {
        if n.has_tag_name("Prefix") {
            continue;
        }
        for attr in n.attributes() {
            if matches!(attr.name(), "IRI" | "datatypeIRI" | "facet") {
                check(attr.value());
            }
        }
        if matches!(n.tag_name().name(), "IRI" | "Import") {
            check(&element_text(n));
        }
    }
    if collisions.is_empty() {
        return Ok((Cow::Borrowed(src), None));
    }

    // Only insert before prefix names and genuine abbreviations. Keep
    // absolute IRIs, literals, comments and XML escaping intact.
    let longest = names
        .iter()
        .map(|name| name.bytes().take_while(|&b| b == b'_').count())
        .max()
        .unwrap_or(0);
    let marker = "_".repeat(longest + 1);
    let mut result = String::new();
    let mut cursor = 0;
    let mut insert = |pos: usize| -> Result<(), HornedError> {
        result.push_str(
            src.get(cursor..pos)
                .ok_or_else(|| HornedError::invalid("overlapping OWL/XML prefix locations"))?,
        );
        result.push_str(&marker);
        cursor = pos;
        Ok(())
    };
    let abbreviated = |s: &str| {
        s.split_once(':')
            .is_some_and(|(name, _)| collisions.contains(name))
    };
    for n in root.descendants().filter(roxmltree::Node::is_element) {
        for a in n.attributes() {
            if (n.has_tag_name("Prefix") && a.name() == "name" && collisions.contains(a.value()))
                || (a.name() == "abbreviatedIRI" && abbreviated(a.value()))
            {
                insert(a.range_value().start)?;
            }
        }
        if n.has_tag_name("AbbreviatedIRI")
            && abbreviated(&element_text(n))
            && let Some(first) = n.first_child()
        {
            insert(first.range().start)?;
        }
    }
    result.push_str(&src[cursor..]);
    Ok((Cow::Owned(result), Some(marker)))
}

fn element_text(n: roxmltree::Node<'_, '_>) -> String {
    n.children()
        .filter(roxmltree::Node::is_text)
        .filter_map(|child| child.text())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_iri_forms_and_query_prefixes_remain_distinct() -> Result<(), HornedError> {
        let xml = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
          <Prefix name="ex" IRI="http://example.org/"/>
          <Prefix name="u" IRI="urn:example:"/>
          <Declaration><Class IRI="ex:A"/></Declaration>
          <Declaration><Class abbreviatedIRI="ex:A"/></Declaration>
          <SubClassOf><Class IRI="ex:A"/><Class abbreviatedIRI="ex:A"/></SubClassOf>
        </Ontology>"#;
        let (ontology, mapping) = read_owx(xml)?;
        assert_eq!(
            mapping.expand_curie_string("ex:A").as_deref().ok(),
            Some("http://example.org/A")
        );
        assert_eq!(
            mapping
                .mappings()
                .map(|(k, _)| k.as_str())
                .collect::<Vec<_>>(),
            ["ex", "u"]
        );
        assert!(ontology.into_iter().any(|a| matches!(a.component,
            horned_owl::model::Component::SubClassOf(sc) if sc.sub != sc.sup)));
        Ok(())
    }

    #[test]
    fn text_references_are_distinct_and_literal_text_is_opaque() -> Result<(), HornedError> {
        let xml = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
          <Prefix name="urn" IRI="http://ex.org/"/>
          <AnnotationAssertion><AnnotationProperty abbreviatedIRI="urn:p"/>
            <IRI>urn:example:A</IRI><AbbreviatedIRI>urn:A</AbbreviatedIRI>
          </AnnotationAssertion>
          <AnnotationAssertion><AnnotationProperty abbreviatedIRI="urn:p"/>
            <IRI>urn:example:A</IRI><Literal>urn:A</Literal>
          </AnnotationAssertion>
        </Ontology>"#;
        let (ontology, _) = read_owx(xml)?;
        let (original, _) = read_owx(
            &xml.replace("name=\"urn\"", "name=\"other\"")
                .replace("urn:p", "other:p")
                .replace(">urn:A</AbbreviatedIRI>", ">other:A</AbbreviatedIRI>"),
        )?;
        assert_eq!(ontology, original);
        Ok(())
    }
}
