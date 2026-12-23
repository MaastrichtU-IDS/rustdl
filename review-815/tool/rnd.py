import random,sys,os
out=sys.argv[1]; n=int(sys.argv[2]); seed0=int(sys.argv[3])
os.makedirs(out,exist_ok=True)
H='Prefix(:=<http://ex/#>)\nOntology(<http://ex/c>\n'
for i in range(n):
    R=random.Random(seed0+i)
    NR=R.choice([4,5,6]); NC=R.choice([4,5,6])
    roles=[f':r{k}' for k in range(NR)]; cls=[f':C{k}' for k in range(NC)]
    def rx(k,pinv=0.2):
        return f'ObjectInverseOf({roles[k]})' if R.random()<pinv else roles[k]
    ax=[]
    sups=set()
    for _ in range(R.choice([1,2,2,3,3,4])):
        s=R.randrange(1,NR)
        L=R.choice([2,2,2,3,3,4])
        body=[rx(R.randrange(0,s),0.15) for _ in range(L)]
        p=R.random()
        if p<0.12: body[0]=roles[s]          # sup∘... ⊑ sup
        elif p<0.24: body[-1]=roles[s]       # ...∘sup ⊑ sup
        ax.append(f'SubObjectPropertyOf(ObjectPropertyChain({" ".join(body)}) {roles[s]})'); sups.add(s)
    for _ in range(R.choice([0,0,1,2])):
        a=R.randrange(0,NR-1); b=R.randrange(a+1,NR)
        ax.append(f'SubObjectPropertyOf({roles[a]} {rx(b,0.3)})')
    if R.random()<0.3:
        ax.append(f'TransitiveObjectProperty({roles[R.randrange(NR)]})')
    if R.random()<0.12:
        ax.append(f'SymmetricObjectProperty({roles[R.randrange(NR)]})')
    if R.random()<0.15:
        a,b=R.sample(range(NR),2); ax.append(f'InverseObjectProperties({roles[a]} {roles[b]})')
    lows=[k for k in range(NR)]
    for _ in range(R.randrange(NC+1,2*NC+3)):
        a=R.choice(cls); b=R.choice(cls)
        ax.append(f'SubClassOf({a} ObjectSomeValuesFrom({rx(R.choice(lows),0.15)} {b}))')
    sl=sorted(sups) or [NR-1]
    for _ in range(R.choice([1,2,2,3])):
        a=R.choice(cls); b=R.choice(cls)
        k=R.choice(sl) if R.random()<0.8 else R.randrange(NR)
        ax.append(f'SubClassOf({a} ObjectAllValuesFrom({rx(k,0.15)} {b}))')
    for _ in range(R.choice([1,1,2])):
        a,b=R.sample(cls,2); ax.append(f'DisjointClasses({a} {b})')
    if R.random()<0.25:
        a,b,c=R.sample(cls,3); ax.append(f'SubClassOf({a} ObjectUnionOf({b} {c}))')
    if R.random()<0.15:
        a,b=R.sample(cls,2); ax.append(f'SubClassOf({a} {b})')
    ax=list(dict.fromkeys(ax))
    with open(f'{out}/g{seed0+i:05d}.ofn','w') as f:
        f.write(H+''.join(f'Declaration(Class({c}))\n' for c in cls)+''.join(f'Declaration(ObjectProperty({r}))\n' for r in roles)+'\n'.join(ax)+'\n)\n')
