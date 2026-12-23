Fixtures from the Fable review of PR #815 (#674), head 1c2accb1. Not for merge.
- can/: 56 hand canaries (+ _ctl controls); can.hermit/: HermiT answers; can.res: head/base results
- exp/fanK_{rd,nr}.ofn: F1 factorial-growth reproducers (RUSTDL_ANYWHERE_BLOCKING=0 RUSTDL_HYPERTABLEAU=0 RUSTDL_NONSIMPLE_MAX_STATES=1 rustdl sat FILE http://ex/#Q)
- tool/: generator, HermiT driver, run/compare scripts
F2 fixture: can/c02_mirror.ofn (HermiT: P, Q, X unsat; run at RUSTDL_NONSIMPLE_MAX_STATES=1)
F5: can/c04c_t2_inverse_reader.ofn is a HermiT defect (Konclude and rustdl: P, Q, X unsat).
