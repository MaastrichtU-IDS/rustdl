"""eval4.py PFX CORES: per file one JSON line in PFX/eval.jsonl: status, time, memory per reasoner and agreement of the answers.
Answers: consistency, unsatisfiable classes, transitive closure over named classes (normalise.py)."""
import sys,os,json,glob,re
H=os.path.expanduser('~/rustdl/'); sys.path.insert(0,H+'sweeps/cmp4/bin')
import normalise as N
from concurrent.futures import ProcessPoolExecutor
F=H+'sweeps/cmp4/'; C=H+'corpus/ore-run/pool_sample/files/'
def load(a,p,ont):
    if a=='K': return N.normalise_file('konclude',p,None)
    if a=='H': return N.normalise_file('hermit',p,None)
    if a=='M': return N.normalise_file('km17',p,ont)
    j=json.load(open(p)); n=N.Normalised(p,'rustdl'); n.consistent=j['consistent']; n.unsat=set(j['unsatisfiable']); n.inc=j['incomplete']; n.guar=j['completeness_guaranteed']; n.dropped=sum(j['dropped'].values()) if isinstance(j.get('dropped'),dict) else 0
    for g in j['equivalent_groups']: n.add_equiv_group(g)
    for e in j['direct_subsumptions']: n.add_edge(*(e if isinstance(e,list) else (e['sub'],e['sup'])))
    return n
def t0(p): return open(p+'.err',errors='replace').read(4000)
def one(a):
    pfx,o=a; r={'o':o,'size':os.path.getsize(C+o+'.owl')}; ans={}
    for x in 'RKHM':
        p=f'{F}{pfx}/{x}/raw/{o}'; 
        try: m=json.load(open(p+'.meta'))
        except Exception: r[x]={'st':'missing'}; continue
        s=dict(cpu=round(m['user']+m['sys'],3),wall=m['wall'],rss=m['rss_kb']//1024,rc=m['rc'])
        t=''.join(open(q,errors='replace').read()[-4000:] for q in (p+'.err',p+'.log') if os.path.exists(q))
        if m['rc']==124: s['st']='timeout'
        elif re.search(r'memory allocation|bad_alloc|OutOfMemory|out of memory|memory limit',t,re.I): s['st']='memory'
        elif x=='H' and 'InconsistentOntologyException' in t0(p):
            # HermiT's classify command reports an inconsistent ontology by this exception: an answer.
            n=N.Normalised(p,'hermit'); n.consistent=False; ans[x]=n; s['st']='ok'
        elif m['rc']!=0 or not os.path.exists(p+'.out') or os.path.getsize(p+'.out')==0:
            s['st']='rejected' if x!='K' else ('memory' if m['rss_kb']>5e6 else 'failed'); s['msg']=t.strip()[-250:]
        else:
            try:
                n=load(x,p+'.out',C+o+'.owl')
                # Konclude writes this Thing/Nothing stub (896 bytes, exit 0) when it could not read the input.
                if x=='K' and os.path.getsize(p+'.out')<1000 and b'Declaration(Class(' in open(C+o+'.owl','rb').read(): s['st']='failed'; s['msg']='empty hierarchy, exit 0'
                else: ans[x]=n; s['st']='ok'
            except Exception as e: s['st']='failed'; s['msg']=repr(e)[:200]
        if x=='R' and s['st']=='ok': s.update(inc=n.inc,guar=n.guar)
        if s['st']=='ok': s.update(cons=n.consistent,unsat=len(n.unsat),edges=len(n.edges),dropped=n.dropped)
        r[x]=s
    # An inconsistent input: every class is unsatisfiable; compare the verdict only.
    def incons(n): return n.consistent is False
    def reach(n):
        su={}
        for x,y in n.edges: su.setdefault(x,[]).append(y)
        out={}
        for x in su:
            seen=set(); st=list(su[x])
            while st:
                y=st.pop()
                if y in seen: continue
                seen.add(y)
                if y in out: seen|=out[y]
                else: st+=su.get(y,())
            out[x]=seen
        return {x:v-{x} for x,v in out.items()}
    cl={x:None if incons(n) else reach(n) for x,n in ans.items()}; d={}
    ks=sorted(cl); E=set()
    for i,x in enumerate(ks):
        for y in ks[i+1:]:
            if cl[x] is None or cl[y] is None:
                same=(cl[x] is None)==(cl[y] is None); d[x+y]=[0,0,0,0] if same else 'consistency'; continue
            ex=ans[x].unsat|ans[y].unsat|ans[x].thing_equiv|ans[y].thing_equiv; na=nb=0; sa=[]; sb=[]
            for c in (cl[x].keys()|cl[y].keys())-ex:
                A=cl[x].get(c,E); B=cl[y].get(c,E)
                if A==B: continue
                u=(A-B)-ex; v=(B-A)-ex; na+=len(u); nb+=len(v)
                if u and len(sa)<2: sa.append([c,min(u)])
                if v and len(sb)<2: sb.append([c,min(v)])
            d[x+y]=[na,nb,len(ans[x].unsat-ans[y].unsat),len(ans[y].unsat-ans[x].unsat)]
            if na or nb: r.setdefault('sample',{})[x+y]=[sa,sb]
    r['cmp']=d; return r
if __name__=='__main__':
    pfx=sys.argv[1]; O=sorted({os.path.basename(p)[:-5] for p in glob.glob(f'{F}{pfx}/M/raw/*.meta')})
    done={}; E=f'{F}{pfx}/eval.jsonl'
    if os.path.exists(E):
        for l in (open(E) if '--all' not in sys.argv else []):
            q=json.loads(l)
            if all(q[x]['st']!='missing' for x in 'RKHM'): done[q['o']]=q
    T=[(pfx,o) for o in O if o not in done]
    with ProcessPoolExecutor(int(sys.argv[2])) as ex:
        for q in ex.map(one,T): done[q['o']]=q
    open(E+'.new','w').writelines(json.dumps(done[o])+'\n' for o in sorted(done)); os.replace(E+'.new',E); print(len(done),'files')
