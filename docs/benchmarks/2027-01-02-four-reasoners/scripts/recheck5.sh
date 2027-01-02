#!/usr/bin/env bash
# Second run of everything in recheck5.list, six at a time on cores 42-47, fixed shares per worker.
for v in $(env | grep -o '^RUSTDL_[A-Z_]*'); do unset $v; done
F=$HOME/rustdl/sweeps/cmp4; C=$HOME/rustdl/corpus/ore-run/pool_sample/files
w(){ awk -v k=$1 'NR%6==k' $F/recheck5.list | while read -r a o why; do d=$F/recheck5/$a/raw; mkdir -p $d; [ -s $d/$o.meta ] && continue
  ARM=$a HARNESS_OUT_DIR=$d taskset -c $((42+$1)) $F/wrap5.sh $C/$o.owl </dev/null; echo "$(date -Is) $a $o $why" >> $F/recheck5.log; done; }
for k in 0 1 2 3 4 5; do w $k & done; wait; touch $F/recheck5.done
