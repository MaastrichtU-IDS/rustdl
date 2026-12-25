//! OWL/XML input shared by `RustDL` and its oracle reader.
//!
//! horned-owl 7 honours only the root `xml:base`, expands full IRIs as CURIEs
//! when a prefix has the name of their scheme, and cannot look up a non-ASCII
//! prefix. [`read_owx`] rewrites the affected references before horned-owl
//! sees them and copies everything else verbatim.
//!
//! There is one rule for a relative reference or namespace, wherever it is: it is
//! *appended* to the base in scope. That is what horned-owl does under the root
//! base and what the OWL API does throughout, since its writer shortens IRIs by
//! cutting the base off as a string. It is not RFC 3986 resolution: under
//! `http://ex.org/o`, `u/A` is `http://ex.org/ou/A`. An inner `xml:base` with a
//! scheme replaces the outer base. A relative inner `xml:base` is resolved
//! against its parent base as XML Base prescribes; here we differ from the OWL
//! API, which takes the relative base as it is and so yields relative IRIs.
//! Without any base, horned-owl's rule stands: a `#fragment` is appended to the
//! ontology IRI and other references to the default namespace.
use horned_owl::curie::{Curie, PrefixMapping};
use horned_owl::error::HornedError;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use oxiri::Iri;
use roxmltree::Node;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const XML_BASE: (&str, &str) = ("http://www.w3.org/XML/1998/namespace", "base");
const OWL: &str = "http://www.w3.org/2002/07/owl#";

/// Prefixes OWL 2 reserves. The OWL API knows them without a declaration.
const STANDARD_PREFIXES: [(&str, &str); 4] = [
    ("owl", OWL),
    ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
    ("rdfs", "http://www.w3.org/2000/01/rdf-schema#"),
    ("xsd", "http://www.w3.org/2001/XMLSchema#"),
];

/// Normalize OWL/XML references before horned-owl 7 expands them.
/// Keep original prefix bindings for subsequent Manchester queries.
///
/// # Errors
/// Fails on XML that is not well formed, on references that cannot be resolved
/// (see the module documentation), and on anything horned-owl rejects.
pub fn read_owx(src: &str) -> Result<(SetOntology<RcStr>, PrefixMapping), HornedError> {
    let (xml, aliases) = normalize(src)?;
    let (ontology, mapping) = horned_owl::io::owx::reader::read(
        &mut xml.as_bytes(),
        horned_owl::io::ParserConfiguration::default(),
    )?;
    if aliases.is_empty() {
        return Ok((ontology, mapping));
    }
    // Preserve insertion order (used for shrinking IRIs) and the separately
    // stored default namespace.
    let mut restored = PrefixMapping::default();
    if let Ok(default) = mapping.expand_curie(&Curie::new(None, "")) {
        restored.set_default(&default);
    }
    for (name, value) in mapping.mappings() {
        let name = match aliases.get(name) {
            Some(Some(original)) => original,
            Some(None) => continue,
            None => name,
        };
        restored
            .add_prefix(name, value)
            .map_err(|_| invalid(format!("invalid prefix `{name}`")))?;
    }
    Ok((ontology, restored))
}

/// Each prefix name made up here, with the declared name it stands for. `None`
/// marks a standard prefix that the document does not declare.
type Aliases = HashMap<String, Option<String>>;

fn invalid(e: impl std::fmt::Display) -> HornedError {
    HornedError::invalid(format!("OWL/XML normalization: {e}"))
}

/// The RFC 3986 scheme `value` starts with. As in horned-owl, a value that has
/// one is a full IRI, however malformed the rest may be.
fn scheme(value: &str) -> Option<&str> {
    let (scheme, _) = value.split_once(':')?;
    (scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')))
    .then_some(scheme)
}

/// Whether horned-owl can look for a prefix in `value` without panicking: it
/// slices by character count (endoli/curie.rs#10).
fn splits_safely(value: &str) -> bool {
    value
        .split_once(':')
        .is_none_or(|(name, _)| name.is_ascii())
}

/// horned-owl also accepts elements without any namespace, and skips others.
fn is_owl(node: Node<'_, '_>) -> bool {
    node.tag_name().namespace().is_none_or(|ns| ns == OWL)
}

fn element_text(n: Node<'_, '_>) -> String {
    n.children()
        .filter(Node::is_text)
        .filter_map(|child| child.text())
        .collect()
}

/// `value` as character data or attribute content. Line breaks and tabs that
/// reach this point were written as references and must stay so.
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            c => out.push(c),
        }
    }
    out
}

/// End of the start tag (or empty-element tag) beginning at `start`.
fn start_tag_end(src: &str, start: usize) -> usize {
    let mut quote = None;
    for (i, b) in src.bytes().enumerate().skip(start) {
        match (quote, b) {
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return i + 1,
            (Some(q), b) if q == b => quote = None,
            _ => {}
        }
    }
    src.len()
}

// Full IRIs must never be treated as CURIEs, including IRIs that will
// acquire their scheme from a base.
fn conflicting_names<'a>(root: Node<'a, '_>, names: &HashSet<&'a str>) -> HashSet<&'a str> {
    let mut collisions = HashSet::new();
    let mut check = |value: &str| {
        if let Some(&name) = scheme(value).and_then(|s| names.get(s)) {
            collisions.insert(name);
        }
    };
    for n in root.descendants().filter(Node::is_element) {
        if n.has_tag_name("Prefix") {
            continue;
        }
        for attr in n.attributes() {
            // horned-owl compares `facet` as it stands, without expansion.
            if matches!(attr.name(), "base" | "IRI" | "datatypeIRI" | "ontologyIRI") {
                check(attr.value());
            }
        }
        if matches!(n.tag_name().name(), "IRI" | "Import") {
            check(element_text(n).trim_ascii());
        }
    }
    collisions
}

/// Where a full or relative IRI is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    /// The text of `<IRI>`. If empty it is the base itself: that is how the
    /// OWL API writes an IRI equal to the base. horned-owl rejects it.
    IriElement,
    /// horned-owl compares this as it stands, without applying a base.
    Facet,
    Other,
}

/// The base that applies to a reference.
#[derive(Clone, Copy)]
enum Base<'s> {
    None,
    Iri(&'s str),
    /// A relative `xml:base` without an absolute parent.
    Unresolved,
}

/// Copies `src`, replacing ranges given in source order.
struct Output<'s> {
    src: &'s str,
    text: String,
    cursor: usize,
}

impl Output<'_> {
    fn replace(&mut self, range: Range<usize>, xml: &str) -> Result<(), HornedError> {
        let before = self
            .src
            .get(self.cursor..range.start)
            .ok_or_else(|| invalid("overlapping replacements"))?;
        self.text.push_str(before);
        self.text.push_str(xml);
        self.cursor = range.end;
        Ok(())
    }
}

struct Normalizer<'s> {
    root_base: Option<&'s str>,
    ontology_iri: Option<&'s str>,
    /// Prefixes declared so far, as horned-owl sees them.
    declared: HashSet<&'s str>,
    /// Those whose namespace depends on an unresolved base.
    unresolved: HashSet<&'s str>,
    aliases: HashMap<&'s str, String>,
    /// Undeclared standard prefixes, and those of them that are used.
    standard: HashMap<&'static str, (String, &'static str)>,
    standard_used: HashSet<&'static str>,
}

impl<'s> Normalizer<'s> {
    fn new(src: &str, root: Node<'s, '_>) -> (Self, Aliases) {
        let names: HashSet<_> = root
            .children()
            .filter(|n| n.has_tag_name("Prefix") && is_owl(*n))
            .filter_map(|n| n.attribute("name"))
            .collect();
        // Leading underscores cannot start a scheme or an OWL prefix. Also
        // avoid any nonstandard name that the document does use.
        let mut stem = "_rustdl".to_owned();
        while src.contains(&stem) || names.iter().any(|n| n.starts_with(&stem)) {
            stem.push('_');
        }
        let mut originals = Aliases::new();
        let mut alias = |original: Option<&str>| {
            let alias = format!("{stem}{}", originals.len());
            originals.insert(alias.clone(), original.map(str::to_owned));
            alias
        };
        let collisions = conflicting_names(root, &names);
        let aliases = names
            .iter()
            .filter(|name| !name.is_ascii() || collisions.contains(*name))
            .map(|&name| (name, alias(Some(name))))
            .collect();
        let standard = STANDARD_PREFIXES
            .into_iter()
            .filter(|(name, _)| !names.contains(name))
            .map(|(name, namespace)| (name, (alias(None), namespace)))
            .collect();
        let normalizer = Self {
            root_base: root.attribute(XML_BASE),
            ontology_iri: root.attribute("ontologyIRI"),
            declared: HashSet::new(),
            unresolved: HashSet::new(),
            aliases,
            standard,
            standard_used: HashSet::new(),
        };
        (normalizer, originals)
    }

    /// A CURIE with a declared prefix, as horned-owl must be given it. `None`
    /// if the prefix is not declared.
    fn curie<'v>(&self, value: &'v str) -> Result<Option<Cow<'v, str>>, HornedError> {
        let Some((name, local)) = value.split_once(':') else {
            return Ok(None);
        };
        if self.unresolved.contains(name) {
            return Err(invalid(format!(
                "the namespace of prefix `{name}` needs an absolute xml:base"
            )));
        }
        Ok(self.declared.contains(name).then(|| {
            self.aliases
                .get(name)
                .map_or(Cow::Borrowed(value), |alias| {
                    Cow::Owned(format!("{alias}:{local}"))
                })
        }))
    }

    /// What to write for an abbreviated IRI.
    fn abbreviated<'v>(&mut self, value: &'v str) -> Result<Cow<'v, str>, HornedError> {
        if let Some(curie) = self.curie(value)? {
            return Ok(curie);
        }
        if let Some((name, local)) = value.split_once(':') {
            if let Some((&name, (alias, _))) = self.standard.get_key_value(name) {
                self.standard_used.insert(name);
                return Ok(Cow::Owned(format!("{alias}:{local}")));
            }
            if !name.is_ascii() {
                return Err(invalid(format!("undeclared prefix `{name}`")));
            }
        }
        Ok(Cow::Borrowed(value))
    }

    /// What to write for a full or relative IRI, so that horned-owl
    /// applies the rule in the module documentation. The value stays as it is
    /// where horned-owl gets there by itself.
    fn reference<'v>(
        &self,
        field: Field,
        value: &'v str,
        base: Base<'_>,
    ) -> Result<Cow<'v, str>, HornedError> {
        if scheme(value).is_some() {
            return Ok(Cow::Borrowed(value));
        }
        if let Some(curie) = self.curie(value)? {
            return Ok(curie);
        }
        let empty = field == Field::IriElement && value.is_empty();
        let safe = splits_safely(value) && field != Field::Facet && !empty;
        let base = match base {
            Base::Iri(base) if safe && self.root_base == Some(base) => None,
            Base::Iri(base) => Some(base),
            Base::None if safe => None,
            Base::None if empty || value.starts_with('#') => self.ontology_iri,
            Base::None => None,
            Base::Unresolved => {
                return Err(invalid("cannot resolve a relative xml:base"));
            }
        };
        if let Some(joined) = base.map(|base| format!("{base}{value}"))
            && scheme(&joined).is_some()
        {
            Ok(Cow::Owned(joined))
        } else if splits_safely(value) {
            Ok(Cow::Borrowed(value))
        } else {
            Err(invalid(format!(
                "`{value}` is neither a full IRI nor relative to one"
            )))
        }
    }

    /// Record a declaration and return the namespace to write. horned-owl
    /// stores `Prefix/@IRI` without applying a base (#854).
    fn declare(&mut self, node: Node<'s, '_>, base: Base<'_>) -> Option<String> {
        let (name, namespace) = (node.attribute("name")?, node.attribute("IRI")?);
        // `_` is reserved; the reader ignores its declaration.
        if name != "_" {
            self.declared.insert(name);
        }
        self.unresolved.remove(name);
        if scheme(namespace).is_some() {
            return None;
        }
        match base {
            // As for a `#fragment` reference in a document without a base.
            Base::None if namespace.starts_with('#') => {
                self.ontology_iri.map(|iri| format!("{iri}{namespace}"))
            }
            Base::None => None,
            Base::Iri(base) => Some(format!("{base}{namespace}")),
            // Only a problem if the prefix is used.
            Base::Unresolved => {
                self.unresolved.insert(name);
                None
            }
        }
    }
}

/// The base that an inner `xml:base` establishes.
fn inner_base(value: &str, parent: Base<'_>) -> Option<String> {
    if scheme(value).is_some() {
        return Some(value.to_owned());
    }
    match parent {
        // Repeating a base changes nothing, even if it is itself relative.
        Base::Iri(parent) if parent == value => Some(value.to_owned()),
        Base::Iri(parent) if scheme(parent).is_some() => {
            let base = Iri::parse(parent).ok()?.resolve(value).ok()?;
            Some(base.into_inner())
        }
        _ => None,
    }
}

type Scopes = Vec<(usize, Option<String>)>;

fn base_in_scope<'s>(scopes: &'s Scopes, root_base: Option<&'s str>) -> Base<'s> {
    match scopes.last() {
        Some((_, Some(base))) => Base::Iri(base),
        Some((_, None)) => Base::Unresolved,
        None => root_base.map_or(Base::None, Base::Iri),
    }
}

/// Rewrite the text of `node`: an IRI, or with a DTD anything containing a
/// reference. The whole content is replaced, whatever pieces it is made of.
fn normalize_text(
    node: Node<'_, '_>,
    base: Base<'_>,
    names: &mut Normalizer<'_>,
    has_dtd: bool,
    out: &mut Output<'_>,
) -> Result<(), HornedError> {
    let name = node.tag_name().name();
    let is_iri = is_owl(node) && matches!(name, "IRI" | "Import" | "AbbreviatedIRI");
    if node.first_element_child().is_some() {
        if is_iri {
            return Err(invalid(format!("unexpected element inside `{name}`")));
        }
        return Ok(());
    }
    if !is_iri && !has_dtd {
        return Ok(());
    }
    let text = element_text(node);
    let written = match name {
        _ if !is_iri => Cow::Borrowed(text.as_str()),
        "AbbreviatedIRI" => names.abbreviated(text.trim_ascii())?,
        "IRI" => names.reference(Field::IriElement, text.trim_ascii(), base)?,
        _ => names.reference(Field::Other, text.trim_ascii(), base)?,
    };
    let src = out.src;
    let Range { start, end } = node.range();
    let content = start_tag_end(src, start);
    if src[..content].ends_with("/>") {
        if written != text {
            let tag = &src[start + 1..content];
            let tag = &tag[..tag
                .find(|c: char| c == '/' || c.is_ascii_whitespace())
                .unwrap_or(tag.len())];
            let xml = format!(">{}</{tag}>", escape(&written));
            out.replace(content - 2..content, &xml)?;
        }
        return Ok(());
    }
    let content = content..start + src[start..end].rfind("</").unwrap_or(end - start);
    if written != text || has_dtd && src[content.clone()].contains('&') {
        out.replace(content, &escape(&written))?;
    }
    Ok(())
}

/// Rewrite the attributes of `node`.
fn normalize_attributes<'s>(
    node: Node<'s, '_>,
    base: Base<'_>,
    names: &mut Normalizer<'s>,
    has_dtd: bool,
    out: &mut Output<'_>,
) -> Result<(), HornedError> {
    let src = out.src;
    let is_prefix = node.has_tag_name((OWL, "Prefix"))
        || node.tag_name().namespace().is_none() && node.has_tag_name("Prefix");
    let is_root = node.parent_element().is_none();
    let namespace = if is_prefix {
        names.declare(node, base)
    } else {
        None
    };
    for attr in node.attributes() {
        let value = attr.value();
        let written = match attr.name() {
            _ if attr.namespace().is_some() || !is_owl(node) => Cow::Borrowed(value),
            "IRI" if is_prefix => Cow::Borrowed(namespace.as_deref().unwrap_or(value)),
            "name" if is_prefix => {
                Cow::Borrowed(names.aliases.get(value).map_or(value, String::as_str))
            }
            "ontologyIRI" | "versionIRI" if is_root => {
                names.reference(Field::Other, value, base)?
            }
            "IRI" | "datatypeIRI" => names.reference(Field::Other, value, base)?,
            "facet" => names.reference(Field::Facet, value, base)?,
            "abbreviatedIRI" => names.abbreviated(value)?,
            _ => Cow::Borrowed(value),
        };
        if written != value || has_dtd && src[attr.range_value()].contains('&') {
            out.replace(attr.range_value(), &escape(&written))?;
        }
    }
    if has_dtd {
        let start = node.range().start;
        let references = |xml: &str| xml.matches('&').count();
        let elsewhere = references(&src[start..start_tag_end(src, start)])
            - node
                .attributes()
                .map(|a| references(&src[a.range()]))
                .sum::<usize>();
        if elsewhere > 0 {
            // horned-owl would not recognise the namespace.
            return Err(invalid("reference in a namespace declaration"));
        }
    }
    Ok(())
}

fn normalize(src: &str) -> Result<(Cow<'_, str>, Aliases), HornedError> {
    let doc = roxmltree::Document::parse_with_options(
        src,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..roxmltree::ParsingOptions::default()
        },
    )
    .map_err(|e| HornedError::invalid(e.to_string()))?;
    let root = doc.root_element();
    let root_range = root.range();
    let (mut names, mut originals) = Normalizer::new(src, root);
    // horned-owl reads only simple entity declarations. Given a DTD, write out
    // every value that uses a reference, so that an entity means its text.
    let has_dtd = src.contains("<!DOCTYPE");
    let mut out = Output {
        src,
        text: String::new(),
        cursor: 0,
    };
    let mut after_root_tag = 0;
    let mut scopes = Scopes::new();
    // Visit in source order. End offsets restore the parent scope even for
    // empty elements and siblings. Copy all unrelated XML verbatim.
    for node in root.descendants().filter(Node::is_element) {
        let range = node.range();
        if range.start < root_range.start {
            // Its source is a declaration in the DOCTYPE, which other uses of
            // the entity share. horned-owl would skip the element.
            return Err(invalid(format!(
                "element `{}` comes from an entity",
                node.tag_name().name()
            )));
        }
        while scopes.last().is_some_and(|(end, _)| *end <= range.start) {
            scopes.pop();
        }
        if node != root
            && let Some(value) = node.attribute(XML_BASE)
        {
            let base = inner_base(value, base_in_scope(&scopes, names.root_base));
            scopes.push((range.end, base));
        }
        let base = base_in_scope(&scopes, names.root_base);
        normalize_attributes(node, base, &mut names, has_dtd, &mut out)?;
        if node == root {
            after_root_tag = out.text.len() + start_tag_end(src, range.start) - out.cursor;
        }
        normalize_text(node, base, &mut names, has_dtd, &mut out)?;
    }
    if out.cursor == 0 {
        return Ok((Cow::Borrowed(src), Aliases::new()));
    }
    let mut text = out.text;
    text.push_str(&src[out.cursor..]);
    originals.retain(|_, original| original.is_some());
    // Declare the standard prefixes in use, with the root's own qualifier.
    let qualifier = src[root_range.start + 1..start_tag_end(src, root_range.start)]
        .split(|c: char| c == '/' || c == '>' || c.is_ascii_whitespace())
        .next()
        .and_then(|name| name.split_once(':'))
        .map_or(String::new(), |(qualifier, _)| format!("{qualifier}:"));
    for name in &names.standard_used {
        let (alias, namespace) = &names.standard[name];
        let declaration = format!("<{qualifier}Prefix name=\"{alias}\" IRI=\"{namespace}\"/>");
        text.insert_str(after_root_tag, &declaration);
        originals.insert(alias.clone(), None);
    }
    Ok((Cow::Owned(text), originals))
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
        assert!(xml.contains("abbreviatedIRI=\"_rustdl0:Thing\""));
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
            xml.replacen("../p/", "https://ex.org/x/base../p/", 1)
        );
        Ok(())
    }

    #[test]
    fn without_a_base_only_fragments_are_joined() -> Result<(), HornedError> {
        // `IRI="#A"` means `urn:o#A` here, so `p:A` must as well.
        let xml = r##"<Ontology ontologyIRI="urn:o"><Prefix name="p" IRI="#"/></Ontology>"##;
        assert!(normalize(xml)?.0.contains(r#"IRI="urn:o#""#));
        let xml = r#"<Ontology ontologyIRI="urn:o"><Prefix name="p" IRI="u/"/></Ontology>"#;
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
            Some("https://ex.org/x/base../p/A")
        );
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod rule_tests {
    use super::*;

    const NS: &str = r#"xmlns="http://www.w3.org/2002/07/owl#""#;

    /// Everything the reader returns, or its error message.
    fn read(xml: &str) -> Result<(SetOntology<RcStr>, PrefixMapping), String> {
        read_owx(xml).map_err(|e| e.to_string())
    }

    fn doc(root: &str, body: &str) -> String {
        format!("<Ontology {NS} {root} ontologyIRI=\"http://ex.org/onto\">{body}</Ontology>")
    }

    fn class(xml: &str) -> String {
        let (ontology, _) = read(xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
        ontology
            .into_iter()
            .find_map(|a| match a.component {
                horned_owl::model::Component::DeclareClass(c) => Some(c.0.0.to_string()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no class: {xml}"))
    }

    const BASES: [&str; 8] = [
        "http://ex.org/o",
        "http://ex.org/o/",
        "http://ex.org/o#",
        "http://ex.org/my onto",
        "http://www.w3.org/2001/XMLSchema#",
        "urn:x",
        "u/",
        "",
    ];
    const REFERENCES: [&str; 16] = [
        "#A",
        "u/A",
        "A",
        "/A",
        "../A",
        "?q",
        "//h/A",
        "",
        "http://ex.org/x y",
        "http:A",
        "_p:A",
        "é:A",
        "#a:b",
        "#café:x",
        "ø:x",
        "minInclusive",
    ];

    // One element per place where a reference can stand.
    const PLACES: [&str; 8] = [
        r#"<Declaration><Class@ IRI="REF"/></Declaration>"#,
        r#"<Declaration@><Class IRI="REF"/></Declaration>"#,
        "<Import@>REF</Import>",
        r#"<Prefix@ name="r" IRI="REF"/><Declaration><Class abbreviatedIRI="r:A"/></Declaration>"#,
        r#"<Annotation><AnnotationProperty IRI="urn:p"/><IRI@>REF</IRI></Annotation>"#,
        r#"<Annotation><AnnotationProperty IRI="urn:p"/><IRI@> REF
           </IRI></Annotation>"#,
        r#"<Annotation><AnnotationProperty IRI="urn:p"/><Literal@ datatypeIRI="REF">1</Literal></Annotation>"#,
        r#"<DatatypeDefinition><Datatype IRI="urn:d"/><DatatypeRestriction><Datatype IRI="urn:e"/>
           <FacetRestriction@ facet="REF"><Literal>1</Literal></FacetRestriction></DatatypeRestriction></DatatypeDefinition>"#,
    ];

    #[test]
    fn repeating_the_root_base_never_changes_an_iri() {
        let mut read_both = 0;
        for base in BASES {
            for reference in REFERENCES {
                for place in PLACES {
                    let root = format!("xml:base=\"{base}\"");
                    let body = format!(
                        r#"<Prefix name="_p" IRI="http://p/"/><Prefix name="é" IRI="http://e/"/>{}"#,
                        place.replace("REF", reference)
                    );
                    let plain = read(&doc(&root, &body.replace('@', "")));
                    let repeated = read(&doc(&root, &body.replace('@', &format!(" {root}"))));
                    read_both += usize::from(plain.is_ok());
                    // Messages differ in the position they give.
                    assert_eq!(plain.ok(), repeated.ok(), "{base:?} {reference:?} {place}");
                }
            }
        }
        assert!(read_both > 700, "only {read_both} documents were read");
    }

    #[test]
    fn references_are_appended_to_any_base() {
        for base in ["http://ex.org/o", "http://ex.org/o/", "http://ex.org/o#"] {
            for reference in ["#A", "u/A", "A", "/A", "../A", "?q", "", "#café:x"] {
                let expected = format!("{base}{reference}");
                let inner = format!(
                    r#"<Declaration xml:base="{base}"><Class IRI="{reference}"/></Declaration>"#
                );
                for root in ["", r#"xml:base="http://other.org/x""#] {
                    assert_eq!(class(&doc(root, &inner)), expected);
                }
                let own = format!(r#"<Declaration><Class IRI="{reference}"/></Declaration>"#);
                assert_eq!(class(&doc(&format!("xml:base=\"{base}\""), &own)), expected);
                let prefix = format!(
                    r#"<Prefix name="p" IRI="{reference}"/><Declaration><Class abbreviatedIRI="p:Z"/></Declaration>"#
                );
                assert_eq!(
                    class(&doc(&format!("xml:base=\"{base}\""), &prefix)),
                    format!("{expected}Z")
                );
            }
        }
    }

    #[test]
    fn a_relative_base_is_resolved_against_its_parent() {
        let nested = |outer: &str, inner: &str| {
            doc(
                r#"xml:base="http://ex.org/a/o""#,
                &format!(
                    r##"<SubClassOf xml:base="{outer}"><Class xml:base="{inner}" IRI="#A"/><Class IRI="urn:B"/></SubClassOf>"##
                ),
            )
        };
        let sub = |xml: &str| {
            read(xml)
                .unwrap()
                .0
                .into_iter()
                .find_map(|a| match a.component {
                    horned_owl::model::Component::SubClassOf(sc) => match sc.sub {
                        horned_owl::model::ClassExpression::Class(c) => Some(c.0.to_string()),
                        _ => None,
                    },
                    _ => None,
                })
                .unwrap()
        };
        // Three levels: the parent is neither the root nor the outermost scope.
        assert_eq!(
            sub(&nested("http://in.org/x/y", "z")),
            "http://in.org/x/z#A"
        );
        assert_eq!(sub(&nested("b/c", "d")), "http://ex.org/a/b/d#A");
        assert_eq!(sub(&nested("b/c", "http://in.org/z")), "http://in.org/z#A");
        let deeper = nested("http://in.org/x/y", "../z").replace(
            "<SubClassOf",
            r#"<SubClassOf xml:base="http://first.org/1/2/3"><ObjectIntersectionOf"#,
        );
        let deeper = deeper.replace(
            r#"<Class IRI="urn:B"/></SubClassOf>"#,
            r#"<Class IRI="urn:C"/></ObjectIntersectionOf><Class IRI="urn:B"/></SubClassOf>"#,
        );
        assert!(normalize(&deeper).unwrap().0.contains("http://in.org/z#A"));
        // Nothing to resolve against: refuse the reference, name the prefix.
        let orphan = doc(
            "",
            r##"<Prefix xml:base="s/" name="gone" IRI="#"/><Declaration><Class KIND/></Declaration>"##,
        );
        assert_eq!(class(&orphan.replace("KIND", r#"IRI="urn:A""#)), "urn:A");
        let e = read(&orphan.replace("KIND", r#"abbreviatedIRI="gone:A""#)).unwrap_err();
        assert!(e.contains("`gone`"), "{e}");
    }

    #[test]
    fn expanding_an_entity_by_hand_changes_nothing() {
        const DTD: &str = r##"<!DOCTYPE Ontology [<!ENTITY a "#A"><!ENTITY a "#second">
            <!ENTITY h "http://ex.org/"><!ENTITY o "&h;o#"><!ENTITY e "é"><!ENTITY c "urn:x:A">
            <!ENTITY f "http://www.w3.org/2001/XMLSchema#">]>"##;
        let expand = |xml: &str| {
            xml.replace("&a;", "#A")
                .replace("&o;", "http://ex.org/o#")
                .replace("&h;", "http://ex.org/")
                .replace("&e;", "é")
                .replace("&c;", "urn:x:A")
                .replace("&f;", "http://www.w3.org/2001/XMLSchema#")
        };
        let subject = r#"<AnnotationProperty IRI="urn:q:p"/><IRI>urn:q:s</IRI>"#;
        for body in [
            // The same entity under two bases, as text and as an attribute.
            &format!(
                r#"<AnnotationAssertion xml:base="http://ex.org/sub">{subject}<IRI>&a;</IRI></AnnotationAssertion>
                   <Declaration><Class IRI="&a;"/></Declaration>"#
            ),
            &format!("<AnnotationAssertion>{subject}<IRI>&a;</IRI></AnnotationAssertion>"),
            &format!(
                r#"<AnnotationAssertion xml:base="&h;s">{subject}<IRI>u&a;B<![CDATA[C]]>D<!-- c -->E</IRI></AnnotationAssertion>"#
            ),
            &format!(
                "<AnnotationAssertion>{subject}<AbbreviatedIRI>&e;:A&e;</AbbreviatedIRI></AnnotationAssertion>"
            ),
            &format!(
                r#"<AnnotationAssertion>{subject}<AbbreviatedIRI>&c;</AbbreviatedIRI></AnnotationAssertion>
                   <Declaration><Class IRI="&c;"/></Declaration>"#
            ),
            &format!(
                r#"<AnnotationAssertion>{subject}<Literal datatypeIRI="&f;string">&o;&amp;a; &lt; &a;</Literal></AnnotationAssertion>"#
            ),
            r#"<Prefix name="n" IRI="&o;"/><Declaration><Class abbreviatedIRI="n:A"/></Declaration>"#,
            r#"<DatatypeDefinition><Datatype IRI="urn:d"/><DatatypeRestriction><Datatype IRI="&f;integer"/>
               <FacetRestriction facet="&f;minInclusive"><Literal>1</Literal></FacetRestriction></DatatypeRestriction></DatatypeDefinition>"#,
        ] {
            let body = format!(
                r#"<Prefix name="é" IRI="http://e/"/><Prefix name="urn" IRI="http://u/"/>{body}"#
            );
            let xml = doc(r#"xml:base="&h;root""#, &body);
            let by_entity = format!("{DTD}{xml}");
            let expected = read(&expand(&xml));
            assert!(expected.is_ok(), "{expected:?}: {body}");
            assert_eq!(read(&by_entity), expected, "{body}");
            assert!(normalize(&by_entity).unwrap().0.starts_with(DTD));
        }
        // horned-owl would skip a whole element: refuse instead.
        let markup = format!(
            r#"<!DOCTYPE Ontology [<!ENTITY m '<Declaration><Class IRI="A"/></Declaration>'>]>{}"#,
            doc("", "&m;")
        );
        assert!(read(&markup).unwrap_err().contains("from an entity"));
        let namespace = r#"<!DOCTYPE Ontology [<!ENTITY o "http://www.w3.org/2002/07/owl#">]><Ontology xmlns="&o;"/>"#;
        assert!(
            read(namespace)
                .unwrap_err()
                .contains("namespace declaration")
        );
    }

    #[test]
    fn text_is_replaced_as_a_whole() {
        let iri = |text: &str| {
            let xml = doc(
                r#"xml:base="http://ex.org/o""#,
                &format!(
                    r#"<Prefix name="é" IRI="http://e/"/><Prefix name="urn" IRI="http://u/"/>
                    <Annotation xml:base="http://ex.org/s"><AnnotationProperty IRI="urn:p"/>{text}</Annotation>"#
                ),
            );
            read(&xml).map(|(o, _)| {
                o.into_iter()
                    .find_map(|a| match a.component {
                        horned_owl::model::Component::OntologyAnnotation(a) => match a.0.av {
                            horned_owl::model::AnnotationValue::IRI(i) => Some(i.to_string()),
                            _ => None,
                        },
                        _ => None,
                    })
                    .unwrap()
            })
        };
        for text in [
            "#AB",
            "#A<![CDATA[B]]>",
            "<![CDATA[#A]]>B",
            "#A<!-- > </x> -->B",
            "#A<?pi x?>B",
            "\n  #AB\t",
            "&#35;AB",
        ] {
            let found = iri(&format!("<IRI>{text}</IRI>"));
            assert_eq!(found.as_deref(), Ok("http://ex.org/s#AB"), "{text}");
        }
        for text in [
            "é:AB",
            "é:A<![CDATA[B]]>",
            " é<![CDATA[:A]]>B ",
            "é:<!-- c -->AB",
        ] {
            let found = iri(&format!("<AbbreviatedIRI>{text}</AbbreviatedIRI>"));
            assert_eq!(found.as_deref(), Ok("http://e/AB"), "{text}");
        }
        let found = iri("<AbbreviatedIRI>urn:A<![CDATA[B]]></AbbreviatedIRI>");
        assert_eq!(found.as_deref(), Ok("http://u/AB"));
        // The OWL API's form of an IRI equal to the base.
        for text in [
            "<IRI></IRI>",
            "<IRI/>",
            "<IRI > </IRI >",
            "<IRI ></IRI>",
            "<IRI\n/>",
        ] {
            assert_eq!(iri(text).as_deref(), Ok("http://ex.org/s"), "{text}");
        }
        let e = iri("<IRI>#A<Class IRI=\"#B\"/></IRI>").unwrap_err();
        assert!(e.contains("unexpected element inside `IRI`"), "{e}");
    }

    #[test]
    fn empty_iri_element_is_the_base_or_the_ontology() {
        let body = r#"<Prefix name="http" IRI="http://h/"/><Annotation><AnnotationProperty IRI="urn:p"/><IRI></IRI></Annotation>"#;
        let full = |iri: &str| body.replace("<IRI></IRI>", &format!("<IRI>{iri}</IRI>"));
        assert_eq!(
            read(&doc("", body)),
            read(&doc("", &full("http://ex.org/onto")))
        );
        let root = r#"xml:base="http://ex.org/o#""#;
        assert_eq!(
            read(&doc(root, body)),
            read(&doc(root, &full("http://ex.org/o#")))
        );
        let anonymous = format!("<Ontology {NS}>{body}</Ontology>");
        assert!(read(&anonymous).unwrap_err().contains("Empty IRI"));
    }

    #[test]
    fn an_unused_prefix_never_stops_the_load() {
        for namespace in [
            "http://ex.org/onto#x#",
            "http://ex.org/my onto#",
            "http://ex.org/{x}/",
            "http://ex.org/[x]/",
            "http://ex.org/a|b/",
            "http://ex.org/%zz/",
            "http://ex.org:port/",
            "file:C:\\onto#",
            "%zz # {}",
            "",
        ] {
            for name in ["old", "é", "http", "_"] {
                let body = format!(
                    r##"<Prefix name="{name}" IRI="{namespace}"/><Declaration><Class IRI="#A"/></Declaration>"##
                );
                for base in ["http://ex.org/o", "http://ex.org/my onto", "", "u/"] {
                    let xml = doc(&format!("xml:base=\"{base}\""), &body);
                    assert_eq!(class(&xml), format!("{base}#A"), "{name} {namespace}");
                }
                assert_eq!(class(&doc("", &body)), "http://ex.org/onto#A");
            }
        }
        // A namespace with a scheme is used exactly as written.
        let xml = doc(
            r#"xml:base="http://ex.org/o""#,
            r#"<Prefix name="old" IRI="http://ex.org/x y#z#"/><Declaration><Class abbreviatedIRI="old:A"/></Declaration>"#,
        );
        assert_eq!(class(&xml), "http://ex.org/x y#z#A");
    }

    #[test]
    fn non_ascii_text_before_a_colon_does_not_panic() {
        for place in PLACES {
            for reference in ["#café:x", "é:x", "é/猫:x", "猫:", "aé:x"] {
                for base in ["", "xml:base=\"\"", "xml:base=\"u/\"", "xml:base=\"urn:b\""] {
                    for prefix in ["", "<Prefix name=\"é\" IRI=\"http://e/\"/>"] {
                        let body = place.replace('@', "").replace("REF", reference);
                        let _ = read(&doc(base, &format!("{prefix}{body}")));
                        let abbreviated = body.replace(" IRI=\"", " abbreviatedIRI=\"");
                        let _ = read(&doc(base, &format!("{prefix}{abbreviated}")));
                    }
                }
            }
        }
        let fragment = r##"<Declaration><Class IRI="#café:x"/></Declaration>"##;
        for (root, expected) in [
            (r#"xml:base="http://ex.org/o""#, "http://ex.org/o#café:x"),
            ("", "http://ex.org/onto#café:x"),
        ] {
            assert_eq!(class(&doc(root, fragment)), expected);
        }
        let header = format!(
            r##"<Ontology {NS} xml:base="http://ex.org/o" ontologyIRI="#é:o" versionIRI="#é:v"/>"##
        );
        let normalized = normalize(&header).unwrap().0;
        assert!(normalized.contains("ontologyIRI=\"http://ex.org/o#é:o\""));
        assert!(read(&header).is_ok());
        let e = read(&doc(
            r#"xml:base="http://ex.org/o""#,
            r#"<Declaration><Class abbreviatedIRI="é:x"/></Declaration>"#,
        ));
        assert!(e.unwrap_err().contains("undeclared prefix `é`"));
    }

    #[test]
    fn standard_prefixes_need_no_declaration() {
        let body = r#"<SubClassOf><Class abbreviatedIRI="owl:Nothing"/><Class abbreviatedIRI="owl:Thing"/></SubClassOf>
            <Annotation><AnnotationProperty abbreviatedIRI="rdfs:label"/><AbbreviatedIRI>rdf:nil</AbbreviatedIRI></Annotation>
            <Declaration><Datatype abbreviatedIRI="xsd:integer"/></Declaration>"#;
        let declarations = STANDARD_PREFIXES
            .map(|(name, iri)| format!("<Prefix name=\"{name}\" IRI=\"{iri}\"/>"))
            .concat();
        let user = r#"<Prefix name="http" IRI="http://h/"/>"#;
        let (undeclared, mapping) = read(&doc("", &format!("{user}{body}"))).unwrap();
        let (declared, _) = read(&doc("", &format!("{user}{declarations}{body}"))).unwrap();
        assert_eq!(undeclared, declared);
        // The document's prefix map gains nothing.
        assert_eq!(mapping, read(&doc("", user)).unwrap().1);
        assert_eq!(
            mapping.expand_curie_string("A").as_deref(),
            Ok("http://ex.org/ontoA")
        );
        // Also with a qualified root element.
        let qualified = r#"<owl:Ontology xmlns:owl="http://www.w3.org/2002/07/owl#"><owl:Declaration><owl:Class abbreviatedIRI="owl:Thing"/></owl:Declaration></owl:Ontology>"#;
        assert_eq!(class(qualified), "http://www.w3.org/2002/07/owl#Thing");
        // The document's own declaration wins.
        let own = r#"<Prefix name="owl" IRI="http://mine/"/><Declaration><Class abbreviatedIRI="owl:Thing"/></Declaration>"#;
        assert_eq!(class(&doc("", own)), "http://mine/Thing");
    }

    #[test]
    fn made_up_names_never_meet_names_in_the_document() {
        let xml = doc(
            "",
            r#"<Prefix name="é" IRI="http://e/"/><Prefix name="_rustdl0" IRI="http://zero/"/><Prefix name="&#95;rustdl_0" IRI="http://one/"/>
            <SubClassOf><Class abbreviatedIRI="é:A"/><Class abbreviatedIRI="_rustdl0:A"/></SubClassOf>
            <SubClassOf><Class abbreviatedIRI="_rustdl1:A"/><Class abbreviatedIRI="&#95;rustdl_0:A"/></SubClassOf>"#,
        );
        let (ontology, mapping) = read(&xml).unwrap();
        let found = format!("{ontology:?}");
        for iri in ["http://e/A", "http://zero/A", "http://one/A", "_rustdl1:A"] {
            assert!(found.contains(iri), "{iri}: {found}");
        }
        let names: Vec<_> = mapping.mappings().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["é", "_rustdl0", "_rustdl_0"]);
        // A name that is used but not declared counts too.
        let undeclared = doc(
            "",
            r#"<Prefix name="é" IRI="http://e/"/><Declaration><Class abbreviatedIRI="_rustdl0:A"/></Declaration>"#,
        );
        assert_eq!(class(&undeclared), "_rustdl0:A");
        // An alias stays internal even when used ahead of its declaration.
        let early = doc(
            "",
            r#"<Declaration><Class abbreviatedIRI="urn:A"/></Declaration><Prefix name="urn" IRI="http://u/"/><Import>urn:i</Import>"#,
        );
        assert_eq!(class(&early), "urn:A");
    }

    #[test]
    fn full_iris_are_recognised_in_every_place() {
        for name in ["a+b", "a-b", "a.b", "urn"] {
            for place in PLACES {
                if place.contains("facet") {
                    continue;
                }
                let body = place.replace('@', "").replace("REF", &format!("{name}:x"));
                let with = |prefix: &str| {
                    let xml = doc(
                        "",
                        &format!("<Prefix name=\"{prefix}\" IRI=\"http://n/\"/>{body}"),
                    );
                    read(&xml).unwrap().0
                };
                // `r` and `urn:p` keep their meaning under either name.
                assert_eq!(with(name), with("other"), "{name} {place}");
            }
        }
    }

    #[test]
    fn a_joined_iri_is_not_taken_for_a_curie() {
        let xml = doc(
            r#"xml:base="urn:root:""#,
            r##"<Prefix name="tag" IRI="http://n/"/><Declaration xml:base="tag:x,1:"><Class IRI="#A"/></Declaration>"##,
        );
        assert_eq!(class(&xml), "tag:x,1:#A");
    }

    #[test]
    fn facet_and_import_follow_the_base() {
        let facet = PLACES[7].replace("REF", "minInclusive");
        let at = |base: &str| read(&doc("", &facet.replace('@', base)));
        assert!(at("").is_err());
        let root = r#"xml:base="http://www.w3.org/2001/XMLSchema#""#;
        assert!(read(&doc(root, &facet.replace('@', ""))).is_ok());
        let expected = facet
            .replace('@', "")
            .replace("facet=\"", "facet=\"http://www.w3.org/2001/XMLSchema#");
        assert_eq!(
            at(r#" xml:base="http://www.w3.org/2001/XMLSchema#""#),
            read(&doc("", &expected))
        );
        assert_eq!(
            read(&doc(
                "",
                r#"<Import xml:base="http://ex.org/i">/x</Import>"#
            )),
            read(&doc("", "<Import>http://ex.org/i/x</Import>"))
        );
    }

    #[test]
    fn unusual_attribute_spacing() {
        let gap = " ".repeat(400);
        let body = format!(
            r##"<Declaration xml:base{gap}={gap}'http://ex.org/"s"'><Class IRI{gap}={gap}"#A"/></Declaration>"##
        );
        assert_eq!(class(&doc("", &body)), "http://ex.org/\"s\"#A");
    }

    #[test]
    fn foreign_elements_are_left_alone() {
        let body = r#"<x:Prefix xmlns:x="http://x/" name="ex" IRI="http://bad/"/><Prefix name="ex" IRI="http://ex.org/"/>
            <Declaration><Class abbreviatedIRI="ex:A"/></Declaration>"#;
        assert_eq!(class(&doc("", body)), "http://ex.org/A");
        // Not a reference: an undeclared prefix here is no error.
        let note = r#"<x:note xmlns:x="http://x/" abbreviatedIRI="ø:b"/><Declaration><Class IRI="urn:A"/></Declaration>"#;
        assert_eq!(class(&doc("", note)), "urn:A");
    }
}
