//! OWL/XML input shared by `RustDL` and its oracle reader.
use horned_owl::curie::PrefixMapping;
use horned_owl::error::HornedError;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use oxiri::Iri;
use std::borrow::Cow;

const XML_BASE: (&str, &str) = ("http://www.w3.org/XML/1998/namespace", "base");

/// Resolve scoped XML Base references before horned-owl 7 (which only
/// remembers the document root's base) interns the wrong entity.
pub fn read_owx(src: &str) -> Result<(SetOntology<RcStr>, PrefixMapping), HornedError> {
    let xml = scoped_iris(src)?;
    horned_owl::io::owx::reader::read(
        &mut xml.as_bytes(),
        horned_owl::io::ParserConfiguration::default(),
    )
}

fn invalid(e: impl std::fmt::Display) -> HornedError {
    HornedError::invalid(format!("OWL/XML base resolution: {e}"))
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

fn scoped_iris(src: &str) -> Result<Cow<'_, str>, HornedError> {
    if !may_have_scope(src) {
        return Ok(Cow::Borrowed(src));
    }
    let doc = roxmltree::Document::parse(src).map_err(invalid)?;
    let root = doc.root_element();
    let mut scopes: Vec<(usize, Iri<String>)> = Vec::new();
    let mut result = String::new();
    let mut cursor = 0;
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
        let Some((_, base)) = scopes.last() else {
            continue;
        };
        let mut replace = |range: std::ops::Range<usize>, value: &str| -> Result<(), HornedError> {
            if Iri::parse(value).is_ok() {
                return Ok(());
            }
            let iri = base.resolve(value).map_err(invalid)?;
            result.push_str(&src[cursor..range.start]);
            result.push_str(&iri.as_str().replace('&', "&amp;").replace('\'', "&apos;"));
            cursor = range.end;
            Ok(())
        };
        // OWL 2 XML Serialization §3.1: only anyURI fields. In particular
        // abbreviated IRIs and the contents of Literal are never rebased.
        for attr in node.attributes() {
            if attr.namespace().is_none() && matches!(attr.name(), "IRI" | "datatypeIRI" | "facet")
            {
                replace(attr.range_value(), attr.value())?;
            }
        }
        if matches!(node.tag_name().name(), "IRI" | "Import")
            && let (Some(first), Some(last)) = (node.first_child(), node.last_child())
        {
            if node.first_element_child().is_some() {
                return Err(invalid("unexpected element inside IRI"));
            }
            let text: String = node
                .children()
                .filter(roxmltree::Node::is_text)
                .filter_map(|n| n.text())
                .collect();
            replace(first.range().start..last.range().end, text.trim())?;
        }
    }
    if cursor == 0 {
        return Ok(Cow::Borrowed(src));
    }
    result.push_str(&src[cursor..]);
    Ok(Cow::Owned(result))
}

#[cfg(test)]
mod tests {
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
        let xml = scoped_iris(src)?;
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
        assert!(scoped_iris(src)?.contains("https://ex.org/#C"));
        assert!(scoped_iris(&src.replace("https://ex.org/", "relative/")).is_err());
        Ok(())
    }
}
