//! Shared static-type and typed-IR vocabulary.
//!
//! The parser, checker, bytecode compiler, documentation generator, and bridge
//! surfaces use this representation instead of maintaining incompatible local
//! type lattices. `Any` means that analysis could not prove a narrower type; it
//! is never an implicit runtime coercion.

use std::collections::BTreeSet;

use crate::span::Span;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StaticType {
    Any,
    None,
    Bool,
    Int,
    Rational,
    Float,
    Str,
    Bytes,
    List,
    ListOf(Box<StaticType>),
    Dict,
    DictOf(Box<StaticType>, Box<StaticType>),
    Tuple,
    TupleOf(Vec<StaticType>),
    FiniteSet,
    SetOf(Box<StaticType>),
    Tensor {
        element: Box<StaticType>,
        rank: Option<usize>,
    },
    Named(String),
    /// A physical quantity (§5.55). `Some(dims)` is a statically known
    /// dimension vector, never [`crate::units::DIMENSIONLESS`] — a
    /// dimensionless result is a plain `float`; `None` is a quantity whose
    /// dimension the checker could not establish (`x: Quantity`).
    Quantity(Option<crate::units::Dims>),
    Trait(String),
    TraitList(String),
    TypeVar {
        name: String,
        bounds: Vec<String>,
    },
    Option(Box<StaticType>),
    Result(Box<StaticType>, Box<StaticType>),
    Signal(Box<StaticType>),
    Union(Vec<StaticType>),
    Function {
        params: Vec<StaticType>,
        ret: Box<StaticType>,
        effects: BTreeSet<String>,
    },
}

impl StaticType {
    pub fn union(types: impl IntoIterator<Item = StaticType>) -> Self {
        let mut flattened = Vec::new();
        for ty in types {
            match ty {
                Self::Union(items) => flattened.extend(items),
                other => flattened.push(other),
            }
        }
        let mut unique = Vec::new();
        for ty in flattened {
            if ty == Self::Any {
                return Self::Any;
            }
            if !unique.contains(&ty) {
                unique.push(ty);
            }
        }
        match unique.len() {
            0 => Self::Any,
            1 => unique.pop().expect("single union member"),
            _ => Self::Union(unique),
        }
    }

    /// Conservative join for control-flow and collection inference.
    pub fn join(left: Self, right: Self) -> Self {
        if left == right {
            return left;
        }
        match (left, right) {
            (Self::Any, _) | (_, Self::Any) => Self::Any,
            (Self::Int, Self::Rational) | (Self::Rational, Self::Int) => Self::Rational,
            (Self::Int | Self::Rational, Self::Float)
            | (Self::Float, Self::Int | Self::Rational) => Self::Float,
            (Self::ListOf(left), Self::ListOf(right)) => {
                Self::ListOf(Box::new(Self::join(*left, *right)))
            }
            (Self::SetOf(left), Self::SetOf(right)) => {
                Self::SetOf(Box::new(Self::join(*left, *right)))
            }
            (Self::DictOf(left_key, left_value), Self::DictOf(right_key, right_value)) => {
                Self::DictOf(
                    Box::new(Self::join(*left_key, *right_key)),
                    Box::new(Self::join(*left_value, *right_value)),
                )
            }
            (Self::TupleOf(left), Self::TupleOf(right)) if left.len() == right.len() => {
                Self::TupleOf(
                    left.into_iter()
                        .zip(right)
                        .map(|(left, right)| Self::join(left, right))
                        .collect(),
                )
            }
            (Self::Quantity(_), Self::Quantity(_)) => Self::Quantity(None),
            (left, right) => Self::union([left, right]),
        }
    }

    /// Whether an evident actual type is certainly incompatible with a slot.
    pub fn conflicts_with(&self, expected: &Self) -> bool {
        use StaticType::*;
        if matches!(self, Any | TypeVar { .. })
            || matches!(expected, Any | Trait(_) | TraitList(_) | TypeVar { .. })
        {
            return false;
        }
        match (self, expected) {
            (None, None | Option(_)) => false,
            (Option(actual), Option(expected)) | (Signal(actual), Signal(expected)) => {
                actual.conflicts_with(expected)
            }
            (_, Option(_) | Signal(_)) => true,
            (Union(actual), expected) => actual.iter().any(|ty| ty.conflicts_with(expected)),
            (actual, Union(expected)) => expected.iter().all(|ty| actual.conflicts_with(ty)),
            (Int, Rational | Float) | (Rational, Float) => false,
            (Float, Rational) => true,
            (Int | Rational | Float, Int | Rational | Float) => false,
            (List, List | ListOf(_)) | (ListOf(_), List) => false,
            (ListOf(actual), ListOf(expected)) => actual.conflicts_with(expected),
            (Dict, Dict | DictOf(_, _)) | (DictOf(_, _), Dict) => false,
            (DictOf(actual_key, actual_value), DictOf(expected_key, expected_value)) => {
                actual_key.conflicts_with(expected_key)
                    || actual_value.conflicts_with(expected_value)
            }
            (Tuple, Tuple | TupleOf(_)) | (TupleOf(_), Tuple) => false,
            (TupleOf(actual), TupleOf(expected)) => {
                actual.len() != expected.len()
                    || actual
                        .iter()
                        .zip(expected)
                        .any(|(actual, expected)| actual.conflicts_with(expected))
            }
            (FiniteSet, FiniteSet | SetOf(_)) | (SetOf(_), FiniteSet) => false,
            (SetOf(actual), SetOf(expected)) => actual.conflicts_with(expected),
            (
                Tensor {
                    element: actual,
                    rank: actual_rank,
                },
                Tensor {
                    element: expected,
                    rank: expected_rank,
                },
            ) => {
                expected_rank.is_some() && actual_rank != expected_rank
                    || actual.conflicts_with(expected)
            }
            (Named(actual), Named(expected)) => actual != expected,
            (Quantity(Some(actual)), Quantity(Some(expected))) => actual != expected,
            (Quantity(_), Quantity(_)) => false,
            (Result(actual_ok, actual_err), Result(expected_ok, expected_err)) => {
                actual_ok.conflicts_with(expected_ok) || actual_err.conflicts_with(expected_err)
            }
            (
                Function {
                    params: actual_params,
                    ret: actual_ret,
                    effects: actual_effects,
                },
                Function {
                    params: expected_params,
                    ret: expected_ret,
                    effects: expected_effects,
                },
            ) => {
                actual_params.len() != expected_params.len()
                    || actual_params
                        .iter()
                        .zip(expected_params)
                        .any(|(actual, expected)| actual.conflicts_with(expected))
                    || actual_ret.conflicts_with(expected_ret)
                    || !actual_effects.is_subset(expected_effects)
            }
            (actual, expected) => actual != expected,
        }
    }

    pub fn display(&self) -> String {
        match self {
            Self::Any => "any".into(),
            Self::None => "None".into(),
            Self::Bool => "bool".into(),
            Self::Int => "int".into(),
            Self::Rational => "rational".into(),
            Self::Float => "float".into(),
            Self::Str => "str".into(),
            Self::Bytes => "bytes".into(),
            Self::List => "list".into(),
            Self::ListOf(item) => format!("list[{}]", item.display()),
            Self::Dict => "dict".into(),
            Self::DictOf(key, value) => format!("dict[{}, {}]", key.display(), value.display()),
            Self::Tuple => "tuple".into(),
            Self::TupleOf(items) => format!(
                "({})",
                items
                    .iter()
                    .map(Self::display)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::FiniteSet => "FiniteSet".into(),
            Self::SetOf(item) => format!("FiniteSet[{}]", item.display()),
            Self::Tensor { element, rank } => match rank {
                Some(rank) => format!("tensor[{}, rank={rank}]", element.display()),
                None => format!("tensor[{}]", element.display()),
            },
            Self::Named(name) | Self::Trait(name) => name.clone(),
            Self::Quantity(None) => "Quantity".into(),
            Self::Quantity(Some(dims)) => {
                format!("Quantity[{}]", crate::units::canonical_unit(*dims))
            }
            Self::TraitList(name) => format!("list[{name}]"),
            Self::TypeVar { name, bounds } => match bounds.is_empty() {
                true => name.clone(),
                false => format!("{name}: {}", bounds.join(" + ")),
            },
            Self::Option(item) => format!("Option[{}]", item.display()),
            Self::Result(ok, error) => format!("Result[{}, {}]", ok.display(), error.display()),
            Self::Signal(item) => format!("Signal[{}]", item.display()),
            Self::Union(items) => items
                .iter()
                .map(Self::display)
                .collect::<Vec<_>>()
                .join(" | "),
            Self::Function {
                params,
                ret,
                effects,
            } => {
                let params = params
                    .iter()
                    .map(Self::display)
                    .collect::<Vec<_>>()
                    .join(", ");
                let effects = effects.iter().cloned().collect::<Vec<_>>().join(", ");
                format!("({params}) -> {} !{{{effects}}}", ret.display())
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeFact {
    pub span: Span,
    pub ty: StaticType,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedFunction {
    pub name: String,
    pub span: Span,
    pub params: Vec<(String, StaticType)>,
    pub ret: StaticType,
    pub effects: BTreeSet<String>,
    pub facts: Vec<TypeFact>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypedModule {
    pub functions: Vec<TypedFunction>,
    pub top_level_facts: Vec<TypeFact>,
}
