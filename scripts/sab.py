import sys
S,which=sys.argv[1],sys.argv[2]
t=open(S+"/hyper.head.rs").read()
def rep(a,b):
    global t
    assert t.count(a)==1,(which,a[:40],t.count(a)); t=t.replace(a,b)
if which=="s0": t=open(S+"/hyper.base.rs").read()
elif which=="s1": # drop the non-Horn anchor loop
    rep("&& blocker.has(label)\n                && !child.has(label)","&& false && blocker.has(label)\n                && !child.has(label)")
elif which=="s2": # drop the functional reverse-witness branch
    rep("return missing(filler)\n","return false && missing(filler)\n")
elif which=="s3": # ignore extra class premises (back to two-atom bodies)
    rep("        let mut trigger = false;\n        for atom in &clause.body {","        if clause.body.len() != 2 { return false; }\n        let mut trigger = false;\n        for atom in &clause.body {")
elif which=="e1": # experiment: scan every non-Horn clause with every surplus label, not only the X anchor
    rep("""            if let Some(label) = anchor
                && blocker.has(label)
                && !child.has(label)
                && self.may_deliver_parent_label(ci, edge, label, blocker, parent, candidate)
            {""","""            let _ = anchor;
            if blocker.labels.iter().any(|&label| {
                !child.has(label)
                    && self.may_deliver_parent_label(ci, edge, label, blocker, parent, candidate)
            }) {""")
open(sys.argv[3],"w").write(t)
