//! #699: the library answers a class expression nested up to the limit
//! (`owl_dl_core::nesting::max_nesting`, default 30,000) on a 1 MiB caller stack, and refuses a
//! deeper one with `ConversionError::TooDeep`, instead of aborting on a stack overflow.
//!
//! At the default limit a debug build runs only `sat` and `consistent` on two shapes, and the
//! refusals; the full matrix runs in `deep_nesting_lowered.rs` under a lowered limit, and at
//! the default limit as the ignored pre-release check
//! [`deep_nesting_full_library_matrix_at_the_default_limit`].
#![allow(clippy::unwrap_used)]

mod deep_nesting_common;

use deep_nesting_common::{
    every_entry_point_refuses, every_shape_answers, justify_and_repair_answer, sat_and_consistent,
};
use owl_dl_core::nesting::DEFAULT_MAX_NESTING;

#[test]
fn at_the_limit_the_library_answers_on_a_1_mib_stack() {
    sat_and_consistent(&["some", "mixed"], DEFAULT_MAX_NESTING);
}

#[test]
fn past_the_limit_the_library_refuses_on_a_1_mib_stack() {
    every_entry_point_refuses(&[DEFAULT_MAX_NESTING + 2, 50_000], DEFAULT_MAX_NESTING);
}

/// The pre-release check (#707's review): the full matrix at the default limit, about 30
/// minutes in a debug build, so ignored. Run it in release:
/// `cargo test --release -p owl-dl-reasoner -p owl-dl-cli --test deep_nesting --test deep_nesting_cli -- --ignored`.
#[test]
#[ignore = "pre-release check (~30 min in debug); run it in release, see the doc comment"]
fn deep_nesting_full_library_matrix_at_the_default_limit() {
    every_shape_answers(DEFAULT_MAX_NESTING);
    justify_and_repair_answer(DEFAULT_MAX_NESTING);
}
