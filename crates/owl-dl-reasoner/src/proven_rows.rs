//! Classes whose saturation row is provably complete, so that `classify` need not run
//! their per-class wedge search (`RUSTDL_SKIP_PROVEN_SEARCHES=1`, experimental,
//! **default OFF**).
//!
//! The ontology-wide gate ([`crate::classify::saturator_complete_fragment`]) refuses a
//! file as soon as one axiom is outside the saturator's fragment, even when that axiom
//! cannot say anything about most classes. This module applies the same gate to the part
//! of the ontology that can say something about a class.
//!
//! # The argument
//!
//! `O` is the converted ontology (`InternalOntology::axioms`), the input of the saturator
//! and of the wedge alike. A *symbol* is a named class or a role id.
//!
//! **1. Modules.** Take a set `L` of symbols and call them live. A concept is *possibly
//! non-empty* under `L` as computed by [`Compiler::concept`]: an atom iff it is live, `⊓`
//! iff every operand is, `⊔` iff some operand is, `∃r.D`, `≥n r.D` (`n ≥ 1`) and `Self(r)`
//! iff `r` is live (and `D` is possibly non-empty), `⊥` never, everything else (`⊤`, `¬`,
//! `∀`, `≤`, `≥0`, nominals) always. By induction, a concept that is not possibly non-empty
//! *is* empty in every interpretation that makes the symbols outside `L` empty. An axiom
//! is *active* when the condition in [`Compiler::axiom`] holds; each condition is chosen so
//! that an inactive axiom is TRUE in every such interpretation (`D ⊑ E` with `D` empty, a
//! domain, range or characteristic of an empty role, a chain with an empty link, a
//! disjointness with at most one non-empty member). `L` is *closed* when the whole
//! signature of every active axiom is live. `M(C)` is the set of active axioms of the
//! least closed set containing `C`. The construction is monotone in the seed.
//!
//! **2. A module decides its classes.** Let `L` be closed, `C ∈ L`, and `M` its active
//! axioms. If `I ⊨ M` with `x ∈ C \ D`, change `I` to make every symbol outside `L` empty.
//! `M` mentions none of them, so `M` still holds and `x ∈ C`; `x ∉ D` still holds, since
//! `D` is unchanged or empty; and every other axiom of `O` holds by 1. So `O ⊨ C ⊑ D`
//! implies `M ⊨ C ⊑ D`, and `C` is unsatisfiable in `O` only if it is in `M`. The converse
//! is monotonicity. For `D ∉ L`, `C ⊑ D` holds only when `C` is unsatisfiable.
//!
//! **3. From the module to rows.** That `M(C)` is in the saturator's fragment says nothing
//! yet about the closure `classify` holds, which was computed from ALL of `O` (other
//! lowerings, joins, marker names, orders). Instead of arguing that every module derivation
//! survives there, this module **saturates the modules on their own**. Let `U` be the union
//! of the modules of the certified classes. `M(C) ⊆ U ⊆ O`, so by 2 and monotonicity
//! `U ⊨ C ⊑ D` iff `O ⊨ C ⊑ D`. `U` must pass the shipped gate, called unchanged on `U` as
//! an ontology, and the lowering's own drop recorder must be empty for it. The closure of
//! `U` then has exactly the superclasses of `C`, on the same contract as `classify`'s
//! saturation fast path, which runs the same `saturate` on the same kind of input.
//!
//! **4. Check against the closure in use.** Later phases read the whole-ontology closure
//! too. A class is certified only if its row there is the same as in the closure of `U`.
//! A missing entry refuses the class. An extra entry contradicts the argument (both
//! closures are sound), so it refuses every class.
//!
//! # Assumptions, and where each is checked
//!
//! - *The gate's contract*: an ontology that `saturator_complete_fragment` admits is
//!   classified completely by the saturator. Not proved here; it is what the default fast
//!   path already rests on. The certificate cannot be stronger.
//! - *No axiom has a meaning beyond the IR's.* Three things do, and are refused: the
//!   universal roles, which cannot be empty ([`ontology_refusal`]); data ranges (`DKey`
//!   atoms), which have fixed extensions, and roles used with one ([`Compiler::is_data`]);
//!   restrictions on non-simple roles outside OWL 2 DL ([`ontology_refusal`]).
//! - *`O` says everything the input says.* Any dropped or approximated axiom refuses the
//!   ontology ([`ontology_refusal`]).
//! - *Both saturations finished.* `classify` returns before this point when its own was
//!   cut; a cut saturation of `U` refuses every class.
//! - *Every axiom shape is known here.* [`Compiler::axiom`] matches without a wildcard.
//!   Shapes with no activation condition (assertions, reflexivity) are always active, and
//!   the gate decides whether they block.
//!
//! The blocking test per axiom is the gate's own `is_saturator_axiom`, called with no
//! functional role, so functional and inverse functional roles always block: the gate
//! admits them only without disjointness, a condition on the whole set.
//!
//! # Cost
//!
//! Activation is a threshold circuit: every symbol, left-hand concept and axiom is a node
//! that turns live when enough of its inputs have. An exploration costs about the size of
//! the module it finds. Classes with a large module share a few growing live sets, first
//! fit; one that fits none of them is explored alone. A total budget
//! ([`WALK_FACTOR`]) proportional to the size of the circuit bounds the sum; classes left
//! over are refused. A blocking axiom that is always active is found by one scan before
//! anything is built.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use owl_dl_core::ontology::{Axiom, InternalOntology, SubRolePath};
use owl_dl_core::top_bottom_roles::{OWL_TOP_DATA_PROPERTY, OWL_TOP_OBJECT_PROPERTY};
use owl_dl_core::{ClassId, ConceptExpr, ConceptId, Role, is_dkey_iri};
use owl_dl_saturation::Subsumers;

use crate::LabelOracle;
use crate::classify::{BareRoleDecls, is_saturator_axiom, saturator_complete_fragment};

/// `RUSTDL_SKIP_PROVEN_SEARCHES=1`: skip the per-class wedge search of the classes this
/// module certifies. Experimental, **default OFF**. It does not affect
/// `completeness_guaranteed`.
#[must_use]
pub fn skip_proven_searches_enabled() -> bool {
    std::env::var_os("RUSTDL_SKIP_PROVEN_SEARCHES").is_some_and(|v| v == "1")
}

/// Edges walked over all explorations, as a multiple of the circuit's edges.
const WALK_FACTOR: usize = 64;

/// Steps within which most modules are explored in full. Larger ones are likely to share
/// most of their size with others.
const SMALL_WALK: usize = 512;

/// Steps after which a class does not fit a shared set.
const SHARED_WALK: usize = 8_192;

/// How many growing live sets classes with large modules are packed into, first fit.
const SHARED_SETS: usize = 4;

/// A shared set that this many classes in a row did not fit is dropped; the next class that
/// passes alone starts a new one. One early class can make a set useless for all others.
const MAX_MISSES: usize = 32;

/// Saturating `U` pays only when it replaces enough searches: at most this many axioms
/// per certified class.
const MAX_AXIOMS_PER_CLASS: usize = 1_000;

/// What the certificate says, by class id.
#[derive(Default)]
pub(crate) struct ProvenRows {
    oracles: Vec<Option<LabelOracle>>,
    /// Classes certified.
    pub(crate) certified: usize,
    /// Classes with a module inside the fragment, before the rows were compared.
    pub(crate) candidates: usize,
    /// Classes whose module was found by growing a shared set.
    pub(crate) shared: usize,
    /// Whether the walk budget ran out, so that some classes were never tried.
    pub(crate) budget_spent: bool,
    /// Why nothing was certified, when something other than the modules decided it.
    pub(crate) refusal: Option<&'static str>,
}

impl ProvenRows {
    fn refused(why: &'static str) -> Self {
        Self {
            refusal: Some(why),
            ..Self::default()
        }
    }

    /// The label oracle of a certified class. `Sat { labels }` holds the EXACT set of
    /// named superclasses, all of them in the whole-ontology closure too, so later phases
    /// neither probe a label (it is a closure hit) nor lose anything by pruning the rest.
    pub(crate) fn oracle(&self, c: ClassId) -> Option<&LabelOracle> {
        self.oracles.get(c.index() as usize)?.as_ref()
    }
}

/// Certify what can be certified. `closure` is the finished closure of `internal`.
pub(crate) fn proven_rows(
    internal: &InternalOntology,
    closure: &Subsumers,
    deadline: Option<Instant>,
) -> ProvenRows {
    if let Some(why) = ontology_refusal(internal, closure) {
        return ProvenRows::refused(why);
    }
    let modules = match Modules::extract(internal) {
        Ok(m) => m,
        Err(why) => return ProvenRows::refused(why),
    };
    let candidates = modules.classes.iter().filter(|&&c| c).count();
    if candidates == 0 {
        return ProvenRows::default();
    }
    if modules.axioms.len() > candidates.saturating_mul(MAX_AXIOMS_PER_CLASS) {
        return ProvenRows::refused("too few classes for the size of their modules");
    }
    // `U`, with the vocabulary and pool of `O`, so that ids agree. A larger pool can only
    // make the gate stricter (`BareRoleDecls`).
    let union = InternalOntology {
        vocabulary: internal.vocabulary.clone(),
        concepts: internal.concepts.clone(),
        axioms: modules
            .axioms
            .iter()
            .map(|&i| internal.axioms[i].clone())
            .collect(),
        ..InternalOntology::default()
    };
    if !saturator_complete_fragment(&union) {
        return ProvenRows::refused("the union of the modules is outside the fragment");
    }
    if !owl_dl_saturation::unlowered_el_constructs(&union).is_empty() {
        return ProvenRows::refused("the saturator drops part of a module");
    }
    let (exact, cut) = owl_dl_saturation::saturate_with_deadline(&union, deadline);
    if cut {
        return ProvenRows::refused("deadline while saturating the modules");
    }
    if exact.globally_inconsistent() || exact.top_is_unsat() {
        return ProvenRows::refused("the global axioms are inconsistent");
    }
    ProvenRows {
        candidates,
        shared: modules.shared,
        budget_spent: modules.budget_spent,
        ..compare_rows(&modules.classes, closure, &exact)
    }
}

/// Step 4 of the module documentation.
fn compare_rows(candidates: &[bool], closure: &Subsumers, exact: &Subsumers) -> ProvenRows {
    let named = |s: &Subsumers, c: ClassId| {
        let mut row = s.subsumers_of(c);
        row.retain(|d| (d.index() as usize) < candidates.len());
        row
    };
    let mut out = ProvenRows {
        oracles: vec![None; candidates.len()],
        ..ProvenRows::default()
    };
    for (i, _) in candidates.iter().enumerate().filter(|(_, ok)| **ok) {
        let c = ClassId::new(u32::try_from(i).expect("class id fits in u32"));
        let oracle = match (exact.is_unsatisfiable(c), closure.is_unsatisfiable(c)) {
            (true, true) => LabelOracle::Unsat {
                guard_refused: false,
            },
            (true, false) => continue,
            (false, true) => return ProvenRows::refused("the closures disagree"),
            (false, false) => {
                let (whole, labels) = (named(closure, c), named(exact, c));
                if whole != labels {
                    let labels: HashSet<ClassId> = labels.into_iter().collect();
                    if whole.iter().any(|d| !labels.contains(d)) {
                        return ProvenRows::refused("the closures disagree");
                    }
                    continue;
                }
                LabelOracle::Sat {
                    labels: labels.into_iter().collect(),
                    derived_sups: Vec::new(),
                    abox_blind: false,
                    block_flagged: false,
                    origin: crate::LabelOrigin::ProvenRow,
                }
            }
        };
        out.oracles[i] = Some(oracle);
        out.certified += 1;
    }
    out
}

/// Reasons to refuse every class that need no look at the axioms.
fn ontology_refusal(internal: &InternalOntology, closure: &Subsumers) -> Option<&'static str> {
    if !internal.dropped.is_empty() {
        return Some("conversion dropped or approximated an axiom");
    }
    if internal.nonsimple_out_of_profile > 0 {
        return Some("a restriction on a non-simple role");
    }
    if internal.collapsed_operands.class_disjointness > 0 {
        return Some("a disjointness axiom repeats a class");
    }
    let universal = [OWL_TOP_OBJECT_PROPERTY, OWL_TOP_DATA_PROPERTY]
        .iter()
        .any(|iri| internal.vocabulary.role_id(iri).is_some());
    if universal || internal.universal_role_folds > 0 {
        return Some("a universal role");
    }
    if closure.globally_inconsistent() || closure.top_is_unsat() {
        return Some("the ontology is inconsistent");
    }
    None
}

/// When a node turns live.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum When {
    Always,
    Never,
    Node(u32),
}

/// Turns the ontology into the activation circuit.
struct Compiler<'a> {
    internal: &'a InternalOntology,
    num_classes: usize,
    /// Input count at which a node turns live. Symbols come first: classes, then roles.
    threshold: Vec<u32>,
    edges: Vec<(u32, u32)>,
    /// Nodes that need ALL of several inputs, with those inputs. They have no edges.
    conjunctions: Vec<(u32, Vec<u32>)>,
    memo: HashMap<ConceptId, When>,
    dkey: Vec<bool>,
    data_role: Vec<bool>,
}

impl<'a> Compiler<'a> {
    fn new(internal: &'a InternalOntology) -> Self {
        let num_classes = internal.vocabulary.num_classes();
        let num_roles = internal.vocabulary.num_roles();
        let mut this = Self {
            internal,
            num_classes,
            threshold: vec![1; num_classes + num_roles],
            edges: Vec::new(),
            conjunctions: Vec::new(),
            memo: HashMap::new(),
            dkey: internal
                .vocabulary
                .classes()
                .map(|(_, iri)| is_dkey_iri(iri))
                .collect(),
            data_role: vec![false; num_roles],
        };
        if this.dkey.contains(&true) {
            this.find_data_roles();
        }
        this
    }

    /// Roles used with a data range anywhere, by a concept or a range axiom.
    fn find_data_roles(&mut self) {
        let mut found: Vec<Role> = Vec::new();
        for (_, expr) in self.internal.concepts.iter_with_ids() {
            if let ConceptExpr::Some(r, f)
            | ConceptExpr::All(r, f)
            | ConceptExpr::Min(_, r, f)
            | ConceptExpr::Max(_, r, f) = expr
                && self.mentions_dkey(*f)
            {
                found.push(*r);
            }
        }
        for ax in &self.internal.axioms {
            if let Axiom::ObjectPropertyRange { role, range } = ax
                && self.mentions_dkey(*range)
            {
                found.push(*role);
            }
        }
        for r in found {
            self.data_role[r.role_id().index() as usize] = true;
        }
    }

    fn mentions_dkey(&self, c: ConceptId) -> bool {
        let mut symbols = Vec::new();
        self.concept_signature(c, &mut symbols);
        symbols
            .iter()
            .any(|&s| self.dkey.get(s as usize).copied().unwrap_or(false))
    }

    /// Whether a symbol is a data range or a role used with one.
    fn is_data(&self, symbol: u32) -> bool {
        let s = symbol as usize;
        if s < self.num_classes {
            self.dkey[s]
        } else {
            self.data_role[s - self.num_classes]
        }
    }

    fn role(&self, r: Role) -> u32 {
        u32::try_from(self.num_classes + r.role_id().index() as usize).expect("ids fit in u32")
    }

    /// A node that turns live when `need` of `inputs` are. Repeated inputs count
    /// repeatedly, which can only turn it live earlier.
    fn gate(&mut self, need: usize, inputs: &[When]) -> When {
        let always = inputs.iter().filter(|w| **w == When::Always).count();
        let nodes: Vec<u32> = inputs
            .iter()
            .filter_map(|w| match w {
                When::Node(n) => Some(*n),
                When::Always | When::Never => None,
            })
            .collect();
        let need = need.saturating_sub(always);
        if need == 0 {
            return When::Always;
        }
        if nodes.len() < need {
            return When::Never;
        }
        if let [only] = nodes[..] {
            return When::Node(only);
        }
        When::Node(self.node(need, &nodes))
    }

    fn node(&mut self, need: usize, inputs: &[u32]) -> u32 {
        let id = u32::try_from(self.threshold.len()).expect("circuit fits in u32");
        self.threshold
            .push(u32::try_from(need).expect("circuit fits in u32"));
        if need > 1 && need == inputs.len() {
            self.conjunctions.push((id, inputs.to_vec()));
        } else {
            self.edges.extend(inputs.iter().map(|&n| (n, id)));
        }
        id
    }

    /// When `c` is possibly non-empty.
    fn concept(&mut self, c: ConceptId) -> When {
        if let Some(&w) = self.memo.get(&c) {
            return w;
        }
        let internal = self.internal;
        let w = owl_dl_core::nesting::deep(|| match internal.concepts.get(c) {
            ConceptExpr::Atomic(id) => When::Node(id.index()),
            ConceptExpr::Bot => When::Never,
            ConceptExpr::And(ops) => {
                let inputs: Vec<When> = ops.iter().map(|&x| self.concept(x)).collect();
                self.gate(inputs.len(), &inputs)
            }
            ConceptExpr::Or(ops) => {
                let inputs: Vec<When> = ops.iter().map(|&x| self.concept(x)).collect();
                self.gate(1, &inputs)
            }
            ConceptExpr::Some(r, f) | ConceptExpr::Min(1.., r, f) => {
                let inputs = [When::Node(self.role(*r)), self.concept(*f)];
                self.gate(2, &inputs)
            }
            ConceptExpr::SelfRestriction(r) => When::Node(self.role(*r)),
            ConceptExpr::Top
            | ConceptExpr::Not(_)
            | ConceptExpr::All(..)
            | ConceptExpr::Min(0, ..)
            | ConceptExpr::Max(..)
            | ConceptExpr::Nominal(_) => When::Always,
        });
        self.memo.insert(c, w);
        w
    }

    /// When an axiom is active. `None`: a declaration, which says nothing.
    fn axiom(&mut self, ax: &Axiom) -> Option<When> {
        let live = |this: &Self, r: &Role| When::Node(this.role(*r));
        Some(match ax {
            Axiom::SubClassOf { sub, sup: _ } => self.concept(*sub),
            Axiom::EquivalentClasses(members) => {
                let inputs: Vec<When> = members.iter().map(|&x| self.concept(x)).collect();
                self.gate(1, &inputs)
            }
            Axiom::DisjointClasses(members) => {
                let inputs: Vec<When> = members.iter().map(|&x| self.concept(x)).collect();
                self.gate(2, &inputs)
            }
            Axiom::DisjointUnion { class, members } => {
                let mut inputs = vec![When::Node(class.index())];
                inputs.extend(members.iter().map(|&x| self.concept(x)));
                self.gate(1, &inputs)
            }
            Axiom::SubObjectPropertyOf { sub, sup: _ } => match sub {
                SubRolePath::Role(r) => live(self, r),
                SubRolePath::Chain(parts) => {
                    let inputs: Vec<When> = parts.iter().map(|r| live(self, r)).collect();
                    self.gate(inputs.len(), &inputs)
                }
            },
            Axiom::EquivalentObjectProperties(roles) | Axiom::DisjointObjectProperties(roles) => {
                let inputs: Vec<When> = roles.iter().map(|r| live(self, r)).collect();
                self.gate(1, &inputs)
            }
            Axiom::InverseObjectProperties(r, s) => {
                let inputs = [live(self, r), live(self, s)];
                self.gate(1, &inputs)
            }
            Axiom::ObjectPropertyDomain { role, .. }
            | Axiom::ObjectPropertyRange { role, .. }
            | Axiom::TransitiveRole(role)
            | Axiom::SymmetricRole(role)
            | Axiom::AsymmetricRole(role)
            | Axiom::IrreflexiveRole(role)
            | Axiom::FunctionalRole(role)
            | Axiom::InverseFunctionalRole(role) => live(self, role),
            Axiom::ReflexiveRole(_)
            | Axiom::ClassAssertion { .. }
            | Axiom::ObjectPropertyAssertion { .. }
            | Axiom::NegativeObjectPropertyAssertion { .. }
            | Axiom::SameIndividual(_)
            | Axiom::DifferentIndividuals(_) => When::Always,
            Axiom::DeclareClass(_)
            | Axiom::DeclareObjectProperty(_)
            | Axiom::DeclareNamedIndividual(_) => return None,
        })
    }

    /// Every symbol of `c`.
    fn concept_signature(&self, c: ConceptId, out: &mut Vec<u32>) {
        self.internal.concepts.any_subconcept(c, |expr| {
            match expr {
                ConceptExpr::Atomic(id) => out.push(id.index()),
                ConceptExpr::Some(r, _)
                | ConceptExpr::All(r, _)
                | ConceptExpr::Min(_, r, _)
                | ConceptExpr::Max(_, r, _)
                | ConceptExpr::SelfRestriction(r) => out.push(self.role(*r)),
                ConceptExpr::And(_)
                | ConceptExpr::Or(_)
                | ConceptExpr::Not(_)
                | ConceptExpr::Top
                | ConceptExpr::Bot
                | ConceptExpr::Nominal(_) => {}
            }
            false
        });
    }

    /// Every symbol of `ax`.
    fn signature(&self, ax: &Axiom) -> Vec<u32> {
        let mut out = Vec::new();
        match ax {
            Axiom::SubClassOf { sub, sup } => {
                self.concept_signature(*sub, &mut out);
                self.concept_signature(*sup, &mut out);
            }
            Axiom::EquivalentClasses(members) | Axiom::DisjointClasses(members) => {
                for &m in members {
                    self.concept_signature(m, &mut out);
                }
            }
            Axiom::DisjointUnion { class, members } => {
                out.push(class.index());
                for &m in members {
                    self.concept_signature(m, &mut out);
                }
            }
            Axiom::SubObjectPropertyOf { sub, sup } => {
                out.push(self.role(*sup));
                match sub {
                    SubRolePath::Role(r) => out.push(self.role(*r)),
                    SubRolePath::Chain(parts) => out.extend(parts.iter().map(|r| self.role(*r))),
                }
            }
            Axiom::EquivalentObjectProperties(roles) | Axiom::DisjointObjectProperties(roles) => {
                out.extend(roles.iter().map(|r| self.role(*r)));
            }
            Axiom::InverseObjectProperties(r, s) => out.extend([self.role(*r), self.role(*s)]),
            Axiom::ObjectPropertyDomain { role, domain: c }
            | Axiom::ObjectPropertyRange { role, range: c } => {
                out.push(self.role(*role));
                self.concept_signature(*c, &mut out);
            }
            Axiom::TransitiveRole(role)
            | Axiom::SymmetricRole(role)
            | Axiom::AsymmetricRole(role)
            | Axiom::ReflexiveRole(role)
            | Axiom::IrreflexiveRole(role)
            | Axiom::FunctionalRole(role)
            | Axiom::InverseFunctionalRole(role)
            | Axiom::ObjectPropertyAssertion { role, .. }
            | Axiom::NegativeObjectPropertyAssertion { role, .. } => out.push(self.role(*role)),
            Axiom::ClassAssertion { class, .. } => self.concept_signature(*class, &mut out),
            Axiom::SameIndividual(_)
            | Axiom::DifferentIndividuals(_)
            | Axiom::DeclareClass(_)
            | Axiom::DeclareObjectProperty(_)
            | Axiom::DeclareNamedIndividual(_) => {}
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Whether an axiom may not be in any certified module: the gate refuses it, whatever the
/// rest of the module is. Functional roles block (see the module documentation).
fn blocks(ax: &Axiom, internal: &InternalOntology, bare: &BareRoleDecls) -> bool {
    let none = HashSet::new();
    matches!(
        ax,
        Axiom::FunctionalRole(_) | Axiom::InverseFunctionalRole(_)
    ) || !is_saturator_axiom(ax, &internal.concepts, &none, &none, true, bare)
}

/// `(from, to)` pairs grouped by `from`.
struct Rows {
    start: Vec<usize>,
    to: Vec<u32>,
}

impl Rows {
    fn new(n: usize, pairs: &[(u32, u32)]) -> Self {
        let mut start = vec![0; n + 1];
        for &(from, _) in pairs {
            start[from as usize + 1] += 1;
        }
        for i in 0..n {
            start[i + 1] += start[i];
        }
        let mut next = start.clone();
        let mut to = vec![0; pairs.len()];
        for &(from, t) in pairs {
            let slot = &mut next[from as usize];
            to[*slot] = t;
            *slot += 1;
        }
        Self { start, to }
    }

    fn row(&self, i: u32) -> &[u32] {
        &self.to[self.start[i as usize]..self.start[i as usize + 1]]
    }
}

/// The compiled circuit.
///
/// A node that needs all of its inputs is looked at only when ONE of them turns live, the
/// one with the fewest such nodes. If another input is still missing, the node waits on
/// that one instead ([`Live::links`]). A class in thousands of definitions
/// (`X ≡ Protein ⊓ …`) therefore costs an exploration nothing for the definitions whose
/// other operands stay dead.
struct Circuit {
    /// For the nodes that count their inputs.
    threshold: Vec<u32>,
    out: Rows,
    /// Conjunction → its inputs.
    inputs: Rows,
    /// Node → conjunctions to look at when it turns live.
    watch: Rows,
    /// Nodes that no module may contain.
    blocking: Vec<bool>,
}

impl Circuit {
    fn new(b: &Compiler<'_>, blocking_nodes: &[u32]) -> Self {
        let n = b.threshold.len();
        let mut uses = vec![0u32; n];
        for &x in b.conjunctions.iter().flat_map(|(_, inputs)| inputs) {
            uses[x as usize] += 1;
        }
        let mut inputs = Vec::new();
        let mut watch = Vec::new();
        for (node, xs) in &b.conjunctions {
            inputs.extend(xs.iter().map(|&x| (*node, x)));
            watch.extend(
                xs.iter()
                    .min_by_key(|x| uses[**x as usize])
                    .map(|&x| (x, *node)),
            );
        }
        let mut blocking = vec![false; n];
        for &node in blocking_nodes {
            blocking[node as usize] = true;
        }
        Self {
            threshold: b.threshold.clone(),
            out: Rows::new(n, &b.edges),
            inputs: Rows::new(n, &inputs),
            watch: Rows::new(n, &watch),
            blocking,
        }
    }

    fn size(&self) -> usize {
        self.threshold.len() + self.out.to.len() + self.inputs.to.len()
    }
}

/// A conjunction waiting for `owner`; `next` is the previous one waiting there.
#[derive(Clone)]
struct Link {
    owner: u32,
    conjunction: u32,
    next: u32,
}

const NO_LINK: u32 = u32::MAX;

/// One live set, grown by [`Live::extend`] and shrunk back by [`Live::undo`].
#[derive(Clone)]
struct Live {
    on: Vec<bool>,
    count: Vec<u32>,
    /// Live nodes in the order they turned live.
    order: Vec<u32>,
    /// How many of `order` have had their out-edges walked.
    walked: usize,
    /// Per node, the last of the conjunctions waiting for it.
    waiting: Vec<u32>,
    /// All waiting conjunctions, in the order they started to wait.
    links: Vec<Link>,
}

/// How [`Live::extend`] ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Walk {
    Closed,
    /// A blocking node is live.
    Blocked,
    /// Out of steps.
    Cut,
}

/// A closed state of [`Live`] to return to.
#[derive(Clone, Copy)]
struct Mark {
    order: usize,
    links: usize,
}

impl Live {
    fn new(n: usize) -> Self {
        Self {
            on: vec![false; n],
            count: vec![0; n],
            order: Vec::new(),
            walked: 0,
            waiting: vec![NO_LINK; n],
            links: Vec::new(),
        }
    }

    fn mark(&self) -> Mark {
        Mark {
            order: self.order.len(),
            links: self.links.len(),
        }
    }

    fn set(&mut self, node: u32) {
        if !std::mem::replace(&mut self.on[node as usize], true) {
            self.order.push(node);
        }
    }

    /// Close the set, in at most `limit` steps, taken from `budget`. Unless the answer is
    /// [`Walk::Closed`], the set is not closed and must be undone or dropped.
    fn extend(&mut self, g: &Circuit, stop: &[bool], limit: usize, budget: &mut usize) -> Walk {
        let limit = limit.min(*budget);
        let mut left = limit;
        let walk = self.walk(g, stop, &mut left);
        *budget -= limit - left;
        walk
    }

    fn walk(&mut self, g: &Circuit, stop: &[bool], budget: &mut usize) -> Walk {
        while let Some(&node) = self.order.get(self.walked) {
            let n = node as usize;
            if g.blocking[n] || stop.get(n).copied().unwrap_or(false) {
                return Walk::Blocked;
            }
            if *budget == 0 {
                return Walk::Cut;
            }
            self.walked += 1;
            let targets = g.out.row(node);
            *budget = budget.saturating_sub(targets.len() + 1);
            for &t in targets {
                let c = &mut self.count[t as usize];
                *c += 1;
                if *c == g.threshold[t as usize] {
                    self.set(t);
                }
            }
            for &conjunction in g.watch.row(node) {
                self.look_at(g, conjunction, budget);
            }
            let mut at = self.waiting[n];
            while at != NO_LINK {
                let link = &self.links[at as usize];
                let conjunction = link.conjunction;
                at = link.next;
                self.look_at(g, conjunction, budget);
            }
        }
        Walk::Closed
    }

    /// Turn a conjunction live, or let it wait for an input that is not.
    fn look_at(&mut self, g: &Circuit, conjunction: u32, budget: &mut usize) {
        let inputs = g.inputs.row(conjunction);
        let missing = inputs.iter().position(|&x| !self.on[x as usize]);
        *budget = budget.saturating_sub(missing.unwrap_or(inputs.len()) + 1);
        let Some(i) = missing else {
            self.set(conjunction);
            return;
        };
        let owner = inputs[i];
        let next = std::mem::replace(
            &mut self.waiting[owner as usize],
            u32::try_from(self.links.len()).expect("circuit fits in u32"),
        );
        self.links.push(Link {
            owner,
            conjunction,
            next,
        });
    }

    fn undo(&mut self, g: &Circuit, mark: Mark) {
        for &node in &self.order[mark.order..self.walked] {
            for &t in g.out.row(node) {
                self.count[t as usize] -= 1;
            }
        }
        for &node in &self.order[mark.order..] {
            self.on[node as usize] = false;
        }
        self.order.truncate(mark.order);
        self.walked = mark.order;
        while self.links.len() > mark.links {
            let link = self.links.pop().expect("not empty");
            self.waiting[link.owner as usize] = link.next;
        }
    }
}

/// The classes whose module has no blocking axiom, and the union of those modules.
struct Modules {
    classes: Vec<bool>,
    /// Indices into `InternalOntology::axioms`, ascending.
    axioms: Vec<usize>,
    /// Classes placed in a shared set.
    shared: usize,
    budget_spent: bool,
}

impl Modules {
    fn extract(internal: &InternalOntology) -> Result<Self, &'static str> {
        const GLOBAL: &str = "a global axiom is outside the fragment";
        let bare = BareRoleDecls::analyze(internal);
        // Before anything is built: an always-active axiom that blocks is in every module.
        for ax in &internal.axioms {
            if trivially_active(ax, internal) && blocks(ax, internal, &bare) {
                return Err(GLOBAL);
            }
        }
        let mut b = Compiler::new(internal);
        let mut blocking: Vec<u32> = Vec::new();
        let mut global: Vec<u32> = Vec::new();
        // The node of each axiom that can become active.
        let mut axiom_of: Vec<(u32, usize)> = Vec::new();
        for (i, ax) in internal.axioms.iter().enumerate() {
            let inputs = match b.axiom(ax) {
                None | Some(When::Never) => continue,
                Some(When::Always) => None,
                Some(When::Node(n)) => Some(n),
            };
            let node = b.node(1, inputs.as_slice());
            if inputs.is_none() {
                global.push(node);
            }
            let signature = b.signature(ax);
            if signature.iter().any(|&s| b.is_data(s)) || blocks(ax, internal, &bare) {
                blocking.push(node);
            }
            b.edges.extend(signature.into_iter().map(|s| (node, s)));
            axiom_of.push((node, i));
        }
        let g = Circuit::new(&b, &blocking);
        let n = b.threshold.len();
        let num_classes = b.num_classes;
        let mut budget = g.size().saturating_mul(WALK_FACTOR);
        let mut unlimited = usize::MAX;
        // One class at a time, on top of the global axioms, and the shared sets.
        let mut alone = Live::new(n);
        for &node in &global {
            alone.set(node);
        }
        if alone.extend(&g, &[], usize::MAX, &mut unlimited) != Walk::Closed {
            return Err(GLOBAL);
        }
        let base = alone.mark();
        let mut shared: Vec<(Live, usize)> = Vec::new();
        let mut placed_shared = 0;
        // Classes whose own module blocks: so does every live set that reaches one.
        let mut refused = b.dkey;
        // Members of a certified module.
        let mut member = vec![false; n];
        for &x in &alone.order {
            member[x as usize] = true;
        }
        for c in 0..num_classes {
            if refused[c] || member[c] {
                continue;
            }
            if budget == 0 {
                break;
            }
            let node = u32::try_from(c).expect("class id fits in u32");
            alone.set(node);
            let mut walk = alone.extend(&g, &refused, SMALL_WALK, &mut budget);
            if walk == Walk::Cut {
                let placed = shared.iter_mut().any(|(state, misses)| {
                    let mark = state.mark();
                    state.set(node);
                    if state.extend(&g, &refused, SHARED_WALK, &mut budget) == Walk::Closed {
                        for &x in &state.order[mark.order..] {
                            member[x as usize] = true;
                        }
                        *misses = 0;
                        return true;
                    }
                    state.undo(&g, mark);
                    *misses += 1;
                    false
                });
                if placed {
                    placed_shared += 1;
                    alone.undo(&g, base);
                    continue;
                }
                walk = alone.extend(&g, &refused, usize::MAX, &mut budget);
                if walk == Walk::Closed {
                    shared.retain(|(_, misses)| *misses < MAX_MISSES);
                    if shared.len() < SHARED_SETS {
                        // Copying a set costs about as much as this many steps.
                        budget = budget.saturating_sub(n / 4);
                        shared.push((alone.clone(), 0));
                    }
                }
            }
            match walk {
                Walk::Closed => {
                    for &x in &alone.order[base.order..] {
                        member[x as usize] = true;
                    }
                }
                Walk::Blocked => refused[c] = true,
                Walk::Cut => {}
            }
            alone.undo(&g, base);
        }
        Ok(Self {
            classes: (0..num_classes).map(|c| member[c] && !refused[c]).collect(),
            axioms: axiom_of
                .iter()
                .filter(|(node, _)| member[*node as usize])
                .map(|&(_, i)| i)
                .collect(),
            shared: placed_shared,
            budget_spent: budget == 0,
        })
    }
}

/// A cheap sufficient test that an axiom is active under every live set.
fn trivially_active(ax: &Axiom, internal: &InternalOntology) -> bool {
    match ax {
        Axiom::SubClassOf { sub, .. } => matches!(
            internal.concepts.get(*sub),
            ConceptExpr::Top
                | ConceptExpr::Not(_)
                | ConceptExpr::All(..)
                | ConceptExpr::Max(..)
                | ConceptExpr::Nominal(_)
        ),
        Axiom::ReflexiveRole(_)
        | Axiom::ClassAssertion { .. }
        | Axiom::ObjectPropertyAssertion { .. }
        | Axiom::NegativeObjectPropertyAssertion { .. }
        | Axiom::SameIndividual(_)
        | Axiom::DifferentIndividuals(_) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fmt::Write as _;
    use std::io::Cursor;

    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;

    use super::*;

    /// Modules too large for [`SMALL_WALK`], tried in the order of the class ids:
    ///
    /// - `A` starts the first shared set.
    /// - `B` blocks there, only because `A1` is live, and starts the second one.
    /// - `D` needs `A1`, so it fits the first set and not the second. It shares `G`, `G1`
    ///   and `M` with `B`: it is placed, and placed right, only if `B` was undone.
    /// - `E` activates a blocking axiom by itself, and `F` the same one again after `E`
    ///   was undone.
    ///
    /// Breaking the rollback of a shared set must fail this test.
    #[test]
    fn a_class_that_does_not_fit_a_shared_set_leaves_no_trace_in_it() {
        let mut body = String::new();
        for c in ["A", "B", "D", "E", "F"] {
            writeln!(body, "Declaration(Class(:{c}))").expect("write");
            for i in 0..SMALL_WALK {
                writeln!(body, "SubClassOf(:{c} :P{i})").expect("write");
            }
        }
        body += "SubClassOf(:A :A1)
            SubClassOf(:B :G) SubClassOf(:B :G1) SubClassOf(:B :B1)
            SubClassOf(ObjectIntersectionOf(:G :G1) :M)
            SubClassOf(ObjectIntersectionOf(:A1 :B1) :T)
            SubClassOf(:T ObjectUnionOf(:Y :Z))
            SubClassOf(:D :A1) SubClassOf(:D :G) SubClassOf(:D :G1)
            SubClassOf(:F :H) SubClassOf(:F :K)
            SubClassOf(:E :H) SubClassOf(:E :K)
            SubClassOf(ObjectIntersectionOf(:H :K) ObjectUnionOf(:Y :Z))";
        let src = format!("Prefix(:=<http://t/>)\nOntology(<http://t/x>\n{body}\n)\n");
        let (onto, _): (SetOntology<RcStr>, _) =
            read(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse");
        let internal = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
        let id = |c: &str| {
            internal
                .vocabulary
                .class_id(&format!("http://t/{c}"))
                .expect("a class of the ontology")
        };
        let order = ["A", "B", "D", "E", "F"].map(|c| id(c).index());
        assert!(order.is_sorted(), "tried in another order: {order:?}");

        let modules = Modules::extract(&internal).expect("no global refusal");
        assert_eq!(modules.shared, 1, "D and only D fits a shared set");
        let refused: BTreeSet<usize> = (0..modules.classes.len())
            .filter(|&c| !modules.classes[c])
            .collect();
        let expected = ["T", "E", "F"].map(|c| id(c).index() as usize);
        assert_eq!(refused, BTreeSet::from(expected));

        let closure = owl_dl_saturation::saturate(&internal);
        let rows = proven_rows(&internal, &closure, None);
        let Some(LabelOracle::Sat { labels, origin, .. }) = rows.oracle(id("D")) else {
            panic!("D is not certified");
        };
        assert_eq!(*origin, crate::LabelOrigin::ProvenRow);
        for c in ["A1", "G", "G1", "M", "P0"] {
            assert!(labels.contains(&id(c)), "D has lost {c}");
        }
        assert!(!labels.contains(&id("B1")));
    }

    /// [`Live::undo`] restores every part of the state, after each way a walk can end.
    #[test]
    fn undo_restores_a_shared_set() {
        // 0 → 1; 2 → 3; 1 ∧ 3 → 4 (blocking); 5 → 1, 5 → 6; 6 ∧ 3 → 7, which starts to
        // wait for 3 after the mark.
        let edges = [(0, 1), (2, 3), (5, 1), (5, 6)];
        let g = Circuit {
            threshold: vec![1; 8],
            out: Rows::new(8, &edges),
            inputs: Rows::new(8, &[(4, 1), (4, 3), (7, 6), (7, 3)]),
            watch: Rows::new(8, &[(1, 4), (6, 7)]),
            blocking: (0..8).map(|n| n == 4).collect(),
        };
        let show = |l: &Live| {
            let links: Vec<_> = l
                .links
                .iter()
                .map(|x| (x.owner, x.conjunction, x.next))
                .collect();
            (
                l.on.clone(),
                l.count.clone(),
                l.order.clone(),
                (l.walked, l.waiting.clone(), links),
            )
        };
        let mut live = Live::new(8);
        live.set(0);
        let mut budget = usize::MAX;
        assert!(live.extend(&g, &[], usize::MAX, &mut budget) == Walk::Closed);
        let (mark, before) = (live.mark(), show(&live));
        for (node, limit, end) in [
            (2, usize::MAX, Walk::Blocked),
            (2, 1, Walk::Cut),
            (5, usize::MAX, Walk::Closed),
        ] {
            live.set(node);
            assert!(live.extend(&g, &[], limit, &mut budget) == end, "{node}");
            assert!(show(&live) != before);
            live.undo(&g, mark);
            assert!(show(&live) == before, "after {node}");
        }
    }

    /// #900: the signature of nested exact cardinalities names each symbol once per distinct
    /// expression, not once per path (`2^12` of them).
    #[test]
    fn a_shared_filler_is_in_the_signature_once() {
        let mut o = InternalOntology::new();
        let b = o.vocabulary.intern_class("urn:t#B");
        let r = Role::named(o.vocabulary.intern_role("urn:t#r"));
        let leaf = o.concepts.atomic(b);
        let c = (0..12).fold(leaf, |c, _| {
            let (least, most) = (o.concepts.min(2, r, c), o.concepts.max(2, r, c));
            o.concepts.and([least, most])
        });
        let compiler = Compiler::new(&o);
        let mut out = Vec::new();
        compiler.concept_signature(c, &mut out);
        assert_eq!(out.len(), 2 * 12 + 1, "a role for each bound, and `B`");
        out.sort_unstable();
        out.dedup();
        assert_eq!(out, [b.index(), compiler.role(r)]);
    }
}
