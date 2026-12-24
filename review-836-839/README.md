Cases from the review of #836 (2951b287) and #839 (c4fa2c8d). "main" is fda44244.

| File | Command | Correct answer | Wrong on |
|---|---|---|---|
| 836_abox.ofn | consistent | inconsistent (HermiT, KM, main) | #836, both merged |
| 836_classify.ofn | classify | j_Q unsatisfiable (main) | #836, both merged |
| 839_classify.ofn | classify | j_P unsatisfiable (main) | #839, both merged |
| both_cross_839stalls.ofn | classify | j_Q unsatisfiable (#836) | main, #839, both merged |
| both_cross_836stalls.ofn | classify | j_Q unsatisfiable (#839) | main, #836, both merged |
| 839_slow.ofn | consistent | consistent, about 0 s (main) | #839, both merged: about 10 CPU-s |
| po00096.ofn | classify | 0.03 s (main) | #839: 0.5 s |
| m1233.ofn | classify | C0 to C3 all unsatisfiable (HermiT) | main misses C0, C3; #836 finds C0 but drops C3 ⊑ C0 |

`mut.py` and `stage.py` are the reviewer's prototype scripts (charge refusals; staged retry). Paths inside them are local to the reviewer's machine.

Recheck of #836 at 238f7513 (time only, answers are correct):

| File | Command | main | #836 |
|---|---|---|---|
| 836v2_slow_a.ofn | consistent | 0.4 CPU-s | 9.7 |
| 836v2_slow_a.ofn | realize | 1.2 CPU-s | 42.5 |
| 836v2_slow.ofn | classify | 0.3 CPU-s | 1.6 |
| 836v2_two_slices_a.ofn | consistent | 8.9 CPU-s | 19.2 |
