//! #698: what a caller can do when a horned-owl reader refuses deep nesting.
//!
//! horned-owl 7's OFN and Manchester readers reject a class expression, data range or
//! annotation nested more than 128 levels deep (`MAX_NESTING`, a constant rustdl cannot
//! change). The OWL/XML and RDF/XML readers have no such limit; rustdl's own limit applies
//! to them instead (#699, [`crate::nesting::max_nesting`]: 30,000 levels by default,
//! `RUSTDL_MAX_NESTING` changes it), with a clean error beyond it.

/// The text horned-owl puts in its error for nesting deeper than its limit.
const TOO_DEEP: &str = "nested more than";

/// The hint for [`nesting_limit_hint`].
pub const NESTING_LIMIT_HINT: &str = "hint: horned-owl's OFN and Manchester readers stop at \
128 nesting levels (#698). Its OWL/XML and RDF/XML readers have no such limit, so converting \
the file (e.g. `robot convert --format owx`) lets rustdl read deeper expressions, up to its \
own limit of 30,000 levels (RUSTDL_MAX_NESTING changes it; deeper is refused with a \
\"nested N levels deep\" error).";

/// The hint to append to a parse error, if the error is horned-owl's nesting limit.
#[must_use]
pub fn nesting_limit_hint(parse_error: &str) -> Option<&'static str> {
    parse_error.contains(TOO_DEEP).then_some(NESTING_LIMIT_HINT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_nesting_error_gets_the_hint() {
        assert_eq!(
            nesting_limit_hint("Validity Error: nested more than 128 levels deep (line 1)"),
            Some(NESTING_LIMIT_HINT)
        );
        assert_eq!(nesting_limit_hint("Validity Error: expected `)`"), None);
    }

    /// The hint names rustdl's own default limit (#699); a change to the default must
    /// change the hint too.
    #[test]
    fn the_hint_names_the_default_limit() {
        let d = crate::nesting::DEFAULT_MAX_NESTING;
        let with_comma = format!("{},{:03}", d / 1000, d % 1000);
        assert!(NESTING_LIMIT_HINT.contains(&format!("limit of {with_comma} levels")));
    }
}
