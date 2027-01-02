"""build_page.py OUT.html: the comparison page, all figures from analysis5.json / eval.jsonl."""
import json,sys,os
F=os.path.expanduser('~/rustdl/sweeps/cmp4/'); A=json.load(open(F+'analysis5.json'))
Q={q['o']:q for q in map(json.loads,open(F+'fin5/eval.jsonl'))}; L={q['o']:q for q in map(json.loads,open(F+'cmp5L/eval.jsonl'))}
NM=dict(R='rustdl',M='KM',K='Konclude',H='HermiT')
def curve(v):
    v=sorted(v); pts=[]; last=0
    for i,x in enumerate(v):
        if not pts or x>last*1.03 or i==len(v)-1: pts.append([round(x,3),i+1]); last=x
    return pts
C={NM[x]:curve([q[x]['cpu'] for q in Q.values() if q[x]['st']=='ok']) for x in 'RMKH'}
ten=[q['M']['cpu'] for q in Q.values() if q['M']['st']=='ok']+[q['M']['cpu'] for q in L.values() if q['M']['st']=='ok']
C['KM tolerant']=curve(ten); s={r['reasoner']:r for r in A['summary']}; p={r['other']:r for r in A['pair']}; co={(r['set'],r['reasoner']):r for r in A['common']}
inc=[q for q in Q.values() if q['R'].get('inc')]; incsame=sum(any('R' in k for k in q['cmp']) and all(d!='consistency' and not any(d) for k,d in q['cmp'].items() if 'R' in k) for q in inc)
ln=A['km_lenient']; f=lambda n:f'{n:,}'
out=[]
for n in ('Konclude','rustdl','KM','HermiT'):
    r=s[n]; ex=ln['ok'] if n=='KM' else 0
    segs=[('ok',r['answered'],'answered'),('len',ex,'only with KM’s tolerant setting'),('to',r['timeout'],'over 60 s'),('no',r['rejected']+r['failed']-ex,'refused or unreadable')]
    out.append(f'<div class="row"><b>{n}</b><div class="bar" role="img" aria-label="{n}: '+', '.join(f'{v} {t}' for _,v,t in segs if v)+'">'+''.join(f'<i class="{c}" style="flex:{v}" title="{f(v)} {t}"></i>' for c,v,t in segs if v)+f'</div><span class="num">{f(r["answered"])}{f" + {ex}" if ex else ""}</span></div>')
pair=[]
for n in ('KM','Konclude','HermiT'):
    r=p[n]; t=r['over1s']
    pair.append(f'<div class="row"><b>{n}</b><div class="bar" role="img" aria-label="rustdl against {n}: more than twice as fast on {r["rustdl_faster2x"]}, similar on {r["similar"]}, more than twice as slow on {r["rustdl_slower2x"]} files">'+''.join(f'<i class="{c}" style="flex:{r[k]}">{f(r[k]) if r[k]/t>.05 else ""}</i>' for c,k in(('win','rustdl_faster2x'),('mid','similar'),('lose','rustdl_slower2x')) if r[k])+f'</div><span class="num">{f(t)} files</span></div>')
rows=''.join(f'<tr><td class="name">{n}<td>{f(co[("all four",n)]["cpu_s"])}<td>{co[("all four",n)]["median_cpu"]}<td>{co[("all four",n)]["median_mb"]}<td>{co[("all four",n)]["p90_mb"]}<td>{f(co[("without HermiT",n)]["cpu_s"]) if n!="HermiT" else "–"}</tr>' for n in ('KM','Konclude','rustdl','HermiT'))
ag=''.join(f'<tr><td class="name">{a["pair"]}<td>{f(a["both"])}<td>{f(a["same"])}<td>{a["differ"]}</tr>' for a in A['agree'])
DIFF=[('1508','rustdl misses 5 subclass relations','rustdl marks its answer incomplete'),('6134','rustdl misses 11 subclass relations','rustdl marks its answer incomplete'),('1707','rustdl misses 2 subclass relations','rustdl marks its answer incomplete'),('4796','rustdl misses 2 subclass relations and 2 unsatisfiable classes','rustdl marks its answer incomplete'),('9540','rustdl and Konclude miss 5 subclass relations that KM and HermiT find','rustdl marks its answer incomplete'),('15682','Konclude misses 12 subclass relations that the other three find','Known: Konclude under-reports on some ontologies'),('6333','KM finds 1 subclass relation that Konclude does not','Not settled: rustdl and HermiT ran out of time'),('3794','KM finds 11 subclass relations that Konclude does not','Not settled: rustdl and HermiT ran out of time')]
assert sorted('ore_ont_'+d[0] for d in DIFF)==sorted(A['differences'])
df=''.join(f'<tr><td class="name">{a}<td>{b}<td>{c}</tr>' for a,b,c in DIFF)
th=[q for q in Q.values() if all(q[x]['st']=='ok' for x in 'RMK')]
sl=sorted(th,key=lambda q:q['R']['cpu']-min(q['M']['cpu'],q['K']['cpu']),reverse=True)[:8]
slow=''.join(f'<tr><td class="name">{q["o"][8:]}<td>{q["R"]["cpu"]:.1f}<td>{q["M"]["cpu"]:.1f}<td>{q["K"]["cpu"]:.1f}</tr>' for q in sl)
lost=sum(q['R']['st']=='timeout' and any(q[x]['st']=='ok' for x in 'MKH') for q in Q.values())
ratio=lambda n:co[('without HermiT','rustdl')]['cpu_s']/co[('without HermiT',n)]['cpu_s']
print(dict(inc=len(inc),incsame=incsame,lost=lost,rk=ratio('Konclude'),rm=ratio('KM'),rh=co[('all four','HermiT')]['cpu_s']/co[('all four','rustdl')]['cpu_s'],ten=len(ten)))
H=open(F+'page5.tmpl.html').read()
for k,v in dict(OUT=''.join(out),PAIR=''.join(pair),ROWS=rows,AG=ag,DF=df,SLOW=slow,CURVES=json.dumps(C),R=f(s['rustdl']['answered']),K=f(s['Konclude']['answered']),M=f(s['KM']['answered']),HT=f(s['HermiT']['answered']),TEN=f(len(ten)),INC=str(len(inc)),INCSAME=str(incsame),LOST=str(lost),RT=str(s['rustdl']['timeout']),RSLOWK=str(p['Konclude']['rustdl_slower2x']),RFASTK=str(p['Konclude']['rustdl_faster2x']),CR=f(co[('without HermiT','rustdl')]['cpu_s']),CK=f(co[('without HermiT','Konclude')]['cpu_s']),RM=f'{ratio("KM"):.1f}',RK=f'{ratio("Konclude"):.1f}',RH=f'{co[("all four","HermiT")]["cpu_s"]/co[("all four","rustdl")]["cpu_s"]:.0f}',N3=f(len(th)),N4=f(co[('all four','KM')]['files']),RSLOWKM=str(p['KM']['rustdl_slower2x']),RFASTKM=str(p['KM']['rustdl_faster2x'])).items(): H=H.replace('{{'+k+'}}',v)
assert '{{' not in H; open(sys.argv[1],'w').write(H)
