#!/bin/bash
# usage: t.sh tag
cd ~/rustdl/wt/r815; export PATH="$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH"; export CARGO_TARGET_DIR=$HOME/rustdl/wt/r815/target
L=/tmp/claude-1000/s/013101713635/scratchpad/r815/t-$1.log; : > $L
timeout 900 taskset -c 40-43 cargo test -p owl-dl-tableau --lib chain_prefix >> $L 2>&1
timeout 1200 taskset -c 40-43 cargo test -p owl-dl-cli --test tableau_parent_eq_cli -- the_retry_fallbacks_match_hermit a_retry_past_the_unread_cap prove_json_carries the_instance_and_prove_surfaces >> $L 2>&1
timeout 900 taskset -c 40-43 cargo test -p owl-dl-cli --test diagnose_completeness_cli >> $L 2>&1
timeout 900 taskset -c 40-43 cargo test -p owl-dl-reasoner --test unencoded_chain_block_stats >> $L 2>&1
grep -E "^test |test result" $L
