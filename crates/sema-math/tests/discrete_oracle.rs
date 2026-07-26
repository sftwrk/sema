use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use num_bigint::BigInt;
use sema_math::{
    bipartite_matching, combinations, connected_components, finite_difference, graph_laplacian,
    greedy_coloring, integer_partitions, linear_recurrence, max_flow, mobius_inversion, orbit,
    permutations, shortest_path, stirling_number,
};

mod common;

const CASES: usize = 32;
const TIMEOUT: Duration = Duration::from_secs(60);
const ORACLE: &str = r#"
import itertools
import numpy as np
import scipy
from scipy.sparse import csr_matrix
from scipy.sparse.csgraph import connected_components, dijkstra, laplacian, maximum_bipartite_matching, maximum_flow

assert np.__version__ == "2.4.6", np.__version__
assert scipy.__version__ == "1.17.1", scipy.__version__
print("NUMPY|2.4.6|SCIPY|1.17.1")

def flat(values):
    return ",".join(str(int(value)) for value in values)

def nested(rows):
    return ";".join(flat(row) for row in rows)

def emit(kind, case, value):
    print(f"{kind}|{case}|{value}")

for case in range(4):
    values = np.array([index ** 3 + case * index for index in range(6)], dtype=object)
    emit("fd", case, flat(np.diff(values, n=2)))

for case in range(4):
    coefficients = [1, case + 1]
    values = [0, 1]
    while len(values) < 9:
        values.append(sum(coefficients[offset] * values[-1 - offset] for offset in range(2)))
    emit("rec", case, flat(values))

for case in range(2):
    values = list(range(1, 4 + case))
    emit("comb", case, nested(itertools.combinations(values, 2)))
    emit("perm", case, nested(itertools.permutations(values, 2)))

for case, value in enumerate((5, 6)):
    rows = []
    def visit(remaining, maximum, current):
        if not remaining:
            rows.append(tuple(current))
            return
        for part in range(min(remaining, maximum), 0, -1):
            visit(remaining - part, part, current + [part])
    visit(value, value, [])
    emit("part", case, nested(rows))

for case, kind in enumerate((1, 2)):
    n, k = 7, 3
    row = [0] * (k + 1)
    row[0] = 1
    for index in range(1, n + 1):
        for subset_count in range(min(index, k), 0, -1):
            multiplier = index - 1 if kind == 1 else subset_count
            row[subset_count] = row[subset_count - 1] + multiplier * row[subset_count]
        row[0] = 0
    emit("stir", case, row[k])

for case in range(2):
    original = [case + index + 1 for index in range(8)]
    summed = [sum(original[divisor - 1] for divisor in range(1, index + 1) if index % divisor == 0) for index in range(1, 9)]
    emit("mob", case, flat(original))
    assert summed

shortest_graphs = [
    [[0, 1, 4, 0], [0, 0, 2, 6], [0, 0, 0, 1], [0, 0, 0, 0]],
    [[0, 3, 1, 0], [0, 0, 0, 2], [0, 1, 0, 7], [0, 0, 0, 0]],
]
for case, graph in enumerate(shortest_graphs):
    distance = dijkstra(csr_matrix(np.asarray(graph, dtype=float)), directed=True, indices=0)[-1]
    emit("short", case, f"{distance:.17e}")

component_graphs = [
    [[0, 1, 0, 0], [1, 0, 0, 0], [0, 0, 0, 1], [0, 0, 1, 0]],
    [[0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 0], [0, 0, 0, 0]],
]
for case, graph in enumerate(component_graphs):
    count, labels = connected_components(csr_matrix(np.asarray(graph)), directed=False)
    groups = [[index for index, label in enumerate(labels) if label == group] for group in range(count)]
    emit("components", case, nested(groups))

flow_graphs = [
    [[0, 3, 2, 0], [0, 0, 1, 2], [0, 0, 0, 3], [0, 0, 0, 0]],
    [[0, 4, 3, 0], [0, 0, 1, 3], [0, 0, 0, 2], [0, 0, 0, 0]],
]
for case, graph in enumerate(flow_graphs):
    emit("flow", case, maximum_flow(csr_matrix(np.asarray(graph, dtype=np.int64)), 0, 3).flow_value)

matching_graphs = [
    [[1, 1, 0], [0, 1, 1], [0, 0, 1]],
    [[1, 0, 0, 0], [1, 1, 0, 0], [0, 1, 1, 0], [0, 0, 1, 1]],
]
for case, graph in enumerate(matching_graphs):
    columns = maximum_bipartite_matching(csr_matrix(np.asarray(graph)), perm_type="column")
    emit("matching", case, nested((row, int(column)) for row, column in enumerate(columns) if column >= 0))

color_graphs = [
    [[0, 1, 1], [1, 0, 1], [1, 1, 0]],
    [[0, 1, 0, 1], [1, 0, 1, 0], [0, 1, 0, 1], [1, 0, 1, 0]],
]
for case, graph in enumerate(color_graphs):
    colors = []
    for vertex, row in enumerate(graph):
        used = {colors[neighbor] for neighbor in range(vertex) if row[neighbor]}
        color = 0
        while color in used:
            color += 1
        colors.append(color)
    emit("color", case, flat(colors))

for case, graph in enumerate(color_graphs):
    matrix = laplacian(csr_matrix(np.asarray(graph, dtype=float))).toarray()
    emit("laplacian", case, ";".join(",".join(f"{value:.17e}" for value in row) for row in matrix))

for case in range(2):
    multiplier = 0.25 * (case + 1)
    value = 0.0
    for _ in range(6):
        value = multiplier * value + 1.0
    emit("orbit", case, f"{value:.17e}")
"#;

fn python() -> Option<OsString> {
    common::oracle_python_or_explain(None, &["numpy", "scipy"])
}

fn ints(values: impl IntoIterator<Item = i64>) -> Vec<BigInt> {
    values.into_iter().map(BigInt::from).collect()
}

fn encode_ints(values: &[BigInt]) -> String {
    values
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn encode_nested_ints(values: &[Vec<BigInt>]) -> String {
    values
        .iter()
        .map(|row| encode_ints(row))
        .collect::<Vec<_>>()
        .join(";")
}

fn encode_nested_usize(values: &[Vec<usize>]) -> String {
    values
        .iter()
        .map(|row| {
            row.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn matrices(case: usize) -> (Vec<Vec<f64>>, Vec<Vec<f64>>, Vec<Vec<f64>>, Vec<Vec<f64>>) {
    let shortest = if case == 0 {
        vec![
            vec![0.0, 1.0, 4.0, 0.0],
            vec![0.0, 0.0, 2.0, 6.0],
            vec![0.0, 0.0, 0.0, 1.0],
            vec![0.0, 0.0, 0.0, 0.0],
        ]
    } else {
        vec![
            vec![0.0, 3.0, 1.0, 0.0],
            vec![0.0, 0.0, 0.0, 2.0],
            vec![0.0, 1.0, 0.0, 7.0],
            vec![0.0, 0.0, 0.0, 0.0],
        ]
    };
    let components = if case == 0 {
        vec![
            vec![0.0, 1.0, 0.0, 0.0],
            vec![1.0, 0.0, 0.0, 0.0],
            vec![0.0, 0.0, 0.0, 1.0],
            vec![0.0, 0.0, 1.0, 0.0],
        ]
    } else {
        vec![
            vec![0.0, 1.0, 0.0, 0.0],
            vec![0.0, 0.0, 1.0, 0.0],
            vec![0.0, 0.0, 0.0, 0.0],
            vec![0.0, 0.0, 0.0, 0.0],
        ]
    };
    let flow = if case == 0 {
        vec![
            vec![0.0, 3.0, 2.0, 0.0],
            vec![0.0, 0.0, 1.0, 2.0],
            vec![0.0, 0.0, 0.0, 3.0],
            vec![0.0, 0.0, 0.0, 0.0],
        ]
    } else {
        vec![
            vec![0.0, 4.0, 3.0, 0.0],
            vec![0.0, 0.0, 1.0, 3.0],
            vec![0.0, 0.0, 0.0, 2.0],
            vec![0.0, 0.0, 0.0, 0.0],
        ]
    };
    let coloring = if case == 0 {
        vec![
            vec![0.0, 1.0, 1.0],
            vec![1.0, 0.0, 1.0],
            vec![1.0, 1.0, 0.0],
        ]
    } else {
        vec![
            vec![0.0, 1.0, 0.0, 1.0],
            vec![1.0, 0.0, 1.0, 0.0],
            vec![0.0, 1.0, 0.0, 1.0],
            vec![1.0, 0.0, 1.0, 0.0],
        ]
    };
    (shortest, components, flow, coloring)
}

fn matching_matrix(case: usize) -> Vec<Vec<f64>> {
    if case == 0 {
        vec![
            vec![1.0, 1.0, 0.0],
            vec![0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0],
        ]
    } else {
        vec![
            vec![1.0, 0.0, 0.0, 0.0],
            vec![1.0, 1.0, 0.0, 0.0],
            vec![0.0, 1.0, 1.0, 0.0],
            vec![0.0, 0.0, 1.0, 1.0],
        ]
    }
}

#[test]
fn bounded_discrete_algorithms_match_pinned_numpy_scipy() {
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
        "sema-discrete-oracle-{}-{unique}",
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
            "discrete oracle exceeded {TIMEOUT:?}"
        );
        thread::sleep(Duration::from_millis(10));
    };
    assert!(
        status.success(),
        "discrete oracle failed: {}",
        fs::read_to_string(&error).unwrap()
    );
    let oracle = fs::read_to_string(&output).unwrap();
    let mut rows = oracle.lines();
    assert_eq!(rows.next(), Some("NUMPY|2.4.6|SCIPY|1.17.1"));
    let mut outcomes = 0usize;
    for row in rows {
        let fields = row.split('|').collect::<Vec<_>>();
        let kind = fields[0];
        let case = fields[1].parse::<usize>().unwrap();
        let expected = fields[2];
        match kind {
            "fd" => {
                let values = ints((0_i64..6).map(|index| index.pow(3) + case as i64 * index));
                assert_eq!(
                    encode_ints(&finite_difference(&values, 2).unwrap()),
                    expected
                );
            }
            "rec" => {
                assert_eq!(
                    encode_ints(
                        &linear_recurrence(&ints([0, 1]), &ints([1, case as i64 + 1]), 9,).unwrap()
                    ),
                    expected
                );
            }
            "comb" => {
                let values = ints(1..4 + case as i64);
                assert_eq!(
                    encode_nested_ints(&combinations(&values, 2).unwrap()),
                    expected
                );
            }
            "perm" => {
                let values = ints(1..4 + case as i64);
                assert_eq!(
                    encode_nested_ints(&permutations(&values, 2).unwrap()),
                    expected
                );
            }
            "part" => {
                assert_eq!(
                    encode_nested_usize(&integer_partitions(5 + case).unwrap()),
                    expected
                );
            }
            "stir" => {
                assert_eq!(
                    stirling_number(7, 3, case + 1).unwrap().to_string(),
                    expected
                );
            }
            "mob" => {
                let original = ints((0..8).map(|index| case as i64 + index + 1));
                let summed = ints((1..=8).map(|index| {
                    (1..=index)
                        .filter(|divisor| index % divisor == 0)
                        .map(|divisor| case as i64 + divisor as i64)
                        .sum()
                }));
                assert_eq!(mobius_inversion(&summed).unwrap(), original);
                assert_eq!(encode_ints(&original), expected);
            }
            "short" => {
                let (shortest, _, _, _) = matrices(case);
                let actual = shortest_path(&shortest, 0, 3).unwrap().distance;
                let expected = expected.parse::<f64>().unwrap();
                assert!((actual - expected).abs() <= 1e-12);
            }
            "components" => {
                let (_, components, _, _) = matrices(case);
                assert_eq!(
                    encode_nested_usize(&connected_components(&components).unwrap()),
                    expected
                );
            }
            "flow" => {
                let (_, _, flow, _) = matrices(case);
                assert_eq!(max_flow(&flow, 0, 3).unwrap().to_string(), expected);
            }
            "matching" => {
                assert_eq!(
                    encode_nested_usize(&bipartite_matching(&matching_matrix(case)).unwrap()),
                    expected
                );
            }
            "color" => {
                let (_, _, _, coloring) = matrices(case);
                let actual = greedy_coloring(&coloring).unwrap();
                assert_eq!(
                    actual
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(","),
                    expected
                );
            }
            "laplacian" => {
                let (_, _, _, coloring) = matrices(case);
                let actual = graph_laplacian(&coloring).unwrap();
                let expected = expected
                    .split(';')
                    .map(|row| {
                        row.split(',')
                            .map(|value| value.parse::<f64>().unwrap())
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>();
                assert_eq!(actual.len(), expected.len());
                for (actual, expected) in actual.iter().flatten().zip(expected.iter().flatten()) {
                    assert!((actual - expected).abs() <= 1e-12);
                }
            }
            "orbit" => {
                let multiplier = 0.25 * (case + 1) as f64;
                let actual = orbit(|state| Ok(vec![multiplier * state[0] + 1.0]), &[0.0], 6)
                    .unwrap()
                    .last()
                    .unwrap()[0];
                let expected = expected.parse::<f64>().unwrap();
                assert!((actual - expected).abs() <= 1e-12);
            }
            _ => panic!("unexpected oracle row {kind}"),
        }
        outcomes += 1;
    }
    assert_eq!(outcomes, CASES);
    assert!(fs::read_to_string(&error).unwrap().is_empty());
    fs::remove_dir_all(&directory).unwrap();
    println!(
        "DISCRETE-EVIDENCE numpy=2.4.6 scipy=1.17.1 cases={CASES} outcomes={outcomes} divergences=0 wall_ms={}",
        started.elapsed().as_millis()
    );
}
