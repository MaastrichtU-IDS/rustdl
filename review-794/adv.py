import sys,os,glob
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from run_set import run,us
exp={"G2","P","PM","Q","X"}
for path in sorted(glob.glob(os.path.join(os.path.dirname(os.path.abspath(__file__)),"../adv794/*.ofn"))):
    name=os.path.basename(path)[:-4]
    e=exp|({"Z"} if name=="adv2_disj" else set())
    for flag in "01":
        for refire in "01":
            v=run(path,flag,refire,{"RUSTDL_WEDGE_BLOCK_VALIDATE":"1"})
            if v is None: print(name,flag,refire,"TIMEOUT"); continue
            a=set(us(v)); w=v["wedge_block_validation"]
            print(f"{name:16} flag={flag} refire={refire} unsat={','.join(sorted(a)):14} miss={','.join(sorted(e-a)) or '-':10} fp={','.join(sorted(a-e)) or '-'} cons={v['consistent']} inc={v['incomplete']} cg={v['completeness_guaranteed']} tsr={v['trusted_sat_refutations']} exits={w['sat_exits']}/{w['validated']}/{w['invalid']} flagged={len(w.get('flagged_sat_classes',[]))}")
