#!/bin/bash
# canbin.sh <binary> : print classes answered unsat at cap1 per non-ctl canary
S=/tmp/claude-1000/s/013101713635/scratchpad/r815
for f in $S/can/*.ofn; do n=$(basename $f .ofn); u=""; for c in $(grep -o 'Declaration(Class(:[A-Za-z]*' $f | sed 's/.*://'); do o=$(RUSTDL_NONSIMPLE_MAX_STATES=1 timeout 60 taskset -c 40-43 $1 sat $f http://ex/#$c 2>/dev/null | head -1); [ "$o" = unsat ] && u="$u,$c"; [ "$o" != unsat ] && [ "$o" != sat ] && u="$u,$c?"; done; echo "$n unsat=${u#,}"; done
