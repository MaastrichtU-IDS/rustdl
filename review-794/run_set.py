import json,os,subprocess,sys,glob
H=os.path.expanduser("~/rustdl/sweeps/pr-bins/794-8c2ddca1/rustdl")
def run(path, flag, refire, extra=None, cmd="classify"):
    env={k:v for k,v in os.environ.items() if not k.startswith("RUSTDL_")}
    env["RUSTDL_WEDGE_EQUAL_PARENT_LABELS"]=flag; env["RUSTDL_WEDGE_REFIRE_ALL"]=refire
    env.update(extra or {})
    try:
        out=subprocess.check_output(["taskset","-c","32-39",H,cmd,"--json","--pair-timeout-ms","1000",path],env=env,timeout=60,stderr=subprocess.DEVNULL)
    except subprocess.TimeoutExpired: return None
    except subprocess.CalledProcessError as e: return {"error":e.returncode}
    return json.loads(out)
def us(v): return sorted(x.split("#")[-1] for x in v["unsatisfiable"])
if __name__=="__main__":
    mode=sys.argv[1]
    if mode=="canaries":
        adj={}
        for l in open(os.path.expanduser("~/rustdl/sweeps/review-778/adjudication-152.txt")):
            p=[x.strip() for x in l.split("|")]
            adj[p[0]]=sorted(p[3].split())
        res={}
        for name,exp in adj.items():
            path=os.path.expanduser(f"~/rustdl/sweeps/review-778/canaries/{name}.ofn")
            for flag in "01":
                for refire in "01":
                    v=run(path,flag,refire)
                    if v is None or "error" in v: st="TIMEOUT/ERR"
                    else:
                        a=us(v); fp=sorted(set(a)-set(exp)); miss=sorted(set(exp)-set(a))
                        st=("OK" if not fp and not miss else ("FP:"+",".join(fp) if fp else "")+("MISS:"+",".join(miss) if miss else ""))
                        if not v["consistent"]: st+=" INCONSISTENT"
                        st+=f" inc={v['incomplete']} cg={v['completeness_guaranteed']}"
                    res[(name,flag,refire)]=st
                    print(name,"flag",flag,"refire",refire,st,flush=True)
