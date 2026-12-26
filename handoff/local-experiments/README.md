# RustDL WIP recovery archive

These are independent historical experiments, integration snapshots and
review copies, **not** a sequence to apply wholesale. Do not merge this
archive into main. No PR branch has been changed. [series.tsv](series.tsv)
maps 26 locally held commit deltas and 33 checkout deltas to their parents,
result trees where available, and SHA-256 digests. The filenames use
local worktree labels, without machine-specific paths.

To recover one experiment, start in a disposable checkout of the recorded
parent. When the parent itself appears in the local commit column, walk
back until a GitHub commit is available, then apply those deltas oldest
first. Use an absolute path to this archive from a separate checkout.

```sh
git apply --check "$ARCHIVE/$PATCH"
git apply --index "$ARCHIVE/$PATCH"
git write-tree
```

Compare the resulting tree with the manifest. For an original merge the
patch is relative to the first parent. It preserves content, without the
original commit metadata or topology. Eight external review patches were
verified in reverse against their working files. The others were applied
in temporary indexes. The compiled HB.class was omitted from the 815
review copy. HB.java is present. Original inputs from the ORE collection
and build outputs are not bundled.

| Snapshot labels | Purpose |
| --- | --- |
| commit-* | Content of local-only commits, including finite consistency, conformance integration, nested prefixes and non-Horn indexing. See the context column. |
| baseline674nested, fix674, merge814, mut815, mutrev823, rev834 | Prefix, wedge return and parent blocking review snapshots, controls and mutation experiments. |
| control804, scope754, probe*, remut, r774 | Temporary controls, profiling hooks, mutation trials, datatype and wedge diagnostics. Some intentionally alter reasoning. |
| integration806, kmrow777, m3777, m3c, replay777 | Incremental conversion, removal, snapshot and replay experiments. |
| blocking363, laws363, cell853 | Assurance and RDF reader trials including earlier staged integration changes. |
| imfix, trial839, *-pr836-src, *-pr839-src, test-src | Guarded paths and parent-obligation review work against different bases, plus an ORE matrix control. |

Check the current server branch before porting any change. Many experiments
were superseded by later PRs. Test instrumentation, mutations and historical
mixtures of main and PR files are retained for diagnosis only.
