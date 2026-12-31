import json,os,glob,random
from datetime import datetime,timedelta
H=os.path.expanduser('~/rustdl/'); F=H+'sweeps/cmp4/'; P=H+'tmp/cmp4page/'
Q={q['o']:q for q in map(json.loads,open(F+'cmp4/eval.jsonl'))}
old={}
for p in glob.glob(P+'c090/*/*.cpu'):
    t=open(p).read().split(); old[os.path.basename(p)[:-8]]=float(t[-2])+float(t[-1])
end={}
for a in 'RKHM':
    for l in open(P+'mt.'+a):
        d,t,f=l.split(); end[a,os.path.basename(f)[:-5]]=datetime.fromisoformat(d+' '+t)
# Slow periods: where rustdl needed over twice its CPU time of the release run, +-3 minutes, and 01:08-01:33.
W=[(datetime(2026,12,31,1,8),datetime(2026,12,31,1,33))]
for o,c in old.items():
    if c>1 and Q[o]['R']['cpu']>2*c: e=end['R',o]; W.append((e-timedelta(seconds=Q[o]['R']['wall']+180),e+timedelta(minutes=3)))
T=[]
for (a,o),e in end.items():
    b=e-timedelta(seconds=Q[o][a]['wall']); slow=any(b<w1 and e>w0 for w0,w1 in W); to=Q[o][a]['st']=='timeout'
    if slow or to: T.append((a,o,'slow' if slow else 'timeout'))
random.Random(7).shuffle(T); T.sort(key=lambda t:t[2]!='slow')
open(F+'recheck.list','w').write('\n'.join(' '.join(t) for t in T)+'\n')
from collections import Counter; print(len(T),Counter((a,w) for a,_,w in T)); print(sorted({(x.strftime('%H:%M'),y.strftime('%H:%M')) for x,y in W}))
