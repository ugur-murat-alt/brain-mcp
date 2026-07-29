use std::io;

use serde::Serialize;

use crate::native_store::{NativeGraphStore, NativeNode, NativeUnresolvedLink};

#[derive(Debug, PartialEq, Serialize)]
pub struct WebGraphPayload {
    pub nodes: Vec<NativeNode>,
    pub links: Vec<WebLink>,
    pub unresolved_links: Vec<NativeUnresolvedLink>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct WebLink {
    pub source: String,
    pub target: String,
    pub relation: &'static str,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct NodeDetailPayload {
    pub path: String,
    pub inbound: Vec<String>,
    pub outbound: Vec<String>,
}

pub fn node_detail_payload(store: &NativeGraphStore, path: &str) -> io::Result<NodeDetailPayload> {
    let neighbors = store.neighbors(path)?;
    Ok(NodeDetailPayload {
        path: path.to_owned(),
        inbound: neighbors.inbound,
        outbound: neighbors.outbound,
    })
}

pub fn graph_payload(store: &NativeGraphStore) -> io::Result<WebGraphPayload> {
    let snapshot = store.snapshot()?;
    Ok(WebGraphPayload {
        nodes: snapshot.nodes,
        links: snapshot
            .edges
            .into_iter()
            .map(|(source, target)| WebLink {
                source,
                target,
                relation: "references",
            })
            .collect(),
        unresolved_links: snapshot.unresolved_links,
    })
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::graph_payload;
    use crate::native_store::NativeGraphStore;

    #[test]
    fn node_detail_payload_exposes_native_inbound_and_outbound_neighbors() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native state");
        std::fs::write(source.path().join("A.md"), "# A\n[[B]]\n").expect("A");
        std::fs::write(source.path().join("B.md"), "# B\n[[C]]\n").expect("B");
        std::fs::write(source.path().join("C.md"), "# C\n").expect("C");
        let store = NativeGraphStore::open(state.path()).expect("store");
        store.import_markdown(source.path()).expect("import");

        let detail = super::node_detail_payload(&store, "B.md").expect("detail");
        assert_eq!(detail.path, "B.md");
        assert_eq!(detail.inbound, vec!["A.md"]);
        assert_eq!(detail.outbound, vec!["C.md"]);
    }

    #[test]
    fn graph_payload_is_derived_from_the_native_sqlite_store() {
        let source = tempdir().expect("source vault");
        let state = tempdir().expect("native state");
        std::fs::write(
            source.path().join("A.md"),
            "---\nbrain_id: node-a\nprovenance: user-confirmed\nconfidence: 0.8\n---\n# A\n[[B]]\n",
        )
        .expect("A");
        std::fs::write(source.path().join("B.md"), "# B\n").expect("B");
        let store = NativeGraphStore::open(state.path()).expect("store");
        store.import_markdown(source.path()).expect("import");

        let payload = graph_payload(&store).expect("payload");
        assert_eq!(payload.nodes.len(), 2);
        let a = payload
            .nodes
            .iter()
            .find(|node| node.path == "A.md")
            .expect("A node");
        assert_eq!(a.brain_id, "node-a");
        assert_eq!(a.provenance.as_deref(), Some("user-confirmed"));
        assert_eq!(a.confidence, Some(0.8));
        let b = payload
            .nodes
            .iter()
            .find(|node| node.path == "B.md")
            .expect("B node");
        assert_eq!(b.brain_id, "path:B.md");
        assert_eq!(payload.links.len(), 1);
        assert_eq!(payload.links[0].source, "A.md");
        assert_eq!(payload.links[0].target, "B.md");
        assert_eq!(payload.links[0].relation, "references");
    }
}
