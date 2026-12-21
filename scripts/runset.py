import json,os,subprocess,sys,glob
def run(binp,path,flag,refire,extra=None):
    env={k:v for k,v in os.environ.items() if not k.startswith("RUSTDL_")}
    if flag is not None: env["RUSTDL_WEDGE_EQUAL_PARENT_LABELS"]=flag
    if refire is not None: env["RUSTDL_WEDGE_REFIRE_ALL"]=refire
    env.update(extra or {})
    try:
        out=subprocess.check_output(["taskset","-c","40-43",binp,"classify","--json","--pair-timeout-ms","1000",path],env=env,timeout=120,stderr=subprocess.DEVNULL)
    except subprocess.TimeoutExpired: return None
    except subprocess.CalledProcessError as e: return {"error":e.returncode}
    return json.loads(out)
def us(v): return sorted(x.split("#")[-1] for x in v["unsatisfiable"])
def hermit(path):
    L=open(path).read().split("\n")
    return sorted(x.strip().lstrip(":").split("#")[-1].rstrip(">") for x in L[1:] if x.strip() and "owl:Nothing" not in x)
if __name__=="__main__":
    mode,binp=sys.argv[1],sys.argv[2]
    cases=[]
    if mode=="canaries":
        d=sys.argv[3]
        for l in open(d+"/adjudication-152.txt"):
            p=[x.strip() for x in l.split("|")]
            cases.append((p[0],d+"/"+p[0]+".ofn",sorted(p[3].split())))
    elif mode=="hermitdir":   # dir of ofn, hermit outputs in sys.argv[4]
        for f in sorted(glob.glob(sys.argv[3]+"/*.ofn")):
            n=os.path.basename(f)[:-4]; cases.append((n,f,hermit(sys.argv[4]+"/"+n+".hermit")))
    tot={}
    for name,path,exp in cases:
        for flag in "01":
            for refire in "01":
                v=run(binp,path,flag,refire)
                if v is None or "error" in v: st="TIMEOUT/ERR"; ok=False; fp=[]
                else:
                    a=us(v); fp=sorted(set(a)-set(exp)); miss=sorted(set(exp)-set(a))
                    ok=not fp and not miss and v["consistent"]
                    st=("OK" if ok else ("FP:"+",".join(fp)+" " if fp else "")+("MISS:"+",".join(miss) if miss else ""))
                    if not v["consistent"]: st+=" INCONSISTENT"
                    st+=f" inc={v['incomplete']} cg={v['completeness_guaranteed']}"
                k=(flag,refire); t=tot.setdefault(k,[0,0,0]); t[0]+=ok; t[1]+=1; t[2]+=bool(fp)
                print(name,"flag",flag,"refire",refire,st,flush=True)
    for k,t in sorted(tot.items()): print("TOTAL flag",k[0],"refire",k[1],f"{t[0]}/{t[1]} fp_files={t[2]}")
