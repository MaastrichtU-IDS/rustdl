//! Single-client, revision-checked JSONL service. One process owns one session.
use anyhow::{Result, ensure};
use horned_owl::{
    io::{ParserConfiguration, ofn::reader::read},
    model::{Component, RcStr},
    ontology::set::SetOntology,
};
use owl_dl_reasoner::session::{ElSession, Rebuild, Receipt, Update};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

mod snapshot;
use snapshot::Snapshot;

const MAX_LINE: u64 = 256 << 20;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Init {
        functional_syntax: String,
    },
    Apply {
        base_revision: u64,
        additions: String,
        removals: String,
    },
    Replace {
        base_revision: u64,
        functional_syntax: String,
    },
    Classify {
        base_revision: Option<u64>,
    },
    Stats {},
}

fn parse(text: &str) -> Result<SetOntology<RcStr>> {
    let (source, _): (SetOntology<RcStr>, _) =
        read(&mut text.as_bytes(), ParserConfiguration::default())
            .map_err(|e| anyhow::anyhow!("invalid functional syntax: {e}"))?;
    ensure!(
        !source
            .iter()
            .any(|a| matches!(a.component, Component::Import(_))),
        "supply a flattened ontology without imports"
    );
    Ok(source)
}

fn reason_name(reason: Rebuild) -> &'static str {
    match reason {
        Rebuild::Removal => "Removal",
        Rebuild::NoCleanBase => "NoCleanBase",
        Rebuild::Fragment => "Fragment",
        Rebuild::Conversion => "Conversion",
        Rebuild::EntityType => "EntityType",
        Rebuild::Unsupported => "Unsupported",
        Rebuild::Global => "Global",
        Rebuild::LargeModule => "LargeModule",
        Rebuild::Module => "Module",
        _ => "Other",
    }
}

fn receipt(r: &Receipt) -> Value {
    let route = match r.update {
        Update::Local { subjects, axioms } => {
            json!({"kind":"local","subjects":subjects,"axioms":axioms})
        }
        Update::Fresh(reason) => json!({"kind":"fresh","reason":reason_name(reason)}),
        _ => json!({"kind":"other"}),
    };
    json!({
        "base_revision":r.base_revision, "revision":r.revision, "update":route,
        "reused":r.reused,"reclassified":r.reclassified,"changed":r.changed,
        "added":r.added,"retired":r.retired,"batch_conversion":r.batch_conversion,
        "compacted":r.compacted,"elapsed_ms":r.elapsed.as_secs_f64()*1000.0
    })
}

struct Service {
    reuse: bool,
    state: Option<ElSession>,
    previous: Option<Snapshot>,
}

impl Service {
    fn new(reuse: bool) -> Self {
        Self {
            reuse,
            state: None,
            previous: None,
        }
    }

    fn edit(
        session: &mut ElSession,
        request: Request,
        reuse: bool,
        previous: &mut Option<Snapshot>,
    ) -> Result<Option<u64>> {
        let base = match request {
            Request::Apply { base_revision, .. } | Request::Replace { base_revision, .. } => {
                base_revision
            }
            Request::Classify { base_revision } => return Ok(base_revision),
            Request::Init { .. } => anyhow::bail!("already initialized"),
            Request::Stats {} => return Ok(None),
        };
        ensure!(base == session.revision(), "stale base_revision");
        match request {
            Request::Apply {
                additions,
                removals,
                ..
            } => {
                let add = parse(&additions)?;
                let del = parse(&removals)?;
                session.apply(&add, &del)?;
                *previous = None;
            }
            Request::Replace {
                functional_syntax, ..
            } => {
                if reuse {
                    *previous = snapshot::replace(session, previous.as_ref(), functional_syntax)?;
                } else {
                    session.replace(parse(&functional_syntax)?)?;
                }
            }
            _ => unreachable!(),
        }
        Ok(Some(base))
    }

    // Keep parsing and transaction errors separate from output failures. Once a
    // commit succeeds a broken pipe must terminate the service, never emit a
    // second error frame suggesting that the edit rolled back.
    fn transact(&mut self, line: &[u8]) -> Result<(bool, Option<u64>)> {
        let request = serde_json::from_slice(line)?;
        if let Some(session) = &mut self.state {
            let stats = matches!(request, Request::Stats {});
            Ok((
                stats,
                Self::edit(session, request, self.reuse, &mut self.previous)?,
            ))
        } else {
            let Request::Init { functional_syntax } = request else {
                anyhow::bail!("init required");
            };
            let source = parse(&functional_syntax)?;
            let next = if self.reuse {
                Snapshot::scan(functional_syntax)
                    .ok()
                    .filter(|s| s.unique(&source))
            } else {
                None
            };
            self.state = Some(ElSession::new(source)?);
            self.previous = next;
            Ok((false, None))
        }
    }
}

fn respond(
    out: &mut impl Write,
    session: &ElSession,
    stats: bool,
    base: Option<u64>,
) -> Result<()> {
    let mut header = json!({"schema_version":1,"status":"ok","revision":session.revision(),
        "receipt":session.last_receipt().map(receipt)});
    if stats {
        serde_json::to_writer(out, &header)?;
    } else {
        // Stream the large IRI map directly without building a JSON DOM for it.
        let t = session.taxonomy(base);
        header["base_revision"] = json!(t.base_revision);
        header["inconsistent"] = json!(t.inconsistent);
        header["consistency_undetermined"] = json!(t.consistency_undetermined);
        header["completeness_guaranteed"] = json!(t.completeness_guaranteed);
        header["dropped"] = json!(t.dropped);
        #[derive(serde::Serialize)]
        struct Answer<'a> {
            #[serde(flatten)]
            header: Value,
            rows: std::collections::BTreeMap<&'a str, Vec<&'a str>>,
            added: Vec<&'a str>,
            retired: Vec<&'a str>,
            unsatisfiable: Vec<&'a str>,
        }
        serde_json::to_writer(
            out,
            &Answer {
                header,
                rows: t.rows,
                added: t.added,
                retired: t.retired,
                unsatisfiable: t.unsatisfiable,
            },
        )?;
    }
    Ok(())
}

fn oversized(line: &[u8], limit: u64) -> bool {
    line.strip_suffix(b"\n").unwrap_or(line).len() as u64 > limit
}

#[test]
fn payload_limit_excludes_lf() {
    assert!(!oversized(b"abc\n", 3));
    assert!(!oversized(b"abc", 3));
    assert!(oversized(b"abcd", 3));
}

pub(super) fn run(reuse: bool) -> Result<()> {
    let mut input = io::stdin().lock();
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut service = Service::new(reuse);
    loop {
        let mut line = Vec::new();
        let size = input
            .by_ref()
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)?;
        if size == 0 {
            return Ok(());
        }
        let result = if oversized(&line, MAX_LINE) {
            if !line.ends_with(b"\n") {
                input.skip_until(b'\n')?;
            }
            Err(anyhow::anyhow!("request exceeds 256 MiB"))
        } else {
            service.transact(&line)
        };
        match result {
            Ok((stats, base)) => {
                respond(
                    &mut out,
                    service.state.as_ref().expect("initialized"),
                    stats,
                    base,
                )?;
            }
            Err(error) => serde_json::to_writer(
                &mut out,
                &json!({
                    "schema_version":1,"status":"error","revision":service.state.as_ref().map(ElSession::revision),
                    "error":error.to_string()
                }),
            )?,
        }
        writeln!(out)?;
        out.flush()?;
    }
}
