use std::cmp::Ordering;
use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use num_bigint::BigInt;
use num_rational::BigRational;

use crate::value::{Value, MAX_EXACT_INTEGER_BITS};

pub const MAX_DICT_ENTRIES: usize = 100_000;
pub const MAX_DICT_KEY_DEPTH: usize = 128;
pub const MAX_DICT_KEY_NODES: usize = 10_000;
/// Retained representative plus canonical payload bytes for one key.
pub const MAX_DICT_KEY_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_DICT_KEY_STRING_BYTES: usize = 1024 * 1024;
/// Aggregate caps prevent valid per-key maxima from multiplying without bound.
pub const MAX_DICT_RETAINED_KEY_NODES: usize = 131_072;
pub const MAX_DICT_RETAINED_KEY_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DictKeyError {
    NaN,
    Unhashable { type_name: String },
    StringKeyRequired { type_name: String },
    Depth,
    Nodes,
    KeyBytes,
    StringBytes,
    ExactIntegerBits { component: &'static str, bits: u64 },
    Entries,
    RetainedNodes,
    RetainedBytes,
}

impl DictKeyError {
    pub fn error_kind(&self) -> &'static str {
        match self {
            Self::NaN | Self::Unhashable { .. } | Self::StringKeyRequired { .. } => "TypeError",
            Self::Depth
            | Self::Nodes
            | Self::KeyBytes
            | Self::StringBytes
            | Self::ExactIntegerBits { .. }
            | Self::Entries
            | Self::RetainedNodes
            | Self::RetainedBytes => "ResourceLimit",
        }
    }
}

impl fmt::Display for DictKeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NaN => write!(formatter, "NaN is not a valid dictionary key"),
            Self::Unhashable { type_name } => {
                write!(formatter, "unhashable dictionary key of type '{type_name}'")
            }
            Self::StringKeyRequired { type_name } => {
                write!(formatter, "string dictionary key required, got '{type_name}'")
            }
            Self::Depth => write!(
                formatter,
                "dictionary key exceeds the {MAX_DICT_KEY_DEPTH}-level depth limit"
            ),
            Self::Nodes => write!(
                formatter,
                "dictionary key exceeds the {MAX_DICT_KEY_NODES}-node limit"
            ),
            Self::KeyBytes => write!(
                formatter,
                "dictionary key exceeds the {MAX_DICT_KEY_BYTES}-byte aggregate key limit"
            ),
            Self::StringBytes => write!(
                formatter,
                "dictionary key contains a string larger than the {MAX_DICT_KEY_STRING_BYTES}-byte limit"
            ),
            Self::ExactIntegerBits { component, bits } => write!(
                formatter,
                "dictionary key {component} requires {bits} bits, exceeding the {MAX_EXACT_INTEGER_BITS}-bit exact-integer limit"
            ),
            Self::Entries => write!(
                formatter,
                "dictionary exceeds the {MAX_DICT_ENTRIES}-entry limit"
            ),
            Self::RetainedNodes => write!(
                formatter,
                "dictionary keys exceed the {MAX_DICT_RETAINED_KEY_NODES}-node retained limit"
            ),
            Self::RetainedBytes => write!(
                formatter,
                "dictionary keys exceed the {MAX_DICT_RETAINED_KEY_BYTES}-byte retained limit"
            ),
        }
    }
}

impl std::error::Error for DictKeyError {}

/// Canonical identity and deterministic order for every immutable Sema key.
/// Bool intentionally has its own domain; finite scalars share exact rational
/// identity, including Float/Sim values represented by their binary fraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DictKey {
    None,
    Bool(bool),
    NegativeInfinity,
    Numeric(BigRational),
    PositiveInfinity,
    Str(Rc<str>),
    Tuple(Vec<DictKey>),
    Enum {
        enum_name: String,
        variant: String,
        payload: Vec<DictKey>,
    },
    Truth(crate::finite::TruthValue),
    FiniteSet(Vec<DictKey>),
}

impl DictKey {
    pub(crate) fn from_value(value: &Value) -> Result<Self, DictKeyError> {
        Self::from_value_with_cost(value).map(|(key, _)| key)
    }

    pub(crate) fn from_value_with_cost(value: &Value) -> Result<(Self, KeyCost), DictKeyError> {
        let mut budget = KeyBudget { nodes: 0, bytes: 0 };
        let key = Self::from_value_inner(value, 0, &mut budget)?;
        Ok((
            key,
            KeyCost {
                nodes: budget.nodes,
                bytes: budget.bytes,
            },
        ))
    }

    fn from_value_inner(
        value: &Value,
        depth: usize,
        budget: &mut KeyBudget,
    ) -> Result<Self, DictKeyError> {
        if depth > MAX_DICT_KEY_DEPTH {
            return Err(DictKeyError::Depth);
        }
        budget.nodes = budget.nodes.checked_add(1).ok_or(DictKeyError::Nodes)?;
        if budget.nodes > MAX_DICT_KEY_NODES {
            return Err(DictKeyError::Nodes);
        }
        match value {
            Value::None => Ok(Self::None),
            Value::Bool(value) => Ok(Self::Bool(*value)),
            Value::Int(value) => {
                budget.add_bytes(std::mem::size_of::<i64>())?;
                Ok(Self::Numeric(BigRational::from_integer(BigInt::from(
                    *value,
                ))))
            }
            Value::BigInt(value) => {
                check_exact_bits("integer", value)?;
                budget.add_bytes(integer_bytes(value).saturating_mul(2))?;
                Ok(Self::Numeric(BigRational::from_integer((**value).clone())))
            }
            Value::Rational(value) => {
                check_exact_bits("rational numerator", value.numer())?;
                check_exact_bits("rational denominator", value.denom())?;
                budget.add_bytes(rational_bytes(value).saturating_mul(2))?;
                Ok(Self::Numeric((**value).clone()))
            }
            Value::Float(value) | Value::Sim(value) if value.is_nan() => Err(DictKeyError::NaN),
            Value::Float(value) | Value::Sim(value) if value.is_infinite() => {
                Ok(if value.is_sign_positive() {
                    Self::PositiveInfinity
                } else {
                    Self::NegativeInfinity
                })
            }
            Value::Float(value) | Value::Sim(value) => {
                let rational =
                    BigRational::from_float(*value).expect("finite f64 has an exact rational");
                budget.add_bytes(rational_bytes(&rational))?;
                Ok(Self::Numeric(rational))
            }
            Value::Str(value) => {
                check_string(value)?;
                budget.add_bytes(value.len().saturating_mul(2))?;
                Ok(Self::Str(Rc::from(value.as_str())))
            }
            Value::Tuple(values) => values
                .iter()
                .map(|value| Self::from_value_inner(value, depth + 1, budget))
                .collect::<Result<_, _>>()
                .map(Self::Tuple),
            Value::Enum(value) => {
                check_string(&value.enum_name)?;
                check_string(&value.variant)?;
                budget.add_bytes(value.enum_name.len().saturating_mul(2))?;
                budget.add_bytes(value.variant.len().saturating_mul(2))?;
                let payload = value
                    .payload
                    .iter()
                    .map(|value| Self::from_value_inner(value, depth + 1, budget))
                    .collect::<Result<_, _>>()?;
                Ok(Self::Enum {
                    enum_name: value.enum_name.clone(),
                    variant: value.variant.clone(),
                    payload,
                })
            }
            Value::Truth(value) => {
                if let crate::finite::TruthValue::Unknown(reason) = value {
                    check_string(reason)?;
                    budget.add_bytes(reason.len().saturating_mul(2))?;
                }
                Ok(Self::Truth(value.clone()))
            }
            Value::FiniteSet(value) => value
                .values()
                .map(|value| Self::from_value_inner(value, depth + 1, budget))
                .collect::<Result<_, _>>()
                .map(Self::FiniteSet),
            other => Err(DictKeyError::Unhashable {
                type_name: other.type_name(),
            }),
        }
    }

    pub(crate) fn stable_hash(&self) -> u64 {
        let mut hash = 0xcbf29ce484222325;
        self.write_hash(&mut hash);
        hash
    }

    pub(crate) fn stable_hash_value(value: &Value) -> Result<u64, DictKeyError> {
        let mut hash = 0xcbf29ce484222325;
        match value {
            Value::None => hash_feed(&mut hash, &[0]),
            Value::Bool(value) => hash_feed(&mut hash, &[1, u8::from(*value)]),
            Value::Float(value) | Value::Sim(value) if value.is_infinite() => {
                hash_feed(&mut hash, &[if value.is_sign_positive() { 4 } else { 2 }]);
            }
            Value::Int(value) => {
                hash_feed(&mut hash, &[3]);
                let bytes = value.to_be_bytes();
                hash_part(&mut hash, minimal_signed_bytes(&bytes));
                hash_part(&mut hash, &[1]);
            }
            Value::Str(value) => {
                check_string(value)?;
                hash_feed(&mut hash, &[5]);
                hash_part(&mut hash, value.as_bytes());
            }
            _ => return Self::from_value(value).map(|key| key.stable_hash()),
        }
        Ok(hash)
    }

    fn write_hash(&self, hash: &mut u64) {
        match self {
            Self::None => hash_feed(hash, &[0]),
            Self::Bool(value) => hash_feed(hash, &[1, u8::from(*value)]),
            Self::NegativeInfinity => hash_feed(hash, &[2]),
            Self::Numeric(value) => {
                hash_feed(hash, &[3]);
                hash_part(hash, &value.numer().to_signed_bytes_be());
                hash_part(hash, &value.denom().to_signed_bytes_be());
            }
            Self::PositiveInfinity => hash_feed(hash, &[4]),
            Self::Str(value) => {
                hash_feed(hash, &[5]);
                hash_part(hash, value.as_bytes());
            }
            Self::Tuple(values) => {
                hash_feed(hash, &[6]);
                hash_feed(hash, &(values.len() as u64).to_be_bytes());
                for value in values {
                    value.write_hash(hash);
                }
            }
            Self::Enum {
                enum_name,
                variant,
                payload,
            } => {
                hash_feed(hash, &[7]);
                hash_part(hash, enum_name.as_bytes());
                hash_part(hash, variant.as_bytes());
                hash_feed(hash, &(payload.len() as u64).to_be_bytes());
                for value in payload {
                    value.write_hash(hash);
                }
            }
            Self::Truth(crate::finite::TruthValue::False) => hash_feed(hash, &[8, 0]),
            Self::Truth(crate::finite::TruthValue::Unknown(reason)) => {
                hash_feed(hash, &[8, 1]);
                hash_part(hash, reason.as_bytes());
            }
            Self::Truth(crate::finite::TruthValue::True) => hash_feed(hash, &[8, 2]),
            Self::FiniteSet(values) => {
                hash_feed(hash, &[9]);
                hash_feed(hash, &(values.len() as u64).to_be_bytes());
                for value in values {
                    value.write_hash(hash);
                }
            }
        }
    }
}

impl DictKey {
    /// Persistent v2 wire order. Existing ranks are immutable; append new key
    /// domains or bump the codec version instead of inserting between them.
    fn wire_rank(&self) -> u8 {
        match self {
            Self::None => 0,
            Self::Bool(_) => 1,
            Self::NegativeInfinity => 2,
            Self::Numeric(_) => 3,
            Self::PositiveInfinity => 4,
            Self::Str(_) => 5,
            Self::Tuple(_) => 6,
            Self::Enum { .. } => 7,
            Self::Truth(_) => 8,
            Self::FiniteSet(_) => 9,
        }
    }
}

impl Ord for DictKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.wire_rank()
            .cmp(&other.wire_rank())
            .then_with(|| match (self, other) {
                (Self::Bool(left), Self::Bool(right)) => left.cmp(right),
                (Self::Numeric(left), Self::Numeric(right)) => left.cmp(right),
                (Self::Str(left), Self::Str(right)) => left.cmp(right),
                (Self::Tuple(left), Self::Tuple(right)) => left.cmp(right),
                (
                    Self::Enum {
                        enum_name: left_name,
                        variant: left_variant,
                        payload: left_payload,
                    },
                    Self::Enum {
                        enum_name: right_name,
                        variant: right_variant,
                        payload: right_payload,
                    },
                ) => (left_name, left_variant, left_payload).cmp(&(
                    right_name,
                    right_variant,
                    right_payload,
                )),
                (Self::Truth(left), Self::Truth(right)) => left.cmp(right),
                (Self::FiniteSet(left), Self::FiniteSet(right)) => left.cmp(right),
                _ => Ordering::Equal,
            })
    }
}

impl PartialOrd for DictKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn hash_part(hash: &mut u64, value: &[u8]) {
    hash_feed(hash, &(value.len() as u64).to_be_bytes());
    hash_feed(hash, value);
}

fn hash_feed(hash: &mut u64, value: &[u8]) {
    for byte in value {
        *hash ^= u64::from(*byte);
        *hash = (*hash).wrapping_mul(0x100000001b3);
    }
}

fn minimal_signed_bytes(bytes: &[u8; 8]) -> &[u8] {
    let mut start = 0;
    while start < bytes.len() - 1
        && ((bytes[start] == 0 && bytes[start + 1] & 0x80 == 0)
            || (bytes[start] == 0xff && bytes[start + 1] & 0x80 != 0))
    {
        start += 1;
    }
    &bytes[start..]
}

fn check_string(value: &str) -> Result<(), DictKeyError> {
    if value.len() > MAX_DICT_KEY_STRING_BYTES {
        return Err(DictKeyError::StringBytes);
    }
    Ok(())
}

fn check_exact_bits(component: &'static str, value: &BigInt) -> Result<(), DictKeyError> {
    let bits = value.bits();
    if bits > MAX_EXACT_INTEGER_BITS {
        return Err(DictKeyError::ExactIntegerBits { component, bits });
    }
    Ok(())
}

fn integer_bytes(value: &BigInt) -> usize {
    usize::try_from(value.bits())
        .unwrap_or(usize::MAX)
        .div_ceil(8)
        .max(1)
}

fn rational_bytes(value: &BigRational) -> usize {
    integer_bytes(value.numer()).saturating_add(integer_bytes(value.denom()))
}

struct KeyBudget {
    nodes: usize,
    bytes: usize,
}

impl KeyBudget {
    fn add_bytes(&mut self, bytes: usize) -> Result<(), DictKeyError> {
        self.bytes = self
            .bytes
            .checked_add(bytes)
            .ok_or(DictKeyError::KeyBytes)?;
        if self.bytes > MAX_DICT_KEY_BYTES {
            return Err(DictKeyError::KeyBytes);
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct KeyCost {
    pub(crate) nodes: usize,
    pub(crate) bytes: usize,
}

#[derive(Clone)]
struct DictEntry {
    representative: Value,
    value: Value,
    cost: KeyCost,
}

/// Ordered dictionary storage. Equal-key overwrite replaces only the value, so
/// iteration and codecs retain the first inserted key representation.
#[derive(Clone, Default)]
pub struct DictVal {
    entries: BTreeMap<DictKey, DictEntry>,
    string_index: BTreeMap<Rc<str>, DictKey>,
    retained_key_nodes: usize,
    retained_key_bytes: usize,
}

impl DictVal {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn from_string_map(values: BTreeMap<String, Value>) -> Result<Self, DictKeyError> {
        if values.len() > MAX_DICT_ENTRIES {
            return Err(DictKeyError::Entries);
        }
        let mut result = Self::new();
        for (key, value) in values {
            result.try_insert(Value::str(key), value)?;
        }
        Ok(result)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.string_index.clear();
        self.retained_key_nodes = 0;
        self.retained_key_bytes = 0;
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        let key = self.string_index.get(key)?;
        self.entries.get(key).map(|entry| &entry.value)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        let key = self.string_index.get(key)?;
        self.entries.get_mut(key).map(|entry| &mut entry.value)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let key = self.string_index.get(key)?.clone();
        self.remove_entry(&key)
    }

    pub fn try_insert_string(
        &mut self,
        key: String,
        value: Value,
    ) -> Result<Option<Value>, DictKeyError> {
        self.try_insert(Value::str(key), value)
    }

    pub fn get_value(&self, key: &Value) -> Result<Option<&Value>, DictKeyError> {
        if let Value::Str(key) = key {
            return Ok(self.get(key));
        }
        Ok(self
            .entries
            .get(&DictKey::from_value(key)?)
            .map(|entry| &entry.value))
    }

    pub fn contains_value(&self, key: &Value) -> Result<bool, DictKeyError> {
        Ok(self.get_value(key)?.is_some())
    }

    pub fn remove_value(&mut self, key: &Value) -> Result<Option<Value>, DictKeyError> {
        if let Value::Str(key) = key {
            return Ok(self.remove(key));
        }
        Ok(self.remove_entry(&DictKey::from_value(key)?))
    }

    fn remove_entry(&mut self, key: &DictKey) -> Option<Value> {
        let entry = self.entries.remove(key)?;
        if let DictKey::Str(text) = key {
            self.string_index.remove(text.as_ref());
        }
        self.retained_key_nodes = self
            .retained_key_nodes
            .checked_sub(entry.cost.nodes)
            .expect("dictionary retained-node accounting remains balanced");
        self.retained_key_bytes = self
            .retained_key_bytes
            .checked_sub(entry.cost.bytes)
            .expect("dictionary retained-byte accounting remains balanced");
        Some(entry.value)
    }

    pub fn try_insert(
        &mut self,
        representative: Value,
        value: Value,
    ) -> Result<Option<Value>, DictKeyError> {
        let (key, cost) = DictKey::from_value_with_cost(&representative)?;
        if let Some(entry) = self.entries.get_mut(&key) {
            return Ok(Some(std::mem::replace(&mut entry.value, value)));
        }
        if self.entries.len() >= MAX_DICT_ENTRIES {
            return Err(DictKeyError::Entries);
        }
        let retained_key_nodes = self
            .retained_key_nodes
            .checked_add(cost.nodes)
            .filter(|nodes| *nodes <= MAX_DICT_RETAINED_KEY_NODES)
            .ok_or(DictKeyError::RetainedNodes)?;
        let retained_key_bytes = self
            .retained_key_bytes
            .checked_add(cost.bytes)
            .filter(|bytes| *bytes <= MAX_DICT_RETAINED_KEY_BYTES)
            .ok_or(DictKeyError::RetainedBytes)?;
        self.entries.insert(
            key.clone(),
            DictEntry {
                representative,
                value,
                cost,
            },
        );
        if let DictKey::Str(text) = &key {
            self.string_index.insert(text.clone(), key);
        }
        self.retained_key_nodes = retained_key_nodes;
        self.retained_key_bytes = retained_key_bytes;
        Ok(None)
    }

    pub fn try_extend(&mut self, other: &Self) -> Result<(), DictKeyError> {
        let additions = other
            .entries
            .iter()
            .filter(|(key, _)| !self.entries.contains_key(*key))
            .collect::<Vec<_>>();
        if self.entries.len().saturating_add(additions.len()) > MAX_DICT_ENTRIES {
            return Err(DictKeyError::Entries);
        }
        let additional_nodes = additions.iter().try_fold(0_usize, |total, (_, entry)| {
            total.checked_add(entry.cost.nodes)
        });
        let retained_key_nodes = additional_nodes
            .and_then(|additional| self.retained_key_nodes.checked_add(additional))
            .filter(|nodes| *nodes <= MAX_DICT_RETAINED_KEY_NODES)
            .ok_or(DictKeyError::RetainedNodes)?;
        let additional_bytes = additions.iter().try_fold(0_usize, |total, (_, entry)| {
            total.checked_add(entry.cost.bytes)
        });
        let retained_key_bytes = additional_bytes
            .and_then(|additional| self.retained_key_bytes.checked_add(additional))
            .filter(|bytes| *bytes <= MAX_DICT_RETAINED_KEY_BYTES)
            .ok_or(DictKeyError::RetainedBytes)?;
        for (key, entry) in &other.entries {
            match self.entries.entry(key.clone()) {
                Entry::Occupied(mut occupied) => occupied.get_mut().value = entry.value.clone(),
                Entry::Vacant(vacant) => {
                    vacant.insert(entry.clone());
                    if let DictKey::Str(text) = key {
                        self.string_index.insert(text.clone(), key.clone());
                    }
                }
            }
        }
        self.retained_key_nodes = retained_key_nodes;
        self.retained_key_bytes = retained_key_bytes;
        Ok(())
    }

    pub fn keys(&self) -> impl Iterator<Item = &Value> {
        self.entries.values().map(|entry| &entry.representative)
    }

    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.entries.values().map(|entry| &entry.value)
    }

    pub fn entries(&self) -> impl Iterator<Item = (&Value, &Value)> {
        self.entries
            .values()
            .map(|entry| (&entry.representative, &entry.value))
    }

    pub(crate) fn canonical_entries(&self) -> impl Iterator<Item = (&DictKey, &Value, &Value)> {
        self.entries
            .iter()
            .map(|(key, entry)| (key, &entry.representative, &entry.value))
    }

    pub fn is_string_only(&self) -> bool {
        self.entries
            .keys()
            .all(|key| matches!(key, DictKey::Str(_)))
    }

    pub fn string_entries(&self) -> Result<Vec<(&str, &Value)>, DictKeyError> {
        self.entries
            .values()
            .map(|entry| match &entry.representative {
                Value::Str(key) => Ok((key.as_str(), &entry.value)),
                other => Err(DictKeyError::StringKeyRequired {
                    type_name: other.type_name(),
                }),
            })
            .collect()
    }

    pub fn deep_clone(&self) -> Self {
        Self {
            entries: self
                .entries
                .iter()
                .map(|(key, entry)| {
                    (
                        key.clone(),
                        DictEntry {
                            representative: entry.representative.clone(),
                            value: entry.value.deep_clone(),
                            cost: entry.cost,
                        },
                    )
                })
                .collect(),
            string_index: self.string_index.clone(),
            retained_key_nodes: self.retained_key_nodes,
            retained_key_bytes: self.retained_key_bytes,
        }
    }

    pub fn eq_values(&self, other: &Self) -> bool {
        self.entries.len() == other.entries.len()
            && self.entries.iter().all(|(key, entry)| {
                other
                    .entries
                    .get(key)
                    .is_some_and(|other| entry.value.eq_val(&other.value))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_keys_share_exact_identity_and_keep_the_first_representative() {
        let mut map = DictVal::new();
        map.try_insert(Value::Int(1), Value::str("int")).unwrap();
        map.try_insert(Value::Float(1.0), Value::str("float"))
            .unwrap();
        map.try_insert(
            Value::rational(BigInt::from(1), BigInt::from(1)).unwrap(),
            Value::str("rational"),
        )
        .unwrap();
        assert_eq!(map.len(), 1);
        assert!(matches!(map.keys().next(), Some(Value::Int(1))));
        assert_eq!(
            map.get_value(&Value::Float(1.0)).unwrap().unwrap().text(),
            "rational"
        );

        map.try_insert(Value::Bool(true), Value::str("bool"))
            .unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(
            map.get_value(&Value::Bool(true)).unwrap().unwrap().text(),
            "bool"
        );
    }

    #[test]
    fn allocation_free_scalar_hash_paths_match_canonical_keys() {
        for value in [
            Value::Int(i64::MIN),
            Value::Int(-129),
            Value::Int(-128),
            Value::Int(-1),
            Value::Int(0),
            Value::Int(127),
            Value::Int(128),
            Value::Int(i64::MAX),
            Value::str("record-key"),
            Value::Float(f64::NEG_INFINITY),
            Value::Sim(f64::INFINITY),
        ] {
            assert_eq!(
                DictKey::stable_hash_value(&value).unwrap(),
                DictKey::from_value(&value).unwrap().stable_hash()
            );
        }
    }

    #[test]
    fn binary_float_zero_and_infinity_keys_are_canonical() {
        let mut map = DictVal::new();
        map.try_insert(Value::Float(0.1), Value::str("binary"))
            .unwrap();
        let exact = Value::rational(
            BigInt::from(3_602_879_701_896_397_i64),
            BigInt::from(36_028_797_018_963_968_i64),
        )
        .unwrap();
        map.try_insert(exact, Value::str("same")).unwrap();
        map.try_insert(
            Value::rational(BigInt::from(1), BigInt::from(10)).unwrap(),
            Value::str("decimal"),
        )
        .unwrap();
        map.try_insert(Value::Float(-0.0), Value::str("negative zero"))
            .unwrap();
        map.try_insert(Value::Int(0), Value::str("zero")).unwrap();
        map.try_insert(Value::Float(f64::INFINITY), Value::str("float inf"))
            .unwrap();
        map.try_insert(Value::Sim(f64::INFINITY), Value::str("sim inf"))
            .unwrap();
        assert_eq!(map.len(), 4);
        assert_eq!(
            map.get_value(&Value::Float(0.1)).unwrap().unwrap().text(),
            "same"
        );
        assert_eq!(
            map.get_value(&Value::Int(0)).unwrap().unwrap().text(),
            "zero"
        );
        assert_eq!(
            map.get_value(&Value::Float(f64::INFINITY))
                .unwrap()
                .unwrap()
                .text(),
            "sim inf"
        );
    }

    #[test]
    fn recursive_tuple_and_enum_keys_use_structural_numeric_identity() {
        let mut map = DictVal::new();
        let tuple = Value::tuple(vec![Value::Int(1), Value::Bool(true)]);
        let tuple_lookup = Value::tuple(vec![Value::Float(1.0), Value::Bool(true)]);
        let enumeration = Value::some(Value::Int(2));
        let enum_lookup = Value::some(Value::Float(2.0));
        map.try_insert(tuple, Value::str("tuple")).unwrap();
        map.try_insert(enumeration, Value::str("enum")).unwrap();
        assert_eq!(
            map.get_value(&tuple_lookup).unwrap().unwrap().text(),
            "tuple"
        );
        assert_eq!(map.get_value(&enum_lookup).unwrap().unwrap().text(), "enum");
    }

    #[test]
    fn invalid_and_oversized_keys_fail_closed() {
        assert_eq!(
            DictKey::from_value(&Value::Float(f64::NAN)),
            Err(DictKeyError::NaN)
        );
        assert!(matches!(
            DictKey::from_value(&Value::list(Vec::new())),
            Err(DictKeyError::Unhashable { .. })
        ));
        assert_eq!(
            DictKey::from_value(&Value::str("x".repeat(MAX_DICT_KEY_STRING_BYTES + 1))),
            Err(DictKeyError::StringBytes)
        );
        let chunk = Value::str("x".repeat(MAX_DICT_KEY_BYTES / 3 + 1));
        let oversized_bytes = Value::tuple(vec![chunk.clone(), chunk.clone(), chunk]);
        assert_eq!(
            DictKey::from_value(&oversized_bytes),
            Err(DictKeyError::KeyBytes)
        );
        let mut deep = Value::Int(0);
        for _ in 0..=MAX_DICT_KEY_DEPTH {
            deep = Value::tuple(vec![deep]);
        }
        assert_eq!(DictKey::from_value(&deep), Err(DictKeyError::Depth));
        let wide = Value::tuple(vec![Value::None; MAX_DICT_KEY_NODES]);
        assert_eq!(DictKey::from_value(&wide), Err(DictKeyError::Nodes));
        let oversized = Value::BigInt(Rc::new(BigInt::from(1_u8) << MAX_EXACT_INTEGER_BITS));
        assert!(matches!(
            DictKey::from_value(&oversized),
            Err(DictKeyError::ExactIntegerBits { .. })
        ));
    }

    #[test]
    fn dictionary_entry_limit_is_enforced_before_mutation() {
        let mut map = DictVal::new();
        for index in 0..MAX_DICT_ENTRIES {
            let text = Rc::new(index.to_string());
            let canonical: Rc<str> = Rc::from(text.as_str());
            let cost = KeyCost {
                nodes: 1,
                bytes: text.len().saturating_mul(2),
            };
            map.entries.insert(
                DictKey::Str(canonical.clone()),
                DictEntry {
                    representative: Value::Str(text),
                    value: Value::None,
                    cost,
                },
            );
            map.string_index
                .insert(canonical.clone(), DictKey::Str(canonical));
            map.retained_key_nodes += cost.nodes;
            map.retained_key_bytes += cost.bytes;
        }
        assert!(matches!(
            map.try_insert(Value::str("overflow"), Value::None),
            Err(DictKeyError::Entries)
        ));
        assert_eq!(map.len(), MAX_DICT_ENTRIES);
    }

    #[test]
    fn retained_key_budgets_fail_before_insert_or_extend_mutation() {
        let mut node_limited = DictVal::new();
        node_limited
            .try_insert(Value::str("kept"), Value::str("old"))
            .unwrap();
        node_limited.retained_key_nodes = MAX_DICT_RETAINED_KEY_NODES;
        assert!(matches!(
            node_limited.try_insert(Value::str("extra"), Value::None),
            Err(DictKeyError::RetainedNodes)
        ));
        assert_eq!(node_limited.len(), 1);
        assert_eq!(node_limited.get("kept").unwrap().text(), "old");

        let mut byte_limited = DictVal::new();
        let kept_key = "a".repeat(MAX_DICT_KEY_STRING_BYTES);
        for character in ['a', 'b', 'c', 'd'] {
            byte_limited
                .try_insert(
                    Value::str(character.to_string().repeat(MAX_DICT_KEY_STRING_BYTES)),
                    if character == 'a' {
                        Value::str("old")
                    } else {
                        Value::None
                    },
                )
                .unwrap();
        }
        assert_eq!(byte_limited.retained_key_bytes, MAX_DICT_RETAINED_KEY_BYTES);
        let mut source = DictVal::new();
        source
            .try_insert(Value::str(kept_key.clone()), Value::str("new"))
            .unwrap();
        source.try_insert(Value::str("extra"), Value::None).unwrap();
        assert_eq!(
            byte_limited.try_extend(&source),
            Err(DictKeyError::RetainedBytes)
        );
        assert_eq!(byte_limited.len(), 4);
        assert_eq!(byte_limited.get(&kept_key).unwrap().text(), "old");
        assert!(!byte_limited.contains_key("extra"));
    }

    #[test]
    fn string_index_and_retained_costs_track_mutation() {
        let mut map = DictVal::new();
        map.try_insert(Value::str("key"), Value::Int(1)).unwrap();
        assert_eq!(map.get("key").and_then(Value::as_i64_exact), Some(1));
        *map.get_mut("key").unwrap() = Value::Int(2);
        assert_eq!(
            map.remove("key").and_then(|value| value.as_i64_exact()),
            Some(2)
        );
        assert!(map.string_index.is_empty());
        assert_eq!(map.retained_key_nodes, 0);
        assert_eq!(map.retained_key_bytes, 0);
        map.try_insert(Value::str("key"), Value::None).unwrap();
        map.clear();
        assert!(map.string_index.is_empty());
        assert_eq!(map.retained_key_nodes, 0);
        assert_eq!(map.retained_key_bytes, 0);
    }
}
