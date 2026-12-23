#!/bin/bash
# usage: t.sh tag   (runs in r823-sab with whatever edits are present)
cd ~/rustdl/wt/r823-sab; export PATH="$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH"; export CARGO_TARGET_DIR=$HOME/rustdl/wt/r823-sab/target
L=/tmp/claude-1000/s/013101713635/scratchpad/r823/t-$1.log; : > $L
git diff --stat >> $L
timeout 1500 nice taskset -c 44-47 cargo test -j4 -p owl-dl-tableau --lib -- --test-threads 4 >> $L 2>&1
timeout 2400 nice taskset -c 44-47 cargo test -j4 -p owl-dl-cli --test tableau_parent_eq_cli -- --test-threads 4 nested_prefix chain_prefix the_retry_fallbacks an_unencoded_chain_context a_guard_miss >> $L 2>&1
echo DONE >> $L
