import subprocess,sys,os,re,statistics
H=os.path.expanduser('~/rustdl/sweeps/pr-bins/823-77be08a8/rustdl'); B=os.path.expanduser('~/rustdl/sweeps/flip754b/bin/rustdl-main-01843433')
out=sys.argv[1]; reps=int(sys.argv[2]); cap=sys.argv[3]; envx=dict(kv.split('=') for kv in sys.argv[4].split(',') if kv); files=sys.argv[5:]
def run(arm,f):
    env=dict(os.environ,RAYON_NUM_THREADS='1',**envx)
    p=subprocess.run(['/usr/bin/time','-f','@@%U %S %M','taskset','-c','44-47','timeout',cap,H if arm=='head' else B,'sat',f,'http://ex/#Q'],capture_output=True,text=True,env=env)
    m=re.search(r'@@([\d.]+) ([\d.]+) (\d+)',p.stderr)
    o=p.stdout.strip().split('\n')[0] if p.stdout.strip() else 'rc%d'%p.returncode
    if '#712' in p.stderr: o+='*'
    if 'no verdict' in p.stderr.lower() or 'node cap' in p.stderr.lower(): o+='!'
    return o,float(m.group(1))+float(m.group(2)),int(m.group(3))/1024
with open(out,'a') as fo:
    for f in files:
        r={'head':[],'base':[]}
        for i in range(reps):
            for arm in (('base','head') if i%2==0 else ('head','base')):
                r[arm].append(run(arm,f))
        def s(a): return '%s cpu=%.3f [%.3f-%.3f] rss=%.1f'%('/'.join(sorted(set(x[0] for x in r[a]))),statistics.median(x[1] for x in r[a]),min(x[1] for x in r[a]),max(x[1] for x in r[a]),statistics.median(x[2] for x in r[a]))
        line='%s\t%s\tbase %s\thead %s'%(os.path.basename(f),sys.argv[4],s('base'),s('head')); print(line,flush=True); fo.write(line+'\n')
