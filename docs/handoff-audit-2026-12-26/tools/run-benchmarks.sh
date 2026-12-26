#!/bin/bash
# all matched runs again, output in memory (first set in invalid-trace-on-netdisk/). Cores 32-37, one heavy job set at a time.
D=~/rustdl/sweeps/handoff-audit; P=~/rustdl/sweeps/pr-bins; C=~/rustdl/corpus/ore-run/pool_sample/files
F="$C/ore_ont_1066.owl $C/ore_ont_15695.owl $C/ore_ont_11196.owl $C/ore_ont_11553.owl"; H="$C/ore_ont_11196.owl $C/ore_ont_11553.owl"
A="main=$P/main-375fe5e3/rustdl base=$P/ff-51bab181/rustdl:on cand=$P/ff-2ff5d01b/rustdl:on candoff=$P/ff-2ff5d01b/rustdl"
B="base=$P/ff-51bab181/rustdl:on cand=$P/ff-2ff5d01b/rustdl:on"
m(){ n=$1; shift; python3 -I $D/matched.py $D/$n "$@" > $D/$n.log 2>&1; echo "$n rc=$? $(date -u +%T)"; }
m broader --arms $A --inputs $(cat $D/broader.txt) --cores 32-37 --global-ms 3000
m stress --arms $A --inputs $(cat $D/stress.txt) --cores 32-37 --global-ms 5000
m b100 --arms $A --inputs $F --cores 32-37 --global-ms 100000
m b60 --arms $B --inputs $H --cores 32-35 --global-ms 60000 --reps 2
( m b300 --arms $B --inputs $H --cores 32-35 --global-ms 300000 ) & ( m b600 --arms $B --inputs $H --cores 36-39 --global-ms 600000 ) & wait
for r in 1 2; do m cont60-$r --contention --arms $B --inputs $H $C/ore_ont_1066.owl --cores 32-37 --global-ms 60000 & done; wait
echo "queue4 done"
