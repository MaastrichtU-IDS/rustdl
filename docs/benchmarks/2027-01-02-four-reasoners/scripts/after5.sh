#!/usr/bin/env bash
# After recheck5: KM --lenient on the files it rejected, second runs over the first, fin5/ and cmp5L/, then the evaluation.
set -u; cd $HOME/rustdl/sweeps/cmp4; while [ ! -e recheck5.done ]; do sleep 5; done
python3 -I - <<'P'
import glob,json,os
r=sorted(os.path.basename(p)[:-5] for p in glob.glob('cmp5/M/raw/*.meta') if json.load(open(p))['rc'] in (2,3))
os.makedirs('lenparts5',exist_ok=True)
for i in range(0,len(r),10): open(f'lenparts5/p{i//10:03d}','w').write('\n'.join(r[i:i+10])+'\n')
print('lenient',len(r))
P
KMX=--lenient PFX=lenient5 PARTS=$PWD/lenparts5 CORES="42 43 44 45 46 47" bash drive5len.sh
python3 -I - <<'P'
import glob,json,os
n=0
def link(s,d):
    for x in ('.meta','.out','.err','.log'):
        if os.path.lexists(d+x): os.remove(d+x)
        if os.path.exists(s+x): os.symlink(os.path.abspath(s+x),d+x)
O=[os.path.basename(p)[:-5] for p in glob.glob('cmp5/R/raw/*.meta')]
for a in 'RM':
    os.makedirs(f'fin5/{a}/raw',exist_ok=True)
    for o in O: link(f'cmp5/{a}/raw/{o}',f'fin5/{a}/raw/{o}')
for l in open('recheck5.list'):
    a,o,w=l.split()
    if json.load(open(f'recheck5/{a}/raw/{o}.meta'))['rc']!=124: link(f'recheck5/{a}/raw/{o}',f'fin5/{a}/raw/{o}'); n+=1
for a in 'KH':
    if not os.path.lexists(f'fin5/{a}'): os.symlink(os.path.abspath(f'fin/{a}'),f'fin5/{a}')
os.makedirs('cmp5L',exist_ok=True)
for a,t in dict(R='fin5/R',K='fin/K',H='fin/H',M='lenient5/M').items():
    if not os.path.lexists(f'cmp5L/{a}'): os.symlink(os.path.abspath(t),f'cmp5L/{a}')
print('second run counted for',n,'files',len(O))
P
taskset -c 42-47 python3 -I eval4.py fin5 6; taskset -c 42-47 python3 -I eval4.py cmp5L 6
