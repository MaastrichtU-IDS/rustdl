//! OWL/XML input shared by `RustDL` and its oracle reader.
//!
//! horned-owl 7 honours only the root `xml:base`, expands full IRIs as CURIEs
//! when a prefix has the name of their scheme, and cannot look up a non-ASCII
//! prefix. [`read_owx`] rewrites the affected references before horned-owl
//! sees them and copies everything else verbatim.
//!
//! horned-owl must not decode anything differently from the parser used here. So
//! every value that is not written literally is written out again with numeric
//! character references only, and a document with a DOCTYPE, or with a
//! reference in a namespace declaration, is first written out as a whole
//! ([`write_out`]). horned-owl never sees a DTD. DTD features that would change
//! the content and that roxmltree does not process are refused, and entities may
//! hold only text ([`check_doctype`]).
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
use roxmltree::{Node, StringStorage};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::ops::Range;

const XML_BASE: (&str, &str) = ("http://www.w3.org/XML/1998/namespace", "base");
const XML: &str = XML_BASE.0;
const OWL: &str = "http://www.w3.org/2002/07/owl#";

/// Prefixes OWL 2 reserves. The OWL API knows them without a declaration.
const STANDARD_PREFIXES: [(&str, &str); 4] = [
    ("owl", OWL),
    ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
    ("rdfs", "http://www.w3.org/2000/01/rdf-schema#"),
    ("xsd", "http://www.w3.org/2001/XMLSchema#"),
];

/// A helper prefix with an empty namespace: what follows it is used exactly as
/// written. No name in a document can contain the colon.
const VERBATIM: &str = ":";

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

/// Whether `value` is a relative path, query or fragment with a colon, such as
/// `a/b:c`. horned-owl takes `a/b` for an undeclared prefix.
fn is_path_with_colon(value: &str) -> bool {
    value
        .split_once(':')
        .is_some_and(|(start, _)| start.contains(['/', '?', '#']))
}

/// horned-owl also accepts elements without any namespace, and skips others.
fn is_owl(node: Node<'_, '_>) -> bool {
    node.tag_name().namespace().is_none_or(|ns| ns == OWL)
}

/// The text of `n`, joined over comments and CDATA sections.
fn element_text<'a>(n: Node<'a, '_>) -> Cow<'a, str> {
    let mut pieces = n
        .children()
        .filter_map(|c| c.text().filter(|_| c.is_text()));
    let first = Cow::Borrowed(pieces.next().unwrap_or_default());
    pieces.fold(first, |text, piece| text + piece)
}

/// Whether the content of `n` is in the source exactly as its text reads:
/// without references, CDATA sections, comments or carriage returns.
fn is_literal(n: Node<'_, '_>) -> bool {
    let Some(child) = n.first_child() else {
        return true;
    };
    child.next_sibling().is_none()
        && matches!(child.text_storage(), Some(StringStorage::Borrowed(text))
            if child.is_text() && text.len() == child.range().len())
}

/// `value` as character data or attribute content. Only numeric references: a
/// DTD can give the named ones another meaning.
fn escape(value: &str, in_attribute: bool) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&#38;"),
            '<' => out.push_str("&#60;"),
            '>' => out.push_str("&#62;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            '\r' => out.push_str("&#13;"),
            // Literal ones would be read as spaces.
            '\n' if in_attribute => out.push_str("&#10;"),
            '\t' if in_attribute => out.push_str("&#9;"),
            c => out.push(c),
        }
    }
    out
}

/// `text` from the first `end` outside quotes, or `None`.
fn from_unquoted<'a>(text: &'a str, end: &[u8]) -> Option<&'a str> {
    let mut quote = None;
    let at = text.bytes().position(|b| match quote {
        Some(q) => {
            if b == q {
                quote = None;
            }
            false
        }
        None if matches!(b, b'"' | b'\'') => {
            quote = Some(b);
            false
        }
        None => end.contains(&b),
    })?;
    Some(&text[at..])
}

/// Skip white space, comments and processing instructions.
fn skip_misc(mut text: &str) -> &str {
    loop {
        text = text.trim_ascii_start();
        // `<!--->` does not end a comment: its end is looked for after `<!--`.
        let (start, end) = if text.starts_with("<!--") {
            (4, "-->")
        } else if text.starts_with("<?") {
            (2, "?>")
        } else {
            return text;
        };
        text = text[start..].split_once(end).map_or("", |(_, rest)| rest);
    }
}

fn refuse<T>(feature: &str) -> Result<T, HornedError> {
    Err(invalid(format!("unsupported DTD feature: {feature}")))
}

/// The most that a document of `len` bytes may grow to: entities and long bases
/// can make the output quadratic in the input.
fn size_limit(len: usize) -> usize {
    // Lower in tests, which then need little text to reach it.
    let least = if cfg!(test) { 1 << 20 } else { 64 << 20 };
    len.saturating_mul(100).max(least)
}

fn check_size(len: usize, limit: usize) -> Result<(), HornedError> {
    if len > limit {
        return Err(invalid(format!(
            "the document expands to more than {limit} bytes"
        )));
    }
    Ok(())
}

/// The length of `text` with its references to the entities in `sizes` expanded.
fn expanded_len(text: &str, sizes: &HashMap<&str, usize>) -> usize {
    text.split('&')
        .skip(1)
        .filter_map(|rest| sizes.get(rest.split_once(';')?.0))
        .fold(text.len(), |sum, size| sum.saturating_add(*size))
}

/// Whether `src` has a DOCTYPE. Refuses the DTD features that roxmltree ignores
/// or processes differently from the XML specification, since a reference
/// would then silently mean another IRI.
fn check_doctype(src: &str) -> Result<bool, HornedError> {
    let prolog = skip_misc(src.trim_start_matches('\u{feff}'));
    let Some(doctype) = prolog.strip_prefix("<!DOCTYPE") else {
        return Ok(false);
    };
    let malformed = || invalid("malformed DOCTYPE");
    let subset = from_unquoted(doctype, b"[>").ok_or_else(malformed)?;
    let Some(mut rest) = subset.strip_prefix('[') else {
        return Ok(true);
    };
    let mut entities = HashMap::new();
    loop {
        rest = skip_misc(rest);
        if rest.starts_with(']') {
            break;
        }
        if rest.starts_with('%') {
            return refuse("parameter entity reference");
        }
        let declaration = rest.strip_prefix("<!").ok_or_else(malformed)?;
        rest = from_unquoted(declaration, b">").ok_or_else(malformed)?;
        check_declaration(
            &declaration[..declaration.len() - rest.len()],
            &mut entities,
        )?;
        rest = &rest[1..];
    }
    let mut sizes = HashMap::new();
    // roxmltree refuses deeper nesting.
    for _ in 0..10 {
        sizes = entities
            .iter()
            .map(|(name, value)| (*name, expanded_len(value.unwrap_or_default(), &sizes)))
            .collect();
    }
    check_size(expanded_len(rest, &sizes), size_limit(src.len()))?;
    Ok(true)
}

/// `entities` collects the first declaration of each entity, `None` if external.
fn check_declaration<'a>(
    declaration: &'a str,
    entities: &mut HashMap<&'a str, Option<&'a str>>,
) -> Result<(), HornedError> {
    if let Some(entity) = declaration.strip_prefix("ENTITY") {
        let entity = entity.trim_ascii_start();
        let (name, value) = entity
            .split_once(|c: char| c.is_ascii_whitespace())
            .unwrap_or((entity, ""));
        // References to the predefined entities never use a declaration.
        if matches!(name, "amp" | "lt" | "gt" | "quot" | "apos") {
            return Ok(());
        }
        // Also a parameter entity, which is never expanded: `% name "…"`.
        if !value.trim_ascii_start().starts_with(['"', '\'']) {
            entities.entry(name).or_insert(None);
            return Ok(());
        }
        // roxmltree finds comments, CDATA sections and tags before it expands
        // character references, so their ends can move.
        if value.contains('<') {
            return refuse("markup in an entity");
        }
        // The first declaration counts, but roxmltree drops external ones.
        if entities.entry(name).or_insert(Some(value)).is_none() {
            return refuse("internal entity declared again after an external one");
        }
        let is_name = |name: &str| {
            name.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | ':'))
                && !name.contains(|c: char| c.is_ascii_whitespace())
        };
        if value
            .split('%')
            .skip(1)
            .any(|s| s.split_once(';').is_some_and(|(name, _)| is_name(name)))
        {
            return refuse("parameter entity reference");
        }
        for reference in value.split("&#").skip(1) {
            let digits = reference.split(';').next().unwrap_or_default();
            let code = match digits.strip_prefix('x') {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => digits.parse(),
            };
            match code {
                // The result is parsed again, as a reference or as markup.
                Ok(0x26 | 0x3c) => {
                    return refuse("character reference to `&` or `<` in an entity declaration");
                }
                // roxmltree makes it a line feed.
                Ok(0x0d) => {
                    return refuse(
                        "character reference to a carriage return in an entity declaration",
                    );
                }
                _ => {}
            }
        }
        return Ok(());
    }
    if let Some(attributes) = declaration.strip_prefix("ATTLIST") {
        let words: Vec<_> = attributes.split_ascii_whitespace().skip(1).collect();
        let harmless =
            |definition: &[&str]| matches!(definition, [_, "CDATA", "#IMPLIED" | "#REQUIRED"]);
        if !words.chunks(3).all(harmless) {
            return refuse("ATTLIST with a default value or a type other than CDATA");
        }
    }
    // roxmltree ends these declarations at the first `>`.
    if declaration.contains('>') {
        return refuse("`>` in a quoted string");
    }
    Ok(())
}

/// Whether a namespace declaration may contain a reference, which horned-owl
/// does not decode. A look-alike in text also counts; that is harmless.
fn has_namespace_reference(src: &str) -> bool {
    // Most documents have no reference at all, and this search is much faster.
    let mut rest = if src.contains('&') { src } else { "" };
    while let Some(at) = rest.find("xmlns") {
        rest = &rest[at + "xmlns".len()..];
        let Some(open) = rest.find(['"', '\'', '<']) else {
            return false;
        };
        let quote = char::from(rest.as_bytes()[open]);
        rest = &rest[open + 1..];
        let end = rest.find([quote, '<']).unwrap_or(rest.len());
        if quote != '<' && rest[..end].contains('&') {
            return true;
        }
    }
    false
}

/// Write the document out from its tree, without a DOCTYPE, comments or CDATA
/// sections, with only numeric character references and with every namespace
/// declared once, on the root.
fn write_out(root: Node<'_, '_>, limit: usize) -> Result<String, HornedError> {
    fn number<'a>(namespaces: &mut Vec<&'a str>, seen: &mut HashSet<&'a str>, ns: &'a str) {
        if ns != XML && seen.insert(ns) {
            namespaces.push(ns);
        }
    }
    let (mut namespaces, mut seen) = (Vec::new(), HashSet::new());
    for node in root.descendants().filter(Node::is_element) {
        if !is_owl(node)
            && let Some(ns) = node.tag_name().namespace()
        {
            number(&mut namespaces, &mut seen, ns);
        }
        for ns in node.attributes().filter_map(|a| a.namespace()) {
            number(&mut namespaces, &mut seen, ns);
        }
    }
    let prefixes: HashMap<_, _> = namespaces
        .iter()
        .enumerate()
        .map(|(i, ns)| (*ns, format!("n{i}:")))
        .collect();
    let prefix = |ns: Option<&str>| match ns {
        Some(XML) => "xml:",
        Some(ns) => prefixes.get(ns).map_or("", String::as_str),
        None => "",
    };
    let tag = |node: Node<'_, '_>| {
        let ns = node.tag_name().namespace().filter(|_| !is_owl(node));
        format!("{}{}", prefix(ns), node.tag_name().name())
    };
    let mut out = String::new();
    let mut node = root;
    // Without recursion: nesting can be deep.
    loop {
        check_size(out.len(), limit)?;
        if node.is_element() {
            out.push('<');
            out.push_str(&tag(node));
            if node == root {
                let _ = write!(out, " xmlns=\"{OWL}\"");
                for (i, ns) in namespaces.iter().enumerate() {
                    let _ = write!(out, " xmlns:n{i}=\"{}\"", escape(ns, true));
                }
            }
            for a in node.attributes() {
                let (prefix, value) = (prefix(a.namespace()), escape(a.value(), true));
                let _ = write!(out, " {prefix}{}=\"{value}\"", a.name());
            }
            out.push('>');
        } else if node.is_text() {
            out.push_str(&escape(node.text().unwrap_or_default(), false));
        }
        if let Some(child) = node.first_child() {
            node = child;
            continue;
        }
        loop {
            if node.is_element() {
                let _ = write!(out, "</{}>", tag(node));
            }
            if node == root {
                return Ok(out);
            }
            if let Some(next) = node.next_sibling() {
                node = next;
                break;
            }
            let Some(parent) = node.parent() else {
                return Ok(out);
            };
            node = parent;
        }
    }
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

/// Prefix names that this module makes up. A leading underscore cannot start a
/// scheme or an OWL prefix, but the reader accepts it.
const ALIAS: &str = "_rustdl";

#[derive(Default)]
struct PrefixNames<'a> {
    declared: HashSet<&'a str>,
    /// Declared names that are also the scheme of a full IRI, which must
    /// not be treated as a CURIE. Includes IRIs that will acquire their
    /// scheme from a base.
    schemes: HashSet<&'a str>,
    /// Names that look made up here, declared or not.
    reserved: HashSet<String>,
}

impl<'a> PrefixNames<'a> {
    fn new(root: Node<'a, '_>) -> Self {
        let mut names = Self {
            declared: root
                .children()
                .filter(|n| n.has_tag_name("Prefix") && is_owl(*n))
                .filter_map(|n| n.attribute("name"))
                .collect(),
            ..Self::default()
        };
        for n in root.descendants().filter(Node::is_element) {
            if n.has_tag_name("Prefix") {
                continue;
            }
            for attr in n.attributes() {
                // horned-owl compares `facet` as it stands, without expansion.
                match attr.name() {
                    "base" | "IRI" | "datatypeIRI" | "ontologyIRI" => names.full(attr.value()),
                    "abbreviatedIRI" => names.reserve(attr.value()),
                    _ => {}
                }
            }
            match n.tag_name().name() {
                "IRI" | "Import" => names.full(element_text(n).trim_ascii()),
                "AbbreviatedIRI" => names.reserve(element_text(n).trim_ascii()),
                _ => {}
            }
        }
        names
    }

    fn full(&mut self, value: &str) {
        if let Some(&name) = scheme(value).and_then(|s| self.declared.get(s)) {
            self.schemes.insert(name);
        }
        self.reserve(value);
    }

    fn reserve(&mut self, value: &str) {
        if value.starts_with(ALIAS)
            && let Some((name, _)) = value.split_once(':')
        {
            self.reserved.insert(name.to_owned());
        }
    }
}

/// Where a full or relative IRI is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    /// The text of `<IRI>`. If empty it is the base itself: that is how the
    /// OWL API writes an IRI equal to the base. horned-owl rejects it.
    IriElement,
    /// horned-owl appends a fragment here to the default namespace, not to the
    /// ontology IRI, if there is no base.
    Datatype,
    /// horned-owl compares this as it stands, without applying a base.
    Facet,
    /// An attribute of the root, which precedes every prefix.
    Root,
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
    limit: usize,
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
        check_size(self.text.len(), self.limit)
    }
}

struct Normalizer<'s> {
    root_base: Option<&'s str>,
    ontology_iri: Option<&'s str>,
    /// The default namespace at this point: at first the ontology IRI.
    default: Option<Cow<'s, str>>,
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
    fn new(root: Node<'s, '_>) -> (Self, Aliases) {
        let names = PrefixNames::new(root);
        let mut originals = Aliases::new();
        let mut next = 0_usize;
        let mut alias = |original: Option<&str>| {
            // Skips each name in the document at most once.
            let alias = loop {
                let candidate = format!("{ALIAS}{next}");
                next += 1;
                if !names.declared.contains(candidate.as_str())
                    && !names.reserved.contains(&candidate)
                {
                    break candidate;
                }
            };
            originals.insert(alias.clone(), original.map(str::to_owned));
            alias
        };
        let mut replaced: Vec<_> = names
            .declared
            .iter()
            .copied()
            .filter(|name| !name.is_ascii() || names.schemes.contains(name))
            .collect();
        replaced.sort_unstable();
        let aliases = replaced
            .into_iter()
            .map(|name| (name, alias(Some(name))))
            .collect();
        let standard = STANDARD_PREFIXES
            .into_iter()
            .filter(|(name, _)| !names.declared.contains(name))
            .chain([(VERBATIM, "")])
            .map(|(name, namespace)| (name, (alias(None), namespace)))
            .collect();
        let normalizer = Self {
            root_base: root.attribute(XML_BASE),
            ontology_iri: root.attribute("ontologyIRI"),
            default: root.attribute("ontologyIRI").map(Cow::Borrowed),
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
        &mut self,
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
        let fragment = value.starts_with('#') && self.ontology_iri.is_some();
        let path = is_path_with_colon(value);
        let has_base = !matches!(base, Base::None);
        let base = match base {
            Base::Iri(base) if safe && self.root_base == Some(base) => {
                return Ok(Cow::Borrowed(value));
            }
            Base::Iri(base) => Some(base),
            Base::None if fragment && safe && field != Field::Datatype => {
                return Ok(Cow::Borrowed(value));
            }
            Base::None if fragment || empty => self.ontology_iri,
            Base::None if path => self.default.as_deref(),
            Base::None => None,
            Base::Unresolved => {
                return Err(invalid("cannot resolve a relative xml:base"));
            }
        };
        let joined = base.map(|base| format!("{base}{value}"));
        match joined {
            Some(joined) if has_base && scheme(&joined).is_some() => Ok(Cow::Owned(joined)),
            joined if path && !matches!(field, Field::Facet | Field::Root) => {
                let (alias, _) = &self.standard[VERBATIM];
                self.standard_used.insert(VERBATIM);
                let iri = joined.as_deref().unwrap_or(value);
                Ok(Cow::Owned(format!("{alias}:{iri}")))
            }
            Some(joined) if scheme(&joined).is_some() => Ok(Cow::Owned(joined)),
            _ if splits_safely(value) => Ok(Cow::Borrowed(value)),
            _ => Err(invalid(format!(
                "`{value}` is neither a full IRI nor relative to one"
            ))),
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
        let written = match base {
            _ if scheme(namespace).is_some() => None,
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
        };
        if name.is_empty() {
            self.default = Some(written.clone().map_or(Cow::Borrowed(namespace), Cow::Owned));
        }
        written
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

/// Rewrite the text of `node` if it is an IRI or not written literally. The
/// whole content is replaced, whatever pieces it is made of.
fn normalize_text(
    node: Node<'_, '_>,
    base: Base<'_>,
    names: &mut Normalizer<'_>,
    out: &mut Output<'_>,
) -> Result<(), HornedError> {
    let name = node.tag_name().name();
    let is_iri = is_owl(node) && matches!(name, "IRI" | "Import" | "AbbreviatedIRI");
    if node.first_element_child().is_some() {
        // horned-owl would skip the inner element.
        if is_iri || is_owl(node) && name == "Literal" {
            return Err(invalid(format!("unexpected element inside `{name}`")));
        }
        return Ok(());
    }
    let literal = is_literal(node);
    if !is_iri && literal {
        return Ok(());
    }
    let text = element_text(node);
    let written = match name {
        _ if !is_iri => Cow::Borrowed(text.as_ref()),
        "AbbreviatedIRI" => names.abbreviated(text.trim_ascii())?,
        "IRI" => names.reference(Field::IriElement, text.trim_ascii(), base)?,
        _ => names.reference(Field::Other, text.trim_ascii(), base)?,
    };
    if literal && written == text {
        return Ok(());
    }
    let src = out.src;
    let Range { start, end } = node.range();
    let content = start_tag_end(src, start);
    if src[..content].ends_with("/>") {
        let tag = &src[start + 1..content];
        let tag = &tag[..tag
            .find(|c: char| c == '/' || c.is_ascii_whitespace())
            .unwrap_or(tag.len())];
        let xml = format!(">{}</{tag}>", escape(&written, false));
        return out.replace(content - 2..content, &xml);
    }
    let content = content..start + src[start..end].rfind("</").unwrap_or(end - start);
    out.replace(content, &escape(&written, false))
}

/// Rewrite the attributes of `node`.
fn normalize_attributes<'s>(
    node: Node<'s, '_>,
    base: Base<'_>,
    names: &mut Normalizer<'s>,
    out: &mut Output<'_>,
) -> Result<(), HornedError> {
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
            "ontologyIRI" | "versionIRI" if is_root => names.reference(Field::Root, value, base)?,
            "IRI" => names.reference(Field::Other, value, base)?,
            "datatypeIRI" => names.reference(Field::Datatype, value, base)?,
            "facet" => names.reference(Field::Facet, value, base)?,
            "abbreviatedIRI" => names.abbreviated(value)?,
            _ => Cow::Borrowed(value),
        };
        let literal = matches!(attr.value_storage(), StringStorage::Borrowed(_));
        if !literal || written != value {
            out.replace(attr.range_value(), &escape(&written, true))?;
        }
    }
    Ok(())
}

fn parse(src: &str) -> Result<roxmltree::Document<'_>, HornedError> {
    roxmltree::Document::parse_with_options(
        src,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..roxmltree::ParsingOptions::default()
        },
    )
    .map_err(|e| HornedError::invalid(e.to_string()))
}

fn normalize(src: &str) -> Result<(Cow<'_, str>, Aliases), HornedError> {
    let has_doctype = check_doctype(src)?;
    let limit = size_limit(src.len());
    let doc = parse(src)?;
    if has_doctype || has_namespace_reference(src) {
        let plain = write_out(doc.root_element(), limit)?;
        drop(doc);
        let (xml, aliases) = edit(&plain, &parse(&plain)?, limit)?;
        return Ok((Cow::Owned(xml.into_owned()), aliases));
    }
    edit(src, &doc, limit)
}

/// Rewrite the values that horned-owl would not read as intended. `src` has no
/// DOCTYPE and no reference in a namespace declaration.
fn edit<'s>(
    src: &'s str,
    doc: &roxmltree::Document<'_>,
    limit: usize,
) -> Result<(Cow<'s, str>, Aliases), HornedError> {
    let root = doc.root_element();
    let root_range = root.range();
    let (mut names, mut originals) = Normalizer::new(root);
    let mut out = Output {
        src,
        text: String::new(),
        cursor: 0,
        limit,
    };
    let mut after_root_tag = 0;
    let mut scopes = Scopes::new();
    // Total length of the bases in `scopes`, which grows with depth times length.
    let mut held = 0;
    let len = |base: &Option<String>| base.as_ref().map_or(0, String::len);
    // Visit in source order. End offsets restore the parent scope even for
    // empty elements and siblings. Copy all unrelated XML verbatim.
    for node in root.descendants().filter(Node::is_element) {
        let range = node.range();
        while let Some((_, base)) = scopes.pop_if(|(end, _)| *end <= range.start) {
            held -= len(&base);
        }
        if node != root
            && let Some(value) = node.attribute(XML_BASE)
        {
            let base = inner_base(value, base_in_scope(&scopes, names.root_base));
            held += len(&base);
            check_size(held, limit)?;
            scopes.push((range.end, base));
        }
        let base = base_in_scope(&scopes, names.root_base);
        normalize_attributes(node, base, &mut names, &mut out)?;
        if node == root {
            after_root_tag = out.text.len() + start_tag_end(src, range.start) - out.cursor;
        }
        normalize_text(node, base, &mut names, &mut out)?;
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
        assert!(xml.contains("IRI='https://ex.org/b/?x=1&#38;y=2'"));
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
            // Values with references are written out with numeric ones.
            xml.replacen("../p/", "https://ex.org/x/base../p/", 1)
                .replace("&amp;b=&apos;'", "&#38;b=&#39;'")
                .replace(
                    "IRI='../p/?a=1&#38;b=&#39;'<",
                    "IRI=&#39;../p/?a=1&#38;b=&#39;&#39;<"
                )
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
        }
        // The OWL namespace itself.
        let namespace = r#"<!DOCTYPE Ontology [<!ENTITY o "http://www.w3.org/2002/07/owl#">]><Ontology xmlns="&o;"><Declaration><Class IRI="urn:A"/></Declaration></Ontology>"#;
        assert_eq!(class(namespace), "urn:A");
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
        let e = iri("<Literal>a<Literal>b</Literal></Literal>").unwrap_err();
        assert!(e.contains("unexpected element inside `Literal`"), "{e}");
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

/// What horned-owl is given must leave nothing for it to decode differently.
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod decoding_tests {
    use super::*;
    use proptest::prelude::*;

    const OWL_NS: &str = r#"xmlns="http://www.w3.org/2002/07/owl#""#;

    fn classes(xml: &str) -> Vec<String> {
        let (ontology, _) = read_owx(xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
        let mut found: Vec<_> = ontology
            .into_iter()
            .filter_map(|a| match a.component {
                horned_owl::model::Component::DeclareClass(c) => Some(c.0.0.to_string()),
                _ => None,
            })
            .collect();
        found.sort();
        found
    }

    fn error(xml: &str) -> String {
        read_owx(xml).expect_err(xml).to_string()
    }

    fn declare(dtd: &str, root: &str, iri: &str) -> String {
        format!(
            "{dtd}<Ontology {OWL_NS} {root}><Declaration><Class IRI=\"{iri}\"/></Declaration></Ontology>"
        )
    }

    /// `&#38;` and other numeric references are the only ones left.
    fn assert_plain(xml: &str) {
        assert!(!xml.contains("<!"), "{xml}");
        assert!(
            xml.split('&').skip(1).all(|rest| rest.starts_with('#')),
            "{xml}"
        );
    }

    #[test]
    fn a_dtd_never_changes_the_predefined_references() {
        for dtd in [
            r#"<!DOCTYPE Ontology [<!-- <!ENTITY amp "Z"> -->]>"#,
            r#"<!DOCTYPE Ontology [<!ENTITY amp "&#38;#38;"><!ENTITY x "y">]>"#,
            r#"<!DOCTYPE Ontology [<?p <!ENTITY amp "Z"> ?>]>"#,
        ] {
            let xml = declare(dtd, r#"xml:base="http://e/a/""#, "&amp;:x");
            assert_plain(&normalize(&xml).unwrap().0);
            assert_eq!(classes(&xml), ["http://e/a/&:x"], "{dtd}");
            let xml = declare(dtd, "", "http://e/A&amp;B");
            assert_eq!(classes(&xml), ["http://e/A&B"], "{dtd}");
        }
    }

    #[test]
    fn without_a_dtd_named_references_and_comments_are_written_out_too() {
        let xml = format!(
            r#"<Ontology {OWL_NS}><AnnotationAssertion><AnnotationProperty IRI="http://e/p?a&amp;b"/><IRI>http://e/A<!-- c -->B</IRI><Literal>&lt;<![CDATA[&]]></Literal></AnnotationAssertion></Ontology>"#
        );
        let written = normalize(&xml).unwrap().0;
        assert_plain(&written);
        for part in ["http://e/p?a&#38;b", ">http://e/AB<", ">&#60;&#38;<"] {
            assert!(written.contains(part), "{part}: {written}");
        }
    }

    #[test]
    fn namespaces_are_read_by_their_decoded_value() {
        let body = r#"<p:Prefix name="q" IRI="http://q/"/><p:Declaration><p:Class abbreviatedIRI="q:A"/></p:Declaration>"#;
        for prolog in ["", "<!DOCTYPE Ontology>", "<!-- <!DOCTYPE -->"] {
            for root in [
                r#"xmlns:p="http://www.w3.org/2002/07/owl&#35;""#,
                r"xmlns:p='http://www.w3.org/2002/07/owl&#x23;'",
                r#"a="xmlns" xmlns:p = "&#104;ttp://www.w3.org/2002/07/owl#""#,
            ] {
                let xml = format!("{prolog}<Ontology {OWL_NS} {root}>{body}</Ontology>");
                assert_eq!(classes(&xml), ["http://q/A"], "{xml}");
            }
        }
        // Declared on an inner element only.
        let xml = format!(
            r#"<Ontology {OWL_NS}><p:Declaration xmlns:p="http://www.w3.org/2002/07/owl&#35;"><p:Class IRI="urn:A"/></p:Declaration></Ontology>"#
        );
        assert_eq!(classes(&xml), ["urn:A"]);
        // Other namespaces, on elements and attributes, stay distinct.
        let xml = format!(
            r#"<Ontology {OWL_NS} xmlns:e="http://e/&#35;" e:ontologyIRI="urn:no"><e:Declaration IRI="urn:no"/>
               <Declaration><Class e:IRI="urn:no" IRI="urn:A"/></Declaration></Ontology>"#
        );
        assert_eq!(classes(&xml), ["urn:A"]);
    }

    #[test]
    fn a_doctype_in_a_comment_is_no_doctype() {
        for comment in ["<!-- <!DOCTYPE -->", "<?p <!DOCTYPE x [ ?>"] {
            let xml = declare(comment, r#"xmlns:e="http://e/""#, "urn:A");
            assert!(matches!(normalize(&xml).unwrap().0, Cow::Borrowed(_)));
            assert_eq!(classes(&xml), ["urn:A"]);
        }
        // `<!--->` starts a comment and does not end it, before and in a DTD.
        let hidden = "<!ENTITY x 'A'><!ENTITY a 'http://e/&#38;x;'>";
        for dtd in [
            format!("<!---> c --><!DOCTYPE Ontology [{hidden}]>"),
            format!("<!DOCTYPE Ontology [<!---> c -->{hidden}<!-- c -->]>"),
        ] {
            assert!(error(&declare(&dtd, "", "&a;")).contains("character reference to"));
        }
        // A real one after a byte order mark, XML declaration and comment.
        let dtd = "\u{feff}<?xml version=\"1.0\"?>\n<!-- ' -->\n<!DOCTYPE Ontology SYSTEM \"a>[b\" [<!ENTITY a \"urn:A\">] >";
        let xml = declare(dtd, "", "&a;");
        assert_plain(&normalize(&xml).unwrap().0);
        assert_eq!(classes(&xml), ["urn:A"]);
    }

    #[test]
    fn unsupported_dtd_features_are_named() {
        for (subset, feature) in [
            ("<!ENTITY % p ''> %p;", "parameter entity reference"),
            (
                "<!ENTITY % p 'x'><!ENTITY a '%p;y'>",
                "parameter entity reference",
            ),
            ("<!ATTLIST Class IRI CDATA 'urn:D'>", "ATTLIST"),
            ("<!ATTLIST Class IRI CDATA #FIXED 'urn:D'>", "ATTLIST"),
            (
                "<!ATTLIST Class a CDATA #IMPLIED IRI CDATA 'u>'>",
                "ATTLIST",
            ),
            ("<!ATTLIST Class IRI NMTOKEN #IMPLIED>", "ATTLIST"),
            ("<!ENTITY a 'x&#38;y'>", "character reference to `&` or `<`"),
            (
                "<!ENTITY a 'x&#x003C;y'>",
                "character reference to `&` or `<`",
            ),
            (
                "<!ENTITY a \"'&#35;>&#038;\">",
                "character reference to `&` or `<`",
            ),
            ("<!ENTITY a 'x&#13;y'>", "to a carriage return"),
            (
                "<!ENTITY a '<?p ?&#62;<!-- ?><b/><?p --><?p ?>'>",
                "markup in an entity",
            ),
            (
                "<!ENTITY a '<!-- &#45;&#45;><b/><!&#45;&#45; -->'>",
                "markup in an entity",
            ),
            ("<!ENTITY a \"<![CDATA[&#65;]]>\">", "markup in an entity"),
            ("<!ENTITY a '<b/>'>", "markup in an entity"),
            (
                "<!ENTITY a SYSTEM 'x'><!ENTITY a 'y'>",
                "declared again after an external one",
            ),
            ("<!NOTATION n SYSTEM 'a>b'>", "`>` in a quoted string"),
        ] {
            let xml = declare(&format!("<!DOCTYPE Ontology [{subset}]>"), "", "urn:A");
            let e = error(&xml);
            assert!(
                e.contains("unsupported DTD feature") && e.contains(feature),
                "{subset}: {e}"
            );
        }
        for subset in [
            "<!ELEMENT Class EMPTY><!ATTLIST Class IRI CDATA #IMPLIED a CDATA #REQUIRED>",
            "<!-- %p; <!ATTLIST Class IRI CDATA 'urn:D'> --><?p %p; ?>",
            "<!ENTITY % p '&#38;'><!ENTITY e SYSTEM 'x'><!ENTITY b '&#35;&amp;&lt;'>",
            "<!ENTITY b 'http://e/%20c;d'><!ENTITY c \"]>'\">",
        ] {
            let xml = declare(&format!("<!DOCTYPE Ontology [{subset}]>"), "", "urn:A");
            assert_eq!(classes(&xml), ["urn:A"], "{subset}");
        }
        for dtd in [
            "<!DOCTYPE Ontology [",
            "<!DOCTYPE",
            "<!DOCTYPE Ontology [<!ENTITY a '",
        ] {
            assert!(!error(&declare(dtd, "", "urn:A")).is_empty());
        }
    }

    #[test]
    fn a_datatype_fragment_without_a_base_follows_the_rule() {
        for prefix in ["", r#"<Prefix name="" IRI="http://other/"/>"#] {
            let literal = |iri: &str| {
                read_owx(&format!(
                    r#"<Ontology {OWL_NS} ontologyIRI="http://e/o">{prefix}<AnnotationAssertion><AnnotationProperty IRI="urn:p"/><IRI>urn:s</IRI><Literal datatypeIRI="{iri}">v</Literal></AnnotationAssertion></Ontology>"#
                ))
                .unwrap()
            };
            assert_eq!(literal("#T"), literal("http://e/o#T"), "{prefix}");
        }
    }

    #[test]
    fn a_relative_path_with_a_colon_follows_the_rule() {
        let sub = |root: &str, prefixes: &str, iri: &str| {
            let xml = format!(
                r#"<Ontology {OWL_NS} {root}>{prefixes}<Declaration><Class IRI="{iri}"/></Declaration></Ontology>"#
            );
            classes(&xml).remove(0)
        };
        let default = r#"<Prefix name="" IRI="http://e/"/><Prefix name="http" IRI="urn:h:"/>"#;
        for path in [
            "a/b", "é/b", "a?é", "#a", "/é", "a/b:c", "é/b:c", "é?b:c", "/é:c:d", "#é:c",
        ] {
            // The default namespace, however it is given.
            assert_eq!(sub("", default, path), format!("http://e/{path}"));
            let onto = r#"ontologyIRI="http://o/""#;
            assert_eq!(sub(onto, "", path), format!("http://o/{path}"));
            let expected = if path.starts_with('#') {
                "http://o/"
            } else {
                "http://e/"
            };
            assert_eq!(sub(onto, default, path), format!("{expected}{path}"));
            // Nothing to append to, or something relative.
            assert_eq!(sub("", "", path), path);
            let relative = r#"<Prefix name="" IRI="r/"/>"#;
            assert_eq!(sub("", relative, path), format!("r/{path}"));
            assert_eq!(sub(r#"xml:base="r/""#, default, path), format!("r/{path}"));
        }
        // The version IRI has only the ontology IRI before it.
        for path in ["v/1", "v/1:2", "é/1:2"] {
            let xml = format!(
                r#"<Ontology {OWL_NS} ontologyIRI="http://o/" versionIRI="{path}">{default}</Ontology>"#
            );
            let found = format!("{:?}", read_owx(&xml).unwrap().0);
            assert!(found.contains(&format!("\"http://o/{path}\"")), "{found}");
        }
    }

    #[test]
    fn growth_is_bounded() {
        let many = "x".repeat(2_000);
        let refs = |count| "&b;".repeat(count);
        let literal = |value: &str, count| {
            format!(
                r#"<!DOCTYPE Ontology [<!ENTITY b "&a;"><!ENTITY a "{value}">]><Ontology {OWL_NS}><Annotation><AnnotationProperty IRI="urn:p"/><Literal>{}</Literal></Annotation></Ontology>"#,
                refs(count)
            )
        };
        assert!(read_owx(&literal(&many, 20)).is_ok());
        // Before parsing.
        let xml = literal(&many, 600);
        assert!(check_doctype(&xml).is_err());
        assert!(error(&xml).contains("expands to more than"));
        // Later declarations do not count.
        assert!(check_doctype(&xml.replace("]>", "<!ENTITY a 'x'>]>")).is_err());
        // While writing, not only afterwards.
        let xml = literal("x", 1000);
        assert!(write_out(parse(&xml).unwrap().root_element(), 100).is_err());
        // References make the text longer again when it is written out.
        let xml = literal(&"'".repeat(2_000), 300);
        assert!(check_doctype(&xml).is_ok());
        assert!(error(&xml).contains("expands to more than"));
        // A long inner base, without any entity.
        let long = "x".repeat(20_000);
        let class = r#"<Declaration><Class IRI="A"/></Declaration>"#;
        let xml = format!(
            r#"<Ontology {OWL_NS}><Annotation xml:base="http://{long}"><AnnotationProperty IRI="p"/>{}<Literal/></Annotation></Ontology>"#,
            r#"<Annotation><AnnotationProperty IRI="p"/><Literal/></Annotation>"#.repeat(500)
        );
        assert!(error(&xml).contains("expands to more than"));
        // Bases held for open elements count too, but not those of siblings.
        let base = format!(r#"<Ontology {OWL_NS} xml:base="http://{long}">"#);
        let (open, close) = (r#"<Annotation xml:base="a/">"#, "</Annotation>");
        let nested = |inner: String| format!("{base}{inner}</Ontology>");
        let deep = nested(open.repeat(300) + &close.repeat(300));
        assert!(error(&deep).contains("expands to more than"));
        assert!(normalize(&nested(format!("{open}{close}").repeat(300))).is_ok());
        // Nested entities, within the nesting that roxmltree allows.
        let mut dtd = "<!ENTITY e0 'xxxxxxxxxx'>".to_owned();
        for i in 1..9 {
            let _ = write!(
                dtd,
                "<!ENTITY e{i} '{}'>",
                format!("&e{};", i - 1).repeat(10)
            );
        }
        let xml = format!("<!DOCTYPE Ontology [{dtd}]><Ontology {OWL_NS}>&e8;{class}</Ontology>");
        assert!(check_doctype(&xml).is_err());
    }

    #[test]
    fn made_up_names_stay_short() {
        let count = 200;
        let body = (0..count)
            .map(|i| format!(r#"<Declaration><Class abbreviatedIRI="é:A{i}"/></Declaration>"#))
            .collect::<Vec<_>>()
            .concat();
        let long = "_".repeat(20_000);
        let xml = format!(
            r#"<Ontology {OWL_NS}><Prefix name="é" IRI="http://e/"/><Prefix name="_rustdl{long}" IRI="http://l/"/>
               <Prefix name="_rustdl0" IRI="http://z/"/>{body}</Ontology>"#
        );
        let written = normalize(&xml).unwrap().0;
        assert!(written.contains(r#""_rustdl1:A0""#));
        assert!(written.len() < xml.len() + 20 * count);
        assert_eq!(classes(&xml).len(), count);
    }

    /// Pieces of values, and how to write each of them in the document.
    const PIECES: [&str; 17] = [
        "#",
        "é:",
        "x:",
        "urn:",
        "u/",
        "http://h/",
        "A",
        "&",
        "<",
        "%",
        "猫",
        "'",
        "&a;",
        ">b",
        "-->",
        "?>\"",
        "]]&gt;",
    ];
    /// The first pieces that make a value usable as an IRI and as a CURIE.
    const IRI_STARTS: std::ops::Range<usize> = 0..6;
    const CURIE_STARTS: std::ops::Range<usize> = 1..4;

    /// Pieces, each with a style.
    type Value = Vec<(usize, u8)>;

    #[derive(Debug, Clone)]
    struct Spec {
        /// The OWL elements are written with a prefix.
        qualified: bool,
        namespace_style: u8,
        base: Option<Value>,
        axioms: Vec<(Option<Value>, Value, Value, Value, Value)>,
    }

    fn value(start: std::ops::Range<usize>) -> impl Strategy<Value = Value> {
        let rest = prop::collection::vec((0..PIECES.len(), 0_u8..8), 0..5);
        ((start, 0_u8..8), rest).prop_map(|(first, mut rest)| {
            rest.insert(0, first);
            rest
        })
    }

    fn spec() -> impl Strategy<Value = Spec> {
        let base = || prop::option::of(value(5..6));
        let axiom = (
            base(),
            value(IRI_STARTS),
            value(IRI_STARTS),
            value(CURIE_STARTS),
            value(0..PIECES.len()),
        );
        (
            any::<bool>(),
            0_u8..3,
            base(),
            prop::collection::vec(axiom, 1..4),
        )
            .prop_map(|(qualified, namespace_style, base, axioms)| Spec {
                qualified,
                namespace_style,
                base,
                axioms,
            })
    }

    fn numeric(text: &str) -> String {
        text.chars().fold(String::new(), |mut out, c| {
            let _ = write!(out, "&#x{:X};", u32::from(c));
            out
        })
    }

    /// Named references, as other writers use them.
    fn named(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    }

    impl Spec {
        fn write(&self, plain: bool) -> String {
            let show = |value: &Value, in_text: bool| -> String {
                value
                    .iter()
                    .map(|&(piece, style)| match (style, PIECES[piece]) {
                        (_, text) if plain => escape(text, true),
                        (0, text) => numeric(text),
                        // roxmltree rejects `<` from an entity in an attribute.
                        (_, "<") if !in_text => named("<"),
                        (1, _) => format!("&e{piece};"),
                        (2, _) => format!("&n{piece};"),
                        (6, _) => format!("&c{piece};"),
                        (7, _) => format!("&r{piece};"),
                        (3, text) if in_text => format!("<![CDATA[{text}]]>"),
                        (4, text) if in_text => {
                            format!("{}<!-- <IRI>&e0;</IRI> <![CDATA[ -->", named(text))
                        }
                        (_, text) => named(text),
                    })
                    .collect()
            };
            let base = |value: &Option<Value>| {
                value.as_ref().map_or(String::new(), |v| {
                    format!(" xml:base=\"{}\"", show(v, false))
                })
            };
            let q = if self.qualified { "o:" } else { "" };
            let mut body = String::new();
            for (inner, a, b, curie, text) in &self.axioms {
                let _ = write!(
                    body,
                    "<{q}SubClassOf{}><{q}Class IRI=\"{}\"/><{q}Class abbreviatedIRI='{}'/></{q}SubClassOf>",
                    base(inner),
                    show(a, false),
                    show(curie, false),
                );
                let _ = write!(
                    body,
                    "<{q}AnnotationAssertion{}><{q}AnnotationProperty IRI=\"urn:p\"/><{q}IRI>{}</{q}IRI><{q}Literal datatypeIRI=\"{}\">{}</{q}Literal></{q}AnnotationAssertion>",
                    base(inner),
                    show(b, true),
                    show(a, false),
                    show(text, true),
                );
                let _ = write!(
                    body,
                    "<{q}AnnotationAssertion><{q}AnnotationProperty IRI=\"urn:p\"/><{q}AbbreviatedIRI>{}</{q}AbbreviatedIRI><{q}Literal>{}</{q}Literal></{q}AnnotationAssertion>",
                    show(curie, true),
                    show(text, true),
                );
            }
            let namespace = match self.namespace_style {
                0 if !plain => "&owl;".to_owned(),
                1 if !plain => numeric(OWL),
                _ => OWL.to_owned(),
            };
            let colon = if self.qualified { ":o" } else { "" };
            let mut dtd = String::new();
            if !plain {
                dtd.push_str("<!-- <!DOCTYPE x [ --><!DOCTYPE Ontology [\n<!-- <!ENTITY e1 'no'> <!ENTITY amp 'no'> %no; -->");
                for (i, piece) in PIECES.iter().enumerate() {
                    let text = named(piece).replace('%', "&#37;");
                    // Only named references where numeric ones are refused.
                    let coded: String = piece
                        .chars()
                        .map(|c| match c {
                            '&' | '<' => named(&c.to_string()),
                            c => numeric(&c.to_string()),
                        })
                        .collect();
                    // Everything literal that the declaration allows.
                    let raw = text.replace("&gt;", ">").replace("&apos;", "'");
                    let _ = write!(
                        dtd,
                        "<!ENTITY n{i} '&e{i};'><!ENTITY e{i} \"{text}\"><!ENTITY e{i} 'no'><!ENTITY c{i} '{coded}'><!ENTITY r{i} \"{raw}\">"
                    );
                }
                let _ = write!(dtd, "<!ENTITY owl '{OWL}'>]>");
            }
            format!(
                "{dtd}<{q}Ontology xmlns{colon}=\"{namespace}\"{} ontologyIRI=\"http://o/o\"><{q}Prefix name=\"é\" IRI=\"http://e/\"/><{q}Prefix name=\"x\" IRI=\"#x\"/><{q}Prefix name=\"urn\" IRI=\"http://u/\"/>{body}</{q}Ontology>",
                base(&self.base)
            )
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]
        /// References, entities, CDATA sections, comments and prefixes are
        /// spelling: they never change what is read.
        #[test]
        fn spelling_never_changes_the_ontology(spec in spec()) {
            let (plain, written) = (spec.write(true), spec.write(false));
            assert_plain(&normalize(&written).unwrap().0);
            prop_assert_eq!(read_owx(&plain).unwrap(), read_owx(&written).unwrap(), "{}", written);
        }
    }
}
