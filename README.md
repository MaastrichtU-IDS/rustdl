# #807 review fixtures for Codex (not for merging)

- `adversarial/`: 20 new rewrites of `stacked` (15 positives, 5 satisfiable controls). The four medium misses are n1, n1b, n2 and n2b; the indirect-functionality residuals are n4, n5 and n7.
- `hermit/`: HermiT outputs for each file.
- `out/`: rustdl run logs (head 136f4222 and base 9d720620, guard on and off).
- `scripts/`: the drivers used.

The #808 hang fixtures (`g363n-case-00292`, `g363u-case-00604`) are in the soundness net (`tests/soundness-net/`).

This branch is an orphan and is not for merging. Delete it after use.
