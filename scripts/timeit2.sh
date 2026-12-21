#!/bin/sh
S=/tmp/claude-1000/s/013101713635/scratchpad/r807
B=$HOME/rustdl/sweeps/pr-bins/807-base-9d720620/rustdl; H=$HOME/rustdl/sweeps/pr-bins/807-136f4222/rustdl
tag=$1; f=$2; shift 2
for rep in 1 2 3; do
  for arm in headoff baseon0 headon0 baseon1 headon1; do
    case $arm in headoff) bin=$H; e="";; baseon0) bin=$B; e="RUSTDL_WEDGE_EQUAL_PARENT_LABELS=1";; headon0) bin=$H; e="RUSTDL_WEDGE_EQUAL_PARENT_LABELS=1";; baseon1) bin=$B; e="RUSTDL_WEDGE_EQUAL_PARENT_LABELS=1 RUSTDL_WEDGE_REFIRE_ALL=1";; headon1) bin=$H; e="RUSTDL_WEDGE_EQUAL_PARENT_LABELS=1 RUSTDL_WEDGE_REFIRE_ALL=1";; esac
    env $e /usr/bin/time -f "$tag $arm $rep %U %S %e" -a -o $S/time/times2.log timeout 600 taskset -c 36-39 $bin classify --json "$@" $f > $S/time/$tag.$arm.$rep.json 2>/dev/null
    echo "$tag $arm $rep rc=$?" >> $S/time/rc2.log
  done
done
