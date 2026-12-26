import os,csv,hashlib
D=os.path.expanduser('~/rustdl/sweeps/handoff-audit/'); C=os.path.expanduser('~/rustdl/corpus/ore-run/pool_sample/files/')
ok=[];bad=[]
for x in csv.DictReader(open(D+'mac-ledger.csv')):
    if x['run']!='stress': continue
    n=f"ore_ont_{x['ore']}.owl"; d=open(C+n).read().rstrip(); e=''
    for k in range(4):
        a,b,r,s=[f'<urn:fmtrial:{k}:{t}>' for t in 'abrs']
        e+=f'\nDeclaration(Class({a}))\nDeclaration(Class({b}))\nDeclaration(ObjectProperty({r}))\nDeclaration(ObjectProperty({s}))\nEquivalentClasses(ObjectSomeValuesFrom({r} {a}) ObjectComplementOf(ObjectSomeValuesFrom({s} {b})))\n'
    t=(d[:-1]+e+')\n').encode(); (ok if hashlib.sha256(t).hexdigest()==x['sha256'] else bad).append(x['ore']); open(D+'stress-inputs/'+n,'wb').write(t)
print('rebuilt with matching checksum',len(ok),'mismatch',bad); open(D+'stress.txt','w').write('\n'.join(D+f'stress-inputs/ore_ont_{i}.owl' for i in ok+bad))
