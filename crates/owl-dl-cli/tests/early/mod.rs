//! `classify` may answer from the shared model or the saturation's inverse contexts, which are on
//! by default, before the engine that a test is about is asked, and it may leave out axioms that
//! nothing reads, so that no engine sees them. A test about an engine calls [`off`] or
//! [`without`]; all others run rustdl as shipped, and [`output`] compares the engines behind.
#![allow(dead_code)] // No file needs all of it.

use std::cell::Cell;
use std::process::{Command, Output};

const NONE: &[(&str, &str)] = &[
    ("RUSTDL_SHARED_MODEL", "0"),
    ("RUSTDL_SAT_INVERSE", "0"),
    ("RUSTDL_UNREAD_ROLES", "0"),
];

thread_local! {
    static OFF: Cell<bool> = const { Cell::new(false) };
}

/// Turn these off in the commands that this test runs from here on.
pub(crate) fn off() {
    OFF.set(true);
}

/// Turn these off in the commands that `f` runs.
pub(crate) fn without<T>(f: impl FnOnce() -> T) -> T {
    let before = OFF.replace(true);
    let out = f();
    OFF.set(before);
    out
}

/// For the environment of a command.
pub(crate) fn vars() -> &'static [(&'static str, &'static str)] {
    if OFF.get() { NONE } else { &[] }
}

/// Run `cmd`. If it is a `classify --json` as shipped, run it with these off too, and check that the
/// engines behind them give the same answer where neither run was cut.
pub(crate) fn output(cmd: &mut Command) -> Output {
    let given = |k: &str| cmd.get_envs().any(|(key, v)| key == k && v.is_some());
    let free: Vec<_> = NONE.iter().filter(|(k, _)| !given(k)).copied().collect();
    if OFF.get() {
        cmd.envs(free.iter().copied());
        return cmd.output().expect("run rustdl");
    }
    let shipped = cmd.output().expect("run rustdl");
    let has = |arg: &str| cmd.get_args().any(|a| a == arg);
    if has("classify") && has("--json") && !free.is_empty() {
        let behind = cmd.envs(free.iter().copied()).output().expect("run rustdl");
        if let (Some(a), Some(b)) = (answer(&shipped), answer(&behind)) {
            assert_eq!(a, b, "as shipped, and with {free:?}: {cmd:?}");
        }
    }
    shipped
}

/// What a complete `classify --json` says. `None` for any other output.
fn answer(out: &Output) -> Option<Vec<serde_json::Value>> {
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let parts = [
        "consistent",
        "unsatisfiable",
        "equivalent_groups",
        "direct_subsumptions",
    ];
    (json["incomplete"] == false).then(|| parts.map(|p| json[p].clone()).to_vec())
}
