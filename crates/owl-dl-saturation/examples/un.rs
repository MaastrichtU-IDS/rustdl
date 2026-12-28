// un FILE [OUT.json]: saturate with named unions, print counts, write the closure for cnt.py.
// PROTOTYPE, not for merging. `un list LIST`: closures of many small files.
use horned_owl::{
    io::{ParserConfiguration, ofn::reader::read},
    model::RcStr,
    ontology::set::SetOntology,
};
use owl_dl_core::{ClassId, convert::convert_ontology};
use std::io::{BufReader, Write};
fn load(f: &str) -> Option<owl_dl_core::ontology::InternalOntology> {
    let (o, _): (SetOntology<RcStr>, _) = read(
        &mut BufReader::new(std::fs::File::open(f).ok()?),
        ParserConfiguration::default(),
    )
    .ok()?;
    convert_ontology(&o).ok()
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a[1] == "list" {
        for f in std::fs::read_to_string(&a[2]).unwrap().lines() {
            println!("# {f}");
            let Some(src) = load(f) else {
                println!("ERR");
                continue;
            };
            let i = owl_dl_saturation::name_unions(&src);
            let s = owl_dl_saturation::saturate(&i);
            let n = src.vocabulary.num_classes() as u32;
            if s.globally_inconsistent() || s.top_is_unsat() {
                println!("INC");
            }
            if s.inverse_cut() {
                println!("CUT");
            }
            let name = |c: u32| {
                i.vocabulary
                    .class_iri(ClassId::new(c))
                    .rsplit('#')
                    .next()
                    .unwrap()
                    .to_owned()
            };
            for c in 0..n {
                if s.is_unsatisfiable(ClassId::new(c)) {
                    println!("{} BOT", name(c));
                    continue;
                }
                for d in s.subsumers_of(ClassId::new(c)) {
                    if d.index() < n && d.index() != c {
                        println!("{} {}", name(c), name(d.index()));
                    }
                }
            }
        }
        return;
    }
    let src = load(&a[1]).unwrap();
    let named = std::env::var("UNION").is_ok_and(|m| m != "off");
    let i = if named {
        owl_dl_saturation::name_unions(&src)
    } else {
        src.clone()
    };
    let n = src.vocabulary.num_classes() as u32;
    let s = owl_dl_saturation::saturate(&i);
    let iri = |c: u32| i.vocabulary.class_iri(ClassId::new(c));
    if std::env::var("NAMES").is_ok() {
        for c in 0..i.vocabulary.num_classes() as u32 {
            eprintln!("N {c} {}", iri(c));
        }
    }
    let (mut p, mut u) = (0usize, 0);
    let mut out = a
        .get(2)
        .map(|f| std::io::BufWriter::new(std::fs::File::create(f).unwrap()));
    for c in 0..n {
        let k = ClassId::new(c);
        if s.is_unsatisfiable(k) {
            u += 1;
            if let Some(o) = &mut out {
                writeln!(o, "{} BOT", iri(c)).unwrap();
            }
            continue;
        }
        for d in s.subsumers_of(k) {
            if d.index() < n && d.index() != c {
                p += 1;
                if let Some(o) = &mut out {
                    writeln!(o, "{} {}", iri(c), iri(d.index())).unwrap();
                }
            }
        }
    }
    println!(
        "pairs {p} unsat {u} cut {} late {}",
        s.inverse_cut(),
        s.inverse_late()
    );
}
