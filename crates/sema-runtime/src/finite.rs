//! Bounded exact finite sets and strong-Kleene three-valued logic.

use std::rc::Rc;

use crate::dict::{DictKey, DictKeyError, MAX_DICT_RETAINED_KEY_NODES};
use crate::value::Value;

pub const MAX_FINITE_SET_ELEMENTS: usize = 4_096;
pub const MAX_POWER_SET_INPUT: usize = 12;
pub const MAX_TRUTH_REASON_BYTES: usize = 256;
pub const MAX_FINITE_SET_RETAINED_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TruthValue {
    False,
    Unknown(Rc<str>),
    True,
}

impl TruthValue {
    pub fn not(self) -> Self {
        match self {
            Self::False => Self::True,
            Self::Unknown(reason) => Self::Unknown(reason),
            Self::True => Self::False,
        }
    }

    pub fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::False, _) | (_, Self::False) => Self::False,
            (Self::True, Self::True) => Self::True,
            (Self::Unknown(left), Self::Unknown(right)) => {
                Self::Unknown(merge_unknown_reasons(&left, &right))
            }
            (Self::Unknown(reason), _) | (_, Self::Unknown(reason)) => Self::Unknown(reason),
        }
    }

    pub fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::True, _) | (_, Self::True) => Self::True,
            (Self::False, Self::False) => Self::False,
            (Self::Unknown(left), Self::Unknown(right)) => {
                Self::Unknown(merge_unknown_reasons(&left, &right))
            }
            (Self::Unknown(reason), _) | (_, Self::Unknown(reason)) => Self::Unknown(reason),
        }
    }

    pub fn xor(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown(left), Self::Unknown(right)) => {
                Self::Unknown(merge_unknown_reasons(&left, &right))
            }
            (Self::Unknown(reason), _) | (_, Self::Unknown(reason)) => Self::Unknown(reason),
            (Self::True, Self::False) | (Self::False, Self::True) => Self::True,
            _ => Self::False,
        }
    }

    pub fn implies(self, other: Self) -> Self {
        self.not().or(other)
    }

    pub fn iff(self, other: Self) -> Self {
        self.clone().implies(other.clone()).and(other.implies(self))
    }

    pub fn display(&self) -> String {
        match self {
            Self::False => "Truth.false".into(),
            Self::Unknown(reason) => format!("Truth.unknown({reason:?})"),
            Self::True => "Truth.true".into(),
        }
    }

    pub fn unknown(reason: impl Into<Rc<str>>) -> Result<Self, FiniteError> {
        let reason = reason.into();
        if reason.is_empty() {
            return Err(FiniteError::typed("Truth.unknown reason cannot be empty"));
        }
        if reason.len() > MAX_TRUTH_REASON_BYTES {
            return Err(FiniteError::resource(format!(
                "Truth.unknown reason exceeds the {MAX_TRUTH_REASON_BYTES}-byte limit"
            )));
        }
        if reason.contains(" | ") {
            return Err(FiniteError::typed(
                "Truth.unknown reason cannot contain the reserved ' | ' separator",
            ));
        }
        Ok(Self::Unknown(reason))
    }
}

fn merge_unknown_reasons(left: &str, right: &str) -> Rc<str> {
    const MAX_ATOMS: usize = 15;
    const OMITTED: &str = "<additional reasons omitted>";
    let atoms = left
        .split(" | ")
        .chain(right.split(" | "))
        .filter(|reason| *reason != OMITTED)
        .collect::<std::collections::BTreeSet<_>>();
    let omitted = atoms.len() > MAX_ATOMS || left.contains(OMITTED) || right.contains(OMITTED);
    let mut reasons = atoms.iter().take(MAX_ATOMS).copied().collect::<Vec<_>>();
    if omitted {
        reasons.push(OMITTED);
    }
    Rc::from(reasons.join(" | "))
}

#[derive(Clone)]
pub struct FiniteSetVal {
    entries: Rc<Vec<(DictKey, Value)>>,
}

impl FiniteSetVal {
    pub fn new(values: Vec<Value>) -> Result<Self, FiniteError> {
        if values.len() > MAX_FINITE_SET_ELEMENTS {
            return Err(FiniteError::resource(format!(
                "finite set input has {} elements, exceeding the {MAX_FINITE_SET_ELEMENTS}-element limit",
                values.len()
            )));
        }
        let mut entries = values
            .into_iter()
            .map(|value| {
                reject_nonfinite(&value)?;
                DictKey::from_value_with_cost(&value)
                    .map(|(key, cost)| (key, value, cost.nodes, cost.bytes))
                    .map_err(FiniteError::key)
            })
            .collect::<Result<Vec<_>, _>>()?;
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        if let Some(pair) = entries
            .windows(2)
            .find(|pair| pair[0].0 == pair[1].0 && pair[0].1.type_name() != pair[1].1.type_name())
        {
            return Err(FiniteError::typed(format!(
                "finite-set elements {} and {} are mathematically equal but use different representations",
                pair[0].1.type_name(),
                pair[1].1.type_name()
            )));
        }
        entries.dedup_by(|left, right| left.0 == right.0);
        let retained = entries.iter().try_fold((0usize, 0usize), |totals, entry| {
            Some((
                totals
                    .0
                    .checked_add(entry.2)
                    .filter(|nodes| *nodes <= MAX_DICT_RETAINED_KEY_NODES)?,
                totals
                    .1
                    .checked_add(entry.3)
                    .filter(|bytes| *bytes <= MAX_FINITE_SET_RETAINED_BYTES)?,
            ))
        });
        if retained.is_none() {
            return Err(FiniteError::resource(format!(
                "finite-set elements exceed the {MAX_DICT_RETAINED_KEY_NODES}-node/{MAX_FINITE_SET_RETAINED_BYTES}-byte retained limit"
            )));
        }
        Ok(Self {
            entries: Rc::new(
                entries
                    .into_iter()
                    .map(|(key, value, _, _)| (key, value))
                    .collect(),
            ),
        })
    }

    pub fn values(&self) -> impl ExactSizeIterator<Item = &Value> {
        self.entries.iter().map(|(_, value)| value)
    }

    pub(crate) fn keys(&self) -> impl ExactSizeIterator<Item = &DictKey> {
        self.entries.iter().map(|(key, _)| key)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn contains(&self, value: &Value) -> Result<bool, FiniteError> {
        let key = DictKey::from_value(value).map_err(FiniteError::key)?;
        Ok(self
            .entries
            .binary_search_by_key(&&key, |(key, _)| key)
            .is_ok())
    }

    pub fn subset_of(&self, other: &Self) -> bool {
        self.keys().all(|key| {
            other
                .entries
                .binary_search_by_key(&key, |(key, _)| key)
                .is_ok()
        })
    }

    pub fn proper_subset_of(&self, other: &Self) -> bool {
        self.len() < other.len() && self.subset_of(other)
    }

    pub fn union(&self, other: &Self) -> Result<Self, FiniteError> {
        self.ensure_compatible_representations(other)?;
        let mut values = self.values().cloned().collect::<Vec<_>>();
        for (key, value) in other.entries.iter() {
            match self.entries.binary_search_by_key(&key, |(key, _)| key) {
                Ok(index) if self.entries[index].1.type_name() != value.type_name() => {
                    return Err(FiniteError::typed(format!(
                        "finite-set union found equal {} and {} representations",
                        self.entries[index].1.type_name(),
                        value.type_name()
                    )))
                }
                Ok(_) => {}
                Err(_) => {
                    if values.len() == MAX_FINITE_SET_ELEMENTS {
                        return Err(FiniteError::resource(
                            "finite-set union exceeds the 4096-element limit",
                        ));
                    }
                    values.push(value.clone());
                }
            }
        }
        Self::new(values)
    }

    pub fn intersection(&self, other: &Self) -> Result<Self, FiniteError> {
        self.ensure_compatible_representations(other)?;
        Self::new(
            self.entries
                .iter()
                .filter(|(key, _)| {
                    other
                        .entries
                        .binary_search_by_key(&key, |(key, _)| key)
                        .is_ok()
                })
                .map(|(_, value)| value.clone())
                .collect(),
        )
    }

    pub fn difference(&self, other: &Self) -> Result<Self, FiniteError> {
        Self::new(
            self.entries
                .iter()
                .filter(|(key, _)| {
                    other
                        .entries
                        .binary_search_by_key(&key, |(key, _)| key)
                        .is_err()
                })
                .map(|(_, value)| value.clone())
                .collect(),
        )
    }

    pub fn symmetric_difference(&self, other: &Self) -> Result<Self, FiniteError> {
        self.difference(other)?.union(&other.difference(self)?)
    }

    fn ensure_compatible_representations(&self, other: &Self) -> Result<(), FiniteError> {
        for (key, value) in self.entries.iter() {
            if let Ok(index) = other.entries.binary_search_by_key(&key, |(key, _)| key) {
                let other_value = &other.entries[index].1;
                if value.type_name() != other_value.type_name() {
                    return Err(FiniteError::typed(format!(
                        "finite-set operation found equal {} and {} representations",
                        value.type_name(),
                        other_value.type_name()
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn cartesian_product(&self, other: &Self) -> Result<Self, FiniteError> {
        let size = self
            .len()
            .checked_mul(other.len())
            .filter(|size| *size <= MAX_FINITE_SET_ELEMENTS)
            .ok_or_else(|| {
                FiniteError::resource("cartesian product exceeds the 4096-element finite-set limit")
            })?;
        let mut values = Vec::with_capacity(size);
        for left in self.values() {
            for right in other.values() {
                values.push(Value::tuple(vec![left.clone(), right.clone()]));
            }
        }
        Self::new(values)
    }

    pub fn power_set(&self) -> Result<Self, FiniteError> {
        if self.len() > MAX_POWER_SET_INPUT {
            return Err(FiniteError::resource(format!(
                "power_set accepts at most {MAX_POWER_SET_INPUT} input elements"
            )));
        }
        let count = 1usize << self.len();
        let values = (0..count)
            .map(|mask| {
                let subset = self
                    .values()
                    .enumerate()
                    .filter(|(index, _)| mask & (1 << index) != 0)
                    .map(|(_, value)| value.clone())
                    .collect();
                Self::new(subset).map(|set| Value::FiniteSet(Rc::new(set)))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Self::new(values)
    }
}

fn reject_nonfinite(value: &Value) -> Result<(), FiniteError> {
    match value {
        Value::Float(number) | Value::Sim(number) if !number.is_finite() => Err(FiniteError {
            kind: "DomainError",
            message: "finite-set elements must be finite; nested NaN and infinity are rejected"
                .into(),
        }),
        Value::Tuple(values) => values.iter().try_for_each(reject_nonfinite),
        Value::Enum(value) => value.payload.iter().try_for_each(reject_nonfinite),
        Value::FiniteSet(value) => value.values().try_for_each(reject_nonfinite),
        _ => Ok(()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FiniteError {
    pub kind: &'static str,
    pub message: String,
}

impl FiniteError {
    fn key(error: DictKeyError) -> Self {
        Self {
            kind: error.error_kind(),
            message: error
                .to_string()
                .replace("dictionary key", "finite-set element"),
        }
    }

    pub fn resource(message: impl Into<String>) -> Self {
        Self {
            kind: "ResourceLimit",
            message: message.into(),
        }
    }

    pub fn typed(message: impl Into<String>) -> Self {
        Self {
            kind: "TypeError",
            message: message.into(),
        }
    }
}
