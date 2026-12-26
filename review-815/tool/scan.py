import subprocess,sys,os,glob,time,threading
from concurrent.futures import ThreadPoolExecutor
H=os.path.expanduser('~/rustdl/sweeps/pr-bins/815-1c2accb1/rustdl')
files=[l.strip() for l in open(sys.argv[1])]
def one(f):
    env=dict(os.environ,RAYON_NUM_THREADS='1',RUSTDL_NONSIMPLE_REPORT='1')
    p=subprocess.Popen(['taskset','-c','36-39',H,'classify','--pair-timeout-ms','1',f],stdout=subprocess.DEVNULL,stderr=subprocess.PIPE,text=True,env=env)
    t=threading.Timer(8,p.kill); t.start(); line=''
    for l in p.stderr:
        if l.startswith('nonsimple:'): line=l.strip(); break
    p.kill(); t.cancel(); p.wait()
    return os.path.basename(f)+'\t'+line
with ThreadPoolExecutor(4) as ex, open(sys.argv[2],'w') as fo:
    for r in ex.map(one,files): fo.write(r+'\n'); fo.flush()
