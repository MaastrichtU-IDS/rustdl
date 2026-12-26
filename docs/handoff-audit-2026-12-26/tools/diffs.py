import json,sys,glob,os,collections
src=open('closure.py').read().split('(ja,A,ua)')[0]; exec(src)
def L(d,f,a):
    try: return clo(f'{d}/{f}-{a}-0.json')
    except Exception: return None
def cmp(x,y):
    P=x[1]-y[1]; P={p for p in P if p[0] not in y[2]}; return P,x[2]-y[2]
for d in ('broader','stress'):
    fs=sorted({os.path.basename(p).rsplit('-',2)[0] for p in glob.glob(d+'/*.json')})
    for a,b in (('main','cand'),('main','candoff'),('base','cand')):
        c=collections.Counter(); out=[]
        for f in fs:
            x,y=L(d,f,a),L(d,f,b)
            if not x or not y: c['no answer '+('both' if not x and not y else a if not x else b)]+=1; continue
            l1,e1=cmp(x,y); l2,e2=cmp(y,x); same=not(l1 or l2 or e1 or e2) and x[0]['consistent']==y[0]['consistent']
            c['same' if same else 'differs']+=1; c[f'{a} incomplete']+=x[0]['incomplete']; c[f'{b} incomplete']+=y[0]['incomplete']; c[f'{a} guaranteed']+=x[0]['completeness_guaranteed']; c[f'{b} guaranteed']+=y[0]['completeness_guaranteed']
            if x[0]['completeness_guaranteed'] and y[0]['completeness_guaranteed'] and not same: c['BOTH GUARANTEED BUT DIFFER']+=1
            if not same: out.append(f"{f}: only {a} {len(l1)}+{len(e1)}e, only {b} {len(l2)}+{len(e2)}e, incomplete {x[0]['incomplete']}/{y[0]['incomplete']} cons {x[0]['consistent']}/{y[0]['consistent']}")
        print(d,len(fs),a,'vs',b,dict(c)); [print('   ',o) for o in out[:12]]
