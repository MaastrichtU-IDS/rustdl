# Two empty duplicate commits on `main` (#576)

`main` holds three commits with the same subject,
"fix(#569): the wedge's ≤n partition enumeration reads the deadline (#576)", all dated
2026-11-25:

| commit | content |
|---|---|
| `29ee20c8` | the real #576 change (1 file, +183 −3) |
| `222cb9f9` | empty: changes no file |
| `2c5759cf` | empty: changes no file |

**Cause.** During a GitHub partial outage on 2026-11-25 (Pull Requests and Git Operations),
`gh pr merge 576` kept returning errors and `gh pr view` kept reporting the PR open, so the
merge was retried in a loop. Each retry that had in fact landed produced another squash commit;
the second and third had nothing left to change.

**Decision (2026-11-30, maintainer).** They stay. Removing them would mean rewriting and
force-pushing every commit after them (49 at the time), which would orphan the commit hashes
cited in merged PRs, issue comments and the `refs/archive/heads/*` branch archive, and force a
rebase of every open branch and checkout. They change no file, so they affect no build, test or
`git blame` line.

**For readers of the history.** Treat `222cb9f9` and `2c5759cf` as no-ops; `29ee20c8` is #576.
Merges are no longer retried in a loop: after a failed merge, check `origin/main` for the commit
before trying again.
