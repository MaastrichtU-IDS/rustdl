# Review cases for #877, #880 and #881

All answers checked with HermiT. Tested heads: #877 `db6e2a9f`, #880 `a6deea2d`, #881 `7a798a41`,
against `main` at `375fe5e3`, at `--pair-timeout-ms` 5, 1000 and 10000.

| File | Expected | main | #877 | #880 | #881 |
|---|---|---|---|---|---|
| `881_ring_sub.ofn` | C ⊑ D | found | lost | lost | lost |
| `881_order.ofn` | C empty | found | found | lost | lost |
| `881_miss_rule_from_target.ofn` | C empty | missed | missed | missed | missed |
| `881_miss_two_heads.ofn` | C empty | missed | missed | missed | missed |
| `881_miss_root_label.ofn` | C empty | missed | missed | missed | missed |
| `881_miss_hop.ofn` | C empty | missed | missed | missed | missed |

`fallback-fix.patch` is an experiment on #881 with test switches (`XP=…`). Only the `XP=64` part,
in `probe_with_fallback`, is the proposed fix for `881_ring_sub.ofn`. Do not apply it as it is.
