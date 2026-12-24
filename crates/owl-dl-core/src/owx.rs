//! OWL/XML reader shared by the CLI, Python, benchmark and oracle loaders.
use horned_owl::curie::PrefixMapping;
use horned_owl::error::HornedError;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Work around endoli/curie.rs#10 in horned-owl 7. A character index
/// into a non-ASCII prefix is used as a UTF-8 byte offset, sometimes
/// selecting a different namespace. Keep the original query bindings.
pub fn read_owx(src: &str) -> Result<(SetOntology<RcStr>, PrefixMapping), HornedError> {
    let (xml, original) = ascii_prefixes(src)?;
    let (ontology, mut mapping) = horned_owl::io::owx::reader::read(
        &mut xml.as_bytes(),
        horned_owl::io::ParserConfiguration::default(),
    )?;
    if !original.is_empty() {
        // Preserve insertion order (used for shrinking IRIs) and the
        // separately stored default namespace.
        let bindings: Vec<_> = mapping
            .mappings()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (name, _) in &bindings {
            mapping.remove_prefix(name);
        }
        for (name, value) in bindings {
            mapping
                .add_prefix(original.get(&name).unwrap_or(&name), &value)
                .map_err(|_| HornedError::invalid("invalid OWL/XML prefix"))?;
        }
    }
    Ok((ontology, mapping))
}

type OriginalNames = HashMap<String, String>;

fn ascii_prefixes(src: &str) -> Result<(Cow<'_, str>, OriginalNames), HornedError> {
    // Character references and internal entities can encode Unicode
    // even when the XML source is entirely ASCII.
    let mut original = OriginalNames::new();
    if (!src.contains("abbreviatedIRI") && !src.contains("AbbreviatedIRI"))
        || (src.is_ascii() && !src.contains('&'))
    {
        return Ok((Cow::Borrowed(src), original));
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
    let mut aliases = HashMap::new();
    let mut next = 0;
    for &name in &names {
        if !name.is_ascii() {
            // Leading underscores cannot start a scheme or an OWL prefix.
            // Also avoid clashing with a nonstandard declaration accepted by the reader.
            let alias = loop {
                let candidate = format!("_rustdl{next}");
                next += 1;
                if !names.contains(candidate.as_str()) {
                    break candidate;
                }
            };
            original.insert(alias.clone(), name.to_owned());
            aliases.insert(name, alias);
        }
    }
    let mut result = String::new();
    let mut cursor = 0;
    let mut replace =
        |range: Range<usize>, value: &str, declaration: bool| -> Result<(), HornedError> {
            let (prefix, suffix) = if declaration {
                (value, "")
            } else if let Some((prefix, _)) = value.split_once(':') {
                (prefix, &value[prefix.len()..])
            } else {
                return Ok(());
            };
            if prefix.is_ascii() {
                return Ok(());
            }
            let alias = aliases
                .get(prefix)
                .ok_or_else(|| HornedError::invalid("undeclared Unicode prefix in OWL/XML"))?;
            result.push_str(
                src.get(cursor..range.start)
                    .ok_or_else(|| HornedError::invalid("overlapping OWL/XML prefix locations"))?,
            );
            result.push_str(alias);
            result.push_str(
                &suffix
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace('"', "&quot;")
                    .replace('\'', "&apos;"),
            );
            cursor = range.end;
            Ok(())
        };
    for n in root.descendants().filter(roxmltree::Node::is_element) {
        if n.has_tag_name("Prefix")
            && let Some(attr) = n.attribute_node("name")
        {
            replace(attr.range_value(), attr.value(), true)?;
        } else if let Some(attr) = n.attribute_node("abbreviatedIRI") {
            replace(attr.range_value(), attr.value(), false)?;
        } else if n.has_tag_name("AbbreviatedIRI")
            && let (Some(first), Some(last)) = (n.first_child(), n.last_child())
        {
            let text: String = n
                .children()
                .filter(roxmltree::Node::is_text)
                .filter_map(|child| child.text())
                .collect();
            replace(first.range().start..last.range().end, &text, false)?;
        }
    }
    if cursor == 0 {
        return Ok((Cow::Borrowed(src), original));
    }
    result.push_str(
        src.get(cursor..)
            .ok_or_else(|| HornedError::invalid("invalid OWL/XML prefix range"))?,
    );
    Ok((Cow::Owned(result), original))
}

#[cfg(test)]
mod tests {
    use super::*;
    use horned_owl::curie::Curie;

    #[test]
    fn escaped_unicode_text_and_query_bindings() -> Result<(), HornedError> {
        let xml = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
          <Prefix name="&#233;" IRI="http://ex.org/ns/"/>
          <Prefix name="&#233;a" IRI="http://ex.org/u/"/>
          <AnnotationAssertion>
            <AnnotationProperty abbreviatedIRI="&#233;:p"/>
            <AbbreviatedIRI>&#233;a:A</AbbreviatedIRI>
            <Literal>&#233;a:A</Literal>
          </AnnotationAssertion>
        </Ontology>"#;
        let (ontology, mapping) = read_owx(xml)?;
        let (expected, _) = read_owx(
            &xml.replace("abbreviatedIRI=\"&#233;:p\"", "IRI=\"http://ex.org/ns/p\"")
                .replace(
                    "<AbbreviatedIRI>&#233;a:A</AbbreviatedIRI>",
                    "<IRI>http://ex.org/u/A</IRI>",
                ),
        )?;
        assert_eq!(ontology, expected);
        assert_eq!(
            mapping
                .mappings()
                .map(|(k, _)| k.as_str())
                .collect::<Vec<_>>(),
            ["é", "éa"]
        );
        assert_eq!(
            mapping
                .expand_curie(&Curie::new(Some("éa"), "A"))
                .as_deref()
                .ok(),
            Some("http://ex.org/u/A")
        );
        Ok(())
    }

    #[test]
    fn utf8_in_reference_does_not_change_ascii_prefix() -> Result<(), HornedError> {
        let xml = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
          <Prefix name="p" IRI="http://ex.org/"/>
          <Declaration><Class abbreviatedIRI="p:猫"/></Declaration>
        </Ontology>"#;
        assert!(matches!(ascii_prefixes(xml)?.0, Cow::Borrowed(_)));
        Ok(())
    }
}
