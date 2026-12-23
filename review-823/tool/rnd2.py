# nested-biased generator: binary chains layered so tails span 2-5 edges; cyclic existentials
import random,sys,os
out=sys.argv[1]; n=int(sys.argv[2]); seed0=int(sys.argv[3])
os.makedirs(out,exist_ok=True)
H='Prefix(:=<http://ex/#>)\nOntology(<http://ex/c>\n'
for i in range(n):
    R=random.Random(seed0+i)
    NB=R.choice([2,2,3]); NS=R.choice([2,3,3,4]); NR=NB+NS; NC=R.choice([4,5,6])
    roles=[f':r{k}' for k in range(NR)]; cls=[f':C{k}' for k in range(NC)]
    def rx(k,pinv=0.15):
        return f'ObjectInverseOf({roles[k]})' if R.random()<pinv else roles[k]
    ax=[]
    for s in range(NB,NR):
        for _ in range(R.choice([1,1,1,2])):
            L=R.choice([2,2,2,2,3])
            # bias legs toward recent sups (nesting)
            def leg():
                k=R.randrange(0,s)
                if s>NB and R.random()<0.45: k=R.randrange(NB,s)
                return rx(k,0.12)
            body=[leg() for _ in range(L)]
            if R.random()<0.08: body[R.choice([0,-1])]=roles[s]
            if len(set(body))==1 and body[0]==roles[s]: continue
            ax.append(f'SubObjectPropertyOf(ObjectPropertyChain({" ".join(body)}) {roles[s]})')
    for _ in range(R.choice([0,0,0,1,2])):
        a=R.randrange(0,NR-1); b=R.randrange(a+1,NR)
        ax.append(f'SubObjectPropertyOf({roles[a]} {rx(b,0.3)})')
    if R.random()<0.12: ax.append(f'TransitiveObjectProperty({roles[R.randrange(NR)]})')
    if R.random()<0.1:
        a,b=R.sample(range(NR),2); ax.append(f'InverseObjectProperties({roles[a]} {roles[b]})')
    # a cycle through all classes on base roles, plus extras
    perm=cls[:]; R.shuffle(perm)
    for j,c in enumerate(perm):
        if R.random()<0.85: ax.append(f'SubClassOf({c} ObjectSomeValuesFrom({rx(R.randrange(NB),0.12)} {perm[(j+1)%NC]}))')
    for _ in range(R.randrange(1,NC+1)):
        a=R.choice(cls); b=R.choice(cls)
        ax.append(f'SubClassOf({a} ObjectSomeValuesFrom({rx(R.randrange(NB) if R.random()<0.8 else R.randrange(NR),0.15)} {b}))')
    for _ in range(R.choice([1,2,2,3])):
        a=R.choice(cls); b=R.choice(cls)
        k=R.randrange(NB,NR) if R.random()<0.9 else R.randrange(NR)
        if R.random()<0.6: k=NR-1-R.choice([0,0,1])%NS
        ax.append(f'SubClassOf({a} ObjectAllValuesFrom({rx(k,0.15)} {b}))')
    for _ in range(R.choice([1,1,2])):
        a,b=R.sample(cls,2); ax.append(f'DisjointClasses({a} {b})')
    if R.random()<0.25:
        a,b,c=R.sample(cls,3); ax.append(f'SubClassOf({a} ObjectUnionOf({b} {c}))')
    if R.random()<0.12:
        a,b=R.sample(cls,2); ax.append(f'SubClassOf({a} {b})')
    ax=list(dict.fromkeys(ax))
    with open(f'{out}/n{seed0+i:06d}.ofn','w') as f:
        f.write(H+''.join(f'Declaration(Class({c}))\n' for c in cls)+''.join(f'Declaration(ObjectProperty({r}))\n' for r in roles)+'\n'.join(ax)+'\n)\n')
