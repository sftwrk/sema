use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sema_math::{
    affine_hull, angle, betti_numbers, convex_hull_2d, coordinate_transform, curl, distance,
    divergence, euler_characteristic, gradient, laplacian, simplex_volume, simplicial_topology,
    sphere_distance, sphere_exp, sphere_geodesic, sphere_log, sphere_project, sphere_tangent,
};

mod common;

const CASES: usize = 32;
const TIMEOUT: Duration = Duration::from_secs(60);
const ORACLE: &str = r#"
import math
import sys
import numpy as np
import scipy
from scipy.spatial import ConvexHull
assert np.__version__ == "2.4.6", np.__version__
assert scipy.__version__ == "1.17.1", scipy.__version__

def vector(values):
    return ",".join(f"{value:.17e}" for value in values)

def closure(facets):
    result = set()
    for facet in facets:
        facet = tuple(sorted(facet))
        for mask in range(1, 1 << len(facet)):
            result.add(tuple(facet[j] for j in range(len(facet)) if mask & (1 << j)))
    return result

def gf2_rank(matrix):
    matrix = np.asarray(matrix, dtype=np.uint8).copy()
    rank = 0
    for column in range(matrix.shape[1]):
        candidates = np.flatnonzero(matrix[rank:, column])
        if not len(candidates):
            continue
        pivot = rank + int(candidates[0])
        matrix[[rank, pivot]] = matrix[[pivot, rank]]
        for row in range(matrix.shape[0]):
            if row != rank and matrix[row, column]:
                matrix[row] ^= matrix[rank]
        rank += 1
        if rank == matrix.shape[0]:
            break
    return rank

def topology(facets):
    simplices = closure(facets)
    maximum = max(len(simplex) for simplex in simplices) - 1
    groups = [sorted(simplex for simplex in simplices if len(simplex) == dimension + 1) for dimension in range(maximum + 1)]
    ranks = [0] * (maximum + 2)
    for dimension in range(1, maximum + 1):
        rows = {simplex: index for index, simplex in enumerate(groups[dimension - 1])}
        boundary = np.zeros((len(groups[dimension - 1]), len(groups[dimension])), dtype=np.uint8)
        for column, simplex in enumerate(groups[dimension]):
            for removed in range(len(simplex)):
                boundary[rows[simplex[:removed] + simplex[removed + 1:]], column] ^= 1
        ranks[dimension] = gf2_rank(boundary)
    counts = [len(group) for group in groups]
    betti = [count - ranks[dimension] - ranks[dimension + 1] for dimension, count in enumerate(counts)]
    euler = sum((1 if dimension % 2 == 0 else -1) * count for dimension, count in enumerate(counts))
    return betti, counts, euler

def facets_for(index):
    kind = index % 4
    if kind == 0:
        return [[0, 1, 2]]
    if kind == 1:
        count = 3 + index % 5
        return [[vertex, (vertex + 1) % count] for vertex in range(count)]
    if kind == 2:
        return [[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]]
    return [[0, 1], [2, 3]]

print(f"NUMPY|{np.__version__}|SCIPY|{scipy.__version__}")
for index in range(32):
    dimension = 2 + index % 5
    left = np.array([0.25 * (index + 1) + 0.5 * (axis + 1) for axis in range(dimension)])
    right = np.array([0.1 * (index + 2) - 0.3 * (axis + 1) for axis in range(dimension)])
    matrix = np.array([[1.0 + 0.05 * (index + row + 1) if row == column else 0.01 * (row + column + 1) for column in range(dimension)] for row in range(dimension)])
    offset = np.array([0.1 * (axis - 1) for axis in range(dimension)])
    point = np.array([1.0 + 0.03 * index, 2.0 - 0.01 * index, 3.0 + 0.02 * index])
    gradient_value = np.array([2.0 * point[0], point[2], point[1]])
    divergence_value = 1.0
    curl_value = np.array([0.0, 0.0, 2.0])
    laplacian_value = 2.0
    outer = np.array([[math.cos(2.0 * math.pi * j / 8.0), math.sin(2.0 * math.pi * j / 8.0)] for j in range(8)])
    hull_points = np.vstack([outer, [[0.0, 0.0], [0.1, -0.1]]])
    hull = ConvexHull(hull_points)
    affine_points = np.array([[1.0, 2.0, 3.0], [2.0, 2.0, 3.0], [1.0, 4.0, 3.0], [2.0, 4.0, 3.0]])
    affine_dimension = int(np.linalg.matrix_rank(affine_points[1:] - affine_points[0]))
    simplex_dimension = 2 + index % 4
    simplex = np.vstack([np.zeros(simplex_dimension), np.diag([1.0 + 0.05 * (index + axis) for axis in range(simplex_dimension)])])
    volume = abs(float(np.linalg.det(simplex[1:] - simplex[0]))) / math.factorial(simplex_dimension)
    radius = 1.0 + 0.01 * index
    alpha = 0.2 + 0.01 * index
    sphere_point = np.array([radius, 0.0, 0.0])
    sphere_target = np.array([radius * math.cos(alpha), radius * math.sin(alpha), 0.0])
    projected = np.array([radius, 0.0, 0.0])
    ambient = np.array([1.0, 2.0, 3.0])
    tangent = ambient - np.dot(sphere_point, ambient) * sphere_point / radius**2
    exponential = sphere_target
    logarithm = np.array([0.0, radius * alpha, 0.0])
    midpoint = np.array([radius * math.cos(alpha / 2.0), radius * math.sin(alpha / 2.0), 0.0])
    betti, counts, euler = topology(facets_for(index))
    print("|".join([
        str(index),
        f"{np.linalg.norm(left - right):.17e}",
        f"{math.acos(np.clip(np.dot(left, right) / (np.linalg.norm(left) * np.linalg.norm(right)), -1.0, 1.0)):.17e}",
        vector(matrix @ left + offset),
        vector(gradient_value),
        f"{divergence_value:.17e}",
        vector(curl_value),
        f"{laplacian_value:.17e}",
        str(len(hull.vertices)),
        f"{hull.volume:.17e}",
        str(affine_dimension),
        f"{volume:.17e}",
        vector(projected),
        vector(tangent),
        vector(exponential),
        vector(logarithm),
        f"{radius * alpha:.17e}",
        vector(midpoint),
        ",".join(str(value) for value in betti),
        ",".join(str(value) for value in counts),
        str(euler),
    ]))
"#;

fn python() -> Option<OsString> {
    common::oracle_python_or_explain(None, &["numpy", "scipy"])
}

fn floats(text: &str) -> Vec<f64> {
    text.split(',')
        .map(|value| value.parse::<f64>().unwrap())
        .collect()
}

fn integers(text: &str) -> Vec<usize> {
    text.split(',')
        .map(|value| value.parse::<usize>().unwrap())
        .collect()
}

fn close(kind: &str, index: usize, actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance * (1.0 + expected.abs()),
        "{kind} case {index}: actual={actual:.17e}, expected={expected:.17e}"
    );
}

fn close_vector(kind: &str, index: usize, actual: &[f64], expected: &[f64], tolerance: f64) {
    assert_eq!(actual.len(), expected.len(), "{kind} case {index}");
    for (actual, expected) in actual.iter().zip(expected) {
        close(kind, index, *actual, *expected, tolerance);
    }
}

fn polygon_area(points: &[Vec<f64>]) -> f64 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
        .map(|(left, right)| left[0] * right[1] - left[1] * right[0])
        .sum::<f64>()
        .abs()
        / 2.0
}

fn facets_for(index: usize) -> Vec<Vec<usize>> {
    match index % 4 {
        0 => vec![vec![0, 1, 2]],
        1 => {
            let count = 3 + index % 5;
            (0..count)
                .map(|vertex| vec![vertex, (vertex + 1) % count])
                .collect()
        }
        2 => vec![vec![0, 1, 2], vec![0, 1, 3], vec![0, 2, 3], vec![1, 2, 3]],
        _ => vec![vec![0, 1], vec![2, 3]],
    }
}

#[test]
fn bounded_geometry_manifolds_and_topology_match_pinned_numpy_scipy() {
    let Some(python) = python() else {
        // Unconfigured oracle: `oracle_python_or_explain` already printed the
        // cause, so skip rather than fail. A CONFIGURED-but-unusable
        // interpreter panics inside that helper and never reaches here.
        return;
    };
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "sema-geometry-oracle-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();
    let output = directory.join("output.txt");
    let error = directory.join("error.txt");
    let mut child = Command::new(python)
        .arg("-c")
        .arg(ORACLE)
        .stdout(Stdio::from(File::create(&output).unwrap()))
        .stderr(Stdio::from(File::create(&error).unwrap()))
        .spawn()
        .unwrap();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(
            started.elapsed() < TIMEOUT,
            "geometry oracle exceeded {TIMEOUT:?}"
        );
        thread::sleep(Duration::from_millis(10));
    };
    assert!(
        status.success(),
        "geometry oracle failed: {}",
        fs::read_to_string(&error).unwrap()
    );
    let oracle = fs::read_to_string(&output).unwrap();
    let mut rows = oracle.lines();
    assert_eq!(rows.next(), Some("NUMPY|2.4.6|SCIPY|1.17.1"));
    let mut outcomes = 0usize;
    for index in 0..CASES {
        let fields = rows.next().unwrap().split('|').collect::<Vec<_>>();
        assert_eq!(fields[0].parse::<usize>().unwrap(), index);
        let dimension = 2 + index % 5;
        let left = (0..dimension)
            .map(|axis| 0.25 * (index + 1) as f64 + 0.5 * (axis + 1) as f64)
            .collect::<Vec<_>>();
        let right = (0..dimension)
            .map(|axis| 0.1 * (index + 2) as f64 - 0.3 * (axis + 1) as f64)
            .collect::<Vec<_>>();
        close(
            "distance",
            index,
            distance(&left, &right).unwrap(),
            fields[1].parse().unwrap(),
            1e-12,
        );
        close(
            "angle",
            index,
            angle(&left, &right).unwrap(),
            fields[2].parse().unwrap(),
            1e-12,
        );
        outcomes += 2;
        let matrix = (0..dimension)
            .map(|row| {
                (0..dimension)
                    .map(|column| {
                        if row == column {
                            1.0 + 0.05 * (index + row + 1) as f64
                        } else {
                            0.01 * (row + column + 1) as f64
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let offset = (0..dimension)
            .map(|axis| 0.1 * (axis as f64 - 1.0))
            .collect::<Vec<_>>();
        close_vector(
            "coordinate_transform",
            index,
            &coordinate_transform(&matrix, &left, &offset).unwrap(),
            &floats(fields[3]),
            1e-12,
        );
        outcomes += dimension;
        let point = [
            1.0 + 0.03 * index as f64,
            2.0 - 0.01 * index as f64,
            3.0 + 0.02 * index as f64,
        ];
        close_vector(
            "gradient",
            index,
            &gradient(|x| Ok(x[0].powi(2) + x[1] * x[2]), &point, 1e-5).unwrap(),
            &floats(fields[4]),
            1e-8,
        );
        close(
            "divergence",
            index,
            divergence(|x| Ok(vec![-x[1], x[0], x[2]]), &point, 1e-5).unwrap(),
            fields[5].parse().unwrap(),
            1e-8,
        );
        close_vector(
            "curl",
            index,
            &curl(|x| Ok(vec![-x[1], x[0], x[2]]), &point, 1e-5).unwrap(),
            &floats(fields[6]),
            1e-8,
        );
        close(
            "laplacian",
            index,
            laplacian(|x| Ok(x[0].powi(2) + x[1] * x[2]), &point, 1e-4).unwrap(),
            fields[7].parse().unwrap(),
            1e-6,
        );
        outcomes += 8;
        let hull_points = (0..8)
            .map(|point| {
                let angle = 2.0 * std::f64::consts::PI * point as f64 / 8.0;
                vec![angle.cos(), angle.sin()]
            })
            .chain([vec![0.0, 0.0], vec![0.1, -0.1]])
            .collect::<Vec<_>>();
        let hull = convex_hull_2d(&hull_points).unwrap();
        assert_eq!(hull.len(), fields[8].parse::<usize>().unwrap());
        close(
            "convex_hull_area",
            index,
            polygon_area(&hull),
            fields[9].parse().unwrap(),
            1e-12,
        );
        let affine = affine_hull(&[
            vec![1.0, 2.0, 3.0],
            vec![2.0, 2.0, 3.0],
            vec![1.0, 4.0, 3.0],
            vec![2.0, 4.0, 3.0],
        ])
        .unwrap();
        assert_eq!(affine.len() - 1, fields[10].parse::<usize>().unwrap());
        let simplex_dimension = 2 + index % 4;
        let mut simplex = vec![vec![0.0; simplex_dimension]];
        for axis in 0..simplex_dimension {
            let mut vertex = vec![0.0; simplex_dimension];
            vertex[axis] = 1.0 + 0.05 * (index + axis) as f64;
            simplex.push(vertex);
        }
        close(
            "volume",
            index,
            simplex_volume(&simplex).unwrap(),
            fields[11].parse().unwrap(),
            1e-12,
        );
        outcomes += 4;
        let radius = 1.0 + 0.01 * index as f64;
        let alpha = 0.2 + 0.01 * index as f64;
        let sphere_point = [radius, 0.0, 0.0];
        let sphere_target = [radius * alpha.cos(), radius * alpha.sin(), 0.0];
        close_vector(
            "sphere_project",
            index,
            &sphere_project(&[2.0, 0.0, 0.0], radius).unwrap(),
            &floats(fields[12]),
            1e-12,
        );
        close_vector(
            "sphere_tangent",
            index,
            &sphere_tangent(&sphere_point, &[1.0, 2.0, 3.0], radius).unwrap(),
            &floats(fields[13]),
            1e-12,
        );
        let tangent = [0.0, radius * alpha, 0.0];
        close_vector(
            "sphere_exp",
            index,
            &sphere_exp(&sphere_point, &tangent, radius).unwrap(),
            &floats(fields[14]),
            1e-12,
        );
        close_vector(
            "sphere_log",
            index,
            &sphere_log(&sphere_point, &sphere_target, radius).unwrap(),
            &floats(fields[15]),
            1e-12,
        );
        close(
            "sphere_distance",
            index,
            sphere_distance(&sphere_point, &sphere_target, radius).unwrap(),
            fields[16].parse().unwrap(),
            1e-12,
        );
        let geodesic = sphere_geodesic(&sphere_point, &sphere_target, radius, 4).unwrap();
        close_vector("geodesic", index, &geodesic[2], &floats(fields[17]), 1e-12);
        outcomes += 16;
        let facets = facets_for(index);
        assert_eq!(betti_numbers(&facets).unwrap(), integers(fields[18]));
        let summary = simplicial_topology(&facets).unwrap();
        assert_eq!(summary.simplex_counts, integers(fields[19]));
        assert_eq!(
            euler_characteristic(&facets).unwrap(),
            fields[20].parse::<i64>().unwrap()
        );
        outcomes += summary.betti_numbers.len() + summary.simplex_counts.len() + 1;
    }
    assert!(rows.next().is_none());
    fs::remove_dir_all(&directory).unwrap();
    println!(
        "GEOMETRY-TOPOLOGY-EVIDENCE numpy=2.4.6 scipy=1.17.1 cases={} outcomes={outcomes} divergences=0 wall_ms={}",
        CASES,
        started.elapsed().as_millis()
    );
}
