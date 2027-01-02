"""Speed control (K,H vs fin/; R vs the release run) and counts by return code."""
import json,glob,os,statistics as S,collections
F=os.path.expanduser('~/rustdl/sweeps/cmp4/')
def L(d): return {os.path.basename(p)[:-5]:json.load(open(p)) for p in glob.glob(F+d+'/raw/*.meta')}
c=lambda m:m['user']+m['sys']
for a in 'RMKH':
    n,o=L('cmp5/'+a),L('fin/'+a); b=[x for x in n if x in o and n[x]['rc']==0==o[x]['rc']]
    r=[c(n[x])/c(o[x]) for x in b if c(o[x])>1]
    print(a,len(n),'rc',collections.Counter(m['rc'] for m in n.values()).most_common(5),'| common ok',len(b),'CPU new',round(sum(c(n[x]) for x in b)),'old',round(sum(c(o[x]) for x in b)),'median ratio',round(S.median(r),3) if r else None,'| new only',sum(n[x]['rc']==0!=o[x]['rc'] for x in n if x in o),'old only',sum(o[x]['rc']==0!=n[x]['rc'] for x in n if x in o))
n=L('cmp5/R'); sl=[]
for x,m in n.items():
    p=os.path.expanduser(f'~/rustdl/missed-net/raw/rel100-B/{x}.out.cpu')
    if m['rc']==0 and os.path.exists(p):
        t=open(p).read().split(); u=float(t[-2])+float(t[-1])
        if u>1: sl.append((c(m)/u,x,os.path.getmtime(F+f'cmp5/R/raw/{x}.meta')))
import time
print('R vs release run: median',round(S.median(s[0] for s in sl),3),'over 1.6x:',[(x,round(r,1),time.strftime('%H:%M',time.gmtime(t))) for r,x,t in sorted(sl,reverse=True) if r>1.6][:25])
