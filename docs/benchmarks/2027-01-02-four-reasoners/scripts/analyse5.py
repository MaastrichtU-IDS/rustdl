"""analyse.py: tables and page data from fin5/eval.jsonl and cmp5L/eval.jsonl (KM --lenient)."""
import json,statistics as S,math,os
F=os.path.expanduser('~/rustdl/sweeps/cmp4/'); NM=dict(R='rustdl',M='KM',K='Konclude',H='HermiT'); X='RMKH'
Q=[json.loads(l) for l in open(F+'fin5/eval.jsonl')]; L={q['o']:q for q in map(json.loads,open(F+'cmp5L/eval.jsonl'))}
def q_(v,p): v=sorted(v); return v[min(len(v)-1,int(p*len(v)))]
out={'n':len(Q),'summary':[],'cactus':[],'pair':[],'agree':[]}
sizes=[q['size'] for q in Q]
for x in X:
    ok=[q for q in Q if q[x]['st']=='ok']; c=[q[x]['cpu'] for q in ok]
    from collections import Counter
    st=Counter(q[x]['st'] for q in Q)
    out['summary'].append(dict(reasoner=NM[x],answered=len(ok),timeout=st['timeout'],rejected=st['rejected'],failed=st['failed']+st['memory'],
      incomplete=sum(bool(q[x].get('inc')) for q in ok),only=sum(all(q[y]['st']!='ok' for y in X if y!=x) for q in ok),
      median_cpu=round(S.median(c),2),p90_cpu=round(q_(c,.9),1),under1=sum(v<1 for v in c),under10=sum(v<10 for v in c)))
    for i,v in enumerate(sorted(c)): out['cactus'].append(dict(reasoner=NM[x],cpu=v,files=i+1))
allok=[q for q in Q if all(q[x]['st']=='ok' for x in X)]; three=[q for q in Q if all(q[x]['st']=='ok' for x in 'RMK')]
for nm,T,xs in (('all four',allok,X),('without HermiT',three,'RMK')):
    out.setdefault('common',[]).extend(dict(set=nm,files=len(T),reasoner=NM[x],cpu_s=round(sum(q[x]['cpu'] for q in T)),median_cpu=round(S.median(q[x]['cpu'] for q in T),2),median_mb=round(S.median(q[x]['rss'] for q in T)),p90_mb=q_([q[x]['rss'] for q in T],.9),max_mb=max(q[x]['rss'] for q in T)) for x in xs)
for x in 'MKH':
    T=[q for q in Q if q['R']['st']==q[x]['st']=='ok']; big=[q for q in T if max(q['R']['cpu'],q[x]['cpu'])>=1]
    r=[q[x]['cpu']/max(q['R']['cpu'],.01) for q in big]
    out['pair'].append(dict(other=NM[x],both=len(T),over1s=len(big),rustdl_faster2x=sum(v>2 for v in r),similar=sum(.5<=v<=2 for v in r),rustdl_slower2x=sum(v<.5 for v in r),rustdl_cpu=round(sum(q['R']['cpu'] for q in T)),other_cpu=round(sum(q[x]['cpu'] for q in T)),
      only_rustdl=sum(q['R']['st']=='ok'!=q[x]['st'] for q in Q),only_other=sum(q[x]['st']=='ok'!=q['R']['st'] for q in Q)))
dis={}
for p in ('KR','MR','HR','HK','HM','KM'):
    c=Counter()
    for q in Q:
        d=q['cmp'].get(p)
        if d is None: continue
        k='same' if d!='consistency' and not any(d) else 'differ'; c[k]+=1
        if k=='differ': dis.setdefault(q['o'],{})[p]=d
    out['agree'].append(dict(pair=f'{NM[p[0]]} / {NM[p[1]]}',both=sum(c.values()),same=c['same'],differ=c['differ']))
out['differences']=dis
lc=Counter(q['M']['st'] for q in L.values()); ld={o:q['cmp'] for o,q in L.items() if any('M' in p and (d=='consistency' or any(d)) for p,d in q['cmp'].items())}
out['km_lenient']=dict(files=len(L),**lc,differ=ld,cpu=round(sum(q['M']['cpu'] for q in L.values() if q['M']['st']=='ok')),rustdl_cpu=round(sum(q['R']['cpu'] for q in L.values() if q['M']['st']==q['R']['st']=='ok')),konclude_cpu_same=round(sum(q['K']['cpu'] for q in L.values() if q['M']['st']==q['K']['st']==q['R']['st']=='ok')))
json.dump(out,open(F+'analysis5.json','w'))
with open(F+'per-file5.tsv','w') as f:
    f.write('ontology\tbytes\t'+'\t'.join(f'{NM[x]}_{k}' for x in X for k in('status','cpu_s','wall_s','peak_mb'))+'\trustdl_incomplete\tkm_lenient_status\tkm_lenient_cpu_s\n')
    for q in Q:
        l=L.get(q['o'],{}).get('M',{}); f.write('\t'.join(map(str,[q['o'],q['size']]+[v for x in X for v in(q[x]['st'],q[x]['cpu'],q[x]['wall'],q[x]['rss'])]+[int(bool(q['R'].get('inc'))),l.get('st',''),l.get('cpu','')]))+'\n')
for k in ('summary','common','pair','agree'): print(k); [print('  ',r) for r in out[k]]
print('differences',len(dis)); [print('  ',o,d) for o,d in dis.items()]
print({k:v for k,v in out['km_lenient'].items() if k!='differ'}); [print('  L',o,d) for o,d in ld.items()]
slow=sorted((q for q in three),key=lambda q:q['R']['cpu']-min(q['M']['cpu'],q['K']['cpu']),reverse=True)
print('rustdl far behind',[(q['o'],q['R']['cpu'],q['M']['cpu'],q['K']['cpu']) for q in slow[:15]])
print('R timeout, others ok',sum(q['R']['st']=='timeout' and any(q[x]['st']=='ok' for x in 'MKH') for q in Q),'none ok',sum(all(q[x]['st']!='ok' for x in X) for q in Q))
