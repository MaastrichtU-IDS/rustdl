//! Deeply nested class expressions and data ranges (#699).
//!
//! The horned-owl readers, rustdl's conversion and its later passes all recurse once per
//! nesting level of a class expression. On a small stack a deep enough expression overflowed
//! one of them, which aborts the process (`fatal runtime error: stack overflow`, exit 134); a
//! Windows main thread (1 MiB) overflowed at about 500 levels, an 8 MiB one at about 4,500.
//!
//! Three pieces make every depth up to [`max_nesting`] answer and every deeper one a clean
//! error, on any caller stack:
//!
//! - [`nesting_depth`] measures an ontology without recursing, so it cannot overflow, and
//!   [`crate::convert::convert_ontology`] refuses an ontology deeper than [`max_nesting`]
//!   with [`crate::convert::ConversionError::TooDeep`];
//! - [`with_stack_for_depth`] runs conversion on a stack sized for the measured depth, which
//!   covers the recursive derived impls of horned-owl's types (`Ord`, `Clone`, `Drop`) that
//!   conversion uses;
//! - [`deep`] wraps each recursive pass over a concept, so it moves to a fresh heap-allocated
//!   stack segment when the current one runs low.
//!
//! The readers run before any of this. The CLI and the Python bindings parse on a stack
//! sized from the input; a library caller parses on its own stack.

use horned_owl::model::{Atom, ClassExpression as CE, Component as C, DataRange as DR, ForIRI};
use horned_owl::ontology::set::SetOntology;

/// The deepest nesting conversion accepts by default, counted as in [`component_depth`]:
/// `ObjectSomeValuesFrom(:r ... ObjectSomeValuesFrom(:r :B))` with 30,000 restrictions is
/// 30,000 deep. The deepest expression in the ORE 2015 corpus is 206. 30,000 is just below
/// where the CLI overflowed before #699 (on an 8 MiB stack, after #706: a mixed `¬∀¬`/`⊔`/`⊓`
/// chain at 32,000 levels, an `∃` chain at 34,000), so the limit refuses nothing that used
/// to answer.
pub const DEFAULT_MAX_NESTING: usize = 30_000;

/// The deepest nesting conversion accepts: `RUSTDL_MAX_NESTING` if it is set to a number,
/// otherwise [`DEFAULT_MAX_NESTING`].
#[must_use]
pub fn max_nesting() -> usize {
    std::env::var("RUSTDL_MAX_NESTING")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(DEFAULT_MAX_NESTING)
}

/// The deepest nesting of class-expression and data-range constructors in `onto`
/// (see [`component_depth`]).
#[must_use]
pub fn nesting_depth<A: ForIRI>(onto: &SetOntology<A>) -> usize {
    onto.iter()
        .map(|ac| component_depth(&ac.component))
        .max()
        .unwrap_or(0)
}

/// A node of the walk in [`component_depth`].
enum Node<'a, A> {
    Ce(&'a CE<A>),
    Dr(&'a DR<A>),
}

/// The deepest nesting of class-expression and data-range constructors in `c`: the most
/// constructors on one path from an operand of the axiom down to a leaf. A named class or a
/// datatype is 0 deep, `ObjectSomeValuesFrom(:r :B)` and `DataComplementOf(xsd:int)` are 1
/// deep, and each enclosing constructor adds one. Computed with an explicit stack, so any
/// depth is measured without recursing.
#[must_use]
pub fn component_depth<A: ForIRI>(c: &C<A>) -> usize {
    let mut todo: Vec<(Node<'_, A>, usize)> = Vec::new();
    let ce = |x| (Node::Ce(x), 0);
    let dr = |x| (Node::Dr(x), 0);
    match c {
        C::SubClassOf(ax) => todo.extend([ce(&ax.sub), ce(&ax.sup)]),
        C::EquivalentClasses(ax) => todo.extend(ax.0.iter().map(ce)),
        C::DisjointClasses(ax) => todo.extend(ax.0.iter().map(ce)),
        C::DisjointUnion(ax) => todo.extend(ax.1.iter().map(ce)),
        C::ObjectPropertyDomain(ax) => todo.push(ce(&ax.ce)),
        C::ObjectPropertyRange(ax) => todo.push(ce(&ax.ce)),
        C::DataPropertyDomain(ax) => todo.push(ce(&ax.ce)),
        C::DataPropertyRange(ax) => todo.push(dr(&ax.dr)),
        C::DatatypeDefinition(ax) => todo.push(dr(&ax.range)),
        C::HasKey(ax) => todo.push(ce(&ax.ce)),
        C::ClassAssertion(ax) => todo.push(ce(&ax.ce)),
        C::Rule(ax) => {
            for atom in ax.head.iter().chain(&ax.body) {
                match atom {
                    Atom::ClassAtom { pred, .. } => todo.push(ce(pred)),
                    Atom::DataRangeAtom { pred, .. } => todo.push(dr(pred)),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    deepest_from(todo)
}

/// The nesting of `ce` alone, counted as in [`component_depth`].
#[must_use]
pub fn class_expression_depth<A: ForIRI>(ce: &CE<A>) -> usize {
    deepest_from(vec![(Node::Ce(ce), 0)])
}

/// The walk of [`component_depth`] from the given roots.
fn deepest_from<A: ForIRI>(mut todo: Vec<(Node<'_, A>, usize)>) -> usize {
    let mut deepest = 0;
    // `above` counts the constructors above the node.
    while let Some((node, above)) = todo.pop() {
        let here = above + 1;
        match node {
            Node::Ce(CE::Class(_)) | Node::Dr(DR::Datatype(_)) => continue,
            Node::Ce(x) => match x {
                CE::ObjectIntersectionOf(xs) | CE::ObjectUnionOf(xs) => {
                    todo.extend(xs.iter().map(|x| (Node::Ce(x), here)));
                }
                CE::ObjectComplementOf(x)
                | CE::ObjectSomeValuesFrom { bce: x, .. }
                | CE::ObjectAllValuesFrom { bce: x, .. }
                | CE::ObjectMinCardinality { bce: x, .. }
                | CE::ObjectMaxCardinality { bce: x, .. }
                | CE::ObjectExactCardinality { bce: x, .. } => todo.push((Node::Ce(x), here)),
                CE::DataSomeValuesFrom { dr, .. }
                | CE::DataAllValuesFrom { dr, .. }
                | CE::DataMinCardinality { dr, .. }
                | CE::DataMaxCardinality { dr, .. }
                | CE::DataExactCardinality { dr, .. } => todo.push((Node::Dr(dr), here)),
                _ => {}
            },
            Node::Dr(x) => match x {
                DR::DataIntersectionOf(xs) | DR::DataUnionOf(xs) => {
                    todo.extend(xs.iter().map(|x| (Node::Dr(x), here)));
                }
                DR::DataComplementOf(x) => todo.push((Node::Dr(x), here)),
                _ => {}
            },
        }
        deepest = deepest.max(here);
    }
    deepest
}

/// [`deep`] moves to a new segment when less than this much stack remains. Larger than any
/// one level of the passes it wraps, in a debug build too.
const RED_ZONE: usize = 512 * 1024;
/// The size of each new segment [`deep`] allocates.
const SEGMENT: usize = 8 * 1024 * 1024;
/// Stack per nesting level that [`with_stack_for_depth`] provides.
const STACK_PER_LEVEL: usize = 8 * 1024;

/// Runs `f`, first moving to a new heap-allocated stack segment if less than 512 KiB of the
/// current stack remains (`stacker::maybe_grow`). Each recursive pass over a concept calls
/// its recursion through this, so the recursion's depth is bounded by memory, not by the
/// caller's stack. When the stack is not low it costs one comparison of the stack pointer.
#[inline]
pub fn deep<R>(f: impl FnOnce() -> R) -> R {
    stacker::maybe_grow(RED_ZONE, SEGMENT, f)
}

/// Runs `f` with at least 8 KiB of stack per level of `depth` (plus 512 KiB), on a new
/// stack if the current one has less. For code that recurses through types it cannot wrap
/// in [`deep`], such as horned-owl's derived `Ord`, `Clone` and `Drop`.
pub fn with_stack_for_depth<R>(depth: usize, f: impl FnOnce() -> R) -> R {
    with_stack(
        depth
            .saturating_mul(STACK_PER_LEVEL)
            .saturating_add(RED_ZONE),
        f,
    )
}

/// Runs `f` with at least `bytes` of stack: on the current stack if that much remains,
/// otherwise on a new heap-allocated one (`stacker::grow`).
///
/// If the new stack cannot be mapped (`stacker` panics before running `f`, e.g. under an
/// address-space limit such as `ulimit -v`; the panic message still reaches stderr), it retries with half the size,
/// down to [`MIN_GROWN_STACK`], and then runs `f` on the current stack. `f` then has less stack
/// than asked for, and on input deep enough to need it overflows; the only alternative was a
/// panic on every input, however shallow. A panic inside `f` itself propagates unchanged.
pub fn with_stack<R>(bytes: usize, f: impl FnOnce() -> R) -> R {
    if matches!(stacker::remaining_stack(), Some(left) if left >= bytes) {
        return f();
    }
    let mut f = Some(f);
    let mut size = bytes;
    loop {
        let grown = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            stacker::grow(size, || (f.take().expect("`f` runs once"))())
        }));
        match grown {
            Ok(r) => return r,
            // `f` ran and panicked: not an allocation failure.
            Err(payload) if f.is_none() => std::panic::resume_unwind(payload),
            Err(_) if size / 2 >= MIN_GROWN_STACK => size /= 2,
            Err(_) => return (f.take().expect("`f` has not run"))(),
        }
    }
}

/// The smallest stack [`with_stack`] falls back to before it uses the current one.
pub const MIN_GROWN_STACK: usize = 1 << 20;

/// The smallest stack [`parse_stack_bytes`] gives.
pub const MIN_PARSE_STACK: usize = 64 << 20;
/// The largest stack [`parse_stack_bytes`] gives.
pub const MAX_PARSE_STACK: usize = 1 << 30;
/// Stack bytes per input byte in [`parse_stack_bytes`]. Measured in release: the OWL/XML
/// reader needs about 1 KB of stack per nesting level, against about 80 bytes of input per
/// level, and flat RDF/XML about 1.6 KB against about 140 bytes, a ratio of 11–13; 64 leaves
/// five times that. A debug build's frames are about seven times larger (its OWL/XML reader
/// overflowed 64 MiB at 10,000 levels), hence 256 there.
const PARSE_STACK_PER_INPUT_BYTE: usize = if cfg!(debug_assertions) { 256 } else { 64 };

/// The stack to parse an input of `input_bytes` on, so that the horned-owl readers (which
/// recurse once per nesting level and cannot be bounded beforehand) do not overflow:
/// `clamp(64 MiB, 64 × input_bytes, 1 GiB)` (256 × in a debug build). Used by the CLI (a thread of this size) and
/// the Python bindings ([`with_stack`]). The stack is reserved, not committed. An input over
/// 16 MB that is one single deep expression can still overflow at the 1 GiB cap.
#[must_use]
pub fn parse_stack_bytes(input_bytes: u64) -> usize {
    usize::try_from(input_bytes)
        .unwrap_or(usize::MAX)
        .saturating_mul(PARSE_STACK_PER_INPUT_BYTE)
        .clamp(MIN_PARSE_STACK, MAX_PARSE_STACK)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;

    fn depth_of(body: &str) -> usize {
        let src = format!(
            "Prefix(:=<http://x/>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
             Ontology(<http://x/o>\n{body}\n)"
        );
        let (o, _): (SetOntology<RcStr>, _) =
            read(&mut src.as_bytes(), ParserConfiguration::default()).unwrap();
        nesting_depth(&o)
    }

    #[test]
    fn depth_counts_constructors_on_the_deepest_path() {
        assert_eq!(depth_of("SubClassOf(:A :B)"), 0);
        assert_eq!(depth_of("SubClassOf(:A ObjectSomeValuesFrom(:r :B))"), 1);
        assert_eq!(
            depth_of(
                "SubClassOf(ObjectIntersectionOf(:A ObjectComplementOf(ObjectAllValuesFrom(:r :B))) :C)"
            ),
            3
        );
        assert_eq!(
            depth_of(
                "SubClassOf(:A DataSomeValuesFrom(:d DataComplementOf(DataComplementOf(xsd:int))))"
            ),
            3
        );
        assert_eq!(
            depth_of("DataPropertyRange(:d DataUnionOf(xsd:int DataComplementOf(xsd:int)))"),
            2
        );
        assert_eq!(depth_of("ClassAssertion(ObjectOneOf(:a) :a)"), 1);
        assert_eq!(
            depth_of("DisjointUnion(:U :A ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:r :B)))"),
            2
        );
    }

    #[test]
    fn a_deep_class_expression_is_measured_without_recursing() {
        let n = 50_000;
        // A 1 MiB thread: a recursive measure would overflow it many times over. The
        // expression is built in the thread, since `RcStr` is not `Send`.
        let got = std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(move || {
                let b = horned_owl::model::Build::<RcStr>::new_rc();
                let r = b.object_property("http://x/r");
                let mut ce: CE<RcStr> = CE::Class(b.class("http://x/B"));
                for _ in 0..n {
                    ce = CE::ObjectSomeValuesFrom {
                        ope: r.clone().into(),
                        bce: Box::new(ce),
                    };
                }
                let ax = C::ClassAssertion(horned_owl::model::ClassAssertion {
                    ce,
                    i: b.named_individual("http://x/a").into(),
                });
                let d = component_depth(&ax);
                // Dropping a deep box chain recurses; give it room.
                with_stack_for_depth(n, move || drop(ax));
                d
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(got, n);
    }

    fn down(n: usize) -> usize {
        if n == 0 { 0 } else { deep(|| down(n - 1)) + 1 }
    }

    #[test]
    fn deep_recursion_runs_on_a_small_stack() {
        let got = std::thread::Builder::new()
            .stack_size(256 << 10)
            .spawn(|| down(200_000))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(got, 200_000);
    }

    /// F4 of #707's review: a stack that cannot be mapped (2^62 bytes is past any address
    /// space) falls back to a smaller one instead of panicking; a panic inside `f` is `f`'s.
    #[cfg(unix)]
    #[test]
    fn an_unmappable_stack_falls_back() {
        let got = std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(|| with_stack(1 << 62, || down(20_000)))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(got, 20_000);
        let inner = std::panic::catch_unwind(|| with_stack(1 << 62, || panic!("from f")));
        let msg = inner.unwrap_err().downcast::<&str>().unwrap();
        assert_eq!(*msg, "from f");
    }
}
