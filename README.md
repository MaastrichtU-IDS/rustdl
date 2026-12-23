Fixtures from the Fable reviews of PR #809 and #812 (#765). Not for merge.
- review-809/: the ORIGINAL 73 #809 canaries (c*, d*) with .hermit answers
- review-812/new, new2: route near-misses (.ofn + .hermit); new3: same with an unrelated loop added (opens the has_return prefilter)
- review-812/sabotage.patch: env-switched sabotages used in the review (RUSTDL_SAB=<n>)
Suggested regression files: r06/d18 (qualified max Domain/Range), q08 (qualified-domain), l04/r05/d19 (<=2 Domain/Range), q07, t02 in new3 (return into a superclass), e04/e07 (chain edge; clause-level).
