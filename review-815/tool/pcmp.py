import sys,collections,statistics
d=collections.defaultdict(lambda: collections.defaultdict(list))
for l in open(sys.argv[1]):
    f,i,arm,rc,cpu,h,n=l.rstrip('\n').split('\t'); d[f][arm].append((int(rc),float(cpu),h,n))
tot={'head':0,'base':0}; cnt=collections.Counter(); out=[]
for f,a in sorted(d.items()):
    hb=[set((x[0],x[2],x[3]) for x in a[k]) for k in ('head','base')]
    hrc={x[0] for x in a['head']}; brc={x[0] for x in a['base']}
    mh=statistics.median(x[1] for x in a['head']); mb=statistics.median(x[1] for x in a['base'])
    if hrc=={0} and brc=={0}:
        tot['head']+=mh; tot['base']+=mb
        same = hb[0]==hb[1]; cnt['both-ok '+('same' if same else 'DIFFER')]+=1
        if not same or (mh>1.15*mb and mh-mb>0.1) or (mb>1.15*mh and mb-mh>0.1): out.append((f,'%.2f->%.2f'%(mb,mh),'x%.2f'%(mh/max(mb,1e-9)),'same' if same else 'DIFFER',[x[1] for x in a['base']],[x[1] for x in a['head']]))
    else:
        k='head rc%s base rc%s'%(sorted(hrc),sorted(brc)); cnt[k]+=1
        if hrc!=brc: out.append((f,k,'%.2f->%.2f'%(mb,mh)))
for k,v in sorted(cnt.items()): print(v,k)
print('CPU both-ok: base %.2f head %.2f ratio %.4f'%(tot['base'],tot['head'],tot['head']/max(tot['base'],1e-9)))
for o in out: print(*o)
