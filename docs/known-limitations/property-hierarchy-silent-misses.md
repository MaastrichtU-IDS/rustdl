# `property-hierarchy` can miss an inclusion without naming a gap

**Status:** open, a sound under-approximation. The rows that are listed hold.

`property-hierarchy` closes the told property axioms and never asks the reasoner. It names the constructs that can lead to more inclusions in `structural_gaps`. An empty list means that none of the known constructs occurs; it does not mean that nothing is missing. To decide one pair, use `rustdl justify FILE subproperty P Q`, which reasons.

A search over 3,700 small random ontologies (December 2026) found 48 missed pairs in 24 files with an empty `structural_gaps`. Their causes:

| Cause | Example | Named now |
|---|---|---|
| A chain that can run along one edge | `r ∘ r⁻ ∘ r ⊑ s` gives `r ⊑ s`; so does `r ∘ r ⊑ s` for a symmetric and transitive `r` | `object-chain-loop` |
| A domain or range that is empty by its form | `Range(r, A ⊓ B)` with `B ⊑ ⊥`; `Domain(r, ∃q.Self)` with an irreflexive `q`; `C ≡ ¬⊤` | `object-empty-property`, `data-empty-property` |
| Chains that only work together | `Symmetric(r)`, `r⁻ ∘ r⁻ ⊑ s`, `s ∘ r ∘ r⁻ ∘ r ⊑ s` gives `r ⊑ s` | no |
| A domain or range that needs reasoning to be empty | `C ≡ ¬(B ⊓ C)`, `Domain(r, ¬C ⊓ ∃q.B)` | no |
| A domain of one element, not written as `⊤ ⊑ {a}` | `⊤ ≡ {a} ⊔ C`, `D ≡ ¬C`, `¬E ⊑ D`, `E ⊑ {a}`, `r⁻ ⊑ s` gives `r ⊑ s` | no |

The last three have no test that is both cheap and certain:

- **Chains together:** this is a question about the language that the chain axioms generate.
- **Empty by reasoning:** it needs the satisfiability of each domain and range, one class query per property.
- **One element:** it needs the size of the domain, which only the full reasoner can bound.

A sound way to close all of them would be to ask the reasoner for each pair of properties, as `justify` does for one. That is quadratic in the number of properties, so it would have to be an option.

Tests: `chain_over_one_edge` and `empty_domain_or_range_by_form` in `crates/owl-dl-reasoner/tests/property_structural_gaps.rs`.
