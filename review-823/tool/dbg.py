import subprocess,sys,os,re,glob,collections
from concurrent.futures import ThreadPoolExecutor
D='/tmp/claude-1000/s/013101713635/scratchpad/r823/sabbin/head'
jobs=[]
for f in sys.argv[1:]:
    for c in re.findall(r'Declaration\(Class\(:(\w+)\)\)',open(f).read()): jobs.append((f,c))
def one(j):
    f,c=j; p=subprocess.run(['taskset','-c','44-47','timeout','30',D,'sat',f,'http://ex/#'+c],capture_output=True,text=True,env=dict(os.environ,RUSTDL_NONSIMPLE_MAX_STATES='1',RAYON_NUM_THREADS='1'))
    return (f,c,p.returncode,'panicked' in p.stderr, p.stdout.strip().split('\n')[0] if p.stdout.strip() else '')
with ThreadPoolExecutor(3) as ex: R=list(ex.map(one,jobs))
print(len(R),collections.Counter((r[2],r[3],r[4]) for r in R))
for r in R:
    if r[3]: print('PANIC',r)
