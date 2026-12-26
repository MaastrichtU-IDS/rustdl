# full-closure comparison of two classify --json outputs: python3 -I closure.py A.json B.json
import json,sys,collections
def clo(p):
    j=json.load(open(p)); g=collections.defaultdict(set); T='http://www.w3.org/2002/07/owl#Thing'
    for a,b in j['direct_subsumptions']: g[a].add(b)
    for q in j['equivalent_groups']:
        for a,b in zip(q,q[1:]+q[:1]): g[a].add(b)
    P=set()
    for a in list(g):
        st=[a]; seen=set()
        while st:
            for y in g[st.pop()]:
                if y not in seen: seen.add(y); st.append(y)
        P|={(a,y) for y in seen if y!=a and y!=T}
    return j,P,set(j['unsatisfiable'])
(ja,A,ua),(jb,B,ub)=clo(sys.argv[1]),clo(sys.argv[2])
print(sys.argv[1].split('/')[-1],'vs',sys.argv[2].split('/')[-1],'| direct',len(ja['direct_subsumptions']),len(jb['direct_subsumptions']),'| implied',len(A),len(B),'| only A',len(A-B),'only B',len(B-A),'| empty',len(ua),len(ub),'only A',len(ua-ub),'only B',len(ub-ua),'| consistent',ja['consistent'],jb['consistent'],'undetermined',ja['consistency_undetermined'],jb['consistency_undetermined'],'| prep_timed_out',ja['prep_timed_out'],jb['prep_timed_out'])
for t,x in (('A',A-B),('B',B-A)):
    if x: print('  only',t,*[tuple(i.split('/')[-1] for i in y) for y in sorted(x)[:4]])
