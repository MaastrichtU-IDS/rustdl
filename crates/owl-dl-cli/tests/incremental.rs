//! Exercise the real pipes, including flushing before the next request.
use horned_owl::{
    io::{
        ParserConfiguration,
        ofn::{reader::read, writer::write},
    },
    model::{MutableOntology, RcStr},
    ontology::{component_mapped::RcComponentMappedOntology, set::SetOntology},
};
use owl_dl_reasoner::session::ElSession;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

type Onto = SetOntology<RcStr>;
struct Client {
    input: Option<ChildStdin>,
    cancel: mpsc::Sender<()>,
    watchdog: Option<std::thread::JoinHandle<bool>>,
    out: BufReader<ChildStdout>,
    revision: u64,
    rows: serde_json::Map<String, Value>,
}

impl Client {
    fn open() -> Self {
        Self::with_reuse(false)
    }

    fn with_reuse(enabled: bool) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
        cmd.args(["incremental", "--jsonl"]);
        if enabled {
            cmd.arg("--reuse-syntax");
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn");
        let out = BufReader::new(child.stdout.take().expect("stdout"));
        let input = child.stdin.take();
        // Own the process outside the test thread so blocked pipe reads,
        // writes and shutdown are all bounded. Always reap on panic.
        let (cancel, rx) = mpsc::channel();
        let watchdog = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(150);
            loop {
                if let Ok(Some(status)) = child.try_wait() {
                    return status.success();
                }
                if std::time::Instant::now() >= deadline
                    || !matches!(
                        rx.recv_timeout(Duration::from_millis(50)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    )
                {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
            }
        });
        Self {
            input,
            cancel,
            watchdog: Some(watchdog),
            out,
            revision: 0,
            rows: serde_json::Map::new(),
        }
    }

    fn send(&mut self, line: &str) -> Value {
        writeln!(self.input.as_mut().expect("stdin"), "{line}").expect("write");
        let mut response = String::new();
        self.out.read_line(&mut response).expect("reply");
        let msg: Value = serde_json::from_str(&response).expect("one JSON object");
        assert_eq!(msg["schema_version"], 1);
        msg
    }

    fn request(&mut self, request: Value) -> Value {
        let line = request.to_string();
        drop(request);
        let msg = self.send(&line);
        assert_eq!(msg["status"], "ok", "{}", msg["error"]);
        msg
    }

    fn check(&mut self, request: Value, source: Onto) {
        let mut msg = self.request(request);
        if self.revision == 0 {
            assert!(msg["base_revision"].is_null());
        } else {
            assert_eq!(msg["base_revision"], self.revision);
            assert_eq!(
                msg["receipt"]["changed"],
                msg["rows"].as_object().expect("rows").len()
            );
            eprintln!(
                "update {} changed {}",
                msg["receipt"]["update"]["kind"], msg["receipt"]["changed"]
            );
        }
        self.revision += 1;
        assert_eq!(msg["revision"], self.revision);
        for name in msg["retired"].as_array().expect("retired") {
            assert!(self.rows.remove(name.as_str().expect("iri")).is_some());
        }
        let mut added = Vec::new();
        for (k, v) in msg["rows"].as_object_mut().expect("rows") {
            if self.rows.insert(k.clone(), v.take()).is_none() {
                added.push(k.clone());
            }
        }
        added.sort();
        assert_eq!(msg["added"], json!(added));
        let oracle = ElSession::new(source).expect("fresh classification");
        let full = oracle.taxonomy(None);
        assert_eq!(self.rows.len(), full.rows.len());
        for (name, row) in full.rows {
            assert_eq!(self.rows[name], json!(row), "{name}");
        }
        assert_eq!(msg["unsatisfiable"], json!(full.unsatisfiable));
        assert_eq!(msg["inconsistent"], full.inconsistent);
        assert_eq!(
            msg["consistency_undetermined"],
            full.consistency_undetermined
        );
        assert_eq!(msg["completeness_guaranteed"], full.completeness_guaranteed);
        assert_eq!(msg["dropped"], full.dropped);
    }
    fn close(mut self) {
        drop(self.input.take());
        assert!(
            self.watchdog
                .take()
                .expect("watchdog")
                .join()
                .expect("wait"),
            "server failed or timed out"
        );
        assert!(self.out.fill_buf().expect("EOF").is_empty());
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(thread) = self.watchdog.take() {
            let _ = self.cancel.send(());
            let _ = thread.join();
        }
    }
}

fn parse(s: &str) -> Onto {
    read(&mut s.as_bytes(), ParserConfiguration::default())
        .expect("fixture")
        .0
}

#[test]
fn transactions() {
    let mut c = Client::open();
    for line in [
        "{",
        r#"{"op":"stats"}"#,
        r#"{"op":"init","functional_syntax":"broken"}"#,
        r#"{"op":"init","functional_syntax":"Ontology(Import(<urn:other>))"}"#,
    ] {
        let error = c.send(line);
        assert_eq!(error["status"], "error");
        assert!(error["revision"].is_null());
    }
    let initial = "Ontology(SubClassOf(<urn:A> <urn:B>) SubClassOf(<urn:C> <urn:D>))";
    c.check(
        json!({"op":"init","functional_syntax":initial}),
        parse(initial),
    );
    for bad in [
        json!({"op":"init","functional_syntax":initial}),
        json!({"op":"replace","base_revision":0,"functional_syntax":"Ontology()"}),
        json!({"op":"apply","base_revision":1,"additions":"Ontology()","removals":"broken"}),
        json!({"op":"apply","base_revision":2,"additions":"Ontology()","removals":initial}),
        json!({"op":"stats","extra":1}),
        json!({"op":"unknown"}),
    ] {
        let err = c.send(&bad.to_string());
        assert_eq!(err["status"], "error", "{bad}");
        assert_eq!(err["revision"], 1);
    }
    let delta = "Ontology(SubClassOf(<urn:A> owl:Nothing))";
    c.check(json!({"op":"apply","base_revision":1,"additions":delta,"removals":"Ontology()"}),
        parse("Ontology(SubClassOf(<urn:A> <urn:B>) SubClassOf(<urn:C> <urn:D>) SubClassOf(<urn:A> owl:Nothing))"));
    let stats = c.request(json!({"op":"stats"}));
    assert_eq!(stats["revision"], 2);
    assert!(stats.get("rows").is_none());
    assert_eq!(
        c.request(json!({"op":"classify","base_revision":1}))["base_revision"],
        1
    );
    c.check(
        json!({"op":"replace","base_revision":2,"functional_syntax":initial}),
        parse(initial),
    );
    let full = c.request(json!({"op":"classify","base_revision":1}));
    assert!(full["base_revision"].is_null());
    assert_eq!(full["rows"].as_object(), Some(&c.rows));
    c.check(
        json!({"op":"apply","base_revision":3,"additions":"Ontology()","removals":"Ontology()"}),
        parse(initial),
    );
    c.close();
}

fn difference(a: &Onto, b: &Onto) -> String {
    let mut delta = Onto::new();
    for ax in a {
        if !b.i().contains(ax) {
            delta.insert(ax.clone());
        }
    }
    let mut buf = Vec::new();
    let mapped: RcComponentMappedOntology = delta.into();
    write(&mut buf, &mapped, None).expect("write OFN");
    String::from_utf8(buf).expect("UTF-8")
}

#[test]
#[ignore = "set RUSTDL_SESSION_OFN and optionally RUSTDL_SESSION_NEXT"]
fn corpus_jsonl() {
    let text =
        std::fs::read_to_string(std::env::var("RUSTDL_SESSION_OFN").expect("path")).expect("file");
    let mut c = Client::open();
    let from = parse(&text);
    c.check(json!({"op":"init","functional_syntax":text}), from.clone());
    if let Ok(path) = std::env::var("RUSTDL_SESSION_NEXT") {
        let next = std::fs::read_to_string(path).expect("next");
        let to = parse(&next);
        let add = difference(&to, &from);
        let del = difference(&from, &to);
        for (a, d, target) in [(&add, &del, &to), (&del, &add, &from)] {
            c.check(
                json!({"op":"apply","base_revision":c.revision,"additions":a,"removals":d}),
                target.clone(),
            );
        }
        for (s, target) in [(&next, &to), (&text, &from)] {
            c.check(
                json!({"op":"replace","base_revision":c.revision,"functional_syntax":s}),
                target.clone(),
            );
        }
    } else {
        let mut names: Vec<_> = c.rows.keys().cloned().collect();
        names.sort();
        let mut current = from.clone();
        let mut prev = String::from("Ontology()");
        for step in 0..10 {
            let name = &names[step * 71 % names.len()];
            let edit = format!("Ontology(SubClassOf(<urn:jsonl:{step}> <{name}>))");
            for ax in &parse(&prev) {
                current.take(ax);
            }
            for ax in &parse(&edit) {
                current.insert(ax.clone());
            }
            c.check(
                json!({"op":"apply","base_revision":c.revision,"additions":edit,"removals":prev}),
                current.clone(),
            );
            prev = edit;
        }
        c.check(
            json!({"op":"replace","base_revision":c.revision,"functional_syntax":text}),
            from,
        );
    }
    c.close();
}

#[test]
fn syntax_reuse_over_live_pipe() {
    let mut c = Client::with_reuse(true);
    let initial = "Ontology(SubClassOf(<urn:A> <urn:B>))";
    c.check(
        json!({"op":"init","functional_syntax":initial}),
        parse(initial),
    );
    for next in [
        "Ontology(SubClassOf(<urn:A> <urn:B>) SubClassOf(<urn:B> owl:Nothing))",
        initial,
        "Ontology()",
    ] {
        let bad=c.send(&json!({"op":"replace","base_revision":c.revision,"functional_syntax":"Ontology(Import(<urn:bad>))"}).to_string());
        assert_eq!(bad["status"], "error");
        assert_eq!(bad["revision"], c.revision);
        c.check(
            json!({"op":"replace","base_revision":c.revision,"functional_syntax":next}),
            parse(next),
        );
    }
    c.close();
}

// Compare public answers, excluding process-local revisions and diagnostics.
// Client::check separately checks each reconstructed patch against a fresh
// classification of the expected complete source.
fn snapshot(c: &mut Client) -> Value {
    let mut full = c.request(json!({"op":"classify"}));
    assert_eq!(full["revision"], c.revision);
    assert!(full["base_revision"].is_null());
    assert_eq!(full["rows"].as_object(), Some(&c.rows));
    let fields = full.as_object_mut().expect("full response");
    fields.remove("revision");
    fields.remove("receipt");
    full
}

fn replay(reuse: bool, restart: bool) -> Vec<Value> {
    // Independent pairs keep the affected module small enough for local reuse.
    let base = "SubClassOf(<urn:A> <urn:B>) SubClassOf(<urn:P> <urn:Q>)
                SubClassOf(<urn:R> <urn:S>) SubClassOf(<urn:T> <urn:U>)
                SubClassOf(<urn:V> <urn:W>)";
    let initial = format!("Ontology({base})");
    let checkpoint = format!("Ontology({base} SubClassOf(<urn:C> <urn:A>))");
    let empty =
        format!("Ontology({base} SubClassOf(<urn:C> <urn:A>) SubClassOf(<urn:B> owl:Nothing))");
    let clash = "SubClassOf(owl:Thing <urn:C>)";
    let inconsistent = format!(
        "Ontology({base} SubClassOf(<urn:C> <urn:A>) SubClassOf(<urn:B> owl:Nothing) {clash})"
    );
    let mut c = Client::with_reuse(reuse);
    c.check(
        json!({"op":"init","functional_syntax":initial}),
        parse(&initial),
    );
    let original = snapshot(&mut c);
    c.check(
        json!({"op":"replace","base_revision":1,"functional_syntax":checkpoint}),
        parse(&checkpoint),
    );
    let saved = snapshot(&mut c);
    assert_eq!(saved["inconsistent"], false);
    assert_eq!(saved["unsatisfiable"], json!([]));
    let receipt = c.request(json!({"op":"stats"}));
    assert_eq!(receipt["receipt"]["update"]["kind"], "local", "{receipt}");

    // First empty three classes, then force an instance of one of them.
    let replace = |base| json!({"op":"replace","base_revision":base,"functional_syntax":empty});
    c.check(replace(2), parse(&empty));
    let before = snapshot(&mut c);
    assert_eq!(before["unsatisfiable"], json!(["urn:A", "urn:B", "urn:C"]));
    assert_eq!(before["inconsistent"], false);
    let delta = format!("Ontology({clash})");
    let apply = |base, add: &str, remove: &str| json!({"op":"apply","base_revision":base,"additions":add,"removals":remove});
    let bad = c.send(&apply(c.revision, &delta, "broken").to_string());
    assert_eq!(bad["status"], "error");
    assert_eq!(bad["revision"], c.revision);
    assert_eq!(snapshot(&mut c), before);
    c.check(
        apply(c.revision, &delta, "Ontology()"),
        parse(&inconsistent),
    );
    let conflict = snapshot(&mut c);
    assert_eq!(conflict["inconsistent"], true);
    // Restart at revision 1 and replay both writes with rebased revisions.
    if restart {
        c.close();
        c = Client::with_reuse(reuse);
        c.check(
            json!({"op":"init","functional_syntax":checkpoint}),
            parse(&checkpoint),
        );
        assert_eq!(snapshot(&mut c), saved);
        let stale = c.send(&replace(2).to_string());
        assert_eq!(stale["status"], "error");
        assert_eq!(stale["revision"], 1);
        assert_eq!(snapshot(&mut c), saved);
        c.check(replace(1), parse(&empty));
        assert_eq!(snapshot(&mut c), before);
        c.check(
            apply(c.revision, &delta, "Ontology()"),
            parse(&inconsistent),
        );
        assert_eq!(snapshot(&mut c), conflict);
    }

    c.check(apply(c.revision, "Ontology()", &delta), parse(&empty));
    assert_eq!(snapshot(&mut c), before);
    c.check(
        json!({"op":"replace","base_revision":c.revision,"functional_syntax":initial}),
        parse(&initial),
    );
    let restored = snapshot(&mut c);
    assert_eq!(restored, original);
    assert!(!c.rows.contains_key("urn:C"));
    assert_eq!(restored["unsatisfiable"], json!([]));
    assert_eq!(restored["inconsistent"], false);
    c.close();
    vec![saved, before, conflict, restored]
}

#[test]
fn restart_and_replay_from_source_checkpoint() {
    let continuous = replay(false, false);
    for (reuse, restart) in [(false, true), (true, false), (true, true)] {
        assert_eq!(
            replay(reuse, restart),
            continuous,
            "reuse={reuse}, restart={restart}"
        );
    }
}
