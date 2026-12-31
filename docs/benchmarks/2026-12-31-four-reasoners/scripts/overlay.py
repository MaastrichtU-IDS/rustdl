"""overlay.py: put the second run over the first in fin/. Slow period: the second run counts. Other timeouts: it counts if it finished."""
import json,os,shutil,glob
F=os.path.expanduser('~/rustdl/sweeps/cmp4/'); n=0; ch=set()
for l in open(F+'recheck.list'):
    a,o,w=l.split(); s=F+f'recheck/{a}/raw/{o}'; d=F+f'fin/{a}/raw/{o}'
    if w!='slow' and json.load(open(s+'.meta'))['rc']==124: continue
    for x in ('.meta','.out','.err','.log'):
        if os.path.exists(d+x): os.remove(d+x)
        if os.path.exists(s+x): shutil.copy2(s+x,d+x)
    n+=1; ch.add(o)
keep=[l for l in open(F+'cmp4/eval.jsonl') if json.loads(l)['o'] not in ch]
open(F+'fin/eval.jsonl','w').writelines(keep); print('replaced',n,'runs in',len(ch),'files; kept',len(keep))
