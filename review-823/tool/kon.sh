#!/bin/bash
# kon.sh file.ofn : Konclude unsat classes
W=/tmp/claude-1000/s/013101713635/scratchpad/r823/kon; J=~/rustdl/peers/jdk-17.0.20.1+1/bin/java
n=$(basename $1 .ofn)
nice taskset -c 44-47 timeout 120 $J -jar ~/rustdl/peers/robot.jar convert --input $1 --format owx --output $W/$n.owx >/dev/null 2>&1 || { echo "$n CONVERT-FAIL"; exit; }
rm -f $W/$n.out.owx
nice taskset -c 44-47 timeout 120 konclude classification -w 1 -i $W/$n.owx -o $W/$n.out.owx > $W/$n.log 2>&1
[ -f $W/$n.out.owx ] || { echo "$n KONCLUDE-FAIL $(tail -1 $W/$n.log)"; exit; }
python3 -I - $W/$n.out.owx $n <<'PY'
import sys,re
s=open(sys.argv[1]).read()
u=set()
for m in re.finditer(r'<EquivalentClasses>(.*?)</EquivalentClasses>',s,re.S):
    if 'owl#Nothing' in m.group(1) or 'owl:Nothing' in m.group(1):
        u|=set(x.split('#')[-1] for x in re.findall(r'IRI="([^"]+)"',m.group(1)) if not x.endswith('Nothing'))
for m in re.finditer(r'<SubClassOf>(.*?)</SubClassOf>',s,re.S):
    c=re.findall(r'IRI="([^"]+)"',m.group(1))
    if len(c)==2 and c[1].endswith('Nothing'): u.add(c[0].split('#')[-1])
print(sys.argv[2],'kon-unsat='+','.join(sorted(u)))
PY
