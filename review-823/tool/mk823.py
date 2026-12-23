import os,sys
out=sys.argv[1]
H='Prefix(:=<http://ex/#>)\nOntology(<http://ex/c>\n'
def w(name, ax, classes="Q P X Z D W Y C S E K"):
    used=[c for c in classes.split() if any((':'+c+' ' in a) or (':'+c+')' in a) for a in ax)]
    with open(f'{out}/{name}.ofn','w') as f:
        f.write(H+''.join(f'Declaration(Class(:{c}))\n' for c in used)+'\n'.join(ax)+'\n)\n')
def ch(body,sup): return f'SubObjectPropertyOf(ObjectPropertyChain({" ".join(body)}) {sup})'
def ex(a,r,b): return f'SubClassOf(:{a} ObjectSomeValuesFrom({r} :{b}))'
def al(a,r,b): return f'SubClassOf(:{a} ObjectAllValuesFrom({r} :{b}))'
def inv(r): return f'ObjectInverseOf({r})'
def sub(a,b): return f'SubObjectPropertyOf({a} {b})'
DJ='DisjointClasses(:Z :D)'
def both(name, ax, dj=DJ):
    w(name, ax+[dj]); w(name+'_ctl', ax)
base4=[ex('Q',':b','P'),ex('P',':r','Y'),ex('Y',':r','W'),ex('W',':r','Z'),ex('W',':a','P'),al('W',':t3','D')]
base5=[ex('Q',':b','P'),ex('P',':r','Y'),ex('Y',':r','C'),ex('C',':r','W'),ex('W',':r','Z'),ex('W',':a','P'),al('W',':t4','D')]
base6=[ex('Q',':b','P'),ex('P',':r','Y'),ex('Y',':r','C'),ex('C',':r','K'),ex('K',':r','W'),ex('W',':r','Z'),ex('W',':a','P'),al('W',':t4','D')]
# tail whose FIRST leg is long: v = u∘r
both('n01_rnest_ur',[ch([':r',':r'],':u'),ch([':u',':r'],':v'),ch([':a',':v'],':t3')]+base4)
# 4-edge tails (prefix at great-grandparent)
both('n02_tail4_right',[ch([':r',':r'],':u'),ch([':r',':u'],':v'),ch([':r',':v'],':w'),ch([':a',':w'],':t4')]+base5)
both('n02b_tail4_left',[ch([':r',':r'],':u'),ch([':u',':r'],':v'),ch([':v',':r'],':w'),ch([':a',':w'],':t4')]+base5)
both('n02c_tail4_bal',[ch([':r',':r'],':u'),ch([':u',':u'],':w'),ch([':a',':w'],':t4')]+base5)
both('n02d_tail5',[ch([':r',':r'],':u'),ch([':u',':u'],':w'),ch([':r',':w'],':w2'),ch([':a',':w2'],':t4')]+base6)
# recursive tails
both('n03_rec_right',[ch([':r',':r'],':u'),ch([':r',':u'],':u'),ch([':a',':u'],':t3')]+base4)
both('n03b_rec_left',[ch([':r',':r'],':u'),ch([':u',':r'],':u'),ch([':a',':u'],':t3')]+base4)
both('n03c_rec_right5',[ch([':r',':r'],':u'),ch([':r',':u'],':u'),ch([':a',':u'],':t4')]+base5)
both('n03d_rec_right6',[ch([':r',':r'],':u'),ch([':r',':u'],':u'),ch([':a',':u'],':t4')]+base6)
# transitive tails
both('n04_trans_tail3',['TransitiveObjectProperty(:r)',ch([':a',':r'],':t3')]+base4)
both('n04b_trans_sub_tail',['TransitiveObjectProperty(:s)',sub(':r',':s'),ch([':a',':s'],':t3')]+base4)
base3=[ex('Q',':b','P'),ex('P',':r','W'),ex('W',':r','Z'),ex('W',':a','P'),al('W',':t3','D')]
both('n04c_trans_tail2',['TransitiveObjectProperty(:r)',ch([':a',':r'],':t3')]+base3)
both('n04d_trans_in_tail',['TransitiveObjectProperty(:s)',sub(':r',':s'),ch([':r',':s'],':v'),ch([':a',':v'],':t3')]+base4)
# mirrored orientation: every tree edge inverse, reader over inverse
mb4=[ex('Q',':b','P'),ex('P',inv(':r'),'Y'),ex('Y',inv(':r'),'W'),ex('W',inv(':r'),'Z'),ex('W',inv(':a'),'P'),al('W',inv(':t3'),'D')]
both('n05_mirror_rnest',[ch([':r',':r'],':u'),ch([':u',':r'],':v'),ch([':v',':a'],':t3')]+mb4)
both('n05b_mirror_rnest2',[ch([':r',':r'],':u'),ch([':r',':u'],':v'),ch([':v',':a'],':t3')]+mb4)
both('n05c_mirror_mid',[ch([':r',':a'],':u'),ch([':r',':r'],':v'),ch([':v',':u'],':t3')]+mb4)
both('n05d_mirror_tail4',[ch([':r',':r'],':u'),ch([':u',':u'],':w'),ch([':w',':a'],':t4')]+[ex('Q',':b','P'),ex('P',inv(':r'),'Y'),ex('Y',inv(':r'),'C'),ex('C',inv(':r'),'W'),ex('W',inv(':r'),'Z'),ex('W',inv(':a'),'P'),al('W',inv(':t4'),'D')])
# subrole / inverse-declared supply of the tail
both('n06_sub_tail',[ch([':r',':r'],':u0'),sub(':u0',':u'),ch([':r',':u'],':v0'),sub(':v0',':v'),ch([':a',':v'],':t3')]+base4)
both('n06b_invsub_tail',[ch([':r',':r'],':u0'),sub(':u0',inv(':ui')),ch([':r',inv(':ui')],':v0'),sub(':v0',inv(':vi')),ch([':a',inv(':vi')],':t3')]+base4)
both('n06c_invdecl_tail',['InverseObjectProperties(:u :ui)','InverseObjectProperties(:v :vi)',ch([':r',':r'],':u'),ch([':r',inv(':ui')],':v'),ch([':a',inv(':vi')],':t3')]+base4)
both('n06d_chain_into_inverse',[ch([inv(':r'),inv(':r')],':ui'),ch([':r',inv(':ui')],':v'),ch([':a',':v'],':t3')]+base4)
both('n06e_sub_legs',[sub(':r0',':r'),sub(':a0',':a'),ch([':r',':r'],':u'),ch([':r',':u'],':v'),ch([':a',':v'],':t3'),ex('Q',':b','P'),ex('P',':r0','Y'),ex('Y',':r0','W'),ex('W',':r0','Z'),ex('W',':a0','P'),al('W',':t3','D')])
both('n06f_reader_super',[sub(':t3',':tt'),ch([':r',':r'],':u'),ch([':r',':u'],':v'),ch([':a',':v'],':t3')]+base4[:-1]+[al('W',':tt','D')])
both('n06g_reader_max',[ch([':r',':r'],':u'),ch([':r',':u'],':v'),ch([':a',':v'],':t3')]+base4[:-1]+[al('W',':t3','D')])
# prefix is itself derived (long first leg + long tail): (b2∘a) ∘ (r r r)
both('n07_long_both',[ch([':c',':a'],':p'),ch([':r',':r'],':u'),ch([':r',':u'],':v'),ch([':p',':v'],':t3'),ex('Q',':b','P'),ex('P',':r','Y'),ex('Y',':r','W'),ex('W',':r','Z'),ex('W',':c','S'),ex('S',':a','P'),al('W',':t3','D')])
# two-stage: t = a∘u (2-edge tail), then t∘r ⊑ t3 (prefix t derived, lands at W-level)
both('n08_stage',[ch([':r',':r'],':u'),ch([':a',':u'],':t'),ch([':t',':r'],':t3')]+base4)
# different tree-edge roles on tail (r1 r2 r3)
both('n09_mixed_roles',[ch([':r2',':r3'],':u'),ch([':r1',':u'],':v'),ch([':a',':v'],':t3'),ex('Q',':b','P'),ex('P',':r1','Y'),ex('Y',':r2','W'),ex('W',':r3','Z'),ex('W',':a','P'),al('W',':t3','D')])
# a-edge comes from the far side via inverse existential (P asks for an a-predecessor)
both('n10_a_from_child',[ch([':r',':r'],':u'),ch([':r',':u'],':v'),ch([':a',':v'],':t3'),ex('Q',':b','P'),ex('P',':r','Y'),ex('Y',':r','W'),ex('W',':r','Z'),ex('Z',':k','S'),ex('S',':a','P'),al('S',':t3','D')])
# disjunction on the path
both('n11_disj',[ch([':r',':r'],':u'),ch([':r',':u'],':v'),ch([':a',':v'],':t3'),'SubClassOf(:Y ObjectUnionOf(:E :K))','SubClassOf(:E ObjectSomeValuesFrom(:r :W))','SubClassOf(:K ObjectSomeValuesFrom(:r :W))',ex('Q',':b','P'),ex('P',':r','Y'),ex('W',':r','Z'),ex('W',':a','P'),al('W',':t3','D')])
