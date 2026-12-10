//! Python exception types + mapping from Rust `ReasonError` /
//! horned-owl parse errors into Python exceptions.
//!
//! Hierarchy:
//!
//! ```text
//! Exception
//! └── RustdlError                 (base — catches everything from rustdl)
//!     ├── ParseError              (horned-owl parse failure)
//!     ├── UnsupportedAxiomError   (HasKey, length-3+ chains, data ranges, ...)
//!     └── UnknownClassError       (IRI not in the ontology: class OR individual)
//! ```

use owl_dl_core::ConversionError;
use owl_dl_reasoner::ReasonError;
use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;

create_exception!(
    rustdl,
    RustdlError,
    PyException,
    "Base exception for all rustdl errors."
);
create_exception!(rustdl, ParseError, RustdlError, "OWL parser failure.");
create_exception!(
    rustdl,
    UnsupportedAxiomError,
    RustdlError,
    "Axiom or class expression rustdl can't represent."
);
create_exception!(
    rustdl,
    UnknownClassError,
    RustdlError,
    "Class IRI not declared in the ontology."
);

/// Register all rustdl exception types on the module so Python
/// callers can `except rustdl.RustdlError:` etc.
pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("RustdlError", m.py().get_type::<RustdlError>())?;
    m.add("ParseError", m.py().get_type::<ParseError>())?;
    m.add(
        "UnsupportedAxiomError",
        m.py().get_type::<UnsupportedAxiomError>(),
    )?;
    m.add("UnknownClassError", m.py().get_type::<UnknownClassError>())?;
    Ok(())
}

/// Map a `ReasonError` into the appropriate Python exception.
pub(crate) fn reason_error_to_py(err: ReasonError) -> PyErr {
    match err {
        ReasonError::Conversion(conv) => match conv {
            ConversionError::UnsupportedAxiom { kind } => {
                UnsupportedAxiomError::new_err(format!("unsupported axiom: {kind}"))
            }
            ConversionError::UnsupportedConcept { kind } => {
                UnsupportedAxiomError::new_err(format!("unsupported concept: {kind}"))
            }
            ConversionError::AnonymousIndividual => {
                UnsupportedAxiomError::new_err("anonymous individuals are not supported")
            }
            ConversionError::UnsupportedDataRange => {
                UnsupportedAxiomError::new_err("data ranges and data properties are not supported")
            }
            // #699: the input is the problem, as with the readers' own nesting limit.
            e @ ConversionError::TooDeep { .. } => ParseError::new_err(e.to_string()),
        },
        ReasonError::UnknownClass(iri) => UnknownClassError::new_err(iri),
        // Mapped to the same Python exception deliberately: it is the "an IRI you passed
        // is not in the ontology" case, and adding a new public exception class would be
        // a bigger break for Python consumers than reusing this one. The MESSAGE
        // discriminates, which is the part that was misleading before.
        ReasonError::UnknownIndividual(iri) => {
            UnknownClassError::new_err(format!("individual IRI not in ontology: {iri}"))
        }
        ReasonError::NoVerdict => {
            RustdlError::new_err("internal: tableau returned NoVerdict (please file a bug)")
        }
        ReasonError::RoleChainUnsupported => {
            UnsupportedAxiomError::new_err("role chain longer than length 2 (unsupported)")
        }
        ReasonError::Inconsistent => {
            RustdlError::new_err("ontology is inconsistent; every assertion is trivially entailed")
        }
    }
}
