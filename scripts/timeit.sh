#!/bin/sh
# usage: timeit.sh <tag> <file> <extra classify args...>   3 interleaved reps of base-off, head-off, head-on(refire0), head-on(refire1)
S=/tmp/claude-1000/s/013101713635/scratchpad/r807
B=$HOME/rustdl/sweeps/pr-bins/807-base-9d720620/rustdl; H=$HOME/rustdl/sweeps/pr-bins/807-136f4222/rustdl
tag=$1; f=$2; shift 2
for rep in 1 2 3; do
  for arm in baseoff headoff headon0 headon1; do
    case $arm in baseoff) bin=$B; e="";; headoff) bin=$H; e="";; headon0) bin=$H; e="RUSTDL_WEDGE_EQUAL_PARENT_LABELS=1";; headon1) bin=$H; e="RUSTDL_WEDGE_EQUAL_PARENT_LABELS=1 RUSTDL_WEDGE_REFIRE_ALL=1";; esac
    env $e /usr/bin/time -f "$tag $arm $rep %U %S %e" -a -o $S/time/times.log timeout 900 taskset -c 36-39 $bin classify --json "$@" $f > $S/time/$tag.$arm.$rep.json 2>/dev/null
    echo "$tag $arm $rep rc=$?" >> $S/time/rc.log
  done
done
