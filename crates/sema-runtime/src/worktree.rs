//! Recursive work-graph state used by durable circuits and executor adapters.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkStatus {
    Pending,
    Running,
    AwaitingSignal,
    Suspended,
    Complete,
    Failed,
    Cancelled,
}

impl WorkStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            WorkStatus::Complete | WorkStatus::Failed | WorkStatus::Cancelled
        )
    }
}

#[derive(Clone, Debug)]
pub struct WorkUnit {
    pub id: String,
    pub parent: String,
    pub dependencies: Vec<String>,
    pub children: Vec<String>,
    pub status: WorkStatus,
    pub stall_reason: String,
}

#[derive(Clone, Debug, Default)]
pub struct WorkTree {
    pub units: Vec<WorkUnit>,
}

impl WorkTree {
    pub fn graft(&mut self, id: String, parent: String, dependencies: Vec<String>) -> bool {
        if self.units.iter().any(|unit| unit.id == id) {
            return false;
        }
        if let Some(parent_unit) = self.units.iter_mut().find(|unit| unit.id == parent) {
            parent_unit.children.push(id.clone());
        }
        self.units.push(WorkUnit {
            id,
            parent,
            dependencies,
            children: Vec::new(),
            status: WorkStatus::Pending,
            stall_reason: String::new(),
        });
        true
    }

    pub fn ready_frontier(&self) -> Vec<&WorkUnit> {
        self.units
            .iter()
            .filter(|unit| {
                unit.status == WorkStatus::Pending
                    && unit.dependencies.iter().all(|dependency| {
                        self.units
                            .iter()
                            .find(|candidate| candidate.id == *dependency)
                            .is_some_and(|candidate| candidate.status == WorkStatus::Complete)
                    })
            })
            .collect()
    }

    pub fn set_status(&mut self, id: &str, status: WorkStatus, reason: &str) {
        if let Some(unit) = self.units.iter_mut().find(|unit| unit.id == id) {
            unit.status = status;
            unit.stall_reason = reason.to_string();
        }
    }

    pub fn is_terminal(&self) -> bool {
        self.units.iter().all(|unit| unit.status.is_terminal())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontier_requires_completed_dependencies() {
        let mut tree = WorkTree::default();
        assert!(tree.graft("a".to_string(), "root".to_string(), Vec::new()));
        assert!(tree.graft("b".to_string(), "root".to_string(), vec!["a".to_string()]));
        assert_eq!(
            tree.ready_frontier()
                .iter()
                .map(|unit| unit.id.as_str())
                .collect::<Vec<_>>(),
            ["a"]
        );
        tree.set_status("a", WorkStatus::Complete, "");
        assert_eq!(
            tree.ready_frontier()
                .iter()
                .map(|unit| unit.id.as_str())
                .collect::<Vec<_>>(),
            ["b"]
        );
    }

    #[test]
    fn duplicate_graft_reports_non_progress() {
        let mut tree = WorkTree::default();
        assert!(tree.graft("same".to_string(), "root".to_string(), Vec::new()));
        assert!(!tree.graft("same".to_string(), "root".to_string(), Vec::new()));
    }
}
