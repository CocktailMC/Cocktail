use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// 依赖边类型。与 RFC §5.1 对齐：
/// - `Requires` / `Wants` 只表达"拉入事务"与失败传播；
/// - `After` 才参与排序。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DepKind {
    Requires,
    Wants,
    After,
}

impl DepKind {
    pub const fn orders(self) -> bool {
        matches!(self, Self::After)
    }

    pub const fn propagates_failure(self) -> bool {
        matches!(self, Self::Requires)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Requires => "requires",
            Self::Wants => "wants",
            Self::After => "after",
        }
    }
}

/// `from` 必须先于 `to`（即 `to.after` 包含 `from`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub kind: DepKind,
}

impl Edge {
    pub fn requires(from: impl Into<String>, to: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            kind: DepKind::Requires,
        }
    }

    pub fn wants(from: impl Into<String>, to: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            kind: DepKind::Wants,
        }
    }

    pub fn after(from: impl Into<String>, to: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            kind: DepKind::After,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphError {
    EmptyNode,
    DuplicateNode(String),
    UnknownNode(String),
    SelfLoop(String),
    Cycle(Vec<String>),
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyNode => write!(f, "graph node id must not be empty"),
            Self::DuplicateNode(id) => write!(f, "duplicate graph node: {id}"),
            Self::UnknownNode(id) => write!(f, "edge references unknown node: {id}"),
            Self::SelfLoop(id) => write!(f, "self loop on node: {id}"),
            Self::Cycle(nodes) => write!(f, "dependency cycle: {}", nodes.join(" -> ")),
        }
    }
}

impl std::error::Error for GraphError {}

/// 拓扑分层。只有 [`DepKind::After`] 边参与排序；`Requires`/`Wants`
/// 不会让任务互相等待（需要等待时必须显式 `After`）。
///
/// 同一层内按节点 ID 排序，保证结果可复现。
pub fn topological_layers(
    nodes: &[String],
    edges: &[Edge],
) -> Result<Vec<Vec<String>>, GraphError> {
    let mut ids = BTreeSet::new();
    for node in nodes {
        if node.trim().is_empty() {
            return Err(GraphError::EmptyNode);
        }
        if !ids.insert(node.clone()) {
            return Err(GraphError::DuplicateNode(node.clone()));
        }
    }

    let mut indegree: BTreeMap<String, usize> = ids.iter().cloned().map(|id| (id, 0)).collect();
    let mut adj: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for edge in edges.iter().filter(|e| e.kind.orders()) {
        if !ids.contains(&edge.from) {
            return Err(GraphError::UnknownNode(edge.from.clone()));
        }
        if !ids.contains(&edge.to) {
            return Err(GraphError::UnknownNode(edge.to.clone()));
        }
        if edge.from == edge.to {
            return Err(GraphError::SelfLoop(edge.from.clone()));
        }
        adj.entry(edge.from.clone())
            .or_default()
            .push(edge.to.clone());
        *indegree.entry(edge.to.clone()).or_insert(0) += 1;
    }

    let mut layers: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = indegree
        .iter()
        .filter(|(_, d)| **d == 0)
        .map(|(id, _)| id.clone())
        .collect();
    let mut placed = 0usize;

    while !current.is_empty() {
        current.sort();
        placed += current.len();
        layers.push(current.clone());

        let mut next = Vec::new();
        for node in &current {
            if let Some(children) = adj.get(node) {
                for child in children {
                    if let Some(deg) = indegree.get_mut(child) {
                        *deg = deg.saturating_sub(1);
                        if *deg == 0 {
                            next.push(child.clone());
                        }
                    }
                }
            }
        }
        current = next;
    }

    if placed != ids.len() {
        let remaining: Vec<String> = indegree
            .into_iter()
            .filter(|(_, d)| *d > 0)
            .map(|(id, _)| id)
            .collect();
        return Err(GraphError::Cycle(remaining));
    }
    Ok(layers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn layers_parallel_and_ordered() {
        let nodes = nodes(&["config", "network", "service", "monitor"]);
        let edges = vec![
            Edge::after("config", "service"),
            Edge::after("network", "service"),
            Edge::after("service", "monitor"),
            // Requires does not order.
            Edge::requires("monitor", "config"),
        ];
        let layers = topological_layers(&nodes, &edges).unwrap();
        assert_eq!(layers.len(), 3);
        assert_eq!(layers[0], vec!["config", "network"]);
        assert_eq!(layers[1], vec!["service"]);
        assert_eq!(layers[2], vec!["monitor"]);
    }

    #[test]
    fn detects_cycle() {
        let nodes = nodes(&["a", "b", "c"]);
        let edges = vec![
            Edge::after("a", "b"),
            Edge::after("b", "c"),
            Edge::after("c", "a"),
        ];
        match topological_layers(&nodes, &edges) {
            Err(GraphError::Cycle(ids)) => assert_eq!(ids.len(), 3),
            other => panic!("expected cycle, got {other:?}"),
        }
    }

    #[test]
    fn self_loop_rejected() {
        let nodes = nodes(&["a"]);
        let edges = vec![Edge::after("a", "a")];
        assert_eq!(
            topological_layers(&nodes, &edges),
            Err(GraphError::SelfLoop("a".into()))
        );
    }

    #[test]
    fn unknown_edge_rejected() {
        let nodes = nodes(&["a"]);
        let edges = vec![Edge::after("ghost", "a")];
        assert_eq!(
            topological_layers(&nodes, &edges),
            Err(GraphError::UnknownNode("ghost".into()))
        );
    }

    #[test]
    fn duplicate_node_rejected() {
        let nodes = nodes(&["a", "a"]);
        assert_eq!(
            topological_layers(&nodes, &[]),
            Err(GraphError::DuplicateNode("a".into()))
        );
    }

    #[test]
    fn requires_edge_only_for_failure() {
        assert!(!DepKind::Requires.orders());
        assert!(DepKind::Requires.propagates_failure());
        assert!(DepKind::After.orders());
        assert!(!DepKind::After.propagates_failure());
    }
}
