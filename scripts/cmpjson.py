import json,sys,glob,os
S=sys.argv[1]; tag=sys.argv[2]
def load(p):
    try: v=json.load(open(p))
    except Exception as e: return None
    return v
def content(v):
    return (v["consistent"],tuple(sorted(v["unsatisfiable"])),tuple(sorted(tuple(sorted(g)) for g in v["equivalent_groups"])),tuple(sorted(json.dumps(r,sort_keys=True) for r in v["direct_subsumptions"])))
ref=None
for p in sorted(glob.glob(f"{S}/time/{tag}.*.json")):
    v=load(p); n=os.path.basename(p)
    if v is None: print(n,"NOJSON"); continue
    c=content(v)
    if ref is None: ref=(n,c,v)
    same="same-content" if c==ref[1] else f"DIFF rows {len(set(c[3])-set(ref[1][3]))}+/{len(set(ref[1][3])-set(c[3]))}- unsat {len(c[1])} vs {len(ref[1][1])}"
    flags={k:v[k] for k in ("incomplete","trusted_sat_refutations","consistency_wedge_blocks_reverified","no_verdict_pairs","completeness_guaranteed","relies_on_trusted_consistency")}
    full="fulljson=ref" if v==ref[2] else "fulljson!=ref"
    print(n,"rows",len(c[3]),"unsat",len(c[1]),"eq",len(c[2]),same,full,flags)
