p='crates/owl-dl-tableau/src/hyper.rs'; s=open(p).read()
def r(a,b):
    global s
    assert s.count(a)==1,(s.count(a),a); s=s.replace(a,b)
r('fn mu(n: u32) -> bool {','thread_local!(static OLDER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });\nfn mu(n: u32) -> bool {')
r('''        drop(engine);
        let retry_deadline = budget.map(|slice| Instant::now() + slice);
''','''        drop(engine);
        if mu(50) {
            OLDER.set(true);
            let mut mid = build();
            let r = mid.decide_with_deadline(depth, budget.map(|slice| Instant::now() + slice));
            OLDER.set(false);
            if r != HyperResult::Stalled { return (r, mid); }
        }
        let retry_deadline = budget.map(|slice| Instant::now() + slice);
''')
r('''    fn preserves_guarded_paths(&self, n: HNode, np: HNode, mp: HNode) -> bool {
''','''    fn preserves_guarded_paths(&self, n: HNode, np: HNode, mp: HNode) -> bool {
        if OLDER.get() { return true; }
''')
r('''    fn missing_parent_constraint(&self, child: &HyperNode, blocker: &HyperNode) -> bool {
''','''    fn missing_parent_constraint(&self, child: &HyperNode, blocker: &HyperNode) -> bool {
        if OLDER.get() { return false; }
''')
r('if mu(22) { *refused = true; }','if mu(22) || mu(50) { *refused = true; }')
open(p,'w').write(s)
