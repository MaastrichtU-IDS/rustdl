//! Whether an XML document is complete. The XML reader below horned-owl checks that end tags
//! match, but takes the end of the file for the end of every element that is still open.
//! A file cut off between two elements then reads as a smaller ontology (#775).

use horned_owl::error::{HornedError, Location};

fn find(src: &[u8], from: usize, end: &[u8]) -> Option<usize> {
    let rest = src.get(from..)?;
    let last = *end.last()?;
    let mut at = 0;
    while let Some(i) = rest[at..].iter().position(|&b| b == last) {
        at += i + 1;
        if rest[..at].ends_with(end) {
            return Some(from + at);
        }
    }
    None
}

/// The position after the start tag whose name begins at `from`. A `>` in a value is no end.
fn start_tag(src: &[u8], from: usize) -> Option<usize> {
    let mut quote = None;
    for (i, &b) in src.iter().enumerate().skip(from) {
        match (quote, b) {
            (None, b'>') => return Some(i + 1),
            (None, b'"' | b'\'') => quote = Some(b),
            (Some(q), b) if q == b => quote = None,
            _ => {}
        }
    }
    None
}

/// As the XML reader does, count the brackets of the declarations in it.
fn doctype(src: &[u8], from: usize) -> Option<usize> {
    let mut open = 0_usize;
    for (i, &b) in src.iter().enumerate().skip(from) {
        match b {
            b'<' => open += 1,
            b'>' if open == 0 => return Some(i + 1),
            b'>' => open -= 1,
            _ => {}
        }
    }
    None
}

/// The depth at the end of the file, or `None` without any element. `src` is a document that the
/// XML reader has accepted, so this only has to find the same tags.
fn open_elements(src: &[u8]) -> Option<usize> {
    let mut depth = None;
    let mut at = 0;
    while let Some(i) = src[at..].iter().position(|&b| b == b'<') {
        let from = at + i + 1;
        let rest = &src[from..];
        let end = if rest.starts_with(b"!--") {
            find(src, from + 3, b"-->")
        } else if rest.starts_with(b"![CDATA[") {
            find(src, from, b"]]>")
        } else if rest.starts_with(b"!") {
            doctype(src, from)
        } else if rest.starts_with(b"?") {
            find(src, from, b"?>")
        } else if rest.starts_with(b"/") {
            depth = Some(depth.unwrap_or(0_usize).saturating_sub(1));
            find(src, from, b">")
        } else {
            let end = start_tag(src, from);
            let empty = end.is_some_and(|end| src[from..end].ends_with(b"/>"));
            depth = Some(depth.unwrap_or(0) + usize::from(!empty));
            end
        };
        let Some(end) = end else { break };
        at = end;
    }
    depth
}

pub(super) fn check(src: &[u8]) -> Result<(), HornedError> {
    let message = match open_elements(src) {
        Some(0) => return Ok(()),
        Some(n) => format!(
            "the file ends before its root element does ({n} element(s) are open): is it cut off?"
        ),
        None => "the file has no root element: is it cut off?".to_owned(),
    };
    // Unlike a validity error, this one does not print the location.
    Err(HornedError::ParserError(message.into(), Location::Unknown))
}
