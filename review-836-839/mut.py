p='crates/owl-dl-tableau/src/hyper.rs'; s=open(p).read()
def r(a,b,n=1):
    global s
    assert s.count(a)==n,(s.count(a),a); s=s.replace(a,b)
s=s.replace('/// Precompute one clause\'s [`ClauseMatchPlan`]','fn mu(n: u32) -> bool {\n    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();\n    *M.get_or_init(|| std::env::var("RVMUT").ok().and_then(|v| v.parse().ok()).unwrap_or(0)) == n\n}\n\n/// Precompute one clause\'s [`ClauseMatchPlan`]',1)
# 836
r('''            if guarded(source) && !candidate.is_some_and(guarded) {
                hit.set(true);''','''            if guarded(source) && !candidate.is_some_and(guarded) {
                if !mu(1) { hit.set(true); }''')
r('            && self.preserves_guarded_paths(n, np, mp)\n','            && (mu(2) || self.preserves_guarded_paths(n, np, mp))\n')
r('if !RECHECK && !self.preserves_guarded_paths(n, np, mp) {','if !RECHECK && !mu(3) && !self.preserves_guarded_paths(n, np, mp) {')
r('''                            // Share #808's per-failed-scan budget across candidates.
                            *refused = true;''','''                            // Share #808's per-failed-scan budget across candidates.
                            if !mu(4) { *refused = true; }''')
r('let guarded = |k: HNode| plan.x_classes.iter().all(|&a| self.nodes[k.index()].has(a));','let guarded = |k: HNode| if mu(5) { plan.x_classes.iter().any(|&a| self.nodes[k.index()].has(a)) } else { plan.x_classes.iter().all(|&a| self.nodes[k.index()].has(a)) };')
r('other.parent.filter(|_| other.parent_role == Some(first))','other.parent.filter(|_| mu(6) || other.parent_role == Some(first))')
r('''    if cl.head.is_empty()
        && let Some(p) = &plan
    {
        sink.push_guarded_path''','''    if (mu(7) || cl.head.is_empty())
        && let Some(p) = &plan
    {
        sink.push_guarded_path''')
r('in base.get(&key).into_iter().chain(extra.get(&key)).flatten() {\n            let plan','in base.get(&key).into_iter().chain(extra.get(&key).filter(|_| !mu(8))).flatten() {\n            let plan')
r('for (i, pair) in plan.order.windows(2).enumerate() {','for (i, pair) in plan.order.windows(2).enumerate().filter(|(i, _)| !(mu(9) && i + 2 < plan.order.len()) && !(mu(10) && i + 2 == plan.order.len())) {')
# 839
r('''            && self.missing_parent_constraint(child, blocker)
        {
            hit.set(true);
            *obligation = true;''','''            && !mu(20) && self.missing_parent_constraint(child, blocker)
        {
            if !mu(21) { hit.set(true); }
            if mu(22) { *refused = true; } else if !mu(23) { *obligation = true; }''')
r('matches!(*a, Atom::Class(c, v) if v == target && !home.has(c)))','matches!(*a, Atom::Class(c, v) if v == target && !home.has(c) && !mu(24)))')
r('''                || !rule
                    .body
                    .iter()
                    .any(|a| matches!(*a, Atom::Class(c, v) if v != target && !child.has(c)))''','''                || !mu(25) && !rule
                    .body
                    .iter()
                    .any(|a| matches!(*a, Atom::Class(c, v) if v != target && !child.has(c)))''')
r('for sub in h.signed_sub_roles(edge).filter(|&r| r != edge) {\n                sink.push_parent','for sub in h.signed_sub_roles(edge).filter(|&r| r != edge && !mu(26)) {\n                sink.push_parent')
r('''                                k == 1
                                    && q.is_none()''','''                                (k == 1 || mu(27))
                                    && (q.is_none() || mu(28))''')
r('if competes(home) && !competes(peer) {','if competes(home) && (mu(29) || !competes(peer)) {')
r('!self.nodes[source.index()].has(filler)\n','(mu(30) || !self.nodes[source.index()].has(filler))\n')
r('if !home.at_most.contains(&bound) && peer.at_most.contains(&bound) {','if (mu(31) || !home.at_most.contains(&bound)) && (mu(32) || peer.at_most.contains(&bound)) {')
r('let edge = if from == *target { role } else { role.flip() };\n        sink.push_parent','let edge = if from == *target || mu(33) { role } else { role.flip() };\n        sink.push_parent')
r('''        if np == mp {
            return false;
        }
        let home = &self.nodes[np.index()];''','''        if np == mp && !mu(34) {
            return false;
        }
        let home = &self.nodes[np.index()];''')
r('''            .chain(extra.get(&edge))
            .flatten()
        {
            let rule''','''            .chain(extra.get(&edge).filter(|_| !mu(35)))
            .flatten()
        {
            let rule''')
r('&& role_matches(role, r, self.sub_roles.as_ref())\n                            })','&& (mu(36) || role_matches(role, r, self.sub_roles.as_ref()))\n                            })')
r('role_matches(incoming.flip(), r, self.sub_roles.as_ref())\n                                    && (mu(36)','(mu(37) || role_matches(incoming.flip(), r, self.sub_roles.as_ref()))\n                                    && (mu(36)')
open(p,'w').write(s)
