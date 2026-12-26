//! Stored form of a checked model. A certificate carries no authority of its
//! own: checking one runs the independent evaluator on the original ontology.
//! The digest and the exact name lists only tie the file to that ontology.
use super::{BTreeMap, BTreeSet, Iri, Model, Ontology, Screen};
use serde::{Deserialize, Deserializer, Serialize, de};
use sha2::{Digest, Sha256};
use std::{fmt, marker::PhantomData};

const FORMAT: &str = "rustdl-finite-model";
const VERSION: u32 = 1;

/// Read before the rest, so a later version is named instead of misread.
#[derive(Deserialize)]
struct Header {
    format: String,
    version: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Certificate<M> {
    format: String,
    version: u32,
    ontology_sha256: String,
    query: Vec<String>,
    model: M,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn encode(model: &Model, bytes: &[u8], query: &[String]) -> serde_json::Result<String> {
    let mut text = serde_json::to_string(&Certificate {
        format: FORMAT.into(),
        version: VERSION,
        ontology_sha256: digest(bytes),
        query: query.to_vec(),
        model,
    })?;
    text.push('\n');
    Ok(text)
}

/// `onto` and `screen` must come from a complete, supported read of `bytes`.
pub(super) fn check(
    certificate: &[u8],
    bytes: &[u8],
    onto: &Ontology,
    screen: &Screen,
    query: &[String],
) -> Result<Model, String> {
    let malformed = |e: serde_json::Error| format!("malformed: {e}");
    let header: Header = serde_json::from_slice(certificate).map_err(malformed)?;
    if header.format != FORMAT {
        return Err(format!("unknown format {:?}", header.format));
    }
    if header.version != VERSION {
        return Err(format!("unsupported version {}", header.version));
    }
    let found: Certificate<Model> = serde_json::from_slice(certificate).map_err(malformed)?;
    if found.ontology_sha256 != digest(bytes) {
        return Err("made for a different ontology file".into());
    }
    if found.query != query {
        return Err(format!("made for a different query: {:?}", found.query));
    }
    let model = found.model;
    same_names("class", &model.classes, &screen.classes)?;
    same_names("object property", &model.properties, &screen.properties)?;
    same_names("individual", &model.individuals, &screen.individuals)?;
    model.check(onto, query)?;
    Ok(model)
}

fn same_names<V>(
    kind: &str,
    listed: &BTreeMap<String, V>,
    used: &BTreeSet<Iri>,
) -> Result<(), String> {
    if let Some(name) = listed.keys().find(|name| !used.contains(name.as_str())) {
        return Err(format!("unknown {kind} {name}"));
    }
    if let Some(name) = used.iter().find(|name| !listed.contains_key(name.as_ref())) {
        return Err(format!("missing {kind} {name}"));
    }
    Ok(())
}

/// A plain map keeps the last of two equal keys and hides the other.
pub(super) fn unique<'de, D: Deserializer<'de>, V: Deserialize<'de>>(
    input: D,
) -> Result<BTreeMap<String, V>, D::Error> {
    struct Unique<V>(PhantomData<V>);
    impl<'de, V: Deserialize<'de>> de::Visitor<'de> for Unique<V> {
        type Value = BTreeMap<String, V>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an object with distinct names")
        }
        fn visit_map<A: de::MapAccess<'de>>(self, mut input: A) -> Result<Self::Value, A::Error> {
            let mut map = BTreeMap::new();
            while let Some((name, value)) = input.next_entry::<String, V>()? {
                if map.contains_key(&name) {
                    return Err(de::Error::custom(format!("repeated name {name}")));
                }
                map.insert(name, value);
            }
            Ok(map)
        }
    }
    input.deserialize_map(Unique(PhantomData))
}
