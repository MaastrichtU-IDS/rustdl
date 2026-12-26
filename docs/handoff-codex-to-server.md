# RustDL transfer to server development

26 December 2026 · The server project manager owns the next changes. Development on this Mac is paused. No builds, tests or benchmarks were started for this handoff. Results below predate the transfer. No project job remained active in the session. System-wide process visibility was restricted.

## Start here

Use a fresh server clone. Review [#876](https://github.com/MaastrichtU-IDS/rustdl/issues/876) against main first. The two WIP branches are archives. Never merge them into main. Their base is 62fb4d0 and the recovery history includes unrelated experimental snapshots and deliberate mutations.

| Branch | Revision | State | Purpose | PR |
|---|---|---|---|---|
| codex/wip-handoff-tools | This document's commit, resolve with `git rev-parse origin/codex/wip-handoff-tools` | finished | [Scripts, fixtures, results and restore instructions](../handoff/mac-tools/README.md) | none |
| codex/wip-local-experiments | e93fc74bcd3dd2e00cfb191e2587e00776485d7d | unfinished experiments, archived | [Recovery instructions](https://github.com/MaastrichtU-IDS/rustdl/tree/e93fc74bcd3dd2e00cfb191e2587e00776485d7d/handoff/local-experiments) | none |

The archive's first parent 47419b40489de38e836ec0894150e658baa5cc55 holds the [manifest](https://github.com/MaastrichtU-IDS/rustdl/blob/47419b40489de38e836ec0894150e658baa5cc55/handoff/local-experiments/series.tsv) and patches for 26 local commit differences and 33 checkout differences. Original local commit IDs identify sources, and the patches preserve their content without publishing their metadata. The other parents are 24 independent WIP snapshots listed below. After fetching the archive, use `git worktree add --detach ../inspection SHA` with the desired snapshot. Compare with its original base before porting code. Reapply a patch only if the corresponding change is absent.

## Open review stack

CI and Python CI were green at the inspected heads. All three PRs remain open. No PR was merged or changed for this transfer. Review in order, then retarget the dependent PRs as their bases land. Recheck the [review fixtures](https://github.com/MaastrichtU-IDS/rustdl/tree/fixtures/block-guards), scan counters, incompleteness signals and mutation controls after each integration.

- [#877](https://github.com/MaastrichtU-IDS/rustdl/pull/877) against main includes #868. A temporary blocker could later deliver a maximum to its parent after a skip was forgotten. Class and maximum deliveries are now indexed across one-edge rule heads, signed subroles and query deltas. Recheck just before Sat with no open disjunction. Restore both #808 and #868 counters. Exhausting 16,384 rechecks in an attempt makes a later Sat incomplete. All three rings, label and two lost cases recovered C at 5 and 1,000 ms. A reduced cap exercised exhaustion. Keep the 877_label regression because the original validator missed it. Nominal handling is unchanged.
- [#880](https://github.com/MaastrichtU-IDS/rustdl/pull/880) builds on #877. XP=2 handles filter-free stars with multiple arms. XP=8 prioritizes witnesses whose maxima can count a predecessor, except with nominals, and defers repeating generators. MN0.patch was updated. Nine of eleven misses recovered at 1,000 ms. The two false complete answers on a_deep and a_hop require #881. The separate 880_po00707_1000ms case found 5/7 empty classes with incomplete true at 1 s and 7/7 complete at 10 s. Follow up on that budget sensitivity. Five alternating single-thread ci-net runs gave median CPU 283 to 269 ms for GALEN and 2,003 to 1,913 ms for Wine. These differences are small. Use the Pellet GALEN copy with hash prefix 9a92f48c83d2 for replication, which differs from archived GALEN. Wine includes Food. Loaded 5 ms runs varied.
- [#881](https://github.com/MaastrichtU-IDS/rustdl/pull/881) builds on #880. The guard recognizes one extra edge on either arm of a filter-free two-arm body. Only direct root edges can return to the predecessor. a_deep requires a local witness and a_hop continues along H. The guard prevents blocking without deriving facts. Both cases and inverse-edge removal controls passed across 60 classifications. Only these two cases changed in 106 fixture comparisons. All eleven misses now recover C. Review longer paths, filters and repeated joins independently. The fixture comparison does not establish general completeness. A fresh integrated soundness and broader ORE comparison remains advisable.

## Verified finite fallback

[Detailed report, flags and evidence](https://github.com/MaastrichtU-IDS/rustdl/blob/db7c85152bb1da3b5f168987f22fd64fdaf0f6cd/docs/handoff-2026-12-26-finite-fallback.md) · [paired CSV](https://github.com/MaastrichtU-IDS/rustdl/blob/db7c85152bb1da3b5f168987f22fd64fdaf0f6cd/docs/finite-fallback-2026-12-26.csv)

1. The first small PR can extract the bounded finite-model search and independent full checker from crates/owl-dl-reasoner/src/finite.rs, finite/search.rs and finite/verify.rs with minimal opt-in CLI wiring. Include positive model tests and deliberately corrupted witnesses, unsupported axioms, timeouts, equality and role constraints. Require validation against the original ontology and query. Only accept a fully checked model. A bounded UNSAT, deadline or rejected model leaves the question open. Keep defaults unchanged. This is a proposed extraction, still requiring review against main.
2. Separate the indexed checker and differential tests against full verification. Then isolate incremental SAT, compact encoding and cross-query reuse. An element witnessing A and omitting B refutes A ⊑ B. Check both facts on the same element. Failure to omit a whole batch establishes no individual positive link.
3. Review witness-aware inverse saturation, inverse-chain and local positive rules separately with independent entailment checks. Keep scheduling, larger domains and hierarchy budgets last with a single owner for classify.rs. Never let a model shortcut suppress the default #876 controls.

The measured change was 51bab18 to 2ff5d01, both experimental. All four targets remained incomplete. At 600 s unvisited roots fell from 4,544 to 3,497 on 11196 but rose from 7,004 to 7,026 on 11553. The latter had 6,978 skipped roots without finite rows. UBERON_0012133 and UBERON_0012134 each inherit a union. Trying to exclude both disjuncts together wastes the budget. The walk covered 410/452 and a separate 48.29 s full-checker replay covered 452/452. The last BFO_0000004 HermiT cross-checks timed out. Treat the gap as missing evidence within the deadline.

Retain seven reductions, 67 inverse positives, four chain controls, 5,632 exclusions including 622 and 154 subsets, and 286 frontier exclusions including the separate 67 UBERON checks. Standard comparisons retained those sets. One loaded run lost 27 UBERON_2001843 exclusions. Heavier overlap lost 62 priority pairs versus 61 in the baseline and both lost 79 UBERON_0007289 exclusions. Watch 1066 and 15695 timeouts. ORE agreement was 180/181 at 3 s and 23/24 at 5 s. The two differences agreed at 15 s but remained incomplete. HermiT supported five extra links on 7361 and two on 10019.

## Negative results and unresolved reports

- #822 was superseded by #823. #833 reintroduced hangs on three small irregular inputs. Restricting #834 to regular cases still lost S on three of twelve. Preserve the controls before revisiting nested prefixes. #850, #852 and #855 were folded into #848. Avoid reintroducing the separate patches.
- The non-Horn MRV anchor index increased 11553 median wall time 16.45% and CPU 4.77% in the archived comparison. Keep it opt-in. Extra deadline alone gave poor coverage on 11553. Avoid overlapping builds and timed trials.
- Internal open tracking includes #876, #777, #775, #674, #561 and #363. Check #841 before treating the 56 historical cert-audit/tdiff discrepancies as new. Reproduce eq_abox_chain_hit and subrole, split and transitive controls with equivalent roles, chain returns, range and conjunctions. These are unfiled leads. No fresh confirmation was attempted during transfer. See #845/#846 and #853/#856/#857 before reopening parser work.
- Open [horned-owl reports](https://github.com/phillord/horned-owl/issues) checked at transfer include #382 versionIRI before type, #385 shared RDF lists, #386 nested xml:base, #387 scheme shadowing, #388 Unicode prefix panic and #389 relative prefix IRIs. See also #381 on profile coverage. RustDL workarounds do not settle upstream status.
- Consult docs/assurance/oracle-defects.md on the current development branch. H6 timezone-free values remain a candidate. H8–H12 include strict infinity, +INF, enumeration beyond infinity, integer/decimal equality and inverse-role cases. H7 links to #773. K1–K10 and H1–H5 have upstream reporting notes. Their current external ticket states were not independently established. Reproduce before attributing any mismatch to an oracle.

## Reproduction and limits

Use the repository lockfile. For the finite comparison set CARGO_PROFILE_RELEASE_LTO=false, CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 and RAYON_NUM_THREADS=1. Build with `cargo build --release --locked -p owl-dl-cli --features compact-allocator`. Set RUSTDL_ORE_DIR to the separate corpus and use RUST_MIN_STACK=33554432 for deep tests. Copy the full opt-in switch block from the linked report only for the experimental side. Distinguish wall deadlines from per-pair milliseconds. Record CPU, memory, process count and input hashes. Use separate clean worktrees for mutations. Java helpers require OWLAPI/HermiT or the corresponding ROBOT jar.

The tool bundles reconstruct 6,144 paths with content checksums. [Large-file exclusions](../handoff/mac-tools/large-files.csv) list 1,748 paths over 10 MB by size and inferred use outside ordinary build and dependency caches. No ORE corpus, credentials or bulk build trees are part of the transfer.

Seven Git repositories yielded 122 registrations including nine missing paths. Mac permissions prevented a complete machine-wide audit. GitHub transport from the shell failed, so published heads were checked through the GitHub API. Stashes were empty. Of 113 present checkouts, 11 still had changes. Eight external review trees were read-only (current, el841 and final copies for PRs 836 and 839, test-src and trial839). Their differences are archived. probe765 is patch-only to avoid uploading a historical private path in its full changelog. baseline674nested retains an untracked HB.class with source archived. The unborn anchor checkout includes an extracted source tree and generated outputs. Its hyper.rs changes are in the 0d0088b recovery patch. No bulk import, file cleanup or pruning was performed. The 24 snapshot worktrees now have detached heads. Old named branches were retained.

Branch status below is transfer triage. Finished includes baseline or fixture work. Abandoned includes superseded proposals. For old branches without a verified PR, status is inferred from the last change. A dash means no link identified. Local names are historical, not instructions to recreate those branches. For main, #868 refers only to the server head.

## GitHub branches at transfer

| Branch | Commit | State | PR or issue | Purpose | Local copy at inventory |
|---|---|---|---|---|---|
| `chore/horned-owl-3x-99` | `2af3234befcb171dc2b8a17a0f40e4cfce6f8da2` | finished | #99 | chore: upgrade horned-owl 1.4 -&gt; 3.0 and drop the [patch.crates-io] fork (#99) | rustdl |
| `codex/661-parent-obligations` | `cc5257d7b5f8570cb2880554b7d77e4ffd4b747d` | finished | #839 merged | Index parent obligations for im1 and cx2 hypertableau blocking | semweb |
| `codex/674-irregular-tree-prefix` | `91b7306c4933f35d6ec1fac0fdb2c149fa8b7ae5` | abandoned | #833 closed | Check generating paths before blocking irregular nested chains (n5823117) | no matching local head |
| `codex/674-nested-parent` | `5fa3fefe0d1f84874bb1589e8fb5107a0baf9a04` | abandoned | #822 closed | Refuse pair blocks that skip right- and mid-nested chain prefixes on fallback (#674) | no matching local head |
| `codex/674-wedge-reader-prefix` | `5d1d43993b7d00e6c2356928e7141b7ec493b266` | abandoned | #834 closed | Preserve nested chain prefixes in hypertableau blocking for n5823117 | no matching local head |
| `codex/876-late-maximum-refire` | `db6e2a9f6709592ba80f32024e93c43547bd5732` | unfinished | #877 open | Recheck blocked generators after a late parent maximum invalidates their blocker | no matching local head |
| `codex/876-nested-joint-returns` | `7a798a41319efc51f0e1d8cff65f0091846d92e8` | unfinished | #881 open | Guard joint returns with a second edge on either arm (#876) | no matching local head |
| `codex/876-positive-return-order` | `a6deea2dbc02122dc049bcde546d09fce41dc615` | unfinished | #880 open | Guard positive returns and prioritize witnesses that can count a predecessor (#876) | no matching local head |
| `codex/absolute-owx` | `585aba3cc9bbc6bdf8fcdd7aea2ebc307597a4d9` | abandoned | #850 closed | Preserve absolute OWL/XML IRIs when the scheme matches a declared prefix | imfix |
| `codex/relative-owx` | `0033d1275bb0ce229b911d83c836b2fb1fb570d4` | abandoned | #855 closed | Resolve relative OWL/XML prefix namespaces against xml:base | imfix |
| `codex/unicode-owx` | `ac93a4ae53ea04a312286093ea92969098b828ae` | abandoned | #852 closed | Preserve Unicode prefixes in OWL/XML without misbinding IRIs or panicking | imfix |
| `codex/verified-finite-fallback` | `db7c85152bb1da3b5f168987f22fd64fdaf0f6cd` | unfinished | #674, #363 context | Verified finite models, inverse witnesses and hierarchy budgets. No PR. | witness-dl |
| `docs/claude-md-supersede-1027` | `8fc6cf9095f1df1bb6cbaffcb52f717ba22ac18b` | finished | — | Superseded wine and variable-capacity notes | no matching local head |
| `docs/varcap-ws2-negative` | `0040daa18d3408febc1121afa20750161460639f` | finished | — | Negative result on variable capacity | no matching local head |
| `feat/complex-class-expression-queries-48` | `0fccfb0c3dbcb31a0c50f870e025118f244828e1` | finished | #51 merged | Complex (anonymous) class-expression queries (#48) | no matching local head |
| `feat/explanation-surface` | `44eb86739bef97cccd4268a0f59859e4148927a1` | finished | #55 merged | Explanation surface: justifications, laconic & proof trees in Protégé | no matching local head |
| `fix/complex-qualifier-counting-91` | `e36a449ee90e75e9a5d7d4a96b428392fe66c9a5` | unfinished | #91 | test(gate): make the empty-list guard a COMPILE-time assertion | rustdl |
| `fix/conjunctive-domain-range-filler-110` | `daa35b7f590b44032a092c0051895c831dc7fc28` | unfinished | #110 | fix(review): close final review findings for #110's conjunctive domain/range filler | no matching local head |
| `fix/instance-depth-fallback-510` | `97cd7e0619b613893fc43eb22faed2e74afd59c5` | unfinished | #510 | #510 (2b): Fable review of the 60 s default: bound the laws script's retry, fix the cost wording | no matching local head |
| `fix/verify-el-instrument-false-positives-87` | `bbd2bd506b913c27389305ae996aa40622f80588` | unfinished | #87 | fix(verify): both instrument false-positive mechanisms on the ORE corpus (#87) | no matching local head |
| `fix/wedge-inverse-roles-135` | `8b9a7a3c931c78369f3f853dff6da0a07fb9050e` | unfinished | #135 | test: flip the classify pin now that the wedge carries the hierarchy (#135) | no matching local head |
| `fixtures/block-guards` | `aac446a82fd417355957eb5ef90b34ad533cf396` | finished | #877, #880 | Review cases for #877 and #880 | no matching local head |
| `fixtures/codex-754` | `956689cde32be915ae0432fcc751f6679dedd1da` | finished | #754 | Fixtures: recheck of flagged classes (#754, #765) | no matching local head |
| `fixtures/codex-807` | `429192559b03d7926bbd2cc039c9da0d893fa00c` | finished | #807 | #807 review fixtures (not for merging) | no matching local head |
| `fixtures/codex-812` | `cd97f1566922fc8d449bb12312734c8b6b9693b6` | finished | #812 | fixtures: #809/#812 review canaries (not for merge) | no matching local head |
| `fixtures/codex-815` | `d1977908e3f1770f153d6bb8a9bad558033536f4` | finished | #815 | fixtures: #815 review canaries (not for merge) | no matching local head |
| `fixtures/codex-823` | `66c336ffc97764eef5bc22ae01a5caf4d9b2c517` | finished | #823 | Fixtures and tools from the #823 review | no matching local head |
| `main` | `375fe5e3d143de265d7a60b981cda0573df9da58` | finished | #868 at handoff | Integration baseline | no matching local head |
| `release/v0.4.20` | `5d0b05323ef8560fa0a80c649645295947cda6d4` | finished | — | release: v0.4.20 — Protégé plugin loads again (packaging-only) | rustdl |
| `test/pin-subrole-trigger-gap-128` | `1a32c41dffa76498240649d5c4fc52978a2fd124` | finished | #128 | test(hyper): pin the sub-role edge / super-role trigger gap (#128) | no matching local head |

## Other local branch heads

A row here is a historical copy, a divergent tip or a branch whose name
is absent from the GitHub inventory. A PR number links the line of work,
not necessarily that exact revision. If GitHub could resolve the SHA
during handoff, the row says *object available*. This does not imply
a live branch. Otherwise see the patch keyed by the first ten digits
of the SHA in the recovery archive. Old main heads are baseline copies.

| Branch | Commit | State | PR or issue | Purpose | Local copy at inventory |
|---|---|---|---|---|---|
| `archive/global-model-rewrite-spec` | `1603429c41d5bfe065d2e2352c5b3518094702b4` | finished | #37 merged | docs(spec): archive the global-model classification rewrite design | rustdl · object available |
| `bench777-comparison` | `c6dcd8206bb20a94a9e20b269ef304d92f5f2bdb` | finished | #805 merged | Benchmark incremental GO-basic and ORE snapshots against KM and ELK | source · object available |
| `block765` | `a34c92607871ce96c181c8b27cb7b5fd1eb02c08` | finished | #788 merged | Reject a folded sibling as blocker for a distinct witness (#765) | source · object available |
| `codex/661-indexed-guarded-paths` | `238f7513742403a05f3e1300faf061d37fee90c7` | finished | #836 merged | Index guarded ancestor paths for gp4 hypertableau blocking | imfix · object available |
| `codex/661-indexed-guarded-paths` | `2951b287d1ed4fc373af011cb656b241d2e61ef4` | finished | #836 merged | Index guarded ancestor paths for gp4 hypertableau blocking | semweb · object available |
| `codex/661-joint-readers` | `2114b5e11083a0389c8fc4af87cc73eced86fc9c` | finished | #837 merged | Guard hypertableau blocking against joint parent constraints | joint661 · object available |
| `codex/661-parent-obligations` | `d7e3ee481dfb9e58b59c84c9e67f18ddb7409322` | finished | #839 merged | Index parent obligations for im1 and cx2 hypertableau blocking | imfix · recovery patch |
| `codex/674-nested-prefixes` | `f8f6d6dc0bb50b9d982443ae42d7bba5605930c6` | finished | #823 merged | Refuse tableau pair blocks across right- and middle-nested chain prefixes (#674) | source · recovery patch |
| `codex/674-unread-role-automata` | `04fa2d9bef1e3b1e757b13752336e03fad3a96fc` | finished | #835 merged | Skip provably unread role automata during encoding | imfix · object available |
| `codex/674-wedge-reader-prefix` | `2f430654a72d68c5e6c41dea51bb0301784a0ba1` | abandoned | #834 closed | Preserve nested chain prefixes in hypertableau blocking for n5823117 | imfix · recovery patch |
| `codex/840-chain-range` | `50a1b53ce21976b0f3bb215670dd30077044f7cd` | finished | #841 merged | Check last-role range coverage before certifying EL saturation | source · object available |
| `codex/842-probe-fallback` | `12ef75a3209408790a255f70728dc9c7426a1eae` | finished | #844 merged | Retry stalled guarded probes with pre-#837 blocking and a fresh budget | semweb · object available |
| `codex/chain-source` | `b9277dfae1ad29b00cb2ccb9395630e79cade1e6` | finished | #830 merged | Check source restrictions before blocking on a matching chain prefix | source · object available |
| `codex/disjoint-union-builtins` | `65ca4574b79e5daf8d78f0e1a8ed61e5b42f9abe` | finished | #846 merged | Preserve owl:Thing and owl:Nothing semantics in DisjointUnion conversion | imfix · object available |
| `codex/nonhorn-anchor-index` | `0d0088b49cc303a3acbe094d055a6ea72e5e4072` | unfinished | #674 context | Opt-in MRV reverse lookup. Mixed performance. | imfix, witness-dl · recovery patch |
| `codex/po00096-parent-work` | `f629f2f11262b516ba3bcdb60c6b51524a5a13aa` | finished | #868 merged | Give each remaining disjunct a bounded search after parent-driven scan stalls | semweb · object available |
| `codex/rdf-header` | `a9f970788cde52afd1ea4a23a24e7297b16e93d2` | finished | #856 merged | Recover logical RDF/XML triples on the ontology IRI | imfix · object available |
| `codex/recheck-flagged` | `e3059d28636f09722cc39c6231e0c2941fa21a90` | finished | #827 merged | Recheck flagged wedge classes on the main tableau (opt-in) | source · object available |
| `codex/required-fillers` | `f3662fe881d779004f4180d90aa1e66060a7d880` | finished | #829 merged | Propagate emptiness through required fillers after a wedge recheck | source · object available |
| `codex/restore-ore-pairs` | `d7d0f2c4b9b87ec0f14b605de542a639524c194a` | finished | #824 merged | Restore alehif-test and notgalen from ORE 2015 and regenerate HermiT oracles | source · recovery patch |
| `codex/scoped-owx` | `087e0152a8531851566c4c416aac5029f3622a7c` | finished | #848 merged | Normalize OWL/XML bases, relative namespaces, absolute IRIs and Unicode prefixes | imfix · object available |
| `codex/shared-rdf-lists` | `a3cab49582fc2de0ef220404b2a526b5b5e49934` | finished | #843 merged | Recover shared RDF lists and report partial RDF/XML reads without rejecting them | imfix · object available |
| `codex/validator-cost` | `ddd9c228b86f06204ada64ca727210ed829e1e11` | finished | #828 merged | Share the wedge validator’s clause index across classify probes | source · object available |
| `data-follow` | `1a7fc34186caf557287a96015fd73df266262c51` | finished | #790 merged | Handle decimal aliases and negative assertions on forced integer witnesses | source · object available |
| `docs/domain-range-gate-strictness` | `86648780abcdfe335810e284299517fddd49d59b` | finished | #122 merged | docs(classify): the Domain/Range gate is now stricter than the engine, and say why | rustdl · object available |
| `docs/layer-a-cost-mechanism-128` | `c63c0466ad62a5a838907973897cb0190ce2359c` | finished | #153 merged | docs(wedge): the Layer A cost is in the match loop, not the index rebuild (#128) | rustdl · object available |
| `docs/self-under-forall-finding` | `21a4f4b7f315c9f8d78cca78f3f642a818f5fd18` | finished | — |  docs: two ORE ontologies where rustdl says consistent and Konclude AND KM say inconsistent | rustdl · object available |
| `docs/update-claude-readme-post-40-43-48` | `b8e03b0c239d80087ca4a1d2e2920f48cbd1d88a` | finished | #54 merged | docs: reflect #40 / #43 / #44–#48 in CLAUDE.md + README | rustdl · object available |
| `feat/bound-the-tail` | `f503187fba020056c6ec8cc368f79783d8670241` | unfinished | #2 |  feat(hyper): default-OFF RUSTDL_SEMANTIC_BRANCHING flag scaffold (Fix#2 Layer A) | rustdl · object available |
| `feat/complex-class-expression-queries-48` | `c1f44d8f089064b8d15a77b7cb14ab8f05469d1f` | unfinished | #48 | docs: P1 implementation plan for incremental reasoning | rustdl · object available |
| `feat/explanation-surface` | `b413893de7512465b1bffa726046d0733162ac65` | unfinished | #43 | release: 0.4.5 — explanation surface in Protégé (justify/prove --json + plugin); dropped-axiom surfacing (#43) | rustdl · object available |
| `feat/expressivity-fills-40-42` | `8545243f211ceeac1d4eaafd94743ac55866478e` | finished | #52 merged | DisjointUnion covering direction in the wedge clausifier (#40) | rustdl · object available |
| `feat/incremental-reasoning-p1` | `8f317dc04d5636f9d57468ff9df44cd079d3387a` | unfinished | — |  docs: handoff — GO-basic result supersedes the "unmeasured" conclusion | rustdl · object available |
| `feat/matrix-ore-tier` | `ed2b0bf8ea44c51dba55e5a5f8ba24632d0d03c6` | unfinished | — |  plan(reasoner): SP0 measurement + SP1 incremental horn_fixpoint impl plan | rustdl · object available |
| `feat/per-pair-fp-gate` | `f83710c0362d8a2e14e46143fed49cf863870ea1` | finished | #85 merged | test(gate): gate the per-pair FP surface — the net's blindness, made reproducible | rustdl · object available |
| `feat/pseudo-model-realize` | `f89cc2dc19b0a3c607687fdb0a92ec68d96fa717` | finished | #57 merged | Pseudo-model realize shortcut (salvaged from #23; default-ON, FP=0) | rustdl · object available |
| `feat/render-manchester` | `1a3d6c018254693570528fb6be09547f7ac2e977` | unfinished | — | chore(release): v0.3.30 — sparse Classification.entailed matrix (D4 giant-ontology memory + print wall) | rustdl · object available |
| `feat/surface-dropped-axioms-43` | `c1617ce27791fad403d6ad2156e0a89ac0cc4ffb` | finished | #53 merged | Surface dropped axioms + graceful degradation (#43) | rustdl · object available |
| `feat/thread-cpu` | `21385bcad498b67a3a7b37227ed891388d3ceac4` | abandoned | #821 closed | feat: add opt-in thread CPU budgets for classification probes | source · object available |
| `feat/verify-refutations-gate-66` | `e897d0bbb32896e4332559b980ac61999d19bb70` | unfinished | #66 |  test(gate): the per-pair FP surface is gated — and the FP=0 net's blindness is now reproducible | rustdl · object available |
| `feat/wedge-semantic-branching` | `1bff67fdd8021f8bcc948e20db24a25e17769aed` | unfinished | — | feat(py): render_manchester — render an ontology's axioms as Manchester | rustdl · object available |
| `finite-consistency` | `31e4a21a44d3fae94648e556f3b42d985a3d4643` | unfinished | — | Bounded consistency prototype, CLI and give-up cases | source · recovery patch |
| `fix-765` | `fffa5045619f06048f65ee66df9b176d66b2e42f` | finished | #770 merged | Fix missed unsatisfiable classes with functional self-loops and inverse existentials | source · object available |
| `fix-766` | `e5125357f6991de403ddd60f850b2984ad4a87ff` | finished | #771 merged | Detect empty intervals between adjacent OWL float and double values | source · object available |
| `fix-767` | `b0f86f2bd2d54921389e3f4600bb61d0ebaf7dba` | finished | #772 merged | Check integer DataOneOf restrictions and exclusions on each witness | source · object available |
| `fix-768` | `d1ff8e2ab695959ee4cc9f7ec160e5d922c83876` | finished | #773 merged | Handle xsd:dateTime midnight rollover, fractional seconds and offset-aware restrictions | source · object available |
| `fix-769` | `1c885bae8c761a338378301515b052398eab287c` | finished | #774 merged | Resolve five W3C consistency cases for data keys, numeric values and XML literals | source · object available |
| `fix-792` | `6941d781e0d98b6acc32b19b2df406e45c4c0301` | finished | #795 merged | Keep nested classification signals and avoid D′ cleanup deadlock on Rayon workers (#792) | source · object available |
| `fix/classify-verify-refutations-66` | `b24f1f9be5411c2d252476679135acf695984088` | unfinished | #72 |  fix(datatypes): rdf:langString — a value the reasoner never received (#72) (#75) | rustdl · object available |
| `fix/classify-verify-refutations-66-clean` | `5ed2cd74ff92acdcfc73997a9d1e651827936957` | unfinished | #66 |  feat(classify): opt-in tableau verification of out-of-fragment refutations (#66) | rustdl · object available |
| `fix/convert-must-use-placement` | `05c0ca8a5f0712298ee601615ea71ea29293cdf6` | finished | #65 merged | fix(convert): restore doc/attribute adjacency for the two feature-gate fns | rustdl · object available |
| `fix/dkey-id-aliasing` | `0cc64ac482fc620a35721e37eecc6b9ee9302f82` | unfinished | — |  docs: DKey aliasing resolution — corrected trigger, two defects, follow-ups | rustdl · object available |
| `fix/gci-domain-nonatomic-head-114` | `a49183355e48e11e26df2a6bdc2273f67bcf55e7` | finished | #116 merged | fix(saturation): a non-atomic GCI domain head must not be discarded (#114) | rustdl · object available |
| `fix/inverse-domain-range-125` | `ced7413bcfe6c43aeb8f67e0a1a23a22ff06534f` | finished | #129 merged | fix(saturation): lower an inverse-role ObjectPropertyDomain/Range (#125) | rustdl · object available |
| `fix/langstring-72` | `973772fe3dd6cd92a5ddc2db5ba86b68c452721d` | finished | #75 merged | fix(datatypes): rdf:langString — a value the reasoner never received (#72) | rustdl · object available |
| `fix/max-merge-pair-choice-76` | `8864b59bad4a329411bf4d3c115d8ff66327d9f9` | finished | #77 merged | fix(tableau): ≤n merge-pair choice was deterministic — a real false positive (#76) | rustdl · object available |
| `fix/nominal-exists-absorption-70` | `ffb8ef00050bf8617bb9abfb3a45fa5b3b53600b` | finished | #71 merged | fix(absorb): absorb `∃R.{a}` antecedents — #70 non-termination | rustdl · object available |
| `fix/pizza-cut-signals` | `c287aee355c4b62a00f7a6be1e2bc9e8648f0037` | finished | #819 merged | test: reject budget cuts before comparing classification hierarchies | source · object available |
| `fix/protege-osgi-import-ranges` | `183e02855ee397c145fd10fd7d11a0fff7fb5fa0` | finished | #64 merged | fix(protege): pin guava/slf4j import ranges to what Protégé actually ships (#63) | rustdl · object available |
| `fix/wedge-neg-sup-encoding-78` | `80a92911beaab804fd41996c2f0b2c2622efe187` | finished | #83 merged | fix(clause): negated-disjunct naming clause was unanchored — wedge Sat on a subsumed pair (#78) | rustdl · object available |
| `fix/wedge-role-hierarchy-default-128` | `6470e81cfd00688b9e36246bdd9c06485c50b7b3` | finished | #143 merged | fix(wedge): split SP1.1 Layer A out of Layer B so the role hierarchy is reachable (#128) | rustdl · object available |
| `fix/xsd-integer-derived-datatypes-121` | `984d66c1d399528c69f8eb5ea20278f68ae7e4fc` | finished | #127 merged | fix(datatypes): give the XSD integer-derived types a DKey bucket (#121) | rustdl · object available |
| `fix724` | `6bc7976f8bd6db085786ca9581136b593638555a` | finished | #804 merged | Recover w0724 qualified maximum clashes across functional self-loop rewrites | source · object available |
| `fixtures-local-6da694d` | `6da694d4028c5823f3e7e003eb7efe94e769a249` | finished | #754, #765 | Local review fixtures | source · object available |
| `guard-growth808` | `a1fe8fe23fefc4275e232237d54dfc4a024ddb94` | finished | #810 merged | Bound repeated parent-guard refusals during recursive generation (#808) | source · object available |
| `integration-765-769` | `4535ee65bb13c1c9c7eec9eef38bfa82e39fc392` | abandoned | #765–769 | Early combined conformance changes | source · recovery patch |
| `integration-conformance` | `a25d84437808ed72c4d5cc3d345a10456ec130f0` | abandoned | #765–769, #776 | Integration sandbox for conformance and finite consistency | source · recovery patch |
| `local/combined823` | `412e8b9f7b196b65f690b8cedd9876eb77a9d9f4` | abandoned | #823, #824 | Local integration of nested prefixes and oracle restoration | source · recovery patch |
| `main` | `adfda71f01c37792601977c46847400c5098eb29` | finished | — | Integration baseline | rustdl · object available |
| `main` | `d426100d142a32da956507298cad0fcf53b40335` | finished | — | Integration baseline | imfix, joint661 · object available |
| `main` | `f4aeddfc2c44183a0765e6091c710412e8dbd9d7` | finished | — | Integration baseline | semweb · object available |
| `obligations363` | `37f124b3ad714f20384ea5859e58477369c5f4e0` | finished | #363 | Reasoning obligations and executable evidence map | source · recovery patch |
| `parent-equal754` | `1821714fdbeef24b1aa6f8c4e46f7e15c6d808e1` | finished | #794 merged | Scope opt-in wedge parent equality to equal children and backwards obligations (#754, #661) | source · object available |
| `pr23-head` | `299bbdd820c0318f48ca90e8bb360b237afa692d` | finished | #23 | Historical realization review checkout | rustdl · object available |
| `profile777` | `981912b78a23d5c661a52e59d27fb770a1297f23` | finished | #777 | GO delta replay profile | source · recovery patch |
| `returns754` | `9c20dfb16800160dba8516940366f968ad24dcca` | finished | #814 merged | Find disjunctive wedge returns on either endpoint and check shared inverse bounds (#754) | source · object available |
| `review-locality` | `ec467bb4838edcdcae114f90f00e4535df97f1ec` | finished | #785 merged | Remove the non-subsumption claim from class-only locality components | source · object available |
| `review-lp3` | `438a95803ace11f1ea604eb644ca440060b404f9` | finished | #787 merged | Use a node budget for lp3_tbox property consistency tests | source · object available |
| `review-oracle` | `231c41dc5fe5c6d20725438bb5c216e578949405` | finished | #784 merged | Record HermiT float infinity and integer/decimal assertion defects | source · object available |
| `review-universal` | `1e1cd407e95f58821ebbffe328304da2d9d9cfc6` | finished | #786 merged | Preserve owl:topObjectProperty in bottom-locality modules | source · object available |
| `scan777` | `e5a8267980e54cf529fd4b750c7cf5b3eba4702d` | finished | #811 merged | Skip unchanged syntax blocks in incremental snapshots (#777 milestone 5B) | source · object available |
| `scoped765` | `deafda6f2fee9985b868509b5fbe4ee426c3f88f` | finished | #809 merged | Recover scoped w0724 clashes at self-predecessor witnesses (#765) | source · object available |
| `semantic754` | `8124be9870853c404a2ed5601af93cd6d7664303` | finished | #807 merged | Check parent delivery across rewritten return rules under the opt-in wedge guard | source · object available |
| `session777` | `d017455f2afef3af3e80470f8feaa7c06f662819` | finished | #796 merged | Add an opt-in Rust EL session for incremental classification by locality (#777) | source · object available |
| `session777-compact` | `609fb3d3b11fb17e4c5a605259ce6c0fbc929ff0` | finished | #799 merged | Retract EL class axioms and compact session indexes without reclassification (#777) | source · object available |
| `session777-delta` | `c73b4981a0f9012d7e1c26782ec5be111ad64a07` | finished | #797 merged | Convert eligible EL session additions incrementally (#777 milestone 2) | source · object available |
| `session777-jsonl` | `a0d2e3697205d0f994c1f6b45890a20f73753bc4` | finished | #802 merged | Serve incremental classification over persistent JSONL (#777, 4B) | source · object available |
| `session777-protege` | `bb02c8f8e1fd1161dbd0a0d78dbfd0a99559f66a` | finished | #803 merged | Integrate persistent incremental class hierarchy updates in Protégé (#777, 4C) | source · object available |
| `session777-receipts` | `085508004490854ed331066c75636dc244f4e04f` | finished | #801 merged | Publish EL session revisions, taxonomy deltas and reuse statistics (#777, 4A) | source · object available |
| `session777-removals` | `fd1c6d200630f040c320c4352bf2a2cb6ddc2354` | finished | #798 merged | Support incremental subclass removals and snapshot replacement in ElSession (#777) | source · object available |
| `session777-roles` | `dae8c82a8774111d05ff9258715c37ad19eabd83` | finished | #800 merged | Handle named role inclusions, binary chains and transitivity in EL sessions (#777, 3C.2) | source · object available |
| `session777-snapshot` | `a4ab637362ca696c7d29f324180a01d7ea2dd6c0` | finished | #806 merged | Reuse unchanged OWL Functional Syntax blocks across JSONL snapshots (#777 milestone 5A) | source · object available |
| `strict-regularity` | `a82076a88824efe4da3abb3bf37379a702e7ba29` | finished | #776 merged | Add optional role-chain regularity validation to rustdl consistent | source · object available |
| `test-363-retained-edit` | `93e026d21204289829192652cd72b7746a194a9d` | finished | #782 merged | Test why a hierarchy-preserving edit must survive later witness invalidation | source · object available |
| `tmp/97` | `a3d26ca2a116680f59896e869edfab6c60e7bfd3` | abandoned | #97 | Temporary review copy | rustdl · object available |
| `verify-780` | `c5b3d8568b8478d50780196b837210fea7227244` | finished | #781 merged | Withhold VerifiedModel when construction reports unresolved reasons | source · object available |
| `wedge-rewrites` | `720d0dd7e038a2951df2b735b60488047a9cb0e2` | finished | #789 merged | Trace the stacked late-delivery miss to subset blocking (#754) | source · object available |
| `witness765` | `862f77a6827be1d7aa1d709daa7e1ed5a5c22fe9` | finished | #812 merged | Recover w0724 predecessor types through inherited and directed witness bounds (#765) | source · object available |

## Archived working snapshots

| Label | WIP commit | Original local HEAD |
|---|---|---|
| baseline674nested | `b81fc10826f6e95170cd93ba0e8c2ff7c291f352` | `23a821e194935bbfb2852d01ba740c6f364656f1` |
| control804 | `0f90cf158db45fd0303d1fb5c7f31e5b23c8be3c` | `6bc7976f8bd6db085786ca9581136b593638555a` |
| fix674 | `422a63de8c5000f4107b44b940fefccc80fa352d` | `9375618f820aa45d08c34b1f18fe30a85119a578` |
| integration806 | `ccb5e4a3d4ca393ebf35debe226a642e6fcf475b` | `bb02c8f8e1fd1161dbd0a0d78dbfd0a99559f66a` |
| kmrow777 | `f0b1c1ebf3fff42d0c76807490bf7373557922d2` | `9c936d8932b58e65496deefa296a718f82f6490a` |
| m3777 | `3b3f237b5af64e34c4b8856f62792fcf00f23b14` | `527a28602d939a1dd4e65de6e6107d4c956603c7` |
| m3c | `8a2560c868b296aaa0cd42766eb10685d8ea24d2` | `a478ecc002de75a193a071e96b44af03341f554a` |
| merge814 | `7af33975658bf8be60316044623ff2745b6febd4` | `9375618f820aa45d08c34b1f18fe30a85119a578` |
| mut815 | `d840943bba52241861a8cde09ba987ec9a67e3a8` | `1c2accb14f6c9a4c9abf29d2be9af87e110b3bae` |
| mutrev823 | `288e123714ad8f995a3d963d04fbe09296d0acc1` | `bb33fa2cd93f14d81694627213f68e971837481d` |
| probe2 | `950f66f48228013568e261c3647b979ab38878e0` | `c9097e73d29ed31afea0b5556a96092e9d8fa298` |
| probe5b | `4230ea258076bde33bb579cec707d86d263ca985` | `e184ed6db89582ffaf452f356171e6fbbe8a6db2` |
| probe6 | `356d376cd23957a197acf8f05145f6709fe7c752` | `3b0790ff6c636a4e10480dfd169e3e331ab1a265` |
| probe754 | `1553069dfc9c8479d8dbe9fb59b3d7085255bd67` | `06b92614f97d7446cf166cb3db8b65494e27b7ca` |
| probe807 | `237958515790d5f3a034ec6f6b540e23c8162fd0` | `136f422247994ed1f370b1bfee9cd1cb412f562b` |
| r774 | `63ca2a6569b0a8873f6c6d9bc344dfb7f9483687` | `1c885bae8c761a338378301515b052398eab287c` |
| remut | `01c322889da742daa5b3cb1ac2383b3df7f763b2` | `cafa9f404f9dc6beb0a2b247767282a51696ea16` |
| scope754 | `5044cef70397d50e81f565faa6f6eae4b794abf4` | `75660069a668b03a773b4deb0bfd093c958a7b8b` |
| imfix | `ab09ef11c461711a83fe8a18109e85044d484ec0` | `d7e3ee481dfb9e58b59c84c9e67f18ddb7409322` |
| blocking363 | `ca90a70dc0e25aa0286e306c3a8678ea3143c442` | `a9f970788cde52afd1ea4a23a24e7297b16e93d2` |
| cell853 | `cdae704b194d37972ac7d073bd6a8950ab26e52d` | `a9f970788cde52afd1ea4a23a24e7297b16e93d2` |
| laws363 | `46644eb45fc226b274ec51e34c2f467ec46c147c` | `a9f970788cde52afd1ea4a23a24e7297b16e93d2` |
| replay777 | `f9a3fde3a85639bbecda9498ced9f0c77ffc7efc` | `a9f970788cde52afd1ea4a23a24e7297b16e93d2` |
| rev834 | `8398ceddf41f2542d04de074255f1a7d7f4f96e0` | `2f430654a72d68c5e6c41dea51bb0301784a0ba1` |
