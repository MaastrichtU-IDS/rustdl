import subprocess,sys,os,re,glob,json
from concurrent.futures import ThreadPoolExecutor
H=os.path.expanduser('~/rustdl/sweeps/pr-bins/823-77be08a8/rustdl'); B=os.path.expanduser('~/rustdl/sweeps/flip754b/bin/rustdl-main-01843433')
d=sys.argv[1]; out=sys.argv[2]; cores=sys.argv[3]
cfgs={'def':{}, 'cap1':{'RUSTDL_NONSIMPLE_MAX_STATES':'1'}}
if len(sys.argv)>4: cfgs={k:cfgs[k] for k in sys.argv[4].split(',')}
def one(job):
    f,c,arm,cfg=job
    env=dict(os.environ, RAYON_NUM_THREADS='1', **cfgs[cfg])
    try:
        p=subprocess.run(['taskset','-c',cores,'timeout','10',H if arm=='head' else B,'sat',f,'http://ex/#'+c],capture_output=True,text=True,env=env)
        o=p.stdout.strip().split('\n')[0] if p.stdout.strip() else f'rc{p.returncode}:'+p.stderr.strip()[:80].replace('\n',' ')
        note='#712' in p.stderr
    except Exception as e: o='EXC';note=False
    return (os.path.basename(f),c,arm,cfg,o,note)
jobs=[]
for f in sorted(glob.glob(d+'/*.ofn')):
    cl=re.findall(r'Declaration\(Class\(:(\w+)\)\)',open(f).read())
    for c in cl:
        for arm in ('head','base'):
            for cfg in cfgs: jobs.append((f,c,arm,cfg))
with ThreadPoolExecutor(int(sys.argv[5]) if len(sys.argv)>5 else 4) as ex, open(out,'w') as fo:
    for r in ex.map(one,jobs): fo.write('\t'.join(map(str,r))+'\n')
