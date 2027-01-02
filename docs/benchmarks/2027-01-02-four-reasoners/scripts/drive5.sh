#!/usr/bin/env bash
# R and M on everything, K and H only on every 19th chunk as a speed control (their versions have not changed).
# Like drive4.sh with one worker per core in CORES (6 at 8 GB each; Michel's OK 2026-12-30). Worker k takes chunks k, k+6, ...
set -u; for v in $(env | grep -o '^RUSTDL_[A-Z_]*'); do unset $v; done
F=$HOME/rustdl/sweeps/cmp4; echo $$ > $F/drive5.pid; H=$HOME/rustdl/sweeps/rel090/hroot/target/release/owl-reasoner-harness
C=$HOME/rustdl/corpus/ore-run/pool_sample/files; PFX=${PFX:-cmp5}; PARTS=${PARTS:-$F/parts}; ARMS=(R K H M)
chunk(){ local p=$1 a=$2 c=$(basename $1) T J; T=$F/$PFX/$a; mkdir -p $T/raw $T/runs; J=$T/runs/$c.jsonl
  [ -s $J ] && [ "$(grep -c '"kind":"case"' $J)" = "$(grep -c . $p)" ] && return
  ARM=$a HARNESS_OUT_DIR=$T/raw taskset -c $3 $H run --corpus $C --only $p --reasoner $F/wrap5.sh --args '{}' --cap-secs 90 --threads 1 --ext owl --out $J > $T/runs/$c.log 2>&1; }
mapfile -t CF < <(ls $PARTS/p*); CO=($CORES); NW=${#CO[@]}
# Fixed lists, no locks: mkdir is not atomic on this file system.
worker(){ local k=$1 j n i c m A; for ((j=k;j<${#CF[@]};j+=NW)); do c=$(basename ${CF[$j]}); i=$((10#${c#p}))
  if ((i%19==0)); then A=(R K M H); else A=(R M); fi; m=${#A[@]}; for ((n=0;n<m;n++)); do chunk ${CF[$j]} ${A[$(((n+i)%m))]} ${CO[$k]}; done; echo "$(date -Is) $c done core ${CO[$k]}" >> $F/drive-$PFX.log; done; }
for ((k=0;k<NW;k++)); do worker $k & done; wait; touch $F/drive-$PFX.done
