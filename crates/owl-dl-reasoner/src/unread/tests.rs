//! Over a pool of files: what is refused, and whether conversion reports the same about the
//! reduced ontology. The rows of the tables are tested in `tests/unread_roles.rs`.

use std::io::BufReader;
use std::time::Instant;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

/// `UNREAD_POOL` is a file with one path of a functional-syntax file per line. Prints
/// `NAME axioms left_out reason scan_ms`, and `DIFFERS` where the diagnostics are not the same.
#[test]
#[ignore = "needs a pool of files"]
fn pool() {
    let list = std::fs::read_to_string(std::env::var_os("UNREAD_POOL").expect("UNREAD_POOL"))
        .expect("the list");
    let mut differ = 0;
    for path in list.split_whitespace() {
        let mut reader = BufReader::new(std::fs::File::open(path).expect("open"));
        let Ok((onto, _)) = read_ofn::<RcStr, _, SetOntology<RcStr>, _>(
            &mut reader,
            ParserConfiguration::default(),
        ) else {
            println!("{path}\tUNPARSED");
            continue;
        };
        let started = Instant::now();
        let reduced = super::reduce(&onto);
        let ms = super::elapsed_ms(started);
        let axioms = onto.iter().count();
        match reduced {
            Err(why) => println!("{path}\t{axioms}\t0\t{why}\t{ms}"),
            Ok(r) => {
                let same = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    super::assert_same_diagnostics(&onto, &r.ontology());
                }))
                .is_ok();
                differ += usize::from(!same);
                let verdict = if same { "same" } else { "DIFFERS" };
                println!("{path}\t{axioms}\t{}\t{verdict}\t{ms}", r.left_out);
            }
        }
    }
    assert_eq!(differ, 0, "diagnostics differ");
}

/// Limits that follow the size of an ontology must not shrink with it.
#[test]
fn limits_follow_the_size_of_the_whole() {
    let sizes = |body: &str| {
        let src = format!("Prefix(:=<http://t/>)\nOntology(<http://t/x>\n{body}\n)\n");
        let (onto, _) = read_ofn::<RcStr, _, SetOntology<RcStr>, _>(
            &mut src.as_bytes(),
            ParserConfiguration::default(),
        )
        .expect("parse");
        let whole = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
        let reduced = super::reduce(&onto).and_then(super::Reduced::convert);
        let rest = reduced.unwrap_or_else(|why| panic!("{why}")).internal;
        [whole, rest].map(|o| {
            (
                owl_dl_saturation::size_for_limits(&o),
                crate::shared_model::size(&o),
            )
        })
    };
    let many = |sup: &dyn Fn(usize) -> String| -> String {
        let axiom = |i| format!("SubClassOf(:A{i} {})", sup(i));
        (0..300).map(axiom).collect::<Vec<_>>().join("\n")
    };
    let some = |r: &str, f: &str| format!("ObjectSomeValuesFrom(:{r} {f})");
    for sup in [
        &(|i| some("r", &format!(":B{i}"))) as &dyn Fn(usize) -> String,
        &|i| {
            some(
                "r",
                &format!(
                    "ObjectIntersectionOf(:B{i} {})",
                    some("s", &format!(":C{i}"))
                ),
            )
        },
    ] {
        let [whole, rest] = sizes(&many(sup));
        assert_eq!(whole, rest);
        assert!(whole.0 >= 900, "{whole:?}");
    }
    for sup in [
        &(|i| format!("ObjectHasValue(:r :a{i})")) as &dyn Fn(usize) -> String,
        &|i| some("r", &format!("ObjectOneOf(:a{i} :b)")),
    ] {
        let [whole, rest] = sizes(&format!("{} ClassAssertion(:A1 :b)", many(sup)));
        assert_eq!(whole.1, rest.1);
        assert!(whole.0 <= rest.0, "{whole:?} {rest:?}");
    }
}

/// Shapes that the functional-syntax reader refuses but another reader or a caller can make: a
/// conjunction of one or of none, and an empty enumeration. The axioms stay.
#[test]
fn malformed_operands_stay() {
    use horned_owl::model::{Build, ClassExpression as CE, MutableOntology, SubClassOf};
    let b: Build<RcStr> = Build::new_rc();
    let c = |n: &str| CE::Class(b.class(format!("http://t/{n}")));
    let left_out = |filler: CE<RcStr>| {
        let mut onto = SetOntology::<RcStr>::new();
        for i in 0..300 {
            let sup = CE::ObjectSomeValuesFrom {
                ope: b.object_property("http://t/r").into(),
                bce: Box::new(filler.clone()),
            };
            onto.insert(SubClassOf::new(sup, c(&format!("A{i}"))));
        }
        super::reduce(&onto).map(|r| r.left_out)
    };
    let few = Err("too few existentials");
    assert_eq!(left_out(c("B")), Ok(300));
    let two = CE::ObjectIntersectionOf(vec![c("B"), c("B")]);
    assert_eq!(left_out(two.clone()), Ok(300));
    assert_eq!(left_out(CE::ObjectIntersectionOf(vec![c("B")])), few);
    assert_eq!(left_out(CE::ObjectIntersectionOf(vec![])), few);
    let nested = CE::ObjectIntersectionOf(vec![]);
    assert_eq!(left_out(CE::ObjectIntersectionOf(vec![two, nested])), few);
    let refused = Err("a class axiom names an individual");
    assert_eq!(left_out(CE::ObjectOneOf(vec![])), refused);
}
