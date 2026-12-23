#!/bin/bash
# hb1.sh file : one HermiT run, 60s cap
J=~/rustdl/peers/jdk-17.0.20.1+1/bin/java
o=$(nice taskset -c 44-47 timeout 60 $J -Xmx2g -cp ~/rustdl/peers/robot.jar:/tmp/claude-1000/s/013101713635/scratchpad/r823/tool HB "$1" 2>/dev/null | grep -P '\t')
[ -z "$o" ] && o="$1	TIMEOUT"
echo "$o"
