#!/bin/sh
S=/tmp/claude-1000/s/013101713635/scratchpad/r807
cd $HOME/rustdl/wt/r807 || exit 1
export PATH="$HOME/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin:$PATH" CARGO_TARGET_DIR=$HOME/rustdl/wt/r807/target
F=crates/owl-dl-tableau/src/hyper.rs
for w in "$@"; do
  python3 -I $S/bin/sab.py $S $w $F || exit 2
  /usr/bin/time -f "SAB-$w %U %S" taskset -c 36-39 sh -c 'cargo test --locked -p owl-dl-cli --test wedge_refire_all_cli 2>&1; cargo test --locked -p owl-dl-tableau --lib scoped_parent_guard 2>&1' > $S/sab-$w.log 2>&1
  cp target/debug/rustdl $S/rustdl-debug-$w 2>/dev/null
done
cp $S/hyper.head.rs $F
touch $S/sab.done
