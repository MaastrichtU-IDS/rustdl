import sys,subprocess,os
wt=os.path.expanduser('~/rustdl/wt/r823-sab'); S='/tmp/claude-1000/s/013101713635/scratchpad/r823'
L=wt+'/crates/owl-dl-tableau/src/lib.rs'; R=wt+'/crates/owl-dl-tableau/src/regime.rs'
sabs={
 'S1_parent':(L,'|| state.parent_prefixes.iter().any(|&r| missing(yp, xp, r))','|| state.parent_prefixes.iter().any(|&r| false && missing(yp, xp, r))'),
 'S2_grand':(L,'|| state.grandparent_prefixes.iter().any(|&r| {','|| state.grandparent_prefixes.iter().any(|&r| false && {'),
 'S3_mirror':(R,'for (prefix, tail) in [(a, b), (b.flip(), a.flip())] {','for (prefix, tail) in [(a, b)] {'),
 'S4a_triples_first':(R,'(supplied(a, &pairs) || supplied(b, &pairs)).then_some(t)','(supplied(b, &pairs)).then_some(t)'),
 'S4b_triples_last':(R,'(supplied(a, &pairs) || supplied(b, &pairs)).then_some(t)','(supplied(a, &pairs)).then_some(t)'),
 'S4c_triples_eq_pairs':(R,'if supplied(tail, &triples) {','if supplied(tail, &pairs) {'),
 'S5_grand_onesided':(L,'.is_some_and(|xg| self.has_chain_prefix(xg, r))','.is_some_and(|xg| true || self.has_chain_prefix(xg, r))'),
 'S6_supplied_noflip':(R,'.any(|&t| ctx.edge_satisfies(t, role) || ctx.edge_satisfies(t.flip(), role))','.any(|&t| ctx.edge_satisfies(t, role))'),
}
for tag in sys.argv[1:]:
    f,old,new=sabs[tag]
    subprocess.run(['git','-C',wt,'checkout','--','crates'],check=True)
    s=open(f).read(); assert s.count(old)==1,(tag,s.count(old)); open(f,'w').write(s.replace(old,new))
    subprocess.run([S+'/tool/t.sh',tag])
    subprocess.run(['cp',wt+'/target/debug/rustdl',S+'/sabbin/'+tag])
subprocess.run(['git','-C',wt,'checkout','--','crates'],check=True)
print('ALLDONE')
