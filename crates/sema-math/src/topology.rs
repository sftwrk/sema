//! Exact bounded simplicial topology over the field F2.
//!
//! Callers provide maximal finite simplices. The kernel constructs their complete
//! downward closure, checks explicit size/work ceilings, and computes boundary
//! ranks, Betti numbers, simplex counts, and the Euler characteristic exactly.

use num_traits::{Signed, ToPrimitive};
use sema_core::math_ast::MathExpr;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::eval::{EvalCtx, R};
use crate::value::{MathError, MathValue};

pub const MAX_TOPOLOGY_FACETS: usize = 4_096;
pub const MAX_TOPOLOGY_VERTICES: usize = 4_096;
pub const MAX_TOPOLOGY_SIMPLEX_VERTICES: usize = 13;
pub const MAX_TOPOLOGY_SIMPLICES: usize = 32_768;
pub const MAX_TOPOLOGY_BOUNDARY_WORDS: usize = 4_000_000;
pub const MAX_TOPOLOGY_XOR_WORK: usize = 100_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopologyError {
    Domain { msg: String },
    Resource { msg: String },
}

impl fmt::Display for TopologyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, msg) = match self {
            Self::Domain { msg } => ("DomainError", msg),
            Self::Resource { msg } => ("ResourceLimit", msg),
        };
        write!(formatter, "{kind}: {msg}")
    }
}

impl std::error::Error for TopologyError {}
impl EvalCtx {
    pub(crate) fn kernel_topology(&mut self, name: &str, args: &[MathExpr]) -> R<MathValue> {
        if args.len() != 1 {
            return Err(MathError::ShapeError {
                expected: format!("1 argument for {name}"),
                got: format!("{} arguments", args.len()),
            });
        }
        let facets = equation_facets(self.eval(&args[0])?)?;
        match name {
            "betti_numbers" => Ok(integer_list(
                betti_numbers(&facets).map_err(topology_math_error)?,
            )),
            "euler_characteristic" => Ok(MathValue::Int(
                euler_characteristic(&facets).map_err(topology_math_error)?,
            )),
            "simplicial_topology" => {
                let summary = simplicial_topology(&facets).map_err(topology_math_error)?;
                Ok(MathValue::Tuple(vec![
                    integer_list(summary.betti_numbers),
                    integer_list(summary.simplex_counts),
                    MathValue::Int(summary.euler_characteristic),
                ]))
            }
            _ => Err(MathError::Undefined {
                name: name.to_string(),
            }),
        }
    }
}

pub(crate) fn is_topology_builtin(name: &str) -> bool {
    matches!(
        name,
        "betti_numbers" | "euler_characteristic" | "simplicial_topology"
    )
}

fn equation_facets(value: MathValue) -> R<Vec<Vec<usize>>> {
    let rows = match value {
        MathValue::List(rows) | MathValue::Tuple(rows) => rows,
        other => {
            return Err(MathError::ShapeError {
                expected: "facets as a list or tuple of exact-integer simplices".into(),
                got: other.type_name().into(),
            });
        }
    };
    rows.into_iter()
        .enumerate()
        .map(|(facet_index, row)| {
            let vertices = match row {
                MathValue::List(vertices) | MathValue::Tuple(vertices) => vertices,
                other => {
                    return Err(MathError::ShapeError {
                        expected: format!("facet {facet_index} as a list or tuple"),
                        got: other.type_name().into(),
                    });
                }
            };
            vertices
                .into_iter()
                .enumerate()
                .map(|(vertex_index, vertex)| {
                    let exact = vertex.exact_rational().ok_or_else(|| MathError::ShapeError {
                        expected: format!(
                            "facet {facet_index} vertex {vertex_index} as an exact integer"
                        ),
                        got: vertex.type_name().into(),
                    })?;
                    if !exact.is_integer() || exact.is_negative() {
                        return Err(MathError::DomainError {
                            msg: format!(
                                "facet {facet_index} vertex {vertex_index} must be a nonnegative exact integer"
                            ),
                        });
                    }
                    exact.to_usize().ok_or_else(|| MathError::ResourceLimit {
                        msg: format!(
                            "facet {facet_index} vertex {vertex_index} exceeds the supported index range"
                        ),
                    })
                })
                .collect()
        })
        .collect()
}

fn integer_list(values: Vec<usize>) -> MathValue {
    MathValue::List(
        values
            .into_iter()
            .map(|value| MathValue::Int(value as i64))
            .collect(),
    )
}

fn topology_math_error(error: TopologyError) -> MathError {
    match error {
        TopologyError::Domain { msg } => MathError::DomainError { msg },
        TopologyError::Resource { msg } => MathError::ResourceLimit { msg },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopologySummary {
    pub betti_numbers: Vec<usize>,
    pub simplex_counts: Vec<usize>,
    pub euler_characteristic: i64,
}

pub fn simplicial_topology(facets: &[Vec<usize>]) -> Result<TopologySummary, TopologyError> {
    let simplices = downward_closure(facets)?;
    // The closure of at least one non-empty facet is non-empty, and every
    // dimension is at least the fold's starting 0.
    let max_dimension = simplices
        .iter()
        .map(|simplex| simplex.len() - 1)
        .fold(0, usize::max);
    let mut by_dimension = vec![Vec::new(); max_dimension + 1];
    for simplex in simplices {
        let dimension = simplex.len() - 1;
        by_dimension[dimension].push(simplex);
    }
    let simplex_counts = by_dimension.iter().map(Vec::len).collect::<Vec<_>>();
    let mut boundary_ranks = vec![0usize; max_dimension + 2];
    for dimension in 1..=max_dimension {
        boundary_ranks[dimension] =
            boundary_rank(&by_dimension[dimension], &by_dimension[dimension - 1])?;
    }
    let betti_numbers = simplex_counts
        .iter()
        .enumerate()
        .map(|(dimension, count)| count - boundary_ranks[dimension] - boundary_ranks[dimension + 1])
        .collect::<Vec<_>>();
    let euler_characteristic = simplex_counts
        .iter()
        .enumerate()
        .map(|(dimension, count)| {
            if dimension % 2 == 0 {
                *count as i64
            } else {
                -(*count as i64)
            }
        })
        .sum();
    Ok(TopologySummary {
        betti_numbers,
        simplex_counts,
        euler_characteristic,
    })
}

pub fn betti_numbers(facets: &[Vec<usize>]) -> Result<Vec<usize>, TopologyError> {
    Ok(simplicial_topology(facets)?.betti_numbers)
}

pub fn euler_characteristic(facets: &[Vec<usize>]) -> Result<i64, TopologyError> {
    Ok(simplicial_topology(facets)?.euler_characteristic)
}

fn downward_closure(facets: &[Vec<usize>]) -> Result<BTreeSet<Vec<usize>>, TopologyError> {
    if facets.is_empty() {
        return domain("simplicial complex requires at least one facet");
    }
    if facets.len() > MAX_TOPOLOGY_FACETS {
        return resource(format!(
            "facet count {} exceeds {MAX_TOPOLOGY_FACETS}",
            facets.len()
        ));
    }
    let mut vertices = BTreeSet::new();
    let mut closure = BTreeSet::new();
    let mut generated = 0usize;
    for facet in facets {
        if facet.is_empty() || facet.len() > MAX_TOPOLOGY_SIMPLEX_VERTICES {
            return domain(format!(
                "facet size must be in 1..={MAX_TOPOLOGY_SIMPLEX_VERTICES}"
            ));
        }
        let mut facet = facet.clone();
        facet.sort_unstable();
        if facet.windows(2).any(|pair| pair[0] == pair[1]) {
            return domain("a simplex cannot repeat a vertex");
        }
        vertices.extend(facet.iter().copied());
        if vertices.len() > MAX_TOPOLOGY_VERTICES {
            return resource(format!("vertex count exceeds {MAX_TOPOLOGY_VERTICES}"));
        }
        let face_count = (1usize << facet.len()) - 1;
        generated = generated
            .checked_add(face_count)
            .ok_or_else(|| TopologyError::Resource {
                msg: "simplicial closure work overflowed".into(),
            })?;
        if generated > MAX_TOPOLOGY_SIMPLICES * 8 {
            return resource(format!(
                "simplicial closure generation exceeds {} candidates",
                MAX_TOPOLOGY_SIMPLICES * 8
            ));
        }
        for mask in 1usize..=face_count {
            let mut face = Vec::with_capacity(mask.count_ones() as usize);
            for (index, vertex) in facet.iter().enumerate() {
                if mask & (1usize << index) != 0 {
                    face.push(*vertex);
                }
            }
            closure.insert(face);
            if closure.len() > MAX_TOPOLOGY_SIMPLICES {
                return resource(format!(
                    "simplicial closure exceeds {MAX_TOPOLOGY_SIMPLICES} simplices"
                ));
            }
        }
    }
    Ok(closure)
}

fn boundary_rank(columns: &[Vec<usize>], rows: &[Vec<usize>]) -> Result<usize, TopologyError> {
    let row_index = rows
        .iter()
        .enumerate()
        .map(|(index, simplex)| (simplex.clone(), index))
        .collect::<BTreeMap<_, _>>();
    let words = rows.len().div_ceil(64);
    let storage = words
        .checked_mul(columns.len())
        .ok_or_else(|| TopologyError::Resource {
            msg: "boundary storage work overflowed".into(),
        })?;
    if storage > MAX_TOPOLOGY_BOUNDARY_WORDS {
        return resource(format!(
            "boundary storage {storage} words exceeds {MAX_TOPOLOGY_BOUNDARY_WORDS}"
        ));
    }
    let mut pivots = (0..rows.len())
        .map(|_| None)
        .collect::<Vec<Option<Vec<u64>>>>();
    let mut rank = 0usize;
    let mut xor_work = 0usize;
    for simplex in columns {
        let mut column = vec![0u64; words];
        for removed in 0..simplex.len() {
            let mut face = simplex.clone();
            face.remove(removed);
            let row = *row_index.get(&face).ok_or_else(|| TopologyError::Domain {
                msg: "simplicial closure omitted a boundary face".into(),
            })?;
            column[row / 64] ^= 1u64 << (row % 64);
        }
        loop {
            let Some(pivot) = highest_bit(&column) else {
                break;
            };
            if let Some(basis) = &pivots[pivot] {
                xor_work = xor_work
                    .checked_add(words)
                    .ok_or_else(|| TopologyError::Resource {
                        msg: "boundary elimination work overflowed".into(),
                    })?;
                if xor_work > MAX_TOPOLOGY_XOR_WORK {
                    return resource(format!(
                        "boundary elimination exceeds {MAX_TOPOLOGY_XOR_WORK} word XORs"
                    ));
                }
                for (word, basis) in column.iter_mut().zip(basis) {
                    *word ^= basis;
                }
            } else {
                pivots[pivot] = Some(column);
                rank += 1;
                break;
            }
        }
    }
    Ok(rank)
}

fn highest_bit(words: &[u64]) -> Option<usize> {
    words
        .iter()
        .enumerate()
        .rev()
        .find(|(_, word)| **word != 0)
        .map(|(word_index, word)| word_index * 64 + (63 - word.leading_zeros()) as usize)
}

fn domain<T>(msg: impl Into<String>) -> Result<T, TopologyError> {
    Err(TopologyError::Domain { msg: msg.into() })
}

fn resource<T>(msg: impl Into<String>) -> Result<T, TopologyError> {
    Err(TopologyError::Resource { msg: msg.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filled_triangle_and_circle_have_exact_invariants() {
        let filled = simplicial_topology(&[vec![0, 1, 2]]).unwrap();
        assert_eq!(filled.simplex_counts, vec![3, 3, 1]);
        assert_eq!(filled.betti_numbers, vec![1, 0, 0]);
        assert_eq!(filled.euler_characteristic, 1);

        let circle = simplicial_topology(&[vec![0, 1], vec![1, 2], vec![0, 2]]).unwrap();
        assert_eq!(circle.simplex_counts, vec![3, 3]);
        assert_eq!(circle.betti_numbers, vec![1, 1]);
        assert_eq!(circle.euler_characteristic, 0);
    }

    #[test]
    fn tetrahedron_boundary_has_sphere_homology() {
        let sphere =
            simplicial_topology(&[vec![0, 1, 2], vec![0, 1, 3], vec![0, 2, 3], vec![1, 2, 3]])
                .unwrap();
        assert_eq!(sphere.simplex_counts, vec![4, 6, 4]);
        assert_eq!(sphere.betti_numbers, vec![1, 0, 1]);
        assert_eq!(sphere.euler_characteristic, 2);
    }

    #[test]
    fn topology_rejects_non_simplices_and_unbounded_facets() {
        assert!(matches!(
            simplicial_topology(&[vec![0, 0]]),
            Err(TopologyError::Domain { .. })
        ));
        assert!(matches!(
            simplicial_topology(&[vec![0; MAX_TOPOLOGY_SIMPLEX_VERTICES + 1]]),
            Err(TopologyError::Domain { .. })
        ));
    }
}
