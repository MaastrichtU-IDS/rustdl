import sys,os
S=sys.argv[1]
src=open(S+"/fx/review-794/adversarial/stacked.ofn").read()
orig="""SubClassOf(:T3 ObjectAllValuesFrom(ObjectInverseOf(:k) :T2))
SubClassOf(:T2 ObjectAllValuesFrom(ObjectInverseOf(:k) :T1))
SubClassOf(:T1 ObjectAllValuesFrom(ObjectInverseOf(:k) :T0))
"""
assert src.count(orig)==1
# rung i: (Tsrc on child node with Kc) delivers Tdst to parent node with Kp
R=[("T3","K2","T2","K1"),("T2","K1","T1","K0"),("T1","K0","T0","U0")]
ZD="Declaration(Class(:Z))\nDisjointClasses(:Z :K0)\nDisjointClasses(:Z :K1)\nDisjointClasses(:Z :U0)\n"
WD="Declaration(Class(:Wz))\nDisjointClasses(:Wz :K0)\nDisjointClasses(:Wz :K1)\nDisjointClasses(:Wz :K2)\n"
ik="ObjectInverseOf(:k)"
V={}
V["n1_conjdisj"]=lambda s,c,d,p:f"SubClassOf(ObjectIntersectionOf(:{s} :{c}) ObjectAllValuesFrom({ik} ObjectUnionOf(:{d} :Z)))\n"
V["n1b_conjdisj_swapped"]=lambda s,c,d,p:f"SubClassOf(ObjectIntersectionOf(:{c} :{s}) ObjectAllValuesFrom({ik} ObjectUnionOf(:{d} :Z)))\n"
V["n2_parentconj_disj"]=lambda s,c,d,p:f"SubClassOf(ObjectIntersectionOf(:{p} ObjectSomeValuesFrom(:k :{s})) ObjectUnionOf(:{d} :Z))\n"
V["n2b_exleft_disj"]=lambda s,c,d,p:f"SubClassOf(ObjectSomeValuesFrom(:k :{s}) ObjectUnionOf(:{d} :Z))\n"
V["n3_childdisj"]=lambda s,c,d,p:f"SubClassOf(:{s} ObjectUnionOf(ObjectAllValuesFrom({ik} :{d}) :Wz))\n"
V["n4_supermax"]=lambda s,c,d,p:f"SubClassOf(:{s} ObjectIntersectionOf(ObjectSomeValuesFrom({ik} :{d}) :Mx))\n"
V["n5_invfunctional"]=lambda s,c,d,p:f"SubClassOf(:{s} ObjectSomeValuesFrom({ik} :{d}))\n"
V["n6_superrole_max"]=lambda s,c,d,p:f"SubClassOf(:{s} ObjectIntersectionOf(ObjectSomeValuesFrom(:s :{d}) ObjectMaxCardinality(1 :s)))\n"
V["n7_qualmax"]=lambda s,c,d,p:f"SubClassOf(:{s} ObjectIntersectionOf(ObjectSomeValuesFrom({ik} ObjectIntersectionOf(:{d} :{p})) ObjectMaxCardinality(1 {ik} :{p})))\n"
V["n8_splitmax"]=lambda s,c,d,p:f"SubClassOf(:{s} ObjectSomeValuesFrom({ik} :{d}))\nSubClassOf(:{s} ObjectMaxCardinality(1 {ik}))\n"
V["n9_disj3"]=lambda s,c,d,p:f"SubClassOf(:{s} ObjectAllValuesFrom({ik} ObjectUnionOf(:{d} :Z :Z2)))\n"
V["n10_twostep"]=lambda s,c,d,p:f"SubClassOf(:{s} :N{s})\nSubClassOf(:N{s} ObjectAllValuesFrom({ik} :{d}))\n"
V["n11_bothconj"]=lambda s,c,d,p:f"SubClassOf(ObjectIntersectionOf(:{p} ObjectSomeValuesFrom(:k ObjectIntersectionOf(:{s} :{c}))) :{d})\n"
V["n12_min1max"]=lambda s,c,d,p:f"SubClassOf(:{s} ObjectIntersectionOf(ObjectMinCardinality(1 {ik} :{d}) ObjectMaxCardinality(1 {ik})))\n"
V["n13_equivmax"]=lambda s,c,d,p:f"SubClassOf(:{s} ObjectSomeValuesFrom({ik} :{d}))\nSubClassOf(:{s} ObjectMaxCardinality(1 {ik} <http://www.w3.org/2002/07/owl#Thing>))\n"
X={"n1_conjdisj":ZD,"n1b_conjdisj_swapped":ZD,"n2_parentconj_disj":ZD,"n2b_exleft_disj":ZD,"n3_childdisj":WD,
 "n4_supermax":f"Declaration(Class(:Mx))\nSubClassOf(:Mx ObjectMaxCardinality(1 {ik}))\n",
 "n5_invfunctional":"InverseFunctionalObjectProperty(:k)\n",
 "n6_superrole_max":f"Declaration(ObjectProperty(:s))\nSubObjectPropertyOf({ik} :s)\n",
 "n9_disj3":ZD+ZD.replace(":Z ",":Z2 ")}
CTL={ # satisfiable-expected controls: drop the side constraint
 "c1_conjdisj_free":("n1_conjdisj","Declaration(Class(:Z))\n"),
 "c2_parentconj_disj_free":("n2_parentconj_disj","Declaration(Class(:Z))\n"),
 "c3_childdisj_free":("n3_childdisj","Declaration(Class(:Wz))\n"),
 "c4_supermax2":("n4_supermax",f"Declaration(Class(:Mx))\nSubClassOf(:Mx ObjectMaxCardinality(2 {ik}))\n"),
 "c6_superrole_nomax":("n6_superrole_max",f"Declaration(ObjectProperty(:s))\n"),
}
def emit(name,key,extra):
    rules="".join(V[key](*r) for r in R)+extra
    open(f"{S}/r807/adv/{name}.ofn","w").write(src.replace(orig,rules))
for k in V: emit(k,k,X.get(k,""))
for n,(k,e) in CTL.items(): emit(n,k,e)
