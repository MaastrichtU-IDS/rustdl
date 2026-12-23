import sys, json, subprocess, glob, os
binp, *dirs = sys.argv[1:]
tot=fp=miss=ok=0
for d in dirs:
    for f in sorted(glob.glob(d+"/*.ofn")):
        h = f[:-4]+".hermit"
        if not os.path.exists(h): continue
        hv = open(h).read().split()
        p = subprocess.run(["taskset","-c","36-43",binp,"classify","--json","--pair-timeout-ms","1000",f],capture_output=True,text=True,timeout=300)
        try: j=json.loads(p.stdout)
        except Exception as e:
            print("ERR", f, p.stderr[-200:]); continue
        if not j["consistent"]: rv=["INCONSISTENT"]
        else: rv=sorted(x.rsplit("/",1)[-1] for x in j["unsatisfiable"])
        tot+=1
        hs,rs=set(hv),set(rv)
        st = "ok" if hs==rs else ("FP" if rs-hs else "MISS")
        if st=="ok": ok+=1
        elif st=="FP": fp+=1
        else: miss+=1
        print(f"{st:5} {os.path.basename(f)[:-4]:45} hermit={hv} rustdl={rv} inc={j['incomplete']} cg={j['completeness_guaranteed']}")
print(f"TOTAL {tot} ok {ok} FP {fp} MISS {miss}")
