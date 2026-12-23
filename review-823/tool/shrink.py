import subprocess,os,sys,re
H=os.path.expanduser('~/rustdl/sweeps/pr-bins/823-77be08a8/rustdl'); B=os.path.expanduser('~/rustdl/sweeps/flip754b/bin/rustdl-main-01843433')
src=sys.argv[1]; cls=sys.argv[2]; out=sys.argv[3]
L=open(src).read().split('\n')
hdr=[l for l in L if l.startswith(('Prefix','Ontology','Declaration'))]; ax=[l for l in L if l and not l.startswith(('Prefix','Ontology','Declaration',')'))]
def run(b,f,t):
    try:
        p=subprocess.run(['taskset','-c','44-47','timeout',str(t),b,'sat',f,'http://ex/#'+cls],capture_output=True,text=True)
        return p.stdout.strip().split('\n')[0] if p.returncode==0 else 'rc%d'%p.returncode
    except Exception as e: return 'exc'
def bad(a):
    open(out,'w').write('\n'.join(hdr+a+[')',''])) 
    return run(B,out,5)=='sat' and run(H,out,12)=='rc124'
assert bad(ax)
i=0
while i<len(ax):
    t=ax[:i]+ax[i+1:]
    if bad(t): ax=t
    else: i+=1
assert bad(ax); print('\n'.join(ax))
