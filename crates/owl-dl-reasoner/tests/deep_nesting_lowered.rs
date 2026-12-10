//! #699: the library's full deep-nesting matrix under a lowered limit
//! (`RUSTDL_MAX_NESTING` = [`LOW`]), so a debug build runs it in seconds: every shape answers
//! at the limit on a 1 MiB stack, through the same sized-stack paths as at the default, and
//! every entry point refuses one level past it. The default limit is in `deep_nesting.rs`.
//!
//! Every test in this binary sets the same value once, before reading it.
#![allow(clippy::unwrap_used)]

mod deep_nesting_common;

use deep_nesting_common::{
    every_entry_point_refuses, every_shape_answers, justify_and_repair_answer,
};

/// The lowered limit.
const LOW: usize = 2_000;

fn lower_the_limit() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: every test of this binary calls this first and sets the same value, and
        // nothing reads the environment before `call_once` returns.
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var("RUSTDL_MAX_NESTING", LOW.to_string());
        }
    });
    assert_eq!(owl_dl_core::nesting::max_nesting(), LOW);
}

#[test]
fn at_a_lowered_limit_every_shape_answers_on_a_1_mib_stack() {
    lower_the_limit();
    every_shape_answers(LOW);
}

#[test]
fn at_a_lowered_limit_justify_and_repair_answer_on_a_1_mib_stack() {
    lower_the_limit();
    justify_and_repair_answer(LOW);
}

#[test]
fn past_a_lowered_limit_every_entry_point_refuses_on_a_1_mib_stack() {
    lower_the_limit();
    every_entry_point_refuses(&[LOW + 2], LOW);
}
