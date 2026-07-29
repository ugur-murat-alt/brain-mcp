use std::{env, net::SocketAddr, path::PathBuf, sync::Arc};

use serde::Deserialize;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    response::{Html, IntoResponse},
    routing::{get, post},
};
use brain_mcp::{
    native_store::{LayoutPosition, NativeGraphStore},
    web::{WebGraphPayload, graph_payload},
};

#[derive(Clone)]
struct AppState {
    store: Arc<NativeGraphStore>,
}

#[tokio::main]
async fn main() {
    let state_dir = env::var_os("BRAIN_NATIVE_STORE_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("XDG_DATA_HOME").map(|path| PathBuf::from(path).join("brain-mcp/native"))
        })
        .or_else(|| {
            env::var_os("HOME")
                .map(|path| PathBuf::from(path).join(".local/share/brain-mcp/native"))
        })
        .unwrap_or_else(|| PathBuf::from(".brain-mcp-native"));
    let store = NativeGraphStore::open(state_dir).expect("open native graph store");
    let port = env::var("BRAIN_WEB_PORT").unwrap_or_else(|_| "8787".to_owned());
    let address: SocketAddr = format!("127.0.0.1:{port}")
        .parse()
        .expect("valid loopback address");
    let app = Router::new()
        .route("/", get(index))
        .route("/health", get(health))
        .route("/assets/d3.min.js", get(d3_script))
        .route("/assets/3d-force-graph.min.js", get(force_graph_3d_script))
        .route("/assets/brain-graph-model.js", get(graph_model_script))
        .route("/api/graph", get(graph))
        .route("/api/node-neighbors", get(node_neighbors))
        .route("/api/layout", get(layout_profile))
        .route("/api/layout/proposals", post(propose_layout))
        .route(
            "/api/layout/proposals/{id}/apply",
            post(apply_layout_proposal),
        )
        .route("/api/layout/timeline", get(layout_timeline))
        .route("/api/layout/checkpoint", get(layout_checkpoint))
        .with_state(AppState {
            store: Arc::new(store),
        });
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .expect("bind Brain Web loopback origin");
    eprintln!("Brain Web listening on http://{address}");
    axum::serve(listener, app).await.expect("serve Brain Web");
}

async fn health() -> impl IntoResponse {
    "ok"
}

async fn d3_script() -> impl IntoResponse {
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        include_str!("../../assets/d3.v7.9.0.min.js"),
    )
}

async fn force_graph_3d_script() -> impl IntoResponse {
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        include_str!("../../assets/3d-force-graph.v1.79.0.min.js"),
    )
}

async fn graph_model_script() -> impl IntoResponse {
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        include_str!("../../assets/brain-graph-model.js"),
    )
}

async fn graph(
    State(state): State<AppState>,
) -> Result<Json<WebGraphPayload>, (axum::http::StatusCode, String)> {
    graph_payload(&state.store)
        .map(Json)
        .map_err(internal_error)
}

#[derive(Deserialize)]
struct NodeNeighborsQuery {
    path: String,
}

async fn node_neighbors(
    State(state): State<AppState>,
    Query(NodeNeighborsQuery { path }): Query<NodeNeighborsQuery>,
) -> Result<Json<brain_mcp::web::NodeDetailPayload>, (axum::http::StatusCode, String)> {
    brain_mcp::web::node_detail_payload(&state.store, &path)
        .map(Json)
        .map_err(internal_error)
}

#[derive(Deserialize)]
struct LayoutQuery {
    #[serde(default = "default_profile")]
    profile: String,
    #[serde(default = "default_dimension")]
    dimension: i64,
}

fn default_profile() -> String {
    "global".to_owned()
}

fn default_dimension() -> i64 {
    2
}

#[derive(Deserialize)]
struct ProposeLayoutRequest {
    profile_id: String,
    dimension: i64,
    expected_revision: i64,
    positions: Vec<LayoutPosition>,
}

#[derive(Deserialize)]
struct ConfirmRequest {
    confirm: bool,
}

#[derive(Deserialize)]
struct TimelineQuery {
    limit: Option<usize>,
}

async fn layout_profile(
    State(state): State<AppState>,
    Query(query): Query<LayoutQuery>,
) -> Result<Json<brain_mcp::native_store::LayoutProfileSnapshot>, (axum::http::StatusCode, String)>
{
    state
        .store
        .layout_profile(&query.profile, query.dimension)
        .map(Json)
        .map_err(layout_error)
}

async fn propose_layout(
    State(state): State<AppState>,
    Json(request): Json<ProposeLayoutRequest>,
) -> Result<Json<brain_mcp::native_store::LayoutProposal>, (axum::http::StatusCode, String)> {
    state
        .store
        .propose_layout(
            &request.profile_id,
            request.dimension,
            request.expected_revision,
            request.positions,
        )
        .map(Json)
        .map_err(layout_error)
}

async fn apply_layout_proposal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<ConfirmRequest>,
) -> Result<Json<brain_mcp::native_store::LayoutProfileSnapshot>, (axum::http::StatusCode, String)>
{
    state
        .store
        .apply_layout_proposal(&id, request.confirm)
        .map(Json)
        .map_err(layout_error)
}

async fn layout_timeline(
    State(state): State<AppState>,
    Query(query): Query<TimelineQuery>,
) -> Result<Json<Vec<brain_mcp::native_store::LayoutAuditEntry>>, (axum::http::StatusCode, String)>
{
    state
        .store
        .layout_timeline(query.limit.unwrap_or(20))
        .map(Json)
        .map_err(layout_error)
}

async fn layout_checkpoint(
    State(state): State<AppState>,
    Query(query): Query<LayoutQuery>,
) -> Result<impl IntoResponse, (axum::http::StatusCode, String)> {
    state
        .store
        .layout_checkpoint(&query.profile, query.dimension)
        .map(|checkpoint| {
            (
                [(
                    axum::http::header::CONTENT_TYPE,
                    "text/markdown; charset=utf-8",
                )],
                checkpoint,
            )
        })
        .map_err(layout_error)
}

fn layout_error(error: std::io::Error) -> (axum::http::StatusCode, String) {
    let status = match error.kind() {
        std::io::ErrorKind::InvalidData => axum::http::StatusCode::CONFLICT,
        std::io::ErrorKind::InvalidInput => axum::http::StatusCode::BAD_REQUEST,
        std::io::ErrorKind::PermissionDenied => axum::http::StatusCode::FORBIDDEN,
        std::io::ErrorKind::NotFound => axum::http::StatusCode::NOT_FOUND,
        _ => axum::http::StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, error.to_string())
}

fn internal_error(error: std::io::Error) -> (axum::http::StatusCode, String) {
    (
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        error.to_string(),
    )
}

async fn index() -> Html<&'static str> {
    Html(INDEX)
}

const INDEX: &str = include_str!("../../assets/brain-web.html");

#[cfg(test)]
mod tests {
    use super::INDEX;

    #[test]
    fn web_ui_exposes_slice_three_layout_and_3d_workflow() {
        assert!(INDEX.contains("id=\"viewMode\""));
        assert!(INDEX.contains("id=\"graph3d\""));
        assert!(INDEX.contains("src=\"/assets/3d-force-graph.min.js\""));
        assert!(INDEX.contains("ForceGraph3D"));
        assert!(INDEX.contains("id=\"layoutProfile\""));
        assert!(INDEX.contains("id=\"saveLayoutNative\""));
        assert!(INDEX.contains("id=\"layoutProposal\""));
        assert!(INDEX.contains("id=\"layoutTimeline\""));
        assert!(INDEX.contains("id=\"downloadCheckpoint\""));
    }

    #[test]
    fn graph_renderers_share_clear_community_visual_language() {
        assert!(!INDEX.contains("id=\"clusters\""));
        assert!(!INDEX.contains("cluster-halo"));
        assert!(INDEX.contains("let communityOrder=new Map()"));
        assert!(INDEX.contains("function color(id)"));
        assert!(INDEX.contains("communityTarget("));
        assert!(INDEX.contains("backgroundColor('#f4f7f3')"));
        assert!(INDEX.contains("linkOpacity(.72)"));
    }

    #[test]
    fn web_ui_exposes_slice_two_quality_and_relationship_tools() {
        assert!(INDEX.contains("id=\"arrow\""));
        assert!(INDEX.contains("id=\"edgeType\""));
        assert!(INDEX.contains("id=\"metadataMode\""));
        assert!(INDEX.contains("id=\"healthList\""));
        assert!(INDEX.contains("id=\"pathFrom\""));
        assert!(INDEX.contains("id=\"pathTo\""));
        assert!(INDEX.contains("shortestPath"));
        assert!(INDEX.contains("analyzeHealth"));
    }

    #[test]
    fn web_ui_uses_a_collision_aware_persistent_force_graph() {
        assert!(INDEX.contains("d3.forceSimulation"));
        assert!(INDEX.contains("d3.forceCollide"));
        assert!(INDEX.contains("layout:v2"));
        assert!(INDEX.contains("anchor.fx=0"));
        assert!(INDEX.contains("src=\"/assets/d3.min.js\""));
        assert!(INDEX.contains("src=\"/assets/brain-graph-model.js\""));
        assert!(INDEX.contains("projectGraph"));
        assert!(INDEX.contains("zoomTier"));
        assert!(INDEX.contains("id=\"hops\""));
        assert!(INDEX.contains("id=\"communityList\""));
        assert!(!INDEX.contains("cdn.jsdelivr.net"));
    }
}
