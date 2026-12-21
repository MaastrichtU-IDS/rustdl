import importlib.util,os,sys,json,subprocess,tempfile,collections
from pathlib import Path
spec=importlib.util.spec_from_file_location("c754","scripts/check-wedge-754.py"); m=importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
D=os.path.expanduser("~/rustdl/wt/r794/target/debug/rustdl")
tot=collections.Counter()
with tempfile.TemporaryDirectory() as tmp:
    for path in m.cases(Path(tmp)):
        exp=[] if path.stem=="late1_ctl" else ["G2","P","PM","Q","X"]
        for sab in sys.argv[1:]:
            for refire in "01":
                env={k:v for k,v in os.environ.items() if not k.startswith("RUSTDL_")}
                env.update(RUSTDL_WEDGE_EQUAL_PARENT_LABELS="1",RUSTDL_WEDGE_REFIRE_ALL=refire,R794_SAB=sab)
                try:
                    v=json.loads(subprocess.check_output(["taskset","-c","32-39",D,"classify","--json","--pair-timeout-ms","1000",str(path)],env=env,timeout=60,stderr=subprocess.DEVNULL))
                    st="match" if v["consistent"] and sorted(x.split("#")[-1] for x in v["unsatisfiable"])==exp else "miss"
                except subprocess.TimeoutExpired: st="timeout"
                except subprocess.CalledProcessError: st="crash"
                tot[(sab,refire,st)]+=1
                if st!="match": print(path.stem,sab,refire,st,flush=True)
for k in sorted(tot): print(k,tot[k])
