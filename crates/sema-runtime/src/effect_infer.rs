//! Effect-row inference (§3.6): what an omitted `!{...}` row actually is.
//!
//! Before this pass an omitted row bought nothing statically — [`crate::typecheck`]
//! returned early when a function declared no row, so the only way to be checked
//! was to be annotated. That is why `assure silver`/`gold` had to demand a row on
//! every callable and why most of them ended up carrying the contentless `!{}`.
//!
//! This module derives the row instead. It builds the call graph over every user
//! callable, seeds each node from the demands [`crate::typecheck`] itself resolves
//! (never a second effect table — see [`crate::effect_demand`]), and solves
//!
//! ```text
//! row(f) = own primitive demand  ∪  ⋃ row(g) for every callee g
//! ```
//!
//! to a least fixed point over the graph's strongly-connected components, so
//! direct and mutual recursion terminate.
//!
//! # Three-valued, because silence is not purity
//!
//! [`InferredRow::Unknown`] is the load-bearing half. A callee the checker cannot
//! resolve — dynamic dispatch, a call through a function-typed value, a foreign
//! `ported def`, a namespace that binds its resource downstream — contributes an
//! undetermined demand, and an undetermined demand makes the whole row
//! undetermined. `Unknown` propagates to every caller along the graph edges.
//! Governance then requires a human-written row exactly there: what cannot be
//! proven degrades to *annotation required*, never to *pure*.
//!
//! # A declared row terminates propagation, on purpose
//!
//! Edges only ever point at callables that declared no row. A callee that wrote
//! `!{...}` contributes exactly that row, even when its own body contains an
//! unanalysable call, because the row is an enforced ceiling and not a guess:
//! [`crate::calls::Interp::check_callee_effects`] rejects any callee whose row the
//! caller does not grant, and the per-operation gate rejects any effect outside
//! the frame's row. Declaring a row is therefore the documented way to resolve an
//! `Unknown` — which is what makes the governance rule "declare it when inference
//! cannot prove it" satisfiable at all. The body of a declared callable is still
//! inferred: that is how `declared ⊇ inferred` gets checked.

use std::collections::{BTreeMap, BTreeSet};

use sema_core::span::Span;

use crate::effect_demand::{EffectDemand, UnknownReason};

/// A callable's effect row as inference resolved it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InferredRow {
    /// Proven: exactly these canonical row entries. Empty is *provable purity*,
    /// the property the explicit `!{}` was standing in for.
    Row(BTreeSet<String>),
    /// Undetermined, with the reason and the span that produced it. Never
    /// purity — see the module docs and [`crate::effect_demand`].
    Unknown(UnknownReason, Span),
}

impl InferredRow {
    /// The proven row, or `None` when inference could not determine one.
    pub(crate) fn proven(&self) -> Option<&BTreeSet<String>> {
        match self {
            Self::Row(row) => Some(row),
            Self::Unknown(..) => None,
        }
    }

    /// Whether inference proved this callable needs no capability at all.
    pub(crate) fn is_provably_pure(&self) -> bool {
        matches!(self, Self::Row(row) if row.is_empty())
    }

    /// Why the row could not be determined, if it could not.
    pub(crate) fn unknown_reason(&self) -> Option<UnknownReason> {
        match self {
            Self::Row(_) => None,
            Self::Unknown(reason, _) => Some(*reason),
        }
    }
}

/// One callable in the call graph.
struct Node {
    /// Demand from callees that are not user callables (builtins, native
    /// registry rows, namespaced operations) plus the declared rows of callees
    /// that wrote one.
    own: BTreeSet<String>,
    /// The first undetermined demand found in this body, if any.
    unknown: Option<(UnknownReason, Span)>,
    /// Callees that declared no row: the edges the fixed point follows.
    edges: BTreeSet<usize>,
}

/// How a callee name resolves to a graph node. Names are the checker's own
/// keys, which are flat across modules (`crate::typecheck`'s registry keeps one
/// entry per name), so a name declared twice cannot be resolved and is treated
/// as undetermined rather than silently attributed to one of them.
enum Resolution {
    One(usize),
    Ambiguous,
}

/// The call graph under construction. [`crate::typecheck`] creates one, walks
/// every body with a recorder installed, feeds each resolved demand to
/// [`Graph::record`], and calls [`Graph::solve`].
pub(crate) struct Graph {
    nodes: Vec<Node>,
    by_name: BTreeMap<String, Resolution>,
}

impl Graph {
    pub(crate) fn new() -> Self {
        Self {
            nodes: Vec::new(),
            by_name: BTreeMap::new(),
        }
    }

    /// Add a callable, returning the node id the recorder attributes demands
    /// to. A callable that declared a row is a node like any other: its body is
    /// still inferred, which is how `declared ⊇ inferred` gets checked. Nothing
    /// ever points *at* it, because a declared row answers `Requires` and only
    /// an omitted one becomes an edge.
    pub(crate) fn add(&mut self) -> usize {
        self.nodes.push(Node {
            own: BTreeSet::new(),
            unknown: None,
            edges: BTreeSet::new(),
        });
        self.nodes.len() - 1
    }

    /// Make `node` addressable as the callee `name`. A second binding for the
    /// same name makes it ambiguous, which resolves to `Unknown` at call sites.
    pub(crate) fn bind(&mut self, name: String, node: usize) {
        match self.by_name.entry(name) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(Resolution::One(node));
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                slot.insert(Resolution::Ambiguous);
            }
        }
    }

    /// Mark a callable whose body cannot be analysed at all — a `ported def`, a
    /// signature-only interface member, or a `simulate`/`by <model>` body. Its
    /// row is whatever it declared; with no declaration it is undetermined.
    pub(crate) fn seal(&mut self, node: usize, reason: UnknownReason, span: Span) {
        self.nodes[node].unknown.get_or_insert((reason, span));
    }

    /// Record one call the checker resolved inside `node`'s body.
    ///
    /// [`UnknownReason::InferredRow`] is precisely "the callee's row is the one
    /// being inferred", so it becomes a graph edge when the callee resolves to a
    /// node and stays undetermined when it does not.
    pub(crate) fn record_resolved(
        &mut self,
        node: usize,
        callee: &str,
        demand: &EffectDemand,
        span: Span,
        target: Option<usize>,
    ) {
        if let (Some(target), EffectDemand::Unknown(UnknownReason::InferredRow)) = (target, demand)
        {
            self.nodes[node].edges.insert(target);
        } else {
            self.record(node, callee, demand, span);
        }
    }

    pub(crate) fn record(&mut self, node: usize, callee: &str, demand: &EffectDemand, span: Span) {
        match demand {
            EffectDemand::None => {}
            EffectDemand::Requires(effects) => {
                let own = &mut self.nodes[node].own;
                own.extend(effects.iter().map(|effect| effect.canonical().to_string()));
            }
            EffectDemand::Unknown(UnknownReason::InferredRow) => match self.by_name.get(callee) {
                Some(Resolution::One(target)) => {
                    let target = *target;
                    self.nodes[node].edges.insert(target);
                }
                Some(Resolution::Ambiguous) | None => {
                    self.seal(node, UnknownReason::DynamicDispatch, span)
                }
            },
            EffectDemand::Unknown(reason) => self.seal(node, *reason, span),
        }
    }

    /// Solve every node's row.
    ///
    /// Components come out of [`strongly_connected`] in reverse topological
    /// order, so every callee outside the component is already solved when the
    /// component is processed. Inside a component each member reaches every
    /// other, so all members share one row and the least fixed point is a single
    /// union — no iteration needed, and recursion of any shape terminates.
    pub(crate) fn solve(&self) -> Vec<InferredRow> {
        let (components, component_of) = strongly_connected(&self.nodes);
        let mut rows: Vec<Option<InferredRow>> = vec![None; self.nodes.len()];
        for (index, members) in components.iter().enumerate() {
            let mut row = BTreeSet::new();
            let mut unknown = None;
            for &member in members {
                let node = &self.nodes[member];
                unknown = unknown.or(node.unknown);
                row.extend(node.own.iter().cloned());
                for &callee in &node.edges {
                    if component_of[callee] == index {
                        continue; // same fixed point; contributes nothing new
                    }
                    match rows[callee].as_ref().expect("callee solved first") {
                        InferredRow::Row(callee) => row.extend(callee.iter().cloned()),
                        InferredRow::Unknown(reason, span) => {
                            unknown = unknown.or(Some((*reason, *span)))
                        }
                    }
                }
            }
            let solved = match unknown {
                Some((reason, span)) => InferredRow::Unknown(reason, span),
                None => InferredRow::Row(row),
            };
            for &member in members {
                rows[member] = Some(solved.clone());
            }
        }
        rows.into_iter()
            .map(|row| row.expect("every node belongs to a component"))
            .collect()
    }

    /// Every callee name that resolves to exactly one node. A name two modules
    /// both declare is skipped, so no module's row is ever attributed to
    /// another module's definition of the same name.
    pub(crate) fn unambiguous(&self) -> impl Iterator<Item = (&str, usize)> {
        self.by_name
            .iter()
            .filter_map(|(name, resolution)| match resolution {
                Resolution::One(node) => Some((name.as_str(), *node)),
                Resolution::Ambiguous => None,
            })
    }
}

/// Tarjan's strongly-connected components, iterative so a deep call chain
/// cannot overflow the stack. Returns the components in reverse topological
/// order plus each node's component index.
fn strongly_connected(nodes: &[Node]) -> (Vec<Vec<usize>>, Vec<usize>) {
    const UNVISITED: u32 = u32::MAX;
    // Indexed edge lists: the frame resumes at "edges already followed", which
    // a `BTreeSet` could only answer by re-walking it.
    let edges = nodes
        .iter()
        .map(|node| node.edges.iter().copied().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let mut index = vec![UNVISITED; nodes.len()];
    let mut low = vec![0u32; nodes.len()];
    let mut on_stack = vec![false; nodes.len()];
    let mut stack: Vec<usize> = Vec::new();
    let mut components: Vec<Vec<usize>> = Vec::new();
    let mut component_of = vec![usize::MAX; nodes.len()];
    let mut next = 0u32;
    // (node, edges already followed) — the explicit recursion frame.
    let mut work: Vec<(usize, usize)> = Vec::new();

    for root in 0..nodes.len() {
        if index[root] != UNVISITED {
            continue;
        }
        work.push((root, 0));
        while let Some((node, edge)) = work.pop() {
            if edge == 0 {
                index[node] = next;
                low[node] = next;
                next += 1;
                stack.push(node);
                on_stack[node] = true;
            }
            match edges[node].get(edge) {
                Some(&callee) => {
                    work.push((node, edge + 1));
                    if index[callee] == UNVISITED {
                        work.push((callee, 0));
                    } else if on_stack[callee] {
                        low[node] = low[node].min(index[callee]);
                    }
                }
                None => {
                    if let Some(&(parent, _)) = work.last() {
                        low[parent] = low[parent].min(low[node]);
                    }
                    if low[node] == index[node] {
                        let mut members = Vec::new();
                        while let Some(member) = stack.pop() {
                            on_stack[member] = false;
                            component_of[member] = components.len();
                            members.push(member);
                            if member == node {
                                break;
                            }
                        }
                        components.push(members);
                    }
                }
            }
        }
    }
    (components, component_of)
}

/// Inferred rows for every callable that was analysed, addressed two ways: by
/// the module's position in the analysed slice plus the callable's definition
/// span (governance reports against a definition), and by the callee name the
/// checker resolves calls to (the registry is patched by name). Definition
/// spans are per-module byte offsets, which is why the first form needs both
/// halves.
#[derive(Default)]
pub struct EffectSummary {
    modules: Vec<BTreeMap<u32, InferredRow>>,
    named: BTreeMap<String, InferredRow>,
}

impl EffectSummary {
    pub(crate) fn new(
        modules: Vec<BTreeMap<u32, InferredRow>>,
        named: BTreeMap<String, InferredRow>,
    ) -> Self {
        Self { modules, named }
    }

    /// The inferred row for the callable defined at `span` in module `module`.
    pub(crate) fn row(&self, module: usize, span: Span) -> Option<&InferredRow> {
        self.modules.get(module)?.get(&span.start)
    }

    /// The proven rows of one module, keyed by definition-span start.
    /// Undetermined rows are absent: there is no set to enforce for them.
    pub(crate) fn proven(&self, module: usize) -> BTreeMap<u32, BTreeSet<String>> {
        let Some(rows) = self.modules.get(module) else {
            return BTreeMap::new();
        };
        rows.iter()
            .filter_map(|(span, row)| Some((*span, row.proven()?.clone())))
            .collect()
    }

    /// Every callable's row keyed by the name calls resolve to.
    pub(crate) fn named(&self) -> impl Iterator<Item = (&str, &InferredRow)> {
        self.named.iter().map(|(name, row)| (name.as_str(), row))
    }
}

/// Why this callable still owes a human-written `!{...}` row at
/// `assure silver`/`gold`, or `None` when inference already proves everything
/// the annotation would have said.
///
/// §3.6 makes an omitted row *inferred*, so demanding one everywhere demands a
/// token that says nothing — which is how most of the corpus ended up carrying
/// `!{}`. A row is required only where the omission hides something: a real
/// capability boundary, a contract other modules import, or a row that could
/// not be proven. Everything else — a module-private callable inference proves
/// pure — needs no annotation.
///
/// Shared by `crate::check` (the `sema check` diagnostic) and `crate::assure`
/// (the `sema assure --grade` gate). Sharing this decision is only half of what
/// keeps the two in step — it settles what a given [`InferredRow`] means, not
/// which row a callable gets. The other half is that every [`EffectSummary`]
/// reaching it comes out of one `crate::typecheck` pipeline, which resolves
/// omitted `-> T`s before solving rows: `check_and_infer` for `check_project`,
/// and its own front half `infer_effects` for `check_file` and the assure gate.
/// When the gate ran a second, cheaper ordering the two disagreed despite
/// sharing this function.
pub(crate) fn required_row_reason(inferred: Option<&InferredRow>, public: bool) -> Option<String> {
    match inferred {
        Some(InferredRow::Row(row)) if !row.is_empty() => Some(format!(
            "inference derives `!{{{}}}` and a capability boundary belongs at the signature",
            row.iter().cloned().collect::<Vec<_>>().join(", ")
        )),
        Some(InferredRow::Row(_)) if public => Some(
            "it is part of this module's public surface, whose contract cannot be re-derived from a body other modules never read (use `!{}` for pure)"
                .to_string(),
        ),
        Some(InferredRow::Row(_)) => None,
        Some(undetermined) => Some(format!(
            "inference cannot determine one ({})",
            describe(undetermined.unknown_reason()?)
        )),
        // Never analysed at all, which has the same standing as undetermined.
        None => Some("inference did not reach it".to_string()),
    }
}

/// Why a row could not be determined, in the wording a diagnostic uses.
pub(crate) fn describe(reason: UnknownReason) -> &'static str {
    match reason {
        UnknownReason::InferredRow => "a callee's own row is still unresolved",
        UnknownReason::HigherOrderValue => "it calls through a function-typed value",
        UnknownReason::ForeignBoundary => "it crosses a foreign boundary",
        UnknownReason::DynamicDispatch => "a callee could not be resolved statically",
        UnknownReason::DeferredResourceGate => {
            "it uses a namespace whose authority is bound at run time"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_SPAN: Span = Span { start: 0, end: 0 };

    fn effects(names: &[&str]) -> EffectDemand {
        EffectDemand::Requires(
            names
                .iter()
                .map(|name| crate::effect_demand::EffectInstance::from_row_entry(name))
                .collect(),
        )
    }

    fn row(inferred: &InferredRow) -> Vec<&str> {
        inferred
            .proven()
            .expect("proven row")
            .iter()
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn transitive_demand_reaches_every_caller() {
        let mut graph = Graph::new();
        let a = graph.add();
        let b = graph.add();
        graph.bind("b".into(), b);
        graph.record(
            a,
            "b",
            &EffectDemand::Unknown(UnknownReason::InferredRow),
            NO_SPAN,
        );
        graph.record(b, "fs.read", &effects(&["fs.read"]), NO_SPAN);
        let rows = graph.solve();
        assert_eq!(row(&rows[a]), ["fs.read"]);
        assert_eq!(row(&rows[b]), ["fs.read"]);
    }

    #[test]
    fn mutual_recursion_reaches_one_fixed_point() {
        let mut graph = Graph::new();
        let a = graph.add();
        let b = graph.add();
        let c = graph.add();
        graph.bind("a".into(), a);
        graph.bind("b".into(), b);
        graph.bind("c".into(), c);
        let edge = EffectDemand::Unknown(UnknownReason::InferredRow);
        graph.record(a, "b", &edge, NO_SPAN);
        graph.record(b, "a", &edge, NO_SPAN);
        graph.record(a, "a", &edge, NO_SPAN); // direct recursion too
        graph.record(b, "c", &edge, NO_SPAN);
        graph.record(a, "net.connect", &effects(&["net.connect"]), NO_SPAN);
        graph.record(c, "fs.write", &effects(&["fs.write"]), NO_SPAN);
        let rows = graph.solve();
        assert_eq!(row(&rows[a]), ["fs.write", "net.connect"]);
        assert_eq!(row(&rows[b]), ["fs.write", "net.connect"]);
        assert_eq!(row(&rows[c]), ["fs.write"]);
    }

    #[test]
    fn unknown_propagates_to_every_caller() {
        let mut graph = Graph::new();
        let a = graph.add();
        let b = graph.add();
        graph.bind("b".into(), b);
        graph.record(
            a,
            "b",
            &EffectDemand::Unknown(UnknownReason::InferredRow),
            NO_SPAN,
        );
        graph.record(
            b,
            "callback",
            &EffectDemand::Unknown(UnknownReason::HigherOrderValue),
            NO_SPAN,
        );
        let rows = graph.solve();
        assert_eq!(
            rows[b].unknown_reason(),
            Some(UnknownReason::HigherOrderValue)
        );
        assert_eq!(
            rows[a].unknown_reason(),
            Some(UnknownReason::HigherOrderValue)
        );
    }

    #[test]
    fn unknown_inside_a_cycle_taints_the_whole_component() {
        let mut graph = Graph::new();
        let a = graph.add();
        let b = graph.add();
        graph.bind("a".into(), a);
        graph.bind("b".into(), b);
        let edge = EffectDemand::Unknown(UnknownReason::InferredRow);
        graph.record(a, "b", &edge, NO_SPAN);
        graph.record(b, "a", &edge, NO_SPAN);
        graph.seal(b, UnknownReason::ForeignBoundary, NO_SPAN);
        let rows = graph.solve();
        assert_eq!(
            rows[a].unknown_reason(),
            Some(UnknownReason::ForeignBoundary)
        );
        assert_eq!(
            rows[b].unknown_reason(),
            Some(UnknownReason::ForeignBoundary)
        );
    }

    #[test]
    fn a_declared_callee_contributes_its_row_not_an_edge() {
        let mut graph = Graph::new();
        let a = graph.add();
        // A callee that declared `!{fs.read}` never reaches `record` as an
        // edge: `required_effects` already answered `Requires`.
        graph.record(a, "reader", &effects(&["fs.read"]), NO_SPAN);
        assert_eq!(row(&graph.solve()[a]), ["fs.read"]);
    }

    #[test]
    fn an_unresolvable_callee_name_is_never_read_as_purity() {
        let mut graph = Graph::new();
        let a = graph.add();
        graph.record(
            a,
            "nowhere",
            &EffectDemand::Unknown(UnknownReason::InferredRow),
            NO_SPAN,
        );
        assert_eq!(
            graph.solve()[a].unknown_reason(),
            Some(UnknownReason::DynamicDispatch)
        );
    }

    #[test]
    fn an_ambiguous_callee_name_is_undetermined() {
        let mut graph = Graph::new();
        let a = graph.add();
        let first = graph.add();
        let second = graph.add();
        graph.bind("dup".into(), first);
        graph.bind("dup".into(), second);
        graph.record(
            a,
            "dup",
            &EffectDemand::Unknown(UnknownReason::InferredRow),
            NO_SPAN,
        );
        assert_eq!(
            graph.solve()[a].unknown_reason(),
            Some(UnknownReason::DynamicDispatch)
        );
    }

    #[test]
    fn a_leaf_with_no_calls_is_provably_pure() {
        let mut graph = Graph::new();
        let a = graph.add();
        assert!(graph.solve()[a].is_provably_pure());
    }

    #[test]
    fn deep_chains_do_not_overflow_the_stack() {
        const DEPTH: usize = 20_000;
        let mut graph = Graph::new();
        let nodes = (0..DEPTH).map(|_| graph.add()).collect::<Vec<_>>();
        for (index, &node) in nodes.iter().enumerate() {
            graph.bind(format!("f{index}"), node);
        }
        for index in 0..DEPTH - 1 {
            graph.record(
                nodes[index],
                &format!("f{}", index + 1),
                &EffectDemand::Unknown(UnknownReason::InferredRow),
                NO_SPAN,
            );
        }
        graph.record(nodes[DEPTH - 1], "fs.read", &effects(&["fs.read"]), NO_SPAN);
        let rows = graph.solve();
        assert_eq!(row(&rows[nodes[0]]), ["fs.read"]);
    }
}
