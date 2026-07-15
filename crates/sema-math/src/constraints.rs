//! Exact bounded finite constraint solving over explicit table relations.
//!
//! Each variable has an explicit finite exact-integer domain. Each relation is
//! `[indices, allowed_tuples]`; a complete assignment is accepted only when its
//! projection at `indices` is one of the listed tuples. This representation is
//! pure, finite, and expressive for arbitrary bounded relations without calling
//! user code from the solver loop.

use std::collections::BTreeSet;
use std::fmt;

use num_traits::{One, ToPrimitive};
use sema_core::math_ast::MathExpr;

use crate::value::MathError;
use crate::{EvalCtx, MathValue};

type R<T> = Result<T, MathError>;

pub const MAX_CONSTRAINT_VARIABLES: usize = 12;
pub const MAX_CONSTRAINT_DOMAIN_VALUES: usize = 256;
pub const MAX_CONSTRAINT_RELATIONS: usize = 256;
pub const MAX_CONSTRAINT_ALLOWED_TUPLES: usize = 100_000;
pub const MAX_CONSTRAINT_SEARCH_SPACE: usize = 1_000_000;
pub const MAX_CONSTRAINT_WORK: usize = 20_000_000;
pub const MAX_CONSTRAINT_SOLUTIONS: usize = 4_096;

const CONSTRAINT_BUILTINS: &[&str] = &["csp", "solve_constraints", "sat"];

pub(crate) fn is_constraint_builtin(name: &str) -> bool {
    CONSTRAINT_BUILTINS.contains(&name)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConstraintError {
    Shape(String),
    Domain(String),
    Resource(String),
}

impl fmt::Display for ConstraintError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shape(message) => write!(formatter, "ShapeError: {message}"),
            Self::Domain(message) => write!(formatter, "DomainError: {message}"),
            Self::Resource(message) => write!(formatter, "ResourceLimit: {message}"),
        }
    }
}

#[derive(Clone, Debug)]
struct Relation {
    indices: Vec<usize>,
    allowed: BTreeSet<Vec<i64>>,
}

#[derive(Clone, Debug)]
struct TableCsp {
    domains: Vec<Vec<i64>>,
    relations: Vec<Relation>,
}

/// Enumerate every model in canonical lexicographic domain order.
///
/// `max_solutions` is an output ceiling, not a truncation request: if the exact
/// model set is larger, the operation fails typed instead of returning a prefix.
pub fn solve_table_constraints(
    domains: &MathValue,
    relations: &MathValue,
    max_solutions: usize,
) -> Result<Vec<Vec<i64>>, ConstraintError> {
    if !(1..=MAX_CONSTRAINT_SOLUTIONS).contains(&max_solutions) {
        return resource(format!(
            "constraint solution ceiling must be in 1..={MAX_CONSTRAINT_SOLUTIONS}"
        ));
    }
    let problem = TableCsp::parse(domains, relations)?;
    let mut assignment = Vec::with_capacity(problem.domains.len());
    let mut models = Vec::new();
    enumerate(&problem, &mut assignment, &mut models, max_solutions)?;
    Ok(models)
}

/// Decide whether the exact bounded table CSP has at least one model.
pub fn table_constraints_satisfiable(
    domains: &MathValue,
    relations: &MathValue,
) -> Result<bool, ConstraintError> {
    let problem = TableCsp::parse(domains, relations)?;
    let mut assignment = Vec::with_capacity(problem.domains.len());
    Ok(has_model(&problem, &mut assignment))
}

impl EvalCtx {
    pub(crate) fn kernel_constraints(&mut self, name: &str, args: &[MathExpr]) -> R<MathValue> {
        let arity_is_valid = match name {
            "csp" | "solve_constraints" => args.len() == 3,
            "sat" => args.len() == 2,
            _ => {
                return Err(MathError::Undefined {
                    name: name.to_string(),
                });
            }
        };
        if !arity_is_valid {
            return Err(MathError::ShapeError {
                expected: if name == "sat" {
                    "2 arguments for sat".into()
                } else {
                    format!("3 arguments for {name}")
                },
                got: format!("{} arguments", args.len()),
            });
        }
        let values = self.eval_all(args)?;
        match name {
            "sat" => Ok(MathValue::Bool(table_constraints_satisfiable(
                &values[0], &values[1],
            )?)),
            "csp" | "solve_constraints" => {
                let max_solutions = values
                    .get(2)
                    .map(|value| {
                        usize::try_from(exact_i64(value, "constraint solution ceiling")?).map_err(
                            |_| {
                                ConstraintError::Domain(
                                    "constraint solution ceiling must be nonnegative".into(),
                                )
                            },
                        )
                    })
                    .transpose()?
                    .unwrap_or(MAX_CONSTRAINT_SOLUTIONS);
                Ok(model_list(solve_table_constraints(
                    &values[0],
                    &values[1],
                    max_solutions,
                )?))
            }
            _ => unreachable!(),
        }
    }
}

impl TableCsp {
    fn parse(domains: &MathValue, relations: &MathValue) -> Result<Self, ConstraintError> {
        let domain_values = sequence(domains)
            .ok_or_else(|| ConstraintError::Shape("constraint domains must be a list".into()))?;
        if domain_values.is_empty() || domain_values.len() > MAX_CONSTRAINT_VARIABLES {
            return shape(format!(
                "constraint variable count must be in 1..={MAX_CONSTRAINT_VARIABLES}"
            ));
        }
        let mut parsed_domains = Vec::with_capacity(domain_values.len());
        let mut search_space = 1_usize;
        for (index, domain) in domain_values.iter().enumerate() {
            let values = sequence(domain).ok_or_else(|| {
                ConstraintError::Shape(format!(
                    "constraint domain {index} must be an exact-integer list"
                ))
            })?;
            if values.is_empty() || values.len() > MAX_CONSTRAINT_DOMAIN_VALUES {
                return shape(format!(
                    "constraint domain {index} size must be in 1..={MAX_CONSTRAINT_DOMAIN_VALUES}"
                ));
            }
            let mut values = values
                .iter()
                .map(|value| exact_i64(value, "constraint domain value"))
                .collect::<Result<Vec<_>, _>>()?;
            values.sort_unstable();
            values.dedup();
            search_space = search_space
                .checked_mul(values.len())
                .filter(|space| *space <= MAX_CONSTRAINT_SEARCH_SPACE)
                .ok_or_else(|| {
                    ConstraintError::Resource(format!(
                        "constraint search space exceeds {MAX_CONSTRAINT_SEARCH_SPACE} assignments"
                    ))
                })?;
            parsed_domains.push(values);
        }

        let relation_values = sequence(relations)
            .ok_or_else(|| ConstraintError::Shape("constraints must be a relation list".into()))?;
        if relation_values.len() > MAX_CONSTRAINT_RELATIONS {
            return resource(format!(
                "constraint relation count exceeds {MAX_CONSTRAINT_RELATIONS}"
            ));
        }
        let mut parsed_relations = Vec::with_capacity(relation_values.len());
        let mut allowed_tuple_count = 0_usize;
        let mut relation_width = 0_usize;
        for (relation_index, relation) in relation_values.iter().enumerate() {
            let fields = sequence(relation).ok_or_else(|| {
                ConstraintError::Shape(format!(
                    "constraint relation {relation_index} must be [indices, allowed_tuples]"
                ))
            })?;
            if fields.len() != 2 {
                return shape(format!(
                    "constraint relation {relation_index} must have two fields"
                ));
            }
            let indices = exact_usize_list(&fields[0], "constraint relation indices")?;
            if indices.is_empty() || indices.len() > parsed_domains.len() {
                return shape(format!(
                    "constraint relation {relation_index} arity must be in 1..={} ",
                    parsed_domains.len()
                ));
            }
            let unique = indices.iter().copied().collect::<BTreeSet<_>>();
            if unique.len() != indices.len()
                || indices.iter().any(|index| *index >= parsed_domains.len())
            {
                return domain(format!(
                    "constraint relation {relation_index} indices must be unique and in range"
                ));
            }
            relation_width = relation_width.checked_add(indices.len()).ok_or_else(|| {
                ConstraintError::Resource("constraint relation width overflow".into())
            })?;
            let tuples = sequence(&fields[1]).ok_or_else(|| {
                ConstraintError::Shape(format!(
                    "constraint relation {relation_index} allowed values must be a tuple list"
                ))
            })?;
            allowed_tuple_count = allowed_tuple_count
                .checked_add(tuples.len())
                .filter(|count| *count <= MAX_CONSTRAINT_ALLOWED_TUPLES)
                .ok_or_else(|| {
                    ConstraintError::Resource(format!(
                        "constraint allowed tuples exceed {MAX_CONSTRAINT_ALLOWED_TUPLES}"
                    ))
                })?;
            let mut allowed = BTreeSet::new();
            for (tuple_index, tuple) in tuples.iter().enumerate() {
                let tuple = exact_i64_list(tuple, "constraint allowed tuple")?;
                if tuple.len() != indices.len() {
                    return shape(format!(
                        "constraint relation {relation_index} tuple {tuple_index} has arity {}, expected {}",
                        tuple.len(),
                        indices.len()
                    ));
                }
                for (value, variable) in tuple.iter().zip(&indices) {
                    if parsed_domains[*variable].binary_search(value).is_err() {
                        return domain(format!(
                            "constraint relation {relation_index} tuple {tuple_index} value {value} is outside variable {variable}'s domain"
                        ));
                    }
                }
                allowed.insert(tuple);
            }
            parsed_relations.push(Relation { indices, allowed });
        }
        search_space
            .checked_mul(relation_width.max(1))
            .filter(|work| *work <= MAX_CONSTRAINT_WORK)
            .ok_or_else(|| {
                ConstraintError::Resource(format!(
                    "constraint evaluation exceeds {MAX_CONSTRAINT_WORK} relation cells"
                ))
            })?;
        Ok(Self {
            domains: parsed_domains,
            relations: parsed_relations,
        })
    }

    fn accepts(&self, assignment: &[i64]) -> bool {
        self.relations.iter().all(|relation| {
            let projected = relation
                .indices
                .iter()
                .map(|index| assignment[*index])
                .collect::<Vec<_>>();
            relation.allowed.contains(&projected)
        })
    }
}

fn enumerate(
    problem: &TableCsp,
    assignment: &mut Vec<i64>,
    models: &mut Vec<Vec<i64>>,
    max_solutions: usize,
) -> Result<(), ConstraintError> {
    if assignment.len() == problem.domains.len() {
        if problem.accepts(assignment) {
            if models.len() == max_solutions {
                return resource(format!(
                    "constraint model set exceeds the {max_solutions}-solution output ceiling"
                ));
            }
            models.push(assignment.clone());
        }
        return Ok(());
    }
    for value in &problem.domains[assignment.len()] {
        assignment.push(*value);
        enumerate(problem, assignment, models, max_solutions)?;
        assignment.pop();
    }
    Ok(())
}

fn has_model(problem: &TableCsp, assignment: &mut Vec<i64>) -> bool {
    if assignment.len() == problem.domains.len() {
        return problem.accepts(assignment);
    }
    for value in &problem.domains[assignment.len()] {
        assignment.push(*value);
        let found = has_model(problem, assignment);
        assignment.pop();
        if found {
            return true;
        }
    }
    false
}

fn sequence(value: &MathValue) -> Option<&[MathValue]> {
    match value {
        MathValue::List(values) | MathValue::Tuple(values) => Some(values),
        _ => None,
    }
}

fn exact_i64(value: &MathValue, label: &str) -> Result<i64, ConstraintError> {
    match value {
        MathValue::Int(value) => Ok(*value),
        MathValue::Exact(value) if value.denom().is_one() => value
            .numer()
            .to_i64()
            .ok_or_else(|| ConstraintError::Resource(format!("{label} exceeds i64"))),
        _ => shape(format!("{label} must be an exact integer")),
    }
}

fn exact_i64_list(value: &MathValue, label: &str) -> Result<Vec<i64>, ConstraintError> {
    sequence(value)
        .ok_or_else(|| ConstraintError::Shape(format!("{label} must be a list")))?
        .iter()
        .map(|value| exact_i64(value, label))
        .collect()
}

fn exact_usize_list(value: &MathValue, label: &str) -> Result<Vec<usize>, ConstraintError> {
    exact_i64_list(value, label)?
        .into_iter()
        .map(|value| {
            usize::try_from(value)
                .map_err(|_| ConstraintError::Domain(format!("{label} must be nonnegative")))
        })
        .collect()
}

fn model_list(models: Vec<Vec<i64>>) -> MathValue {
    MathValue::List(
        models
            .into_iter()
            .map(|model| MathValue::List(model.into_iter().map(MathValue::Int).collect()))
            .collect(),
    )
}

fn shape<T>(message: String) -> Result<T, ConstraintError> {
    Err(ConstraintError::Shape(message))
}

fn domain<T>(message: String) -> Result<T, ConstraintError> {
    Err(ConstraintError::Domain(message))
}

fn resource<T>(message: String) -> Result<T, ConstraintError> {
    Err(ConstraintError::Resource(message))
}

impl From<ConstraintError> for MathError {
    fn from(error: ConstraintError) -> Self {
        match error {
            ConstraintError::Shape(expected) => MathError::ShapeError {
                expected,
                got: "invalid finite table-constraint descriptor".into(),
            },
            ConstraintError::Domain(msg) => MathError::DomainError { msg },
            ConstraintError::Resource(msg) => MathError::ResourceLimit { msg },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(value: i64) -> MathValue {
        MathValue::Int(value)
    }

    fn list(values: Vec<MathValue>) -> MathValue {
        MathValue::List(values)
    }

    fn domain(values: &[i64]) -> MathValue {
        list(values.iter().copied().map(int).collect())
    }

    fn relation(indices: &[i64], tuples: &[&[i64]]) -> MathValue {
        list(vec![
            domain(indices),
            list(tuples.iter().map(|tuple| domain(tuple)).collect()),
        ])
    }

    #[test]
    fn explicit_table_relations_enumerate_canonical_exact_models() {
        let domains = list(vec![domain(&[2, 0, 1]), domain(&[0, 1, 2])]);
        let relations = list(vec![relation(&[0, 1], &[&[0, 2], &[1, 1], &[2, 0]])]);
        assert_eq!(
            solve_table_constraints(&domains, &relations, 3).unwrap(),
            vec![vec![0, 2], vec![1, 1], vec![2, 0]]
        );
        assert!(table_constraints_satisfiable(&domains, &relations).unwrap());
    }

    #[test]
    fn empty_relation_is_an_exact_unsatisfiable_problem() {
        let domains = list(vec![domain(&[0, 1])]);
        let relations = list(vec![relation(&[0], &[])]);
        assert!(solve_table_constraints(&domains, &relations, 4)
            .unwrap()
            .is_empty());
        assert!(!table_constraints_satisfiable(&domains, &relations).unwrap());
    }

    #[test]
    fn malformed_relations_and_model_prefixes_fail_typed() {
        let domains = list(vec![domain(&[0, 1]), domain(&[0, 1])]);
        let repeated_index = list(vec![relation(&[0, 0], &[&[0, 0]])]);
        assert!(matches!(
            solve_table_constraints(&domains, &repeated_index, 4),
            Err(ConstraintError::Domain(_))
        ));
        let unrestricted = list(Vec::new());
        assert!(matches!(
            solve_table_constraints(&domains, &unrestricted, 3),
            Err(ConstraintError::Resource(_))
        ));
    }

    #[test]
    fn search_space_is_bounded_before_enumeration() {
        let domains = list((0..7).map(|_| domain(&[0, 1, 2, 3, 4, 5, 6, 7])).collect());
        assert!(matches!(
            table_constraints_satisfiable(&domains, &list(Vec::new())),
            Err(ConstraintError::Resource(_))
        ));
    }
}
