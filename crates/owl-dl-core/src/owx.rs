//! OWL/XML input shared by `RustDL` and its oracle reader.
use horned_owl::curie::PrefixMapping;
use horned_owl::error::HornedError;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use oxiri::Iri;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const XML_BASE: (&str, &str) = ("http://www.w3.org/XML/1998/namespace", "base");

/// Normalize OWL/XML references before horned-owl 7 expands them.
/// Keep original prefix bindings for subsequent Manchester queries.
pub fn read_owx(src: &str) -> Result<(SetOntology<RcStr>, PrefixMapping), HornedError> {
    let (xml, original) = normalize(src)?;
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

fn invalid(e: impl std::fmt::Display) -> HornedError {
    HornedError::invalid(format!("OWL/XML normalization: {e}"))
}

// Fast path for OWLAPI's usual prolog and root-only base. An unfamiliar
// prolog or a prefixed root simply goes through the XML parser.
fn may_have_scope(src: &str) -> bool {
    let Some((before, after)) = src.split_once("xml:base") else {
        return false;
    };
    let start = before.trim_start_matches('\u{feff}').trim_start();
    let start = start
        .strip_prefix("<?xml ")
        .and_then(|s| s.split_once("?>"))
        .map_or(start, |(_, s)| s.trim_start());
    !start.starts_with("<Ontology") || start.contains('>') || after.contains("xml:base")
}

fn element_text(n: roxmltree::Node<'_, '_>) -> String {
    n.children()
        .filter(roxmltree::Node::is_text)
        .filter_map(|child| child.text())
        .collect()
}

// Full IRIs must never be treated as CURIEs, including IRIs that will
// acquire their scheme from an enclosing XML base.
fn conflicting_names<'a>(
    root: roxmltree::Node<'a, '_>,
    names: &HashSet<&'a str>,
) -> HashSet<&'a str> {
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
            if attr.name() == "base" || matches!(attr.name(), "IRI" | "datatypeIRI" | "facet") {
                check(attr.value());
            }
        }
        if matches!(n.tag_name().name(), "IRI" | "Import") {
            check(element_text(n).trim());
        }
    }
    collisions
}

fn prefix_aliases<'a>(
    root: roxmltree::Node<'a, '_>,
    original: &mut OriginalNames,
) -> HashMap<&'a str, String> {
    let names: HashSet<_> = root
        .children()
        .filter(|n| n.has_tag_name("Prefix"))
        .filter_map(|n| n.attribute("name"))
        .collect();
    let collisions = conflicting_names(root, &names);
    // endoli/curie.rs#10 also requires ASCII aliases for Unicode prefixes.
    let mut aliases = HashMap::new();
    let mut next = 0;
    for &name in &names {
        if !name.is_ascii() || collisions.contains(name) {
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
    aliases
}

fn normalize(src: &str) -> Result<(Cow<'_, str>, OriginalNames), HornedError> {
    let mut original = OriginalNames::new();
    if !may_have_scope(src)
        && !src.contains("Prefix")
        && (src.is_ascii() && !src.contains('&')
            || (!src.contains("abbreviatedIRI") && !src.contains("AbbreviatedIRI")))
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
    let aliases = prefix_aliases(root, &mut original);
    let mut scopes: Vec<(usize, Iri<String>)> = Vec::new();
    let mut result = String::new();
    let mut cursor = 0;
    let mut replace = |range: Range<usize>, value: &str| -> Result<(), HornedError> {
        result.push_str(
            src.get(cursor..range.start)
                .ok_or_else(|| invalid("overlapping replacements"))?,
        );
        result.push_str(
            &value
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
                .replace('\'', "&apos;"),
        );
        cursor = range.end;
        Ok(())
    };
    // Visit in source order. End offsets restore the parent scope even for
    // empty elements and siblings. Copy all unrelated XML verbatim.
    for node in root
        .descendants()
        .skip(1)
        .filter(roxmltree::Node::is_element)
    {
        while scopes
            .last()
            .is_some_and(|(end, _)| *end <= node.range().start)
        {
            scopes.pop();
        }
        if let Some(value) = node.attribute(XML_BASE) {
            let base = if let Ok(absolute) = Iri::parse(value.to_owned()) {
                absolute
            } else if let Some((_, parent)) = scopes.last() {
                parent.resolve(value).map_err(invalid)?
            } else {
                let parent = root
                    .attribute(XML_BASE)
                    .ok_or_else(|| invalid("relative xml:base without an absolute parent"))?;
                Iri::parse(parent)
                    .map_err(invalid)?
                    .resolve(value)
                    .map_err(invalid)?
            };
            scopes.push((node.range().end, base));
        }
        let mut rewrite =
            |range: Range<usize>, field: &str, value: &str| -> Result<(), HornedError> {
                match field {
                    "IRI" | "Import" | "datatypeIRI" | "facet" => {
                        if Iri::parse(value).is_ok() {
                            return Ok(());
                        }
                        // horned-owl applies the root base to entity references,
                        // but stores Prefix/@IRI verbatim (#854). Resolve the
                        // namespace before appending any abbreviated local name.
                        if let Some((_, base)) = scopes.last() {
                            replace(range, base.resolve(value).map_err(invalid)?.as_str())?;
                        } else if field == "IRI"
                            && node.has_tag_name("Prefix")
                            && let Some(base) = root.attribute(XML_BASE)
                        {
                            let iri = Iri::parse(base)
                                .map_err(invalid)?
                                .resolve(value)
                                .map_err(invalid)?;
                            replace(range, iri.as_str())?;
                        }
                    }
                    "name" if node.has_tag_name("Prefix") => {
                        if let Some(alias) = aliases.get(value) {
                            replace(range, alias)?;
                        }
                    }
                    "abbreviatedIRI" | "AbbreviatedIRI" => {
                        if let Some((name, local)) = value.split_once(':') {
                            if let Some(alias) = aliases.get(name) {
                                replace(range, &format!("{alias}:{local}"))?;
                            } else if !name.is_ascii() {
                                return Err(invalid("undeclared Unicode prefix"));
                            }
                        }
                    }
                    _ => {}
                }
                Ok(())
            };
        for attr in node.attributes().filter(|a| a.namespace().is_none()) {
            rewrite(attr.range_value(), attr.name(), attr.value())?;
        }
        let name = node.tag_name().name();
        if matches!(name, "IRI" | "Import" | "AbbreviatedIRI")
            && let (Some(first), Some(last)) = (node.first_child(), node.last_child())
        {
            if node.first_element_child().is_some() {
                return Err(invalid("unexpected element inside IRI"));
            }
            rewrite(
                first.range().start..last.range().end,
                name,
                element_text(node).trim(),
            )?;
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
mod scope_tests {
    use super::*;

    #[test]
    fn relative_bases_restore_siblings_and_preserve_literals() -> Result<(), HornedError> {
        let src = r##"<Ontology xml:base="https://ex.org/a/">
            <Annotation xml:base="../b/">
                <IRI xml:base="c/">#A</IRI>
                <Class xml:base="d/" IRI="#B"/>
                <Class IRI='?x=1&amp;y=2'/>
                <Class abbreviatedIRI="owl:Thing"/>
                <Literal datatypeIRI="types#d">#value</Literal>
            </Annotation>
            <Class IRI="#C"/>
        </Ontology>"##;
        let xml = normalize(src)?.0;
        assert!(xml.contains(">https://ex.org/b/c/#A</IRI>"));
        assert!(xml.contains("IRI=\"https://ex.org/b/d/#B\""));
        assert!(xml.contains("IRI='https://ex.org/b/?x=1&amp;y=2'"));
        assert!(xml.contains("abbreviatedIRI=\"owl:Thing\""));
        assert!(xml.contains("datatypeIRI=\"https://ex.org/b/types#d\">#value</Literal>"));
        assert!(xml.contains("<Class IRI=\"#C\"/>"));
        Ok(())
    }

    #[test]
    fn nested_base_without_root_needs_an_absolute_anchor() -> Result<(), HornedError> {
        let src = r##"<Ontology><Class xml:base="https://ex.org/" IRI="#C"/></Ontology>"##;
        assert!(normalize(src)?.0.contains("https://ex.org/#C"));
        assert!(normalize(&src.replace("https://ex.org/", "relative/")).is_err());
        Ok(())
    }
}
#[cfg(test)]
mod absolute_tests {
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
#[cfg(test)]
mod unicode_tests {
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
        assert!(matches!(normalize(xml)?.0, Cow::Borrowed(_)));
        Ok(())
    }
}

#[cfg(test)]
mod relative_tests {
    use super::*;

    #[test]
    fn only_namespace_values_change() -> Result<(), HornedError> {
        let xml = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xml:base="https://ex.org/x/base">
            <Prefix name="p" IRI='../p/?a=1&amp;b=&apos;'/>
            <Prefix name="q" IRI="urn:q:"/>
            <Literal>IRI='../p/?a=1&amp;b=&apos;'</Literal>
        </Ontology>"#;
        assert_eq!(
            normalize(xml)?.0,
            xml.replacen("../p/", "https://ex.org/p/", 1)
        );
        Ok(())
    }

    #[test]
    fn no_explicit_base_keeps_original_input() -> Result<(), HornedError> {
        let xml = r##"<Ontology ontologyIRI="urn:o"><Prefix name="p" IRI="#"/></Ontology>"##;
        assert!(matches!(normalize(xml)?.0, Cow::Borrowed(_)));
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
