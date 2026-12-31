# `realize` can lose a direct type when `classify` finds only half of an equivalence

**Found:** 2026-12-31 (review of #896's nominal half) · **Status:** open · **Severity:** a missing
direct type with no signal in `realize`. `types` is complete here.

`C1` and `C3` are equivalent, and `i0` and `i1` belong to both:

```
SubClassOf(:C1 ObjectSomeValuesFrom(ObjectInverseOf(:t) :C1))
SubClassOf(:C1 ObjectAllValuesFrom(:s :C4))
SubClassOf(:C4 :C5)
SubClassOf(:C5 ObjectSomeValuesFrom(:s ObjectSomeValuesFrom(:s :C3)))
SubObjectPropertyOf(:t :s)
SubClassOf(:C4 ObjectMaxCardinality(1 :s))
SubClassOf(:C3 ObjectSomeValuesFrom(ObjectInverseOf(:s) ObjectOneOf(:i1)))
SubClassOf(:C5 ObjectSomeValuesFrom(ObjectInverseOf(:r) ObjectOneOf(:i1)))
ClassAssertion(:C1 :i0)
ObjectPropertyAssertion(:s :i0 :i1)
```

`classify` finds `C1 ⊑ C3` but not `C3 ⊑ C1`, which follows only through the facts about the
individuals. `realize` therefore takes `C3` for a strict superclass of `C1` and lists only `C1` as
a direct type. Version 0.9.0 found neither half, and then the check of pairs of direct types (#388)
kept both. So finding more in `classify` can remove a correct direct type.

`classify` does report the gap (`wedge_abox_blind: true`, #533). `realize` does not pass it on, and
`direct_types_unverified` stays `false`, since it speaks only of types that are listed.

**Way around it:** `RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE=1` finds both halves, and both types are
direct again, at a time cost.

**Possible fixes, neither built:**

- Test `D ⊑ C` before `D` is dropped from the direct types because of `C ⊑ D`. That is exact, but
  needs a test for each such pair of types, where #388 tests only the pairs that remain. On a
  deep hierarchy nearly every type is dropped, so the cost has to be measured first.
- Report it: set a field when `classify` was `wedge_abox_blind`. That is cheap, but
  `direct_types_unverified` means something else today, and other causes of a one-way equivalence
  (any subsumption that `classify` misses) would still go unreported.
