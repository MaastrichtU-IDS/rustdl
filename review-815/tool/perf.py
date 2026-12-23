import subprocess,sys,os,json,hashlib,re
from concurrent.futures import ThreadPoolExecutor
H=os.path.expanduser('~/rustdl/sweeps/pr-bins/815-1c2accb1/rustdl'); B=os.path.expanduser('~/rustdl/sweeps/pr-bins/815-base-512ade1d/rustdl')
files=[l.strip() for l in open(sys.argv[1]) if l.strip()]; out=sys.argv[2]; cmd=sys.argv[3]; cap=sys.argv[4]; reps=int(sys.argv[5]); workers=int(sys.argv[6]); cores=sys.argv[7]
envx=dict(kv.split('=') for kv in sys.argv[8:])
def norm(s):
    try:
        j=json.loads(s)
        def strip(o):
            if isinstance(o,dict): return {k:strip(v) for k,v in sorted(o.items()) if not re.search(r'(_ms|elapsed|time|seconds|wall)',k)}
            if isinstance(o,list): return [strip(x) for x in o]
            return o
        return hashlib.md5(json.dumps(strip(j),sort_keys=True).encode()).hexdigest()[:10]
    except Exception: return 'raw:'+hashlib.md5(s.encode()).hexdigest()[:10]
def run(arm,f):
    args={'classify':['classify','--json','--pair-timeout-ms','1000',f],'consistent':['consistent','--json',f]}[cmd] if cmd!='sat' else None
    if cmd.startswith('sat:'): args=['sat',f,cmd[4:]]
    env=dict(os.environ,RAYON_NUM_THREADS='1',**envx)
    p=subprocess.run(['/usr/bin/time','-f','@@%U %S','taskset','-c',cores,'timeout',cap,H if arm=='head' else B]+args,capture_output=True,text=True,env=env)
    m=re.search(r'@@([\d.]+) ([\d.]+)',p.stderr); cpu=float(m.group(1))+float(m.group(2)) if m else -1
    rc=p.returncode
    return rc,cpu,(norm(p.stdout) if rc==0 else 'rc%d'%rc),('#712' in p.stderr)
def one(f):
    rows=[]
    for i in range(reps):
        order=('head','base') if i%2==0 else ('base','head')
        for arm in order:
            rc,cpu,h,n=run(arm,f); rows.append((os.path.basename(f),i,arm,rc,'%.3f'%cpu,h,n))
    return rows
with ThreadPoolExecutor(workers) as ex, open(out,'w') as fo:
    for rows in ex.map(one,files):
        for r in rows: fo.write('\t'.join(map(str,r))+'\n')
        fo.flush()
