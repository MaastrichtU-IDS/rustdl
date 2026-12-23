# Cases for rechecking classes the wedge validator flags (#754, #765)

Measured on main cafa9f40, defaults unless stated.

- `754-807/`, `754-814/`: 70 adversarial cases from the #807 and #814 reviews. Default classify matches HermiT on 59.
- `765/`: the two #765 reproducers, scoped versions, a control, and 8 new variants (5 missed by default classify).
- `hermit.tsv`: file and unsatisfiable classes from HermiT (robot.jar, OWL API).
- `ore34.tsv`: one run each, one thread, 90 s cap, on the 34 ORE files with an invalid exit in the December census.
