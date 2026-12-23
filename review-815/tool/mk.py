import os,sys
out=sys.argv[1]
H='Prefix(:=<http://ex/#>)\nOntology(<http://ex/c>\n'
def w(name, ax, classes="Q P X Z D W Y C S E"):
    used=[c for c in classes.split() if any((':'+c+' ' in a) or (':'+c+')' in a) for a in ax)]
    with open(f'{out}/{name}.ofn','w') as f:
        f.write(H+''.join(f'Declaration(Class(:{c}))\n' for c in used)+'\n'.join(ax)+'\n)\n')
def ch(body,sup): return f'SubObjectPropertyOf(ObjectPropertyChain({" ".join(body)}) {sup})'
def ex(a,r,b): return f'SubClassOf(:{a} ObjectSomeValuesFrom({r} :{b}))'
def al(a,r,b): return f'SubClassOf(:{a} ObjectAllValuesFrom({r} :{b}))'
def inv(r): return f'ObjectInverseOf({r})'
DJ='DisjointClasses(:Z :D)'
def both(name, ax):
    w(name, ax+[DJ]); w(name+'_ctl', ax)
# c01 lp3
lp3=[ch([':a',':r'],':t'),ch([':t',':r'],':t2'),ex('Q',':b','P'),ex('P',':r','X'),ex('X',':r','Z'),ex('X',':a','P'),al('X',':t2','D')]
both('c01_lp3',lp3)
# c02 mirrored (all tree edges inverse)
both('c02_mirror',[ch([':r',':a'],':t'),ch([':r',':t'],':t2'),ex('Q',':b','P'),ex('P',inv(':r'),'X'),ex('X',inv(':r'),'Z'),ex('X',inv(':a'),'P'),al('X',inv(':t2'),'D')])
# c02b mirrored chain written with inverse members
both('c02b_mirror_invchain',[ch([inv(':ri'),inv(':ai')],':t') if False else ch([inv(':ai'),inv(':ri')],':t'),ch([':t',inv(':ri')],':t2'),ex('Q',':b','P'),ex('P',inv(':ri'),'X'),ex('X',inv(':ri'),'Z'),ex('X',inv(':ai'),'P'),al('X',':t2','D')])
# c03 subroles
both('c03_subroles',['SubObjectPropertyOf(:a0 :a)','SubObjectPropertyOf(:r0 :r)','SubObjectPropertyOf(:t :tt)',ch([':a',':r'],':t'),ch([':tt',':r'],':t2'),ex('Q',':b','P'),ex('P',':r0','X'),ex('X',':r0','Z'),ex('X',':a0','P'),al('X',':t2','D')])
# c04 inverse inclusions / declared inverses
both('c04_invpairs',['InverseObjectProperties(:a :ai)','InverseObjectProperties(:r :ri)',ch([':a',':r'],':t'),ch([':t',':r'],':t2'),ex('Q',':b','P'),ex('P',inv(':ri'),'X'),ex('X',inv(':ri'),'Z'),ex('X',inv(':ai'),'P'),al('X',':t2','D')])
both('c04b_signed_sub',[f'SubObjectPropertyOf(:q {inv(":r")})',f'SubObjectPropertyOf(:g {inv(":a")})',ch([':a',':r'],':t'),ch([':t',':r'],':t2'),ex('Q',':b','P'),ex('P',inv(':q'),'X'),ex('X',inv(':q'),'Z'),ex('X',inv(':g'),'P'),al('X',':t2','D')])
both('c04c_t2_inverse_reader',['InverseObjectProperties(:t2 :t2i)',ch([':a',':r'],':t'),ch([':t',':r'],':t2'),ex('Q',':b','P'),ex('P',':r','X'),ex('X',':r','Z'),ex('X',':a','P'),al('X',inv(':t2i'),'D')])
# c05 symmetric
both('c05_sym_r',['SymmetricObjectProperty(:r)']+lp3)
both('c05b_sym_a',['SymmetricObjectProperty(:a)']+lp3)
# c06 len3
both('c06_len3',[ch([':a',':r',':r'],':t2'),ex('Q',':b','P'),ex('P',':r','X'),ex('X',':r','Z'),ex('X',':a','P'),al('X',':t2','D')])
# c07 len4 (direct), c08 right-nested, c08b left-nested
base4=[ex('Q',':b','P'),ex('P',':r','Y'),ex('Y',':r','W'),ex('W',':r','Z'),ex('W',':a','P'),al('W',':t3','D')]
both('c07_len4',[ch([':a',':r',':r',':r'],':t3')]+base4)
both('c08_rnest',[ch([':r',':r'],':u'),ch([':r',':u'],':v'),ch([':a',':v'],':t3')]+base4)
both('c08b_lnest',[ch([':a',':r'],':u'),ch([':u',':r'],':v'),ch([':v',':r'],':t3')]+base4)
both('c08c_midnest',[ch([':a',':r'],':u'),ch([':r',':r'],':v'),ch([':u',':v'],':t3')]+base4)
# len5
base5=[ex('Q',':b','P'),ex('P',':r','Y'),ex('Y',':r','C'),ex('C',':r','W'),ex('W',':r','Z'),ex('W',':a','P'),al('W',':t4','D')]
both('c07b_len5',[ch([':a',':r',':r',':r',':r'],':t4')]+base5)
# c09 different sources
both('c09_diffsrc',[ch([':a',':r'],':t'),ch([':t',':r'],':t2'),ex('Q',':b','W'),ex('W',':a','P'),ex('P',':r','X'),ex('X',':r','Z'),ex('X',':a','P'),al('X',':t2','D')])
# c10 transitive mixes
both('c10_trans_r',['TransitiveObjectProperty(:r)']+lp3)
both('c10b_trans_t2',['TransitiveObjectProperty(:t2)']+lp3)
both('c10c_trans_sub_t2',['TransitiveObjectProperty(:s)','SubObjectPropertyOf(:s :t2)']+lp3)
both('c10d_trans_t',['TransitiveObjectProperty(:t)']+lp3)
both('c11_trans_prefix',['SubObjectPropertyOf(:a :t)','TransitiveObjectProperty(:t)',ch([':t',':r'],':t2'),ex('Q',':b','P'),ex('P',':a','X'),ex('X',':a','P'),ex('X',':r','Z'),al('X',':t2','D')])
# pure transitivity late reader (out of scope per PR)
both('c11b_pure_trans',['SubObjectPropertyOf(:a :t)','SubObjectPropertyOf(:r :t)','TransitiveObjectProperty(:t)',ex('Q',':b','P'),ex('P',':r','X'),ex('X',':r','Z'),ex('X',':a','P'),al('X',':t','D')])
# c12 sibling source
both('c12_sibling',[ch([inv(':p'),':a'],':t'),ch([':t',':r'],':t2'),ch([':c',':p'],':g'),ex('Q',':c','P'),ex('P',':p','S'),ex('P',':a','X'),ex('X',':r','Z'),ex('X',':c','P'),al('X',':g','E'),al('E',':t2','D')])
# c12b sibling: the ∀ is written directly on S via g
both('c12b_sibling2',[ch([inv(':p'),':a'],':t'),ch([':t',':r'],':t2'),ex('Q',':b','P'),ex('P',':p','S'),ex('P',':a','X'),ex('X',':r','Z'),ex('X',':b','P'),al('S',':t2','D')])
# c13 right-leg (suffix) variant: r∘a⁻ style where y is middle via outgoing leg
both('c13_updown',[ch([inv(':r'),inv(':a')],':t'),ch([inv(':r'),':t'],':t2'),ex('Q',':b','P'),ex('P',':r','X'),ex('X',':r','Z'),ex('X',':a','P'),al('Z',':t2','D'),'SubClassOf(:X :NX)','DisjointClasses(:NX :D)'][:-2]+['DisjointClasses(:X :D)'])
# c14 two interleaved chains, prefix from great-grandparent
both('c14_deep',[ch([':a',':r'],':t'),ch([':t',':a'],':u'),ch([':u',':r'],':t2'),ex('Q',':b','P'),ex('P',':r','X'),ex('X',':r','Z'),ex('X',':a','P'),al('X',':t2','D')])
# c15 lp3 with a disjunction on the path
both('c15_disj',[ch([':a',':r'],':t'),ch([':t',':r'],':t2'),ex('Q',':b','P'),ex('P',':r','X'),'SubClassOf(:X ObjectUnionOf(ObjectSomeValuesFrom(:r :Z) :E))','SubClassOf(:E ObjectSomeValuesFrom(:r :Z))',ex('X',':a','P'),al('X',':t2','D')])
# c16 reflexive-ish: r∘sup ⊑ sup form
both('c16_leftrec',[ch([':a',':r'],':t'),ch([':t',':r'],':t'),ex('Q',':b','P'),ex('P',':r','X'),ex('X',':r','Y'),ex('Y',':r','Z'),ex('X',':a','P'),al('X',':t','D')])
