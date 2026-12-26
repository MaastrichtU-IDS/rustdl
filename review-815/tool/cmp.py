import sys,collections,os
herm={}
for l in open(sys.argv[1]):
    f,v=l.rstrip('\n').split('\t',1); f=os.path.basename(f)
    herm[f]=None if not v.startswith('unsat=') else set(x for x in v[6:].split(',') if x)
res=collections.defaultdict(dict)
for l in open(sys.argv[2]):
    f,c,arm,cfg,o,note=l.rstrip('\n').split('\t'); res[(f,c)][(arm,cfg)]=(o,note=='True')
cnt=collections.Counter(); rows=[]
for (f,c),d in sorted(res.items()):
    if herm.get(f) is None: cnt['hermit-n/a']+=1; continue
    truth='unsat' if c in herm[f] else 'sat'
    for cfg in sorted(set(k[1] for k in d)):
        h,hn=d[('head',cfg)]; b,bn=d[('base',cfg)]
        def cl(o,n):
            if o not in('sat','unsat'): return 'other'
            if o==truth: return 'ok'
            return 'FP' if o=='unsat' else ('miss+note' if n else 'MISS-SILENT')
        k=(cfg,'base:'+cl(b,bn),'head:'+cl(h,hn)); cnt[k]+=1
        if cl(b,bn)!='ok' or cl(h,hn)!='ok': rows.append((f,c,cfg,truth,'base='+b+('*' if bn else ''),'head='+h+('*' if hn else '')))
for k,v in sorted(cnt.items(),key=str): print(v,k)
if len(sys.argv)>3:
    for r in rows: print(*r)
