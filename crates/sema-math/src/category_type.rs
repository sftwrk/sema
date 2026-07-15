//! Bounded finite-category laws and simply typed lambda-calculus kernels.
//!
//! Categories use `[object_count, sources, targets, identities, composition]`.
//! Morphisms are zero-based; `composition[after][before]` is `after ∘ before`,
//! and `-1` denotes a non-composable pair. STLC terms use de Bruijn indices and
//! tagged lists such as `["lam", "Nat", ["var", 0]]`.

use std::fmt;
use std::rc::Rc;

use num_traits::{One, ToPrimitive};
use sema_core::math_ast::MathExpr;

use crate::symbolic::Sym;
use crate::value::{MathError, MathValue};
use crate::EvalCtx;

type R<T> = Result<T, MathError>;

pub const MAX_CATEGORY_OBJECTS: usize = 64;
pub const MAX_CATEGORY_MORPHISMS: usize = 128;
pub const MAX_STLC_CONTEXT: usize = 256;
pub const MAX_STLC_DEPTH: usize = 128;
pub const MAX_STLC_NODES: usize = 4_096;
pub const MAX_STLC_NORMAL_NODES: usize = 100_000;
pub const MAX_STLC_REDUCTIONS: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CategoryTypeError {
    Domain { msg: String },
    Shape { msg: String },
    Resource { msg: String },
}

impl fmt::Display for CategoryTypeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, msg) = match self {
            Self::Domain { msg } => ("DomainError", msg),
            Self::Shape { msg } => ("ShapeError", msg),
            Self::Resource { msg } => ("ResourceLimit", msg),
        };
        write!(formatter, "{kind}: {msg}")
    }
}

impl std::error::Error for CategoryTypeError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FiniteCategory {
    object_count: usize,
    sources: Vec<usize>,
    targets: Vec<usize>,
    identities: Vec<usize>,
    composition: Vec<Vec<Option<usize>>>,
}

impl FiniteCategory {
    pub fn new(
        object_count: usize,
        sources: Vec<usize>,
        targets: Vec<usize>,
        identities: Vec<usize>,
        composition: Vec<Vec<i64>>,
    ) -> Result<Self, CategoryTypeError> {
        if !(1..=MAX_CATEGORY_OBJECTS).contains(&object_count) {
            return domain(format!(
                "category object count must be in 1..={MAX_CATEGORY_OBJECTS}"
            ));
        }
        let morphism_count = sources.len();
        if !(1..=MAX_CATEGORY_MORPHISMS).contains(&morphism_count) {
            return resource(format!(
                "category morphism count must be in 1..={MAX_CATEGORY_MORPHISMS}"
            ));
        }
        if targets.len() != morphism_count {
            return shape("category source and target lengths must match");
        }
        if identities.len() != object_count {
            return shape("category must provide one identity index per object");
        }
        if composition.len() != morphism_count
            || composition.iter().any(|row| row.len() != morphism_count)
        {
            return shape("category composition must be a square morphism-count matrix");
        }
        if sources
            .iter()
            .chain(targets.iter())
            .any(|object| *object >= object_count)
        {
            return domain("category morphism endpoint is outside the object range");
        }
        if identities
            .iter()
            .any(|identity| *identity >= morphism_count)
        {
            return domain("category identity is outside the morphism range");
        }
        let composition = composition
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|morphism| match morphism {
                        -1 => Ok(None),
                        value if value >= 0 && (value as usize) < morphism_count => {
                            Ok(Some(value as usize))
                        }
                        _ => domain("category composition result must be -1 or a morphism index"),
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            object_count,
            sources,
            targets,
            identities,
            composition,
        })
    }

    pub fn object_count(&self) -> usize {
        self.object_count
    }

    pub fn morphism_count(&self) -> usize {
        self.sources.len()
    }

    pub fn laws_hold(&self) -> bool {
        for object in 0..self.object_count {
            let identity = self.identities[object];
            if self.sources[identity] != object || self.targets[identity] != object {
                return false;
            }
        }
        for after in 0..self.morphism_count() {
            for before in 0..self.morphism_count() {
                let composable = self.targets[before] == self.sources[after];
                match self.composition[after][before] {
                    Some(result)
                        if composable
                            && self.sources[result] == self.sources[before]
                            && self.targets[result] == self.targets[after] => {}
                    None if !composable => {}
                    _ => return false,
                }
            }
        }
        for morphism in 0..self.morphism_count() {
            let left_identity = self.identities[self.targets[morphism]];
            let right_identity = self.identities[self.sources[morphism]];
            if self.composition[left_identity][morphism] != Some(morphism)
                || self.composition[morphism][right_identity] != Some(morphism)
            {
                return false;
            }
        }
        for after in 0..self.morphism_count() {
            for middle in 0..self.morphism_count() {
                if self.targets[middle] != self.sources[after] {
                    continue;
                }
                for before in 0..self.morphism_count() {
                    if self.targets[before] != self.sources[middle] {
                        continue;
                    }
                    let after_middle = self.composition[after][middle].unwrap();
                    let middle_before = self.composition[middle][before].unwrap();
                    if self.composition[after_middle][before]
                        != self.composition[after][middle_before]
                    {
                        return false;
                    }
                }
            }
        }
        true
    }

    pub fn compose(&self, after: usize, before: usize) -> Result<usize, CategoryTypeError> {
        self.require_valid()?;
        if after >= self.morphism_count() || before >= self.morphism_count() {
            return domain("category composition index is outside the morphism range");
        }
        self.composition[after][before].ok_or_else(|| CategoryTypeError::Domain {
            msg: "category morphisms are not composable".into(),
        })
    }

    pub fn hom(&self, source: usize, target: usize) -> Result<Vec<usize>, CategoryTypeError> {
        self.require_valid()?;
        if source >= self.object_count || target >= self.object_count {
            return domain("category hom object is outside the object range");
        }
        Ok((0..self.morphism_count())
            .filter(|morphism| {
                self.sources[*morphism] == source && self.targets[*morphism] == target
            })
            .collect())
    }

    pub fn isomorphisms(&self) -> Result<Vec<Vec<usize>>, CategoryTypeError> {
        self.require_valid()?;
        let mut result = Vec::new();
        for morphism in 0..self.morphism_count() {
            let source = self.sources[morphism];
            let target = self.targets[morphism];
            for inverse in 0..self.morphism_count() {
                if self.sources[inverse] == target
                    && self.targets[inverse] == source
                    && self.composition[inverse][morphism] == Some(self.identities[source])
                    && self.composition[morphism][inverse] == Some(self.identities[target])
                {
                    result.push(vec![morphism, inverse]);
                }
            }
        }
        Ok(result)
    }

    fn require_valid(&self) -> Result<(), CategoryTypeError> {
        if self.laws_hold() {
            Ok(())
        } else {
            domain("finite category laws do not hold")
        }
    }
}

pub fn functor_laws_hold(
    source: &FiniteCategory,
    target: &FiniteCategory,
    object_map: &[usize],
    morphism_map: &[usize],
) -> Result<bool, CategoryTypeError> {
    source.require_valid()?;
    target.require_valid()?;
    if object_map.len() != source.object_count()
        || morphism_map.len() != source.morphism_count()
        || object_map
            .iter()
            .any(|object| *object >= target.object_count())
        || morphism_map
            .iter()
            .any(|morphism| *morphism >= target.morphism_count())
    {
        return Ok(false);
    }
    for morphism in 0..source.morphism_count() {
        let image = morphism_map[morphism];
        if target.sources[image] != object_map[source.sources[morphism]]
            || target.targets[image] != object_map[source.targets[morphism]]
        {
            return Ok(false);
        }
    }
    for object in 0..source.object_count() {
        if morphism_map[source.identities[object]] != target.identities[object_map[object]] {
            return Ok(false);
        }
    }
    for after in 0..source.morphism_count() {
        for before in 0..source.morphism_count() {
            if let Some(composed) = source.composition[after][before] {
                if target.composition[morphism_map[after]][morphism_map[before]]
                    != Some(morphism_map[composed])
                {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
pub fn natural_transformation_laws_hold(
    source: &FiniteCategory,
    target: &FiniteCategory,
    left_object_map: &[usize],
    left_morphism_map: &[usize],
    right_object_map: &[usize],
    right_morphism_map: &[usize],
    components: &[usize],
) -> Result<bool, CategoryTypeError> {
    if !functor_laws_hold(source, target, left_object_map, left_morphism_map)?
        || !functor_laws_hold(source, target, right_object_map, right_morphism_map)?
        || components.len() != source.object_count()
    {
        return Ok(false);
    }
    for object in 0..source.object_count() {
        let component = components[object];
        if component >= target.morphism_count()
            || target.sources[component] != left_object_map[object]
            || target.targets[component] != right_object_map[object]
        {
            return Ok(false);
        }
    }
    for morphism in 0..source.morphism_count() {
        let source_object = source.sources[morphism];
        let target_object = source.targets[morphism];
        let left = target.composition[right_morphism_map[morphism]][components[source_object]];
        let right = target.composition[components[target_object]][left_morphism_map[morphism]];
        if left != right {
            return Ok(false);
        }
    }
    Ok(true)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SimpleType {
    Unit,
    Bool,
    Nat,
    Function(Box<SimpleType>, Box<SimpleType>),
    Product(Box<SimpleType>, Box<SimpleType>),
    Sum(Box<SimpleType>, Box<SimpleType>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StlcTerm {
    Var(usize),
    Unit,
    Bool(bool),
    Nat(u64),
    Lambda(SimpleType, Box<StlcTerm>),
    Apply(Box<StlcTerm>, Box<StlcTerm>),
    Pair(Box<StlcTerm>, Box<StlcTerm>),
    First(Box<StlcTerm>),
    Second(Box<StlcTerm>),
    Left(Box<StlcTerm>, SimpleType),
    Right(SimpleType, Box<StlcTerm>),
    If(Box<StlcTerm>, Box<StlcTerm>, Box<StlcTerm>),
    Successor(Box<StlcTerm>),
    Case(Box<StlcTerm>, Box<StlcTerm>, Box<StlcTerm>),
}

pub fn infer_stlc_type(
    term: &StlcTerm,
    context: &[SimpleType],
) -> Result<SimpleType, CategoryTypeError> {
    if context.len() > MAX_STLC_CONTEXT {
        return resource(format!("STLC context exceeds {MAX_STLC_CONTEXT} entries"));
    }
    if term_nodes(term) > MAX_STLC_NODES {
        return resource(format!("STLC input exceeds {MAX_STLC_NODES} nodes"));
    }
    let context_nodes = context.iter().fold(0usize, |total, item| {
        total.saturating_add(simple_type_nodes(item))
    });
    if context_nodes > MAX_STLC_NODES {
        return resource(format!("STLC context types exceed {MAX_STLC_NODES} nodes"));
    }
    infer_stlc_type_at(term, context, 0)
}

fn infer_stlc_type_at(
    term: &StlcTerm,
    context: &[SimpleType],
    depth: usize,
) -> Result<SimpleType, CategoryTypeError> {
    if depth > MAX_STLC_DEPTH {
        return resource(format!("STLC inference depth exceeds {MAX_STLC_DEPTH}"));
    }
    match term {
        StlcTerm::Var(index) => {
            context
                .get(*index)
                .cloned()
                .ok_or_else(|| CategoryTypeError::Domain {
                    msg: format!("unbound STLC de Bruijn index {index}"),
                })
        }
        StlcTerm::Unit => Ok(SimpleType::Unit),
        StlcTerm::Bool(_) => Ok(SimpleType::Bool),
        StlcTerm::Nat(_) => Ok(SimpleType::Nat),
        StlcTerm::Lambda(parameter, body) => {
            if context.len() == MAX_STLC_CONTEXT {
                return resource(format!("STLC context exceeds {MAX_STLC_CONTEXT} entries"));
            }
            let mut body_context = Vec::with_capacity(context.len() + 1);
            body_context.push(parameter.clone());
            body_context.extend_from_slice(context);
            Ok(SimpleType::Function(
                Box::new(parameter.clone()),
                Box::new(infer_stlc_type_at(body, &body_context, depth + 1)?),
            ))
        }
        StlcTerm::Apply(function, argument) => {
            let function_type = infer_stlc_type_at(function, context, depth + 1)?;
            let argument_type = infer_stlc_type_at(argument, context, depth + 1)?;
            match function_type {
                SimpleType::Function(parameter, result) if *parameter == argument_type => {
                    Ok(*result)
                }
                SimpleType::Function(parameter, _) => domain(format!(
                    "STLC application expected {}, got {}",
                    render_simple_type(&parameter),
                    render_simple_type(&argument_type)
                )),
                other => domain(format!(
                    "STLC application requires a function, got {}",
                    render_simple_type(&other)
                )),
            }
        }
        StlcTerm::Pair(left, right) => Ok(SimpleType::Product(
            Box::new(infer_stlc_type_at(left, context, depth + 1)?),
            Box::new(infer_stlc_type_at(right, context, depth + 1)?),
        )),
        StlcTerm::First(pair) => match infer_stlc_type_at(pair, context, depth + 1)? {
            SimpleType::Product(left, _) => Ok(*left),
            other => domain(format!(
                "STLC fst requires a product, got {}",
                render_simple_type(&other)
            )),
        },
        StlcTerm::Second(pair) => match infer_stlc_type_at(pair, context, depth + 1)? {
            SimpleType::Product(_, right) => Ok(*right),
            other => domain(format!(
                "STLC snd requires a product, got {}",
                render_simple_type(&other)
            )),
        },
        StlcTerm::Left(value, right) => Ok(SimpleType::Sum(
            Box::new(infer_stlc_type_at(value, context, depth + 1)?),
            Box::new(right.clone()),
        )),
        StlcTerm::Right(left, value) => Ok(SimpleType::Sum(
            Box::new(left.clone()),
            Box::new(infer_stlc_type_at(value, context, depth + 1)?),
        )),
        StlcTerm::If(condition, then_term, else_term) => {
            if infer_stlc_type_at(condition, context, depth + 1)? != SimpleType::Bool {
                return domain("STLC if condition must have type Bool");
            }
            let then_type = infer_stlc_type_at(then_term, context, depth + 1)?;
            let else_type = infer_stlc_type_at(else_term, context, depth + 1)?;
            if then_type == else_type {
                Ok(then_type)
            } else {
                domain("STLC if branches must have the same type")
            }
        }
        StlcTerm::Successor(value) => {
            if infer_stlc_type_at(value, context, depth + 1)? == SimpleType::Nat {
                Ok(SimpleType::Nat)
            } else {
                domain("STLC succ operand must have type Nat")
            }
        }
        StlcTerm::Case(value, left_body, right_body) => {
            let SimpleType::Sum(left_type, right_type) =
                infer_stlc_type_at(value, context, depth + 1)?
            else {
                return domain("STLC case scrutinee must have a sum type");
            };
            if context.len() == MAX_STLC_CONTEXT {
                return resource(format!("STLC context exceeds {MAX_STLC_CONTEXT} entries"));
            }
            let mut left_context = Vec::with_capacity(context.len() + 1);
            left_context.push(*left_type);
            left_context.extend_from_slice(context);
            let mut right_context = Vec::with_capacity(context.len() + 1);
            right_context.push(*right_type);
            right_context.extend_from_slice(context);
            let left_result = infer_stlc_type_at(left_body, &left_context, depth + 1)?;
            let right_result = infer_stlc_type_at(right_body, &right_context, depth + 1)?;
            if left_result == right_result {
                Ok(left_result)
            } else {
                domain("STLC case branches must have the same type")
            }
        }
    }
}

pub fn normalize_stlc(term: &StlcTerm, max_steps: usize) -> Result<StlcTerm, CategoryTypeError> {
    if max_steps > MAX_STLC_REDUCTIONS {
        return resource(format!(
            "STLC reduction budget exceeds {MAX_STLC_REDUCTIONS}"
        ));
    }
    if term_nodes(term) > MAX_STLC_NODES {
        return resource(format!("STLC input exceeds {MAX_STLC_NODES} nodes"));
    }
    let mut result = term.clone();
    for step in 0..=max_steps {
        let Some(next) = reduce_stlc_once(&result)? else {
            return Ok(result);
        };
        if step == max_steps {
            return resource("STLC reduction budget exhausted before normal form");
        }
        if term_nodes(&next) > MAX_STLC_NORMAL_NODES {
            return resource(format!(
                "STLC normalized term exceeds {MAX_STLC_NORMAL_NODES} nodes"
            ));
        }
        result = next;
    }
    unreachable!()
}

fn reduce_stlc_once(term: &StlcTerm) -> Result<Option<StlcTerm>, CategoryTypeError> {
    match term {
        StlcTerm::Apply(function, argument) => {
            if let StlcTerm::Lambda(_, body) = function.as_ref() {
                return Ok(Some(substitute_top(argument, body)?));
            }
            if let Some(next) = reduce_stlc_once(function)? {
                return Ok(Some(StlcTerm::Apply(Box::new(next), argument.clone())));
            }
            Ok(reduce_stlc_once(argument)?
                .map(|next| StlcTerm::Apply(function.clone(), Box::new(next))))
        }
        StlcTerm::Lambda(parameter, body) => {
            Ok(reduce_stlc_once(body)?
                .map(|next| StlcTerm::Lambda(parameter.clone(), Box::new(next))))
        }
        StlcTerm::Pair(left, right) => {
            if let Some(next) = reduce_stlc_once(left)? {
                return Ok(Some(StlcTerm::Pair(Box::new(next), right.clone())));
            }
            Ok(reduce_stlc_once(right)?.map(|next| StlcTerm::Pair(left.clone(), Box::new(next))))
        }
        StlcTerm::First(pair) => {
            if let StlcTerm::Pair(left, _) = pair.as_ref() {
                return Ok(Some(*left.clone()));
            }
            Ok(reduce_stlc_once(pair)?.map(|next| StlcTerm::First(Box::new(next))))
        }
        StlcTerm::Second(pair) => {
            if let StlcTerm::Pair(_, right) = pair.as_ref() {
                return Ok(Some(*right.clone()));
            }
            Ok(reduce_stlc_once(pair)?.map(|next| StlcTerm::Second(Box::new(next))))
        }
        StlcTerm::Left(value, right_type) => {
            Ok(reduce_stlc_once(value)?
                .map(|next| StlcTerm::Left(Box::new(next), right_type.clone())))
        }
        StlcTerm::Right(left_type, value) => {
            Ok(reduce_stlc_once(value)?
                .map(|next| StlcTerm::Right(left_type.clone(), Box::new(next))))
        }
        StlcTerm::If(condition, then_term, else_term) => match condition.as_ref() {
            StlcTerm::Bool(true) => Ok(Some(*then_term.clone())),
            StlcTerm::Bool(false) => Ok(Some(*else_term.clone())),
            _ => {
                if let Some(next) = reduce_stlc_once(condition)? {
                    return Ok(Some(StlcTerm::If(
                        Box::new(next),
                        then_term.clone(),
                        else_term.clone(),
                    )));
                }
                if let Some(next) = reduce_stlc_once(then_term)? {
                    return Ok(Some(StlcTerm::If(
                        condition.clone(),
                        Box::new(next),
                        else_term.clone(),
                    )));
                }
                Ok(reduce_stlc_once(else_term)?
                    .map(|next| StlcTerm::If(condition.clone(), then_term.clone(), Box::new(next))))
            }
        },
        StlcTerm::Successor(value) => {
            if let StlcTerm::Nat(number) = value.as_ref() {
                let next = number
                    .checked_add(1)
                    .filter(|next| *next <= i64::MAX as u64)
                    .ok_or_else(|| CategoryTypeError::Resource {
                        msg: "STLC Nat successor exceeds the exact runtime integer range".into(),
                    })?;
                return Ok(Some(StlcTerm::Nat(next)));
            }
            Ok(reduce_stlc_once(value)?.map(|next| StlcTerm::Successor(Box::new(next))))
        }
        StlcTerm::Case(value, left_body, right_body) => match value.as_ref() {
            StlcTerm::Left(payload, _) => Ok(Some(substitute_top(payload, left_body)?)),
            StlcTerm::Right(_, payload) => Ok(Some(substitute_top(payload, right_body)?)),
            _ => {
                if let Some(next) = reduce_stlc_once(value)? {
                    return Ok(Some(StlcTerm::Case(
                        Box::new(next),
                        left_body.clone(),
                        right_body.clone(),
                    )));
                }
                if let Some(next) = reduce_stlc_once(left_body)? {
                    return Ok(Some(StlcTerm::Case(
                        value.clone(),
                        Box::new(next),
                        right_body.clone(),
                    )));
                }
                Ok(reduce_stlc_once(right_body)?
                    .map(|next| StlcTerm::Case(value.clone(), left_body.clone(), Box::new(next))))
            }
        },
        StlcTerm::Var(_) | StlcTerm::Unit | StlcTerm::Bool(_) | StlcTerm::Nat(_) => Ok(None),
    }
}

fn substitute_top(argument: &StlcTerm, body: &StlcTerm) -> Result<StlcTerm, CategoryTypeError> {
    let occurrences = bound_variable_occurrences(body, 0);
    let retained =
        term_nodes(body)
            .checked_sub(occurrences)
            .ok_or_else(|| CategoryTypeError::Resource {
                msg: "STLC substitution node accounting underflow".into(),
            })?;
    let inserted = occurrences
        .checked_mul(term_nodes(argument))
        .ok_or_else(|| CategoryTypeError::Resource {
            msg: "STLC substitution node count overflow".into(),
        })?;
    let output_nodes =
        retained
            .checked_add(inserted)
            .ok_or_else(|| CategoryTypeError::Resource {
                msg: "STLC substitution node count overflow".into(),
            })?;
    if output_nodes > MAX_STLC_NORMAL_NODES {
        return resource(format!(
            "STLC substitution exceeds {MAX_STLC_NORMAL_NODES} output nodes"
        ));
    }
    let lifted = shift_term(argument, 1, 0)?;
    let substituted = substitute_term(body, 0, &lifted, 0)?;
    shift_term(&substituted, -1, 0)
}

fn bound_variable_occurrences(term: &StlcTerm, depth: usize) -> usize {
    match term {
        StlcTerm::Var(index) => usize::from(*index == depth),
        StlcTerm::Unit | StlcTerm::Bool(_) | StlcTerm::Nat(_) => 0,
        StlcTerm::Lambda(_, body) => bound_variable_occurrences(body, depth + 1),
        StlcTerm::Apply(left, right) | StlcTerm::Pair(left, right) => {
            bound_variable_occurrences(left, depth)
                .saturating_add(bound_variable_occurrences(right, depth))
        }
        StlcTerm::First(value)
        | StlcTerm::Second(value)
        | StlcTerm::Left(value, _)
        | StlcTerm::Right(_, value)
        | StlcTerm::Successor(value) => bound_variable_occurrences(value, depth),
        StlcTerm::If(first, second, third) => bound_variable_occurrences(first, depth)
            .saturating_add(bound_variable_occurrences(second, depth))
            .saturating_add(bound_variable_occurrences(third, depth)),
        StlcTerm::Case(value, left_body, right_body) => bound_variable_occurrences(value, depth)
            .saturating_add(bound_variable_occurrences(left_body, depth + 1))
            .saturating_add(bound_variable_occurrences(right_body, depth + 1)),
    }
}

fn shift_term(
    term: &StlcTerm,
    amount: isize,
    cutoff: usize,
) -> Result<StlcTerm, CategoryTypeError> {
    Ok(match term {
        StlcTerm::Var(index) if *index >= cutoff => {
            let shifted =
                index
                    .checked_add_signed(amount)
                    .ok_or_else(|| CategoryTypeError::Domain {
                        msg: "invalid STLC de Bruijn shift".into(),
                    })?;
            StlcTerm::Var(shifted)
        }
        StlcTerm::Var(index) => StlcTerm::Var(*index),
        StlcTerm::Unit => StlcTerm::Unit,
        StlcTerm::Bool(value) => StlcTerm::Bool(*value),
        StlcTerm::Nat(value) => StlcTerm::Nat(*value),
        StlcTerm::Lambda(parameter, body) => StlcTerm::Lambda(
            parameter.clone(),
            Box::new(shift_term(body, amount, cutoff + 1)?),
        ),
        StlcTerm::Apply(function, argument) => StlcTerm::Apply(
            Box::new(shift_term(function, amount, cutoff)?),
            Box::new(shift_term(argument, amount, cutoff)?),
        ),
        StlcTerm::Pair(left, right) => StlcTerm::Pair(
            Box::new(shift_term(left, amount, cutoff)?),
            Box::new(shift_term(right, amount, cutoff)?),
        ),
        StlcTerm::First(pair) => StlcTerm::First(Box::new(shift_term(pair, amount, cutoff)?)),
        StlcTerm::Second(pair) => StlcTerm::Second(Box::new(shift_term(pair, amount, cutoff)?)),
        StlcTerm::Left(value, right) => {
            StlcTerm::Left(Box::new(shift_term(value, amount, cutoff)?), right.clone())
        }
        StlcTerm::Right(left, value) => {
            StlcTerm::Right(left.clone(), Box::new(shift_term(value, amount, cutoff)?))
        }
        StlcTerm::If(condition, then_term, else_term) => StlcTerm::If(
            Box::new(shift_term(condition, amount, cutoff)?),
            Box::new(shift_term(then_term, amount, cutoff)?),
            Box::new(shift_term(else_term, amount, cutoff)?),
        ),
        StlcTerm::Successor(value) => {
            StlcTerm::Successor(Box::new(shift_term(value, amount, cutoff)?))
        }
        StlcTerm::Case(value, left_body, right_body) => StlcTerm::Case(
            Box::new(shift_term(value, amount, cutoff)?),
            Box::new(shift_term(left_body, amount, cutoff + 1)?),
            Box::new(shift_term(right_body, amount, cutoff + 1)?),
        ),
    })
}

fn substitute_term(
    term: &StlcTerm,
    target: usize,
    replacement: &StlcTerm,
    depth: usize,
) -> Result<StlcTerm, CategoryTypeError> {
    Ok(match term {
        StlcTerm::Var(index) if *index == target + depth => {
            shift_term(replacement, depth as isize, 0)?
        }
        StlcTerm::Var(index) => StlcTerm::Var(*index),
        StlcTerm::Unit => StlcTerm::Unit,
        StlcTerm::Bool(value) => StlcTerm::Bool(*value),
        StlcTerm::Nat(value) => StlcTerm::Nat(*value),
        StlcTerm::Lambda(parameter, body) => StlcTerm::Lambda(
            parameter.clone(),
            Box::new(substitute_term(body, target, replacement, depth + 1)?),
        ),
        StlcTerm::Apply(function, argument) => StlcTerm::Apply(
            Box::new(substitute_term(function, target, replacement, depth)?),
            Box::new(substitute_term(argument, target, replacement, depth)?),
        ),
        StlcTerm::Pair(left, right) => StlcTerm::Pair(
            Box::new(substitute_term(left, target, replacement, depth)?),
            Box::new(substitute_term(right, target, replacement, depth)?),
        ),
        StlcTerm::First(pair) => {
            StlcTerm::First(Box::new(substitute_term(pair, target, replacement, depth)?))
        }
        StlcTerm::Second(pair) => {
            StlcTerm::Second(Box::new(substitute_term(pair, target, replacement, depth)?))
        }
        StlcTerm::Left(value, right) => StlcTerm::Left(
            Box::new(substitute_term(value, target, replacement, depth)?),
            right.clone(),
        ),
        StlcTerm::Right(left, value) => StlcTerm::Right(
            left.clone(),
            Box::new(substitute_term(value, target, replacement, depth)?),
        ),
        StlcTerm::If(condition, then_term, else_term) => StlcTerm::If(
            Box::new(substitute_term(condition, target, replacement, depth)?),
            Box::new(substitute_term(then_term, target, replacement, depth)?),
            Box::new(substitute_term(else_term, target, replacement, depth)?),
        ),
        StlcTerm::Successor(value) => StlcTerm::Successor(Box::new(substitute_term(
            value,
            target,
            replacement,
            depth,
        )?)),
        StlcTerm::Case(value, left_body, right_body) => StlcTerm::Case(
            Box::new(substitute_term(value, target, replacement, depth)?),
            Box::new(substitute_term(left_body, target, replacement, depth + 1)?),
            Box::new(substitute_term(right_body, target, replacement, depth + 1)?),
        ),
    })
}

fn term_nodes(term: &StlcTerm) -> usize {
    match term {
        StlcTerm::Var(_) | StlcTerm::Unit | StlcTerm::Bool(_) | StlcTerm::Nat(_) => 1,
        StlcTerm::Lambda(parameter, body) => 1usize
            .saturating_add(simple_type_nodes(parameter))
            .saturating_add(term_nodes(body)),
        StlcTerm::First(body) | StlcTerm::Second(body) | StlcTerm::Successor(body) => {
            1usize.saturating_add(term_nodes(body))
        }
        StlcTerm::Apply(left, right) | StlcTerm::Pair(left, right) => 1usize
            .saturating_add(term_nodes(left))
            .saturating_add(term_nodes(right)),
        StlcTerm::Left(value, other) | StlcTerm::Right(other, value) => 1usize
            .saturating_add(term_nodes(value))
            .saturating_add(simple_type_nodes(other)),
        StlcTerm::If(first, second, third) | StlcTerm::Case(first, second, third) => 1usize
            .saturating_add(term_nodes(first))
            .saturating_add(term_nodes(second))
            .saturating_add(term_nodes(third)),
    }
}

fn simple_type_nodes(value: &SimpleType) -> usize {
    match value {
        SimpleType::Unit | SimpleType::Bool | SimpleType::Nat => 1,
        SimpleType::Function(left, right)
        | SimpleType::Product(left, right)
        | SimpleType::Sum(left, right) => 1usize
            .saturating_add(simple_type_nodes(left))
            .saturating_add(simple_type_nodes(right)),
    }
}

impl EvalCtx {
    pub(crate) fn kernel_category_type(&mut self, name: &str, args: &[MathExpr]) -> R<MathValue> {
        let expected = match name {
            "category_validate" | "category_isomorphisms" => 1,
            "category_compose" | "category_hom" | "stlc_check" => 3,
            "functor_validate" => 4,
            "natural_transformation_validate" => 7,
            "stlc_type" => 2,
            "stlc_normalize" => 2,
            "stlc_definitional_equal" => 3,
            _ => {
                return Err(MathError::Undefined {
                    name: name.to_string(),
                });
            }
        };
        if args.len() != expected {
            return Err(MathError::ShapeError {
                expected: format!("{expected} arguments for {name}"),
                got: format!("{} arguments", args.len()),
            });
        }
        let values = self.eval_all(args)?;
        let result = match name {
            "category_validate" => MathValue::Bool(parse_category(&values[0])?.laws_hold()),
            "category_compose" => MathValue::Int(parse_category(&values[0])?.compose(
                exact_usize(&values[1], "after morphism")?,
                exact_usize(&values[2], "before morphism")?,
            )? as i64),
            "category_hom" => usize_list(parse_category(&values[0])?.hom(
                exact_usize(&values[1], "source object")?,
                exact_usize(&values[2], "target object")?,
            )?),
            "category_isomorphisms" => {
                nested_usize_list(parse_category(&values[0])?.isomorphisms()?)
            }
            "functor_validate" => MathValue::Bool(functor_laws_hold(
                &parse_category(&values[0])?,
                &parse_category(&values[1])?,
                &exact_usize_list(&values[2], "functor object map")?,
                &exact_usize_list(&values[3], "functor morphism map")?,
            )?),
            "natural_transformation_validate" => MathValue::Bool(natural_transformation_laws_hold(
                &parse_category(&values[0])?,
                &parse_category(&values[1])?,
                &exact_usize_list(&values[2], "left functor object map")?,
                &exact_usize_list(&values[3], "left functor morphism map")?,
                &exact_usize_list(&values[4], "right functor object map")?,
                &exact_usize_list(&values[5], "right functor morphism map")?,
                &exact_usize_list(&values[6], "natural-transformation components")?,
            )?),
            "stlc_type" => {
                let term = parse_stlc_term(&values[0])?;
                let context = parse_stlc_context(&values[1])?;
                simple_type_value(&infer_stlc_type(&term, &context)?)
            }
            "stlc_check" => {
                let term = parse_stlc_term(&values[0])?;
                let context = parse_stlc_context(&values[1])?;
                let expected = parse_simple_type(&values[2])?;
                MathValue::Bool(infer_stlc_type(&term, &context)? == expected)
            }
            "stlc_normalize" => {
                let term = parse_stlc_term(&values[0])?;
                infer_stlc_type(&term, &[])?;
                let max_steps = exact_usize(&values[1], "STLC reduction budget")?;
                stlc_term_value(&normalize_stlc(&term, max_steps)?)?
            }
            "stlc_definitional_equal" => {
                let left = parse_stlc_term(&values[0])?;
                let right = parse_stlc_term(&values[1])?;
                let left_type = infer_stlc_type(&left, &[])?;
                let right_type = infer_stlc_type(&right, &[])?;
                let max_steps = exact_usize(&values[2], "STLC reduction budget")?;
                MathValue::Bool(
                    left_type == right_type
                        && normalize_stlc(&left, max_steps)? == normalize_stlc(&right, max_steps)?,
                )
            }
            _ => unreachable!(),
        };
        Ok(result)
    }
}

pub(crate) fn is_category_type_builtin(name: &str) -> bool {
    matches!(
        name,
        "category_validate"
            | "category_compose"
            | "category_hom"
            | "category_isomorphisms"
            | "functor_validate"
            | "natural_transformation_validate"
            | "stlc_type"
            | "stlc_check"
            | "stlc_normalize"
            | "stlc_definitional_equal"
    )
}

fn parse_category(value: &MathValue) -> Result<FiniteCategory, CategoryTypeError> {
    let fields = sequence(value).ok_or_else(|| CategoryTypeError::Shape {
        msg: "category must be [object_count, sources, targets, identities, composition]".into(),
    })?;
    if fields.len() != 5 {
        return shape("category must contain exactly five fields");
    }
    let composition_rows = sequence(&fields[4]).ok_or_else(|| CategoryTypeError::Shape {
        msg: "category composition must be a nested exact-integer list".into(),
    })?;
    let composition = composition_rows
        .iter()
        .map(|row| exact_i64_list(row, "category composition row"))
        .collect::<Result<Vec<_>, _>>()?;
    FiniteCategory::new(
        exact_usize(&fields[0], "category object count")?,
        exact_usize_list(&fields[1], "category sources")?,
        exact_usize_list(&fields[2], "category targets")?,
        exact_usize_list(&fields[3], "category identities")?,
        composition,
    )
}

fn parse_simple_type(value: &MathValue) -> Result<SimpleType, CategoryTypeError> {
    let mut nodes = 0usize;
    parse_simple_type_at(value, 0, &mut nodes)
}

fn parse_simple_type_at(
    value: &MathValue,
    depth: usize,
    nodes: &mut usize,
) -> Result<SimpleType, CategoryTypeError> {
    if depth > MAX_STLC_DEPTH {
        return resource(format!("STLC type depth exceeds {MAX_STLC_DEPTH}"));
    }
    *nodes = nodes
        .checked_add(1)
        .ok_or_else(|| CategoryTypeError::Resource {
            msg: "STLC type node count overflow".into(),
        })?;
    if *nodes > MAX_STLC_NODES {
        return resource(format!("STLC type input exceeds {MAX_STLC_NODES} nodes"));
    }
    if let Some(name) = symbol_name(value) {
        return match name {
            "Unit" | "unit" => Ok(SimpleType::Unit),
            "Bool" | "bool" => Ok(SimpleType::Bool),
            "Nat" | "nat" => Ok(SimpleType::Nat),
            _ => domain(format!("unknown STLC type {name}")),
        };
    }
    let fields = sequence(value).ok_or_else(|| CategoryTypeError::Shape {
        msg: "STLC type must be Unit, Bool, Nat, or a tagged binary type".into(),
    })?;
    if fields.len() != 3 {
        return shape("STLC function/product/sum type must contain three fields");
    }
    let left = Box::new(parse_simple_type_at(&fields[1], depth + 1, nodes)?);
    let right = Box::new(parse_simple_type_at(&fields[2], depth + 1, nodes)?);
    match symbol_name(&fields[0]) {
        Some("->" | "function") => Ok(SimpleType::Function(left, right)),
        Some("*" | "product") => Ok(SimpleType::Product(left, right)),
        Some("+" | "sum") => Ok(SimpleType::Sum(left, right)),
        _ => domain("unknown STLC composite type constructor"),
    }
}

fn parse_stlc_term(value: &MathValue) -> Result<StlcTerm, CategoryTypeError> {
    let mut nodes = 0usize;
    parse_stlc_term_at(value, 0, &mut nodes)
}

fn unary_term_field<'a>(
    fields: &'a [MathValue],
    tag: &str,
) -> Result<&'a MathValue, CategoryTypeError> {
    if fields.len() == 2 {
        Ok(&fields[1])
    } else {
        shape(format!("STLC {tag} term must contain two fields"))
    }
}

fn parse_stlc_term_at(
    value: &MathValue,
    depth: usize,
    nodes: &mut usize,
) -> Result<StlcTerm, CategoryTypeError> {
    if depth > MAX_STLC_DEPTH {
        return resource(format!("STLC term depth exceeds {MAX_STLC_DEPTH}"));
    }
    *nodes = nodes
        .checked_add(1)
        .ok_or_else(|| CategoryTypeError::Resource {
            msg: "STLC node count overflow".into(),
        })?;
    if *nodes > MAX_STLC_NODES {
        return resource(format!("STLC input exceeds {MAX_STLC_NODES} nodes"));
    }
    let fields = sequence(value).ok_or_else(|| CategoryTypeError::Shape {
        msg: "STLC term must be a tagged list".into(),
    })?;
    let tag = fields
        .first()
        .and_then(symbol_name)
        .ok_or_else(|| CategoryTypeError::Shape {
            msg: "STLC term tag must be a symbol".into(),
        })?;
    match tag {
        "var" => Ok(StlcTerm::Var(exact_usize(
            unary_term_field(fields, tag)?,
            "STLC variable index",
        )?)),
        "unit" if fields.len() == 1 => Ok(StlcTerm::Unit),
        "bool" => match unary_term_field(fields, tag)? {
            MathValue::Bool(value) => Ok(StlcTerm::Bool(*value)),
            _ => shape("STLC bool term payload must be bool"),
        },
        "nat" => Ok(StlcTerm::Nat(exact_u64(
            unary_term_field(fields, tag)?,
            "STLC Nat literal",
        )?)),
        "lam" if fields.len() == 3 => Ok(StlcTerm::Lambda(
            parse_simple_type_at(&fields[1], 0, nodes)?,
            Box::new(parse_stlc_term_at(&fields[2], depth + 1, nodes)?),
        )),
        "app" if fields.len() == 3 => Ok(StlcTerm::Apply(
            Box::new(parse_stlc_term_at(&fields[1], depth + 1, nodes)?),
            Box::new(parse_stlc_term_at(&fields[2], depth + 1, nodes)?),
        )),
        "pair" if fields.len() == 3 => Ok(StlcTerm::Pair(
            Box::new(parse_stlc_term_at(&fields[1], depth + 1, nodes)?),
            Box::new(parse_stlc_term_at(&fields[2], depth + 1, nodes)?),
        )),
        "fst" => Ok(StlcTerm::First(Box::new(parse_stlc_term_at(
            unary_term_field(fields, tag)?,
            depth + 1,
            nodes,
        )?))),
        "snd" => Ok(StlcTerm::Second(Box::new(parse_stlc_term_at(
            unary_term_field(fields, tag)?,
            depth + 1,
            nodes,
        )?))),
        "inl" if fields.len() == 3 => Ok(StlcTerm::Left(
            Box::new(parse_stlc_term_at(&fields[1], depth + 1, nodes)?),
            parse_simple_type_at(&fields[2], 0, nodes)?,
        )),
        "inr" if fields.len() == 3 => Ok(StlcTerm::Right(
            parse_simple_type_at(&fields[1], 0, nodes)?,
            Box::new(parse_stlc_term_at(&fields[2], depth + 1, nodes)?),
        )),
        "if" if fields.len() == 4 => Ok(StlcTerm::If(
            Box::new(parse_stlc_term_at(&fields[1], depth + 1, nodes)?),
            Box::new(parse_stlc_term_at(&fields[2], depth + 1, nodes)?),
            Box::new(parse_stlc_term_at(&fields[3], depth + 1, nodes)?),
        )),
        "succ" => Ok(StlcTerm::Successor(Box::new(parse_stlc_term_at(
            unary_term_field(fields, tag)?,
            depth + 1,
            nodes,
        )?))),
        "case" if fields.len() == 4 => Ok(StlcTerm::Case(
            Box::new(parse_stlc_term_at(&fields[1], depth + 1, nodes)?),
            Box::new(parse_stlc_term_at(&fields[2], depth + 1, nodes)?),
            Box::new(parse_stlc_term_at(&fields[3], depth + 1, nodes)?),
        )),
        _ => shape(format!("invalid STLC {tag} term shape")),
    }
}

fn parse_stlc_context(value: &MathValue) -> Result<Vec<SimpleType>, CategoryTypeError> {
    let fields = sequence(value).ok_or_else(|| CategoryTypeError::Shape {
        msg: "STLC context must be a list of types".into(),
    })?;
    if fields.len() > MAX_STLC_CONTEXT {
        return resource(format!("STLC context exceeds {MAX_STLC_CONTEXT} entries"));
    }
    let mut nodes = 0usize;
    fields
        .iter()
        .map(|field| parse_simple_type_at(field, 0, &mut nodes))
        .collect()
}

fn simple_type_value(value: &SimpleType) -> MathValue {
    match value {
        SimpleType::Unit => symbol_value("Unit"),
        SimpleType::Bool => symbol_value("Bool"),
        SimpleType::Nat => symbol_value("Nat"),
        SimpleType::Function(left, right) => MathValue::List(vec![
            symbol_value("->"),
            simple_type_value(left),
            simple_type_value(right),
        ]),
        SimpleType::Product(left, right) => MathValue::List(vec![
            symbol_value("*"),
            simple_type_value(left),
            simple_type_value(right),
        ]),
        SimpleType::Sum(left, right) => MathValue::List(vec![
            symbol_value("+"),
            simple_type_value(left),
            simple_type_value(right),
        ]),
    }
}

fn stlc_term_value(value: &StlcTerm) -> Result<MathValue, CategoryTypeError> {
    Ok(match value {
        StlcTerm::Var(index) => MathValue::List(vec![
            symbol_value("var"),
            MathValue::Int(
                i64::try_from(*index).map_err(|_| CategoryTypeError::Resource {
                    msg: "STLC variable index exceeds the exact runtime integer range".into(),
                })?,
            ),
        ]),
        StlcTerm::Unit => MathValue::List(vec![symbol_value("unit")]),
        StlcTerm::Bool(value) => {
            MathValue::List(vec![symbol_value("bool"), MathValue::Bool(*value)])
        }
        StlcTerm::Nat(value) => MathValue::List(vec![
            symbol_value("nat"),
            MathValue::Int(
                i64::try_from(*value).map_err(|_| CategoryTypeError::Resource {
                    msg: "STLC Nat exceeds the exact runtime integer range".into(),
                })?,
            ),
        ]),
        StlcTerm::Lambda(parameter, body) => MathValue::List(vec![
            symbol_value("lam"),
            simple_type_value(parameter),
            stlc_term_value(body)?,
        ]),
        StlcTerm::Apply(function, argument) => MathValue::List(vec![
            symbol_value("app"),
            stlc_term_value(function)?,
            stlc_term_value(argument)?,
        ]),
        StlcTerm::Pair(left, right) => MathValue::List(vec![
            symbol_value("pair"),
            stlc_term_value(left)?,
            stlc_term_value(right)?,
        ]),
        StlcTerm::First(pair) => MathValue::List(vec![symbol_value("fst"), stlc_term_value(pair)?]),
        StlcTerm::Second(pair) => {
            MathValue::List(vec![symbol_value("snd"), stlc_term_value(pair)?])
        }
        StlcTerm::Left(value, right) => MathValue::List(vec![
            symbol_value("inl"),
            stlc_term_value(value)?,
            simple_type_value(right),
        ]),
        StlcTerm::Right(left, value) => MathValue::List(vec![
            symbol_value("inr"),
            simple_type_value(left),
            stlc_term_value(value)?,
        ]),
        StlcTerm::If(condition, then_term, else_term) => MathValue::List(vec![
            symbol_value("if"),
            stlc_term_value(condition)?,
            stlc_term_value(then_term)?,
            stlc_term_value(else_term)?,
        ]),
        StlcTerm::Successor(value) => {
            MathValue::List(vec![symbol_value("succ"), stlc_term_value(value)?])
        }
        StlcTerm::Case(value, left_body, right_body) => MathValue::List(vec![
            symbol_value("case"),
            stlc_term_value(value)?,
            stlc_term_value(left_body)?,
            stlc_term_value(right_body)?,
        ]),
    })
}

fn render_simple_type(value: &SimpleType) -> String {
    match value {
        SimpleType::Unit => "Unit".into(),
        SimpleType::Bool => "Bool".into(),
        SimpleType::Nat => "Nat".into(),
        SimpleType::Function(left, right) => format!(
            "({} -> {})",
            render_simple_type(left),
            render_simple_type(right)
        ),
        SimpleType::Product(left, right) => {
            format!(
                "({} * {})",
                render_simple_type(left),
                render_simple_type(right)
            )
        }
        SimpleType::Sum(left, right) => {
            format!(
                "({} + {})",
                render_simple_type(left),
                render_simple_type(right)
            )
        }
    }
}

fn sequence(value: &MathValue) -> Option<&[MathValue]> {
    match value {
        MathValue::List(values) | MathValue::Tuple(values) => Some(values),
        _ => None,
    }
}

fn exact_i64(value: &MathValue, name: &str) -> Result<i64, CategoryTypeError> {
    match value {
        MathValue::Int(value) => Ok(*value),
        MathValue::Exact(value) if value.denom().is_one() => {
            value
                .numer()
                .to_i64()
                .ok_or_else(|| CategoryTypeError::Resource {
                    msg: format!("{name} exceeds i64"),
                })
        }
        _ => shape(format!("{name} must be an exact integer")),
    }
}

fn exact_u64(value: &MathValue, name: &str) -> Result<u64, CategoryTypeError> {
    let value = exact_i64(value, name)?;
    u64::try_from(value).map_err(|_| CategoryTypeError::Domain {
        msg: format!("{name} must be nonnegative"),
    })
}

fn exact_usize(value: &MathValue, name: &str) -> Result<usize, CategoryTypeError> {
    let value = exact_i64(value, name)?;
    usize::try_from(value).map_err(|_| CategoryTypeError::Domain {
        msg: format!("{name} must be nonnegative"),
    })
}

fn exact_i64_list(value: &MathValue, name: &str) -> Result<Vec<i64>, CategoryTypeError> {
    sequence(value)
        .ok_or_else(|| CategoryTypeError::Shape {
            msg: format!("{name} must be an exact-integer list"),
        })?
        .iter()
        .map(|value| exact_i64(value, name))
        .collect()
}

fn exact_usize_list(value: &MathValue, name: &str) -> Result<Vec<usize>, CategoryTypeError> {
    sequence(value)
        .ok_or_else(|| CategoryTypeError::Shape {
            msg: format!("{name} must be an exact-integer list"),
        })?
        .iter()
        .map(|value| exact_usize(value, name))
        .collect()
}

fn symbol_name(value: &MathValue) -> Option<&str> {
    match value {
        MathValue::Sym(value) => match value.as_ref() {
            Sym::Var(name) => Some(name),
            _ => None,
        },
        _ => None,
    }
}

fn symbol_value(name: &str) -> MathValue {
    MathValue::Sym(Rc::new(Sym::var(name)))
}

fn usize_list(values: Vec<usize>) -> MathValue {
    MathValue::List(
        values
            .into_iter()
            .map(|value| MathValue::Int(value as i64))
            .collect(),
    )
}

fn nested_usize_list(values: Vec<Vec<usize>>) -> MathValue {
    MathValue::List(values.into_iter().map(usize_list).collect())
}

fn category_type_error(error: CategoryTypeError) -> MathError {
    match error {
        CategoryTypeError::Domain { msg } => MathError::DomainError { msg },
        CategoryTypeError::Shape { msg } => MathError::ShapeError {
            expected: msg,
            got: "invalid category/type-theory input".into(),
        },
        CategoryTypeError::Resource { msg } => MathError::ResourceLimit { msg },
    }
}

fn domain<T>(msg: impl Into<String>) -> Result<T, CategoryTypeError> {
    Err(CategoryTypeError::Domain { msg: msg.into() })
}

fn shape<T>(msg: impl Into<String>) -> Result<T, CategoryTypeError> {
    Err(CategoryTypeError::Shape { msg: msg.into() })
}

fn resource<T>(msg: impl Into<String>) -> Result<T, CategoryTypeError> {
    Err(CategoryTypeError::Resource { msg: msg.into() })
}

impl From<CategoryTypeError> for MathError {
    fn from(error: CategoryTypeError) -> Self {
        category_type_error(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arrow_category() -> FiniteCategory {
        FiniteCategory::new(
            2,
            vec![0, 1, 0],
            vec![0, 1, 1],
            vec![0, 1],
            vec![vec![0, -1, -1], vec![-1, 1, 2], vec![2, -1, -1]],
        )
        .unwrap()
    }

    #[test]
    fn finite_category_functor_and_naturality_laws_are_checked() {
        let category = arrow_category();
        assert!(category.laws_hold());
        assert_eq!(category.compose(1, 2).unwrap(), 2);
        assert_eq!(category.hom(0, 1).unwrap(), vec![2]);
        assert_eq!(
            category.isomorphisms().unwrap(),
            vec![vec![0, 0], vec![1, 1]]
        );
        assert!(functor_laws_hold(&category, &category, &[0, 1], &[0, 1, 2]).unwrap());
        assert!(!functor_laws_hold(&category, &category, &[1, 0], &[0, 1, 2]).unwrap());
        assert!(natural_transformation_laws_hold(
            &category,
            &category,
            &[0, 1],
            &[0, 1, 2],
            &[0, 1],
            &[0, 1, 2],
            &[0, 1],
        )
        .unwrap());
    }

    #[test]
    fn malformed_category_laws_fail_without_partial_results() {
        let mut category = arrow_category();
        category.composition[1][2] = Some(1);
        assert!(!category.laws_hold());
        assert!(matches!(
            category.compose(1, 2),
            Err(CategoryTypeError::Domain { .. })
        ));
    }

    #[test]
    fn stlc_products_sums_beta_and_de_bruijn_capture_are_exact() {
        let identity = StlcTerm::Lambda(SimpleType::Nat, Box::new(StlcTerm::Var(0)));
        assert_eq!(
            infer_stlc_type(&identity, &[]).unwrap(),
            SimpleType::Function(Box::new(SimpleType::Nat), Box::new(SimpleType::Nat))
        );
        let application = StlcTerm::Apply(Box::new(identity), Box::new(StlcTerm::Nat(7)));
        assert_eq!(normalize_stlc(&application, 1).unwrap(), StlcTerm::Nat(7));
        let capture_safe = StlcTerm::Apply(
            Box::new(StlcTerm::Lambda(
                SimpleType::Nat,
                Box::new(StlcTerm::Lambda(
                    SimpleType::Bool,
                    Box::new(StlcTerm::Var(1)),
                )),
            )),
            Box::new(StlcTerm::Nat(9)),
        );
        assert_eq!(
            normalize_stlc(&capture_safe, 1).unwrap(),
            StlcTerm::Lambda(SimpleType::Bool, Box::new(StlcTerm::Nat(9)))
        );
        let sum_case = StlcTerm::Case(
            Box::new(StlcTerm::Left(Box::new(StlcTerm::Nat(3)), SimpleType::Bool)),
            Box::new(StlcTerm::Successor(Box::new(StlcTerm::Var(0)))),
            Box::new(StlcTerm::Nat(0)),
        );
        assert_eq!(infer_stlc_type(&sum_case, &[]).unwrap(), SimpleType::Nat);
        assert_eq!(normalize_stlc(&sum_case, 2).unwrap(), StlcTerm::Nat(4));
    }

    #[test]
    fn stlc_type_and_reduction_fail_closed() {
        let bad_application =
            StlcTerm::Apply(Box::new(StlcTerm::Bool(true)), Box::new(StlcTerm::Nat(0)));
        assert!(matches!(
            infer_stlc_type(&bad_application, &[]),
            Err(CategoryTypeError::Domain { .. })
        ));
        let reducible = StlcTerm::Successor(Box::new(StlcTerm::Nat(1)));
        assert!(matches!(
            normalize_stlc(&reducible, 0),
            Err(CategoryTypeError::Resource { .. })
        ));
    }

    #[test]
    fn substitution_growth_is_rejected_before_beta_allocation() {
        fn repeated_pair(value: &StlcTerm, leaves: usize) -> StlcTerm {
            if leaves == 1 {
                return value.clone();
            }
            let left = leaves / 2;
            StlcTerm::Pair(
                Box::new(repeated_pair(value, left)),
                Box::new(repeated_pair(value, leaves - left)),
            )
        }

        let mut argument = StlcTerm::Nat(0);
        for _ in 0..120 {
            argument = StlcTerm::Successor(Box::new(argument));
        }
        let explosive = StlcTerm::Apply(
            Box::new(StlcTerm::Lambda(
                SimpleType::Nat,
                Box::new(repeated_pair(&StlcTerm::Var(0), 1_024)),
            )),
            Box::new(argument),
        );
        assert!(term_nodes(&explosive) <= MAX_STLC_NODES);
        assert!(matches!(
            normalize_stlc(&explosive, 1),
            Err(CategoryTypeError::Resource { .. })
        ));
    }

    #[test]
    fn type_annotations_and_contexts_share_hard_node_ceilings() {
        fn product_type(leaves: usize) -> SimpleType {
            if leaves == 1 {
                return SimpleType::Nat;
            }
            let left = leaves / 2;
            SimpleType::Product(
                Box::new(product_type(left)),
                Box::new(product_type(leaves - left)),
            )
        }

        let oversized = product_type(2_049);
        assert!(simple_type_nodes(&oversized) > MAX_STLC_NODES);
        assert!(matches!(
            infer_stlc_type(&StlcTerm::Var(0), &[oversized.clone()]),
            Err(CategoryTypeError::Resource { .. })
        ));
        let encoded = simple_type_value(&oversized);
        assert!(matches!(
            parse_simple_type(&encoded),
            Err(CategoryTypeError::Resource { .. })
        ));
        let annotated = MathValue::List(vec![
            symbol_value("lam"),
            encoded,
            MathValue::List(vec![symbol_value("var"), MathValue::Int(0)]),
        ]);
        assert!(matches!(
            parse_stlc_term(&annotated),
            Err(CategoryTypeError::Resource { .. })
        ));
    }

    #[test]
    fn natural_numbers_never_wrap_at_the_runtime_boundary() {
        let oversized = StlcTerm::Nat(i64::MAX as u64 + 1);
        assert!(matches!(
            stlc_term_value(&oversized),
            Err(CategoryTypeError::Resource { .. })
        ));
        let successor = StlcTerm::Successor(Box::new(StlcTerm::Nat(i64::MAX as u64)));
        assert!(matches!(
            normalize_stlc(&successor, 1),
            Err(CategoryTypeError::Resource { .. })
        ));
    }
}
