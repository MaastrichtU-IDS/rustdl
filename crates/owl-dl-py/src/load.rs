//! Parse OWL ontologies from a file path or bytes, mapping
//! horned-owl parse errors to `ParseError`.

use horned_owl::curie::PrefixMapping;
use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::io::omn::reader::read as read_omn;
use horned_owl::io::owx::reader::read as read_owx;
use horned_owl::io::rdf::reader::{ConcreteRcRDFOntology, read as read_rdf};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use pyo3::PyResult;
use std::io::Cursor;
use std::path::Path;

use crate::errors::ParseError;

/// Detect the parse format from a file path's extension
/// (`.ofn` | `.owx` | `.rdf` | `.owl` | `.omn`).
fn format_from_path(path: &str) -> PyResult<&'static str> {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("ofn") => Ok("ofn"),
        Some("owx") => Ok("owx"),
        Some("rdf" | "owl") => Ok("rdf-xml"),
        Some("omn") => Ok("omn"),
        Some(other) => Err(ParseError::new_err(format!(
            "unknown extension `.{other}` — pass format= explicitly via classify_bytes() or rename file to .ofn / .owx / .rdf / .omn"
        ))),
        None => Err(ParseError::new_err(format!(
            "no extension on `{path}` — pass format= explicitly via classify_bytes()"
        ))),
    }
}

/// Parse an ontology from a file path. Format is auto-detected from
/// the file extension (`.ofn` | `.owx` | `.rdf` | `.owl` | `.omn`).
pub(crate) fn load_path(path: &str) -> PyResult<Loaded> {
    let src = std::fs::read_to_string(path)
        .map_err(|e| ParseError::new_err(format!("read {path}: {e}")))?;
    let format = format_from_path(path)?;
    parse_with_format(&src, format)
}

/// #597: what a query's conversion dropped, plus #543's two universal-role flags
/// (class level, role level) and #589's `data_case_split_risk`, as the Python
/// wrappers warn them, and #692's `nonsimple_out_of_profile`.
pub(crate) type ConversionNotes = (
    std::collections::BTreeMap<String, u64>,
    bool,
    bool,
    bool,
    usize,
);

thread_local! {
    /// #597: the notes of the last noted load on this thread. A Python wrapper
    /// clears it, calls the native query, and takes it, so it never parses the file
    /// a second time. A thread-local, not a return value, so the 26 natives keep
    /// their signatures; the Python call and its native run on one thread.
    static LAST_NOTES: std::cell::RefCell<Option<ConversionNotes>> =
        const { std::cell::RefCell::new(None) };
}

/// #597: record `notes` for the Python wrapper to take.
pub(crate) fn set_notes(notes: ConversionNotes) {
    LAST_NOTES.with(|c| *c.borrow_mut() = Some(notes));
}

/// #597: the notes of `ontology`'s conversion, from the already-parsed ontology
/// (the parse, which dominates, is not repeated). A conversion that fails records
/// nothing; the query itself then fails on the same conversion.
pub(crate) fn note_conversion(ontology: &SetOntology<RcStr>) {
    if let Ok(f) = owl_dl_reasoner::conversion_flags(ontology) {
        set_notes((
            f.dropped.by_kind().clone(),
            f.universal_role_ordinary,
            f.universal_role_ordinary_for_roles,
            f.data_case_split_risk,
            f.nonsimple_out_of_profile,
        ));
    }
}

/// [`load_path`], recording the conversion's notes for the Python wrapper (#597).
pub(crate) fn load_path_noted(path: &str) -> PyResult<Loaded> {
    let ontology = load_path(path)?;
    note_conversion(&ontology);
    Ok(ontology)
}

/// `rustdl._take_conversion_notes()`: the notes the last noted native query on
/// this thread recorded, cleared on read; `None` if there are none (#597).
#[pyo3::pyfunction]
#[pyo3(name = "_take_conversion_notes")]
pub(crate) fn take_conversion_notes() -> Option<ConversionNotes> {
    LAST_NOTES.with(|c| c.borrow_mut().take())
}

/// Like [`load_path`], but also returns the [`PrefixMapping`] the OFN/OWX/OMN
/// reader collected — used to resolve Manchester class-expression strings
/// (e.g. `:A`) against the ontology's own prefixes. The RDF/XML reader does
/// not expose a prefix map, so that path returns `PrefixMapping::default()`.
pub(crate) fn load_path_with_pm(path: &str) -> PyResult<(Loaded, PrefixMapping)> {
    let src = std::fs::read_to_string(path)
        .map_err(|e| ParseError::new_err(format!("read {path}: {e}")))?;
    let format = format_from_path(path)?;
    parse_with_format_pm(&src, format)
}

/// Parse from bytes with an explicit format string.
pub(crate) fn load_bytes(data: &[u8], format: &str) -> PyResult<Loaded> {
    let src = std::str::from_utf8(data)
        .map_err(|e| ParseError::new_err(format!("ontology bytes are not valid UTF-8: {e}")))?;
    parse_with_format(src, format)
}

/// A reader's error, with #698's hint when it is horned-owl's nesting limit.
fn parse_error(format: &str, e: &dyn std::fmt::Display) -> pyo3::PyErr {
    let msg = format!("parse {format}: {e}");
    match owl_dl_core::parse_limits::nesting_limit_hint(&msg) {
        Some(hint) => ParseError::new_err(format!("{msg}\n{hint}")),
        None => ParseError::new_err(msg),
    }
}

fn parse_with_format_pm(src: &str, format: &str) -> PyResult<(Loaded, PrefixMapping)> {
    let ((onto, pm), depth) =
        on_parse_stack(src, |(o, _)| o, || parse_with_format_pm_here(src, format))?;
    Ok((Loaded::new(onto, depth), pm))
}

fn parse_with_format_pm_here(
    src: &str,
    format: &str,
) -> PyResult<(SetOntology<RcStr>, PrefixMapping)> {
    let mut reader = Cursor::new(src);
    let cfg = ParserConfiguration::default();
    let result = match format {
        "ofn" => read_ofn(&mut reader, cfg).map(|(o, pm): (SetOntology<RcStr>, _)| (o, pm)),
        "owx" => read_owx(&mut reader, cfg).map(|(o, pm): (SetOntology<RcStr>, _)| (o, pm)),
        // rdf::reader::read exposes no PrefixMapping; use the default (empty) one.
        "rdf-xml" | "rdf" => read_rdf(&mut reader, cfg.into())
            .map(|(o, _): (ConcreteRcRDFOntology, _)| (o.into(), PrefixMapping::default())),
        "omn" | "manchester" => {
            read_omn(&mut reader, cfg).map(|(o, pm): (SetOntology<RcStr>, _)| (o, pm))
        }
        other => {
            return Err(ParseError::new_err(format!(
                "unknown format `{other}` — expected one of: ofn, owx, rdf-xml, omn"
            )));
        }
    };
    result.map_err(|e| parse_error(format, &e))
}

fn parse_with_format(src: &str, format: &str) -> PyResult<Loaded> {
    let (onto, depth) = on_parse_stack(src, |o| o, || parse_with_format_here(src, format))?;
    Ok(Loaded::new(onto, depth))
}

/// #699: a parsed ontology, dropped on a stack sized for its nesting depth. horned-owl's
/// derived `Drop` recurses once per level, and a native query drops its ontology on the
/// calling Python thread, whose stack may be 1 MiB.
pub(crate) struct Loaded {
    onto: Option<SetOntology<RcStr>>,
    depth: usize,
}

impl Loaded {
    fn new(onto: SetOntology<RcStr>, depth: usize) -> Self {
        Self {
            onto: Some(onto),
            depth,
        }
    }

    /// Runs `f` on a stack sized for this ontology's nesting: for work that copies, renders
    /// or drops its axioms (justifications, repairs, Manchester rendering) on this thread.
    pub(crate) fn on_stack<R>(&self, f: impl FnOnce() -> R) -> R {
        owl_dl_core::nesting::with_stack_for_depth(self.depth, f)
    }
}

impl std::ops::Deref for Loaded {
    type Target = SetOntology<RcStr>;
    fn deref(&self) -> &SetOntology<RcStr> {
        self.onto.as_ref().expect("taken only in `drop`")
    }
}

impl Drop for Loaded {
    fn drop(&mut self) {
        if let Some(onto) = self.onto.take() {
            owl_dl_core::nesting::with_stack_for_depth(self.depth, move || drop(onto));
        }
    }
}

/// #699: run `parse` on a stack sized from the input (see
/// `owl_dl_core::nesting::parse_stack_bytes`), since the horned-owl readers recurse once per
/// nesting level and the calling thread's stack may be small (1 MiB on a Windows main
/// thread). A `SetOntology` is not `Send`, so this grows the stack on the same thread
/// instead of moving to another. A parsed ontology nested deeper than
/// `owl_dl_core::nesting::max_nesting` is refused here with `ParseError`, and dropped on the
/// grown stack, since dropping it recurses as deep as it is nested. Returns the parse and its
/// nesting depth.
fn on_parse_stack<T>(
    src: &str,
    onto: fn(&T) -> &SetOntology<RcStr>,
    parse: impl FnOnce() -> PyResult<T>,
) -> PyResult<(T, usize)> {
    use owl_dl_core::nesting;
    let bytes = nesting::parse_stack_bytes(src.len() as u64);
    nesting::with_stack(bytes, || {
        let parsed = parse()?;
        let (depth, limit) = (
            nesting::nesting_depth(onto(&parsed)),
            nesting::max_nesting(),
        );
        if depth > limit {
            return Err(ParseError::new_err(
                owl_dl_core::convert::ConversionError::TooDeep { depth, limit }.to_string(),
            ));
        }
        Ok((parsed, depth))
    })
}

fn parse_with_format_here(src: &str, format: &str) -> PyResult<SetOntology<RcStr>> {
    let mut reader = Cursor::new(src);
    let cfg = ParserConfiguration::default();
    let result = match format {
        "ofn" => read_ofn(&mut reader, cfg).map(|(o, _): (SetOntology<RcStr>, _)| o),
        "owx" => read_owx(&mut reader, cfg).map(|(o, _): (SetOntology<RcStr>, _)| o),
        // rdf::reader::read returns ConcreteRDFOntology; convert via the
        // From<ConcreteRDFOntology> impl that horned-owl provides for SetOntology.
        "rdf-xml" | "rdf" => {
            read_rdf(&mut reader, cfg.into()).map(|(o, _): (ConcreteRcRDFOntology, _)| o.into())
        }
        "omn" | "manchester" => read_omn(&mut reader, cfg).map(|(o, _): (SetOntology<RcStr>, _)| o),
        other => {
            return Err(ParseError::new_err(format!(
                "unknown format `{other}` — expected one of: ofn, owx, rdf-xml, omn"
            )));
        }
    };
    result.map_err(|e| parse_error(format, &e))
}
