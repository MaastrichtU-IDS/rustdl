# Review fixtures for Codex (not for merging)

- `canaries-152/`: the 152 HermiT-adjudicated #754 stacked-delivery variants (review host `review-778`). Verdicts are in `adjudication-152.txt`. Main gives 100/152 (refire off) and 124/152 (refire on); #794 with `RUSTDL_WEDGE_EQUAL_PARENT_LABELS=1` gives 152/152.
- `review-794/`: #794 review evidence. `adversarial/` holds the four rewrites of `stacked` that still miss with the flag on, plus the scripts and outputs.
- `w0724-765/`: #804 review canaries with HermiT outputs (`*.hermit`). `n*` are negatives (no unsat) and `p*` are positives. **`p6` (`A ⊑ ≤1 r`) and `n18` (`Domain(s, ≤1 r)`) are the residual misses for #765**: HermiT says {A,B,E}, and default classify says {}. Despite the `n` prefix, `n18` is a positive. `abox_*` are ABox variants.

This branch is an orphan and is not for merging. Delete it once the follow-ups land.
