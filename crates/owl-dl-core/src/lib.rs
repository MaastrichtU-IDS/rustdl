//! Core IR, normalization, and shared utilities for the rustdl OWL DL reasoner.
//!
//! Phase 0 (in progress) lands the interned concept IR with structural sharing.
//! Phase 1 will add NNF, structural transformation, absorption, told-subsumers,
//! and told-disjoints.
//!
//! See `owl-dl-reasoner-rust-strategy-v2.md` at the workspace root for the
//! full plan.

pub mod absorb;
pub mod approx_saturation;
pub mod clause;
pub mod clause_coverage;
mod component_order;
pub mod convert;
pub mod convert_back;
pub mod data_axioms;
pub mod definitions;
pub mod disjunction_existential;
pub mod disjunctive_antecedent;
pub mod dropped;
pub mod functional_forall;
pub mod ir;
pub mod locality;
pub mod negation_gci;
pub mod nesting;
pub mod nonsimple;
pub mod normalize;
pub mod ontology;
pub mod owx;
pub mod parse_limits;
pub mod provenance;
pub mod rdf;
pub mod residual_absorbability;
pub mod residual_trigger;
pub mod role_hierarchy;
pub mod rules;
pub mod set_operands;
pub mod string_facets;
pub mod string_lang;
pub mod told;
pub mod told_definition_match;
pub mod top_bottom_roles;
pub mod transform;
pub mod value_sort;
pub mod vocab;

pub use absorb::{AbsorbedTBox, ConceptRule, NominalRule, RoleRule, absorb, absorb_roles};
pub use convert::{
    ConversionError, DKEY_IRI_PREFIX, OWL_NOTHING_IRI, OWL_THING_IRI, convert_class_expression,
    convert_component, convert_individual, convert_object_property, convert_ontology,
    decode_anyuri_dkey, decode_bool_dkey, decode_date_dkey, decode_date_oneof_dkey,
    decode_datetime_dkey, decode_datetime_oneof_dkey, decode_decimal_dkey,
    decode_decimal_oneof_dkey, decode_double_dkey, decode_double_oneof_dkey, decode_float_dkey,
    decode_float_oneof_dkey, decode_int_oneof_dkey, decode_int_set_dkey, decode_integer_dkey,
    decode_string_dkey, display_class_iri, is_builtin_class_iri, is_dkey_iri, is_lang_dkey_iri,
    lang_dkey_display,
};
pub use convert_back::{axiom_to_component, concept_to_class_expression, convert_back};
pub use data_axioms::{
    DateKey, DateTimeKey, Decimal, OrdF64, StrSet, literal_provably_outside_range,
};
pub use definitions::{Definitions, extract_definitions};
pub use dropped::DroppedAxioms;
pub use ir::{ClassId, ConceptExpr, ConceptId, ConceptPool, IndividualId, Role, RoleId};
pub use normalize::{is_nnf, nnf_axioms, nnf_complement, to_nnf};
pub use ontology::{Axiom, CapacityFold, InternalOntology, SubRolePath};
pub use role_hierarchy::{RoleHierarchy, RoleHierarchyBuilder};
pub use rules::{is_hidden_class_iri, is_rule_iri};
pub use set_operands::CollapsedOperands;
pub use told::{ToldTables, build_told_tables};
pub use transform::transform;
pub use value_sort::ValueSort;
pub use vocab::Vocabulary;
