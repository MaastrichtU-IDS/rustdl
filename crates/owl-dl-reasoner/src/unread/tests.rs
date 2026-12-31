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
        let Ok((onto, _)) =
            read_ofn::<RcStr, SetOntology<RcStr>, _>(&mut reader, ParserConfiguration::default())
        else {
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
                    super::assert_same_diagnostics(&onto, &r.ontology);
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
