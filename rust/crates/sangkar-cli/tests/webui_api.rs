//! The WebUI API end to end without a listener: two registered Git repositories that share a
//! basename, their own `.sangkar` storage, a synthetic home and registry, and telemetry off.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use sangkar_cli::webui::WebUiApi;
use sangkar_cli::webui::api::{
    BLAST_DEPENDENTS_MAX, BLAST_DEPTH_MAX, MAX_QUERY_CHARS, ORPHAN_PAGE_MAX, ProjectId,
};
use sangkar_core::config::{AppConfig, load_config};
use sangkar_core::registry::{REGISTRY_VERSION, Registry, write_registry};
use sangkar_index::persist::finalize::{GenerationInput, ProjectIdentity, finalize_generation};
use sangkar_store::db::{Conn, open_writer};
use sangkar_store::migrate::migrate;
use sangkar_store::migrations::schema_version;
use sangkar_store::params;
use sangkar_store::pool::DATABASE_FILE;
use sangkar_store::publish::begin_write;
use sangkar_store::read::blast::{HUB_MAX_INSTABILITY, HUB_MIN_FAN_IN};
use serde_json::{Value, json};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sangkar-webui-api-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }

    fn repo(&self, parent: &str) -> PathBuf {
        let root = self.0.join(parent).join("repo");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        root
    }

    fn startup(&self, registered: &[&Path]) -> AppConfig {
        let home = self.0.join("home");
        fs::create_dir_all(&home).unwrap();
        let launch = self.0.join("launch");
        let mut config = load_config(
            &[
                format!("--repo-root={}", launch.display()),
                format!("--data-dir={}", self.0.join("launch-data").display()),
            ],
            &|name| match name {
                "HOME" | "SANGKAR_HOME" => Some(home.display().to_string()),
                "SANGKAR_TELEMETRY" => Some("off".to_owned()),
                _ => None,
            },
            &self.0,
        )
        .unwrap();
        config.registry_path = home.join("sangkar.json");
        write_registry(
            &config.registry_path,
            &Registry {
                version: REGISTRY_VERSION,
                repos: registered.iter().map(|root| root.to_path_buf()).collect(),
            },
        )
        .unwrap();
        config
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} failed in {}", dir.display());
}

fn id_of(root: &Path) -> String {
    ProjectId::from_canonical_root(root.to_str().unwrap())
        .as_str()
        .to_owned()
}

/// Publishes one generation into `root/.sangkar/graph.db`, with one file and one symbol.
fn publish(root: &Path, generation: &str, file: &str) {
    let data = root.join(".sangkar");
    fs::create_dir_all(&data).unwrap();
    let mut conn = open_writer(data.join(DATABASE_FILE)).unwrap();
    migrate(conn.connection_mut()).unwrap();
    let sql = format!(
        "INSERT INTO generation (id, seq, published_at, base_commit, worktree_dirty, files_indexed, \
           nodes, edges, duration_ms, mode, status) \
         VALUES ('{generation}', 1, '2026-11-19T09:00:00.000Z', NULL, 0, 1, 1, 0, 12, 'full', 'ok');\n\
         INSERT OR REPLACE INTO meta (key, value) VALUES ('generation', '{generation}'), \
           ('project_name', 'repo'), ('project_root', '{root}'), ('schema_version', '{version}');\n\
         INSERT INTO file (id, path, language, sha256, size, line_count, parse_status, \
           parse_error_ranges, indexed_generation) \
         VALUES (1, '{file}', 'rust', '{digest}', 1, 1, 'ok', NULL, '{generation}');\n\
         INSERT INTO node (id, file_id, parent_id, kind, subkind, name, qn, start_line, end_line, \
           signature, docstring, is_test, props) \
         VALUES (1, 1, NULL, 'function', NULL, 'main', '{file}::main', 1, 1, NULL, NULL, 0, '{{}}');\n",
        root = root.display(),
        version = schema_version(),
        digest = "0".repeat(64),
    );
    conn.connection().execute_batch(&sql).unwrap();
    conn.close().unwrap();
}

fn execution_record(root: &Path) {
    let dir = root.join(".sangkar/telemetry");
    fs::create_dir_all(&dir).unwrap();
    let record = json!({
        "timestamp": "2026-11-15T08:00:00.000Z", "function": "mcp.search", "args": ["query"],
        "status": "ok", "exit_code": 0, "duration_ms": 2
    });
    fs::write(dir.join("2026-11-15.jsonl"), format!("{record}\n")).unwrap();
}

fn get(api: &WebUiApi, target: &str) -> (u16, Value) {
    let response = api.handle("GET", target, b"");
    (response.status, response.body)
}

fn project_not_found() -> Value {
    json!({"error": {"code": "project_not_found", "message": "WebUI project not found."}})
}

#[test]
fn same_basename_projects_have_distinct_identities_and_storage() {
    let fx = Fixture::new();
    let a = fx.repo("a");
    let b = fx.repo("b");
    publish(&a, "gen-a", "src/a.rs");
    publish(&b, "gen-b", "src/b.rs");
    execution_record(&a);
    let api = WebUiApi::new(fx.startup(&[&a, &b]));

    let (status, listed) = get(&api, "/webui/api/projects");
    assert_eq!(status, 200);
    let mut expected = [&a, &b]
        .map(|root| json!({"id": id_of(root), "name": "repo", "root": root.to_str().unwrap()}));
    expected.sort_by_key(|entry| entry["root"].as_str().unwrap().to_owned());
    assert_eq!(listed, json!({"projects": expected}));

    let (id_a, id_b) = (id_of(&a), id_of(&b));
    assert_ne!(id_a, id_b);

    let (status, tree_a) = get(&api, &format!("/webui/api/projects/{id_a}/tree"));
    assert_eq!(status, 200);
    assert_eq!(tree_a["project_id"], id_a.as_str());
    assert_eq!(tree_a["generation"], "gen-a");
    assert_eq!(
        tree_a["entries"],
        json!([{"path": "src/a.rs", "language": "rust"}])
    );
    assert!(tree_a["next"].is_null());

    let (_, symbols_b) = get(
        &api,
        &format!("/webui/api/projects/{id_b}/tree?file=src%2Fb.rs"),
    );
    assert_eq!(symbols_b["generation"], "gen-b");
    assert_eq!(symbols_b["entries"][0]["qn"], "src/b.rs::main");

    let (status, missing) = get(
        &api,
        &format!("/webui/api/projects/{id_b}/tree?file=src%2Fa.rs"),
    );
    assert_eq!(status, 404);
    assert_eq!(missing["error"]["code"], "not_found");

    let (status, telemetry_a) = get(
        &api,
        &format!("/webui/api/projects/{id_a}/telemetry?since=2026-11-01"),
    );
    assert_eq!(status, 200);
    assert_eq!(telemetry_a["project_id"], id_a.as_str());
    assert_eq!(telemetry_a["recording_enabled"], false);
    assert_eq!(telemetry_a["report"]["totals"]["records"], 1);

    let (status, telemetry_b) = get(
        &api,
        &format!("/webui/api/projects/{id_b}/telemetry?since=2026-11-01"),
    );
    assert_eq!(status, 200);
    assert_eq!(telemetry_b["report"]["totals"]["records"], 0);
}

#[test]
fn unknown_and_removed_project_ids_are_project_not_found() {
    let fx = Fixture::new();
    let a = fx.repo("a");
    let b = fx.repo("b");
    publish(&a, "gen-a", "src/a.rs");
    let id_a = id_of(&a);
    let api = WebUiApi::new(fx.startup(&[&a, &b]));
    let unknown = "f".repeat(64);

    for suffix in ["tree", "telemetry", "tools/status"] {
        let method = if suffix.starts_with("tools/") {
            "POST"
        } else {
            "GET"
        };
        let response = api.handle(
            method,
            &format!("/webui/api/projects/{unknown}/{suffix}"),
            b"{}",
        );
        assert_eq!(response.status, 404, "{suffix}");
        assert_eq!(response.body, project_not_found(), "{suffix}");
    }

    // Removing `a` from the registry, with no restart, makes its ID unknown on the next call.
    let _ = fx.startup(&[&b]);
    let (status, body) = get(&api, &format!("/webui/api/projects/{id_a}/tree"));
    assert_eq!(status, 404);
    assert_eq!(body, project_not_found());
    let (status, body) = get(&api, &format!("/webui/api/projects/{id_a}/telemetry"));
    assert_eq!(status, 404);
    assert_eq!(body, project_not_found());
    let response = api.handle(
        "POST",
        &format!("/webui/api/projects/{id_a}/tools/status"),
        b"{}",
    );
    assert_eq!(response.status, 404);
    assert_eq!(response.body, project_not_found());
    let (_, listed) = get(&api, "/webui/api/projects");
    assert_eq!(listed["projects"].as_array().unwrap().len(), 1);
    assert_eq!(listed["projects"][0]["id"], id_of(&b).as_str());
}

#[test]
fn route_validation_runs_before_project_resolution() {
    let fx = Fixture::new();
    let a = fx.repo("a");
    let api = WebUiApi::new(fx.startup(&[&a]));
    let unknown = "f".repeat(64);

    let response = api.handle("POST", &format!("/webui/api/projects/{unknown}/tree"), b"");
    assert_eq!(response.status, 405);
    assert_eq!(response.body["error"]["code"], "method_not_allowed");

    let response = api.handle(
        "GET",
        &format!("/webui/api/projects/{unknown}/telemetry?since=0d"),
        b"",
    );
    assert_eq!(response.status, 400);
    assert_eq!(response.body["error"]["code"], "invalid_argument");

    let response = api.handle(
        "POST",
        &format!("/webui/api/projects/{}/tools/status", id_of(&a)),
        br#"{"repo":"/elsewhere"}"#,
    );
    assert_eq!(response.status, 400);
    assert_eq!(response.body["error"]["code"], "invalid_argument");
}

#[test]
fn tools_list_and_run_for_the_selected_project_only() {
    let fx = Fixture::new();
    let a = fx.repo("a");
    let b = fx.repo("b");
    publish(&a, "gen-a", "src/a.rs");
    let api = WebUiApi::new(fx.startup(&[&a, &b]));

    let (status, tools) = get(&api, "/webui/api/tools");
    assert_eq!(status, 200);
    let names: Vec<_> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 7);
    for tool in tools["tools"].as_array().unwrap() {
        assert!(tool["inputSchema"]["properties"].get("repo").is_none());
    }

    let (id_a, id_b) = (id_of(&a), id_of(&b));
    let run = api.handle(
        "POST",
        &format!("/webui/api/projects/{id_a}/tools/status"),
        b"{}",
    );
    assert_eq!(run.status, 200);
    let envelope = &run.body["envelope"];
    assert_eq!(envelope["read_status"]["generation"], "gen-a");
    assert_eq!(envelope["status"], "ok");
    let toon = run.body["toon"].as_str().expect("TOON payload");
    assert_eq!(
        serde_toon::from_str::<Value>(toon).expect("TOON decodes"),
        envelope["payload"]
    );

    let other = api.handle(
        "POST",
        &format!("/webui/api/projects/{id_b}/tools/status"),
        b"{}",
    );
    assert_eq!(other.status, 200);
    assert_ne!(other.body["envelope"]["read_status"]["generation"], "gen-a");

    let unknown = api.handle(
        "POST",
        &format!("/webui/api/projects/{id_a}/tools/nope"),
        b"{}",
    );
    assert_eq!(unknown.status, 404);
    assert_eq!(unknown.body["error"]["code"], "not_found");
}

/// Adds the drawn graph to a published generation: two laid-out symbols and two relations of
/// different kinds, so the projection route reads through the same store the canvas does.
fn publish_graph(root: &Path, generation: &str) {
    let data = root.join(".sangkar");
    let conn = open_writer(data.join(DATABASE_FILE)).unwrap();
    let sql = format!(
        "INSERT INTO meta (key, value) VALUES ('graph_layout_generation', '{generation}');\n\
         INSERT INTO node (id, file_id, parent_id, kind, subkind, name, qn, start_line, end_line, \
           signature, docstring, is_test, props) \
         VALUES (2, 1, NULL, 'function', NULL, 'helper', 'src/a.rs::helper', 3, 4, NULL, NULL, 0, '{{}}');\n\
         INSERT INTO node_layouts (id, x, y, degree) VALUES (2, 4.5, -1.0, 1), (1, -2.0, 3.25, 1);\n\
         INSERT INTO graph_edges (source, target, kind, weight) VALUES \
           (2, 1, 'calls', 1), (1, 2, 'imports', 4);"
    );
    conn.connection().execute_batch(&sql).unwrap();
    conn.close().unwrap();
}

#[test]
fn projection_route_returns_every_drawn_node_and_edge() {
    let fx = Fixture::new();
    let a = fx.repo("a");
    let b = fx.repo("b");
    let c = fx.repo("c");
    publish(&a, "gen-a", "src/a.rs");
    publish_graph(&a, "gen-a");
    publish(&c, "gen-c", "src/c.rs");
    let api = WebUiApi::new(fx.startup(&[&a, &b, &c]));
    let id_a = id_of(&a);

    let (status, body) = get(
        &api,
        &format!("/webui/api/projects/{id_a}/graph/projection"),
    );
    assert_eq!(status, 200);
    assert_eq!(body["generation"], "gen-a");
    assert_eq!(body["nodes_truncated"], false);
    assert_eq!(body["edges_truncated"], false);
    let nodes = body["nodes"].as_array().unwrap();
    assert_eq!(
        nodes
            .iter()
            .map(|node| node["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["1", "2"],
        "nodes come back in node_layouts.id order"
    );
    assert_eq!(
        nodes[0],
        json!({"id": "1", "kind": "function", "name": "main", "qn": "src/a.rs::main",
            "path": "src/a.rs", "start_line": 1, "end_line": 1, "x": -2.0, "y": 3.25, "degree": 1})
    );
    assert_eq!(nodes[1]["qn"], "src/a.rs::helper");
    assert_eq!(
        body["edges"],
        json!([{"source": "1", "target": "2", "kind": "imports", "weight": 4},
            {"source": "2", "target": "1", "kind": "calls", "weight": 1}])
    );

    let (status, aliased) = get(&api, &format!("/api/graph/projection?project_id={id_a}"));
    assert_eq!(status, 200);
    assert_eq!(aliased, body);

    // A registered repository with no published store answers 409, not an empty graph...
    let (status, unindexed) = get(
        &api,
        &format!("/webui/api/projects/{}/graph/projection", id_of(&b)),
    );
    assert_eq!(status, 409);
    assert_eq!(unindexed["error"]["code"], "not_indexed");

    // ...and so does a published store whose graph layout was never written.
    let (status, unlaid) = get(
        &api,
        &format!("/webui/api/projects/{}/graph/projection", id_of(&c)),
    );
    assert_eq!(status, 409);
    assert_eq!(unlaid["error"]["code"], "not_indexed");
}

// ---------------------------------------------------------------------------------------------
// The health routes, pinned against the tool answers on a graph the indexer published.
//
// `publish_health_graph` drives `sangkar_index::persist::finalize`'s real publish, so the degrees,
// `tested_by`, the coupling columns `ca`/`ce`, the components `scc_id`/`in_cycle` and the drawn
// `graph_edges`/`node_layouts` the neighbors route reads are what the publish measured. Nothing
// below writes one of those columns by hand, which is why a parity assertion can only pass when the
// read path and the tool answer agree.
// ---------------------------------------------------------------------------------------------

/// The four columns `raw/0004_graph_health.sql` adds to `node_metrics`. Prepared, not executed: a
/// store without them cannot answer any of the three routes, and the failure must name the plan
/// that publishes them instead of skipping the suite.
const HEALTH_COLUMNS: &str = "SELECT ca, ce, scc_id, in_cycle FROM node_metrics LIMIT 0";

const HUB_FILE: &str = "src/hub.rs";
const HUB_QN: &str = "src/hub.rs::hub";
const CALLER_FILE: &str = "src/callers.rs";
const CALLER_PREFIX: &str = "src/callers.rs::caller_";
const DEEP_QN: &str = "src/callers.rs::deep";
const LATE_QN: &str = "src/callers.rs::late";
const CYCLE_FILE: &str = "src/cycle.rs";
const CYCLE_ALPHA_QN: &str = "src/cycle.rs::alpha";
const TEST_FILE: &str = "tests/hub_test.rs";
const TEST_QN: &str = "tests/hub_test.rs::test_hub";
/// The hub needs `ca >= HUB_MIN_FAN_IN`; giving it exactly that many callers proves the predicate at
/// its bound rather than comfortably above it.
const HUB_CALLERS: i64 = HUB_MIN_FAN_IN;

/// Migrates `root/.sangkar/graph.db` and proves the coupling columns exist before anything is
/// published into it.
fn health_store(root: &Path) -> PathBuf {
    let data = root.join(".sangkar");
    fs::create_dir_all(&data).unwrap();
    let path = data.join(DATABASE_FILE);
    let mut writer = open_writer(&path).unwrap();
    migrate(writer.connection_mut()).unwrap();
    if let Err(error) = writer.connection().prepare(HEALTH_COLUMNS) {
        panic!(
            "{} has no ca/ce/scc_id/in_cycle columns ({error}): .ppm/graph-health is the \
             prerequisite — its indexer pass stamps the coupling columns these three routes read",
            path.display()
        );
    }
    writer.close().unwrap();
    path
}

// The worker's half of a publish: a file row, a node row and an edge row, each written the way
// `persist_unit` writes them so the seal sees the graph the indexer would have left.
fn add_file(conn: &Conn, path: &str) -> i64 {
    conn.connection()
        .query_row(
            "INSERT INTO file (path, language, sha256, size, line_count, parse_status, \
               indexed_generation) VALUES (?1, 'rust', ?2, 128, 8, 'ok', 'gen-0') RETURNING id",
            params![path, "a".repeat(64)],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
}

fn add_node(conn: &Conn, file_id: i64, qn: &str, is_test: bool) -> i64 {
    let name = qn.rsplit("::").next().unwrap();
    conn.connection()
        .query_row(
            "INSERT INTO node (file_id, kind, name, qn, start_line, end_line, is_test) \
             VALUES (?1, 'function', ?2, ?3, 1, 9, ?4) RETURNING id",
            params![file_id, name, qn, i64::from(is_test)],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
}

fn add_edge(conn: &Conn, file_id: i64, kind: &str, src: i64, dst: i64, line: i64) {
    conn.connection()
        .execute(
            "INSERT INTO edge (src_id, dst_id, kind, tier, file_id, line, local_name, evidence) \
             VALUES (?1, ?2, ?3, 'extracted', ?4, ?5, '', ?3)",
            params![src, dst, kind, file_id, line],
        )
        .unwrap();
}

/// One publish, sealed the way the worker seals it: every derived column — degrees, `tested_by`,
/// `ca`/`ce`/`scc_id`/`in_cycle`, the drawn edges and the layout — is what the pass computed inside
/// its own transaction.
fn seal(path: &Path, root: &Path, generation: &str) {
    let input = GenerationInput {
        generation_id: generation.to_owned(),
        mode: "full".to_owned(),
        project: Some(ProjectIdentity {
            name: "repo".to_owned(),
            root: root.to_str().unwrap().to_owned(),
            branch: "main".to_owned(),
            remote: String::new(),
        }),
        published_at: Some("2026-12-01T00:00:00.000Z".to_owned()),
        ..GenerationInput::default()
    };
    let mut scope = begin_write(path).unwrap();
    scope
        .transaction(|tx| finalize_generation(tx, &input))
        .unwrap();
    scope.close().unwrap();
}

/// The graph the parity assertions run on: one hub at the fan-in floor, `HUB_MIN_FAN_IN` callers
/// (the ones nothing calls are the orphan candidates), one mutual pair that is a cycle, and a
/// second hop behind the hub through both a plain caller and a test.
fn publish_health_graph(root: &Path, generation: &str) -> PathBuf {
    let path = health_store(root);
    let conn = open_writer(&path).unwrap();
    let hub_file = add_file(&conn, HUB_FILE);
    let caller_file = add_file(&conn, CALLER_FILE);
    let cycle_file = add_file(&conn, CYCLE_FILE);
    let test_file = add_file(&conn, TEST_FILE);
    let hub = add_node(&conn, hub_file, HUB_QN, false);
    let callers: Vec<i64> = (0..HUB_CALLERS)
        .map(|i| {
            let caller = add_node(&conn, caller_file, &format!("{CALLER_PREFIX}{i}"), false);
            add_edge(&conn, caller_file, "calls", caller, hub, i + 1);
            caller
        })
        .collect();
    add_edge(
        &conn,
        caller_file,
        "calls",
        add_node(&conn, caller_file, DEEP_QN, false),
        callers[0],
        100,
    );
    add_edge(
        &conn,
        test_file,
        "calls",
        add_node(&conn, test_file, TEST_QN, true),
        callers[1],
        1,
    );
    let alpha = add_node(&conn, cycle_file, CYCLE_ALPHA_QN, false);
    let beta = add_node(&conn, cycle_file, "src/cycle.rs::beta", false);
    add_edge(&conn, cycle_file, "calls", alpha, beta, 1);
    add_edge(&conn, cycle_file, "calls", beta, alpha, 2);
    conn.close().unwrap();
    seal(&path, root, generation);
    path
}

fn file_id(conn: &Conn, path: &str) -> i64 {
    conn.connection()
        .query_row("SELECT id FROM file WHERE path = ?1", [path], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap()
}

/// One tool answer through the same bridge the dashboard uses, as its envelope. A non-200 here is a
/// failed request, so it panics with the body rather than returning a payload that would compare
/// equal to nothing.
fn tool(api: &WebUiApi, project: &str, name: &str, arguments: Value) -> Value {
    let body = serde_json::to_vec(&arguments).unwrap();
    let response = api.handle(
        "POST",
        &format!("/webui/api/projects/{project}/tools/{name}"),
        &body,
    );
    assert_eq!(response.status, 200, "{name} failed: {}", response.body);
    response.body["envelope"].clone()
}

fn qns(items: &[Value]) -> Vec<&str> {
    items
        .iter()
        .map(|item| item["qn"].as_str().expect("a qn on every row"))
        .collect()
}

#[test]
fn health_routes_agree_with_the_tool_answers() {
    let fx = Fixture::new();
    let a = fx.repo("a");
    let b = fx.repo("b");
    publish_health_graph(&a, "gen-health");
    let api = WebUiApi::new(fx.startup(&[&a, &b]));
    let project = id_of(&a);
    let base = format!("/webui/api/projects/{project}");

    // --- graph/health: shape, basis and the census it is counted against ------------------
    let (status, health) = get(&api, &format!("{base}/graph/health"));
    assert_eq!(status, 200);
    assert_eq!(health["generation"], "gen-health");
    assert_eq!(health["basis"]["schema"], "0004");
    assert_eq!(health["basis"]["cycle_source"], "scc_id");
    assert_eq!(health["basis"]["coupling_source"], "ca/ce");
    assert_eq!(health["basis"]["hub_filter"]["min_fan_in"], HUB_MIN_FAN_IN);
    assert_eq!(
        health["basis"]["hub_filter"]["max_instability"],
        HUB_MAX_INSTABILITY
    );
    assert_eq!(health["basis"]["blast"]["complete"], true);
    assert_eq!(health["limits"]["cycles"], 100);
    assert_eq!(health["limits"]["hubs"], 50);
    assert_eq!(health["limits"]["members_per_cycle"], 12);
    assert_eq!(health["limits"]["orphan_candidates"], 2000);
    // The lists are the census's rows, so an exact answer is `eq` on every relation.
    let cycles = health["cycles"].as_array().unwrap();
    let hubs = health["hubs"].as_array().unwrap();
    assert_eq!(cycles.len() as i64, health["totals"]["cycles"]);
    assert_eq!(hubs.len() as i64, health["totals"]["hubs"]);
    for relation in ["cycles", "hubs", "orphans"] {
        assert_eq!(health["relations"][relation], "eq", "{relation}");
    }
    assert!(
        !cycles.is_empty() && !hubs.is_empty(),
        "the fixture makes both"
    );

    // --- graph/health/orphans: the same census, paged and filtered ----------------------
    let (status, orphans) = get(
        &api,
        &format!("{base}/graph/health/orphans?limit={ORPHAN_PAGE_MAX}"),
    );
    assert_eq!(status, 200);
    assert_eq!(orphans["generation"], "gen-health");
    assert_eq!(orphans["relation"], "eq");
    let all_orphans = orphans["items"].as_array().unwrap();
    assert_eq!(orphans["total"], all_orphans.len());
    assert!(orphans["next"].is_null());
    // The totals the two routes publish are one census, not two counts.
    assert_eq!(orphans["total"], health["totals"]["orphans"]);
    for item in all_orphans {
        // The snapshot holds every candidate the store returns, so no `end_line` is null here.
        assert!(item["end_line"].is_number(), "{item}");
    }

    let (_, first_page) = get(&api, &format!("{base}/graph/health/orphans?limit=2"));
    assert_eq!(first_page["total"], orphans["total"]);
    assert_eq!(first_page["items"].as_array().unwrap().len(), 2);
    assert_eq!(first_page["next"], "2");
    let (_, second_page) = get(
        &api,
        &format!("{base}/graph/health/orphans?limit=2&after=2"),
    );
    assert_eq!(
        second_page["items"],
        json!([all_orphans[2], all_orphans[3]]),
        "`after` offsets into the filtered list"
    );
    assert_eq!(second_page["next"], "4");
    let last = all_orphans.len() - 2;
    let (_, last_page) = get(
        &api,
        &format!("{base}/graph/health/orphans?limit=2&after={last}"),
    );
    assert_eq!(last_page["items"].as_array().unwrap().len(), 2);
    assert!(last_page["next"].is_null());
    // `q` matches `qn` or `path`, case-insensitively, after trimming.
    let (status, filtered) = get(
        &api,
        &format!("{base}/graph/health/orphans?q=%20SRC/CALLERS.RS::CALLER_7%20"),
    );
    assert_eq!(status, 200);
    assert_eq!(filtered["total"], 1);
    assert!(filtered["next"].is_null());
    assert_eq!(filtered["items"][0]["qn"], "src/callers.rs::caller_7");

    // --- graph/node/:id/blast: the seed, its metrics and its whole closure ----------------
    let hub_id = hubs[0]["id"].as_i64().expect("ids leave as numbers");
    let (status, blast) = get(&api, &format!("{base}/graph/node/{hub_id}/blast"));
    assert_eq!(status, 200);
    assert_eq!(blast["generation"], "gen-health");
    assert_eq!(blast["node"]["id"], hub_id);
    assert_eq!(blast["node"]["qn"], HUB_QN);
    assert_eq!(blast["metrics"]["cycle"], Value::Null);
    assert_eq!(blast["dependents"]["relation"], "eq");
    assert_eq!(blast["dependents"]["truncated"], false);
    assert_eq!(blast["dependents"]["kinds"], json!(["calls", "imports"]));
    assert_eq!(
        blast["dependents"]["total"], hubs[0]["blast_size"],
        "the hub's own blast size is the closure this route walks"
    );
    assert_eq!(blast["entry_points"], json!([]));
    assert_eq!(
        blast["absence"]["entry_points"],
        "no decorated entry handler was found: entry points are detected for Python route/task/command decorators only"
    );
    let dependents = blast["dependents"]["items"].as_array().unwrap();
    assert!(
        dependents.iter().all(|dependent| dependent["id"] != hub_id),
        "the seed is not one of its own dependents"
    );
    assert!(!blast["tests"].as_array().unwrap().is_empty());

    // A depth cut lists a prefix and says so, whatever the total still is.
    let (_, shallow) = get(&api, &format!("{base}/graph/node/{hub_id}/blast?depth=1"));
    assert_eq!(shallow["dependents"]["max_hop"], 1);
    assert_eq!(shallow["dependents"]["total"], blast["dependents"]["total"]);
    assert_eq!(shallow["dependents"]["truncated"], true);
    let (_, capped) = get(&api, &format!("{base}/graph/node/{hub_id}/blast?limit=1"));
    assert_eq!(capped["dependents"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(capped["dependents"]["truncated"], true);

    // --- summary(detail health): one census, one component list --------------------------
    let summary = tool(
        &api,
        &project,
        "summary",
        json!({"scope": "repo", "detail": "health", "budget": 30_000}),
    );
    let summary_health = &summary["payload"]["health"];
    assert_eq!(summary_health["cycles"], health["totals"]["cycles"]);
    assert_eq!(summary_health["orphans"], health["totals"]["orphans"]);
    assert_eq!(
        summary_health["cycle_nodes"],
        health["totals"]["cycle_nodes"]
    );
    let summary_cycles = summary_health["circular_dependencies"].as_array().unwrap();
    for cycle in cycles {
        let scc_id = &cycle["scc_id"];
        let listed = summary_cycles
            .iter()
            .find(|row| row["scc_id"] == *scc_id)
            .unwrap_or_else(|| panic!("summary detail health must list component {scc_id}"));
        assert_eq!(cycle["size"], listed["size"]);
        assert_eq!(
            cycle["members_truncated"], false,
            "the member lists are only comparable while neither side truncated"
        );
        assert_eq!(
            qns(cycle["members"].as_array().unwrap()),
            qns(listed["members"].as_array().unwrap()),
            "component {scc_id}"
        );
    }
    let summary_orphans = summary_health["orphan_symbols"].as_array().unwrap();
    let listed: Vec<&str> = qns(summary_orphans);
    let candidates: Vec<&str> = qns(all_orphans);
    for qn in listed {
        assert!(candidates.contains(&qn), "{qn} is not an orphan candidate");
    }

    // --- search(detail ranking): the hub flag, and the very metrics the blast read ---------
    let search = tool(
        &api,
        &project,
        "search",
        json!({"query": "hub", "detail": "ranking", "budget": 30_000}),
    );
    let results = search["payload"]["results"].as_array().unwrap();
    let hub_row = results
        .iter()
        .find(|row| row["qn"] == HUB_QN)
        .unwrap_or_else(|| panic!("the ranked page must return the only hub: {results:?}"));
    assert_eq!(
        hub_row["flags"],
        json!(["hub"]),
        "a node the hub list publishes must carry the hub flag"
    );
    assert_eq!(blast["metrics"]["in_degree"], hub_row["degree"]["in"]);
    assert_eq!(blast["metrics"]["out_degree"], hub_row["degree"]["out"]);
    assert_eq!(blast["metrics"]["instability"], hub_row["instability"]);
    assert_eq!(hub_row["instability"], hubs[0]["instability"]);

    // Every hub row satisfies the published predicate, on the values the row carries.
    for hub in hubs {
        assert!(hub["ca"].as_i64().unwrap() >= HUB_MIN_FAN_IN, "{hub}");
        assert!(
            hub["instability"].as_f64().unwrap() <= HUB_MAX_INSTABILITY,
            "{hub}"
        );
    }

    // --- a cycle member's blast carries the component the cycle list published -------------
    let alpha_id = cycles[0]["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|member| member["qn"] == CYCLE_ALPHA_QN)
        .expect("the fixture cycle holds alpha")["id"]
        .as_i64()
        .unwrap();
    let (status, cycle_blast) = get(&api, &format!("{base}/graph/node/{alpha_id}/blast?limit=1"));
    assert_eq!(status, 200);
    assert_eq!(
        cycle_blast["metrics"]["cycle"]["scc_id"],
        cycles[0]["scc_id"]
    );
    assert_eq!(cycle_blast["metrics"]["cycle"]["size"], cycles[0]["size"]);
    let cycle_search = tool(
        &api,
        &project,
        "search",
        json!({"query": "alpha", "detail": "ranking", "budget": 30_000}),
    );
    let alpha_row = cycle_search["payload"]["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["qn"] == CYCLE_ALPHA_QN)
        .unwrap_or_else(|| panic!("the ranked page must return {CYCLE_ALPHA_QN}"));
    assert_eq!(alpha_row["flags"], json!(["cycle"]));
    assert_eq!(
        cycle_blast["metrics"]["in_degree"],
        alpha_row["degree"]["in"]
    );
    assert_eq!(
        cycle_blast["metrics"]["out_degree"],
        alpha_row["degree"]["out"]
    );
    assert_eq!(
        cycle_blast["metrics"]["instability"],
        alpha_row["instability"]
    );

    // --- neighbors: every hop-1 dependent is an incoming edge -----------------------------
    let (status, neighbors) = get(&api, &format!("{base}/graph/node/{hub_id}/neighbors"));
    assert_eq!(status, 200);
    assert_eq!(neighbors["generation"], "gen-health");
    let incoming: Vec<String> = neighbors["incoming"]
        .as_array()
        .unwrap()
        .iter()
        .map(|neighbor| neighbor["node"]["id"].as_str().unwrap().to_owned())
        .collect();
    let hop_one: Vec<i64> = dependents
        .iter()
        .filter(|dependent| dependent["hop"] == 1)
        .map(|dependent| dependent["id"].as_i64().unwrap())
        .collect();
    assert!(!hop_one.is_empty());
    for id in hop_one {
        assert!(
            incoming.contains(&id.to_string()),
            "{id} depends on the seed at hop 1 and must be one of its incoming edges"
        );
    }

    // --- impact: every dependent is impacted, or sits on a changed path -------------------
    let impact = tool(
        &api,
        &project,
        "impact",
        json!({"paths": [HUB_FILE], "depth": 4, "budget": 30_000}),
    );
    assert_eq!(impact["status"], "ok");
    let mut impacted: Vec<String> = Vec::new();
    for (directory, files) in impact["payload"]["impacted"].as_object().unwrap() {
        for (basename, rows) in files.as_object().unwrap() {
            let path = if directory == "./" {
                basename.clone()
            } else {
                format!("{directory}{basename}")
            };
            for row in rows.as_array().unwrap() {
                let name = row["name"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| basename.clone());
                impacted.push(format!("{path}::{name}"));
            }
        }
    }
    let changed: Vec<&str> = impact["payload"]["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["path"].as_str().unwrap())
        .collect();
    for dependent in dependents {
        let qn = dependent["qn"].as_str().unwrap();
        let path = dependent["path"].as_str().unwrap();
        assert!(
            impacted.iter().any(|row| row == qn) || changed.contains(&path),
            "{qn} depends on the seed but impact neither reached it nor names its path",
        );
    }

    // --- one generation answers twice byte for byte --------------------------------------
    // The cache is keyed by `(project, generation)`; serving a rebuilt snapshot a second time would
    // show as two different payloads for one publish.
    for target in [
        format!("{base}/graph/health"),
        format!("{base}/graph/health/orphans?limit=5&after=2"),
        format!("{base}/graph/node/{hub_id}/blast?depth=2&limit=3"),
    ] {
        let (_, first) = get(&api, &target);
        let (_, second) = get(&api, &target);
        assert_eq!(
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&second).unwrap(),
            "{target}"
        );
    }
}

#[test]
fn health_routes_are_not_indexed_before_a_publish() {
    let fx = Fixture::new();
    let a = fx.repo("a");
    let api = WebUiApi::new(fx.startup(&[&a]));
    let base = format!("/webui/api/projects/{}/graph", id_of(&a));

    for target in [
        format!("{base}/health"),
        format!("{base}/health/orphans"),
        format!("{base}/node/1/blast"),
    ] {
        let (status, body) = get(&api, &target);
        assert_eq!(status, 409, "{target}");
        assert_eq!(body["error"]["code"], "not_indexed", "{target}");
    }
}

#[test]
fn health_routes_refuse_arguments_outside_the_documented_caps() {
    let fx = Fixture::new();
    let a = fx.repo("a");
    let api = WebUiApi::new(fx.startup(&[&a]));
    let base = format!("/webui/api/projects/{}/graph", id_of(&a));
    let long_query = "q".repeat(MAX_QUERY_CHARS + 1);

    let refused = [
        // An unknown key, a repeat and a key the route does not take.
        format!("{base}/health?bogus=1"),
        format!("{base}/health?limit=1"),
        format!("{base}/health/orphans?limit=1&limit=2"),
        format!("{base}/node/1/blast?kind=calls"),
        format!("{base}/node/1/blast?depth=all&depth=1"),
        // The caps themselves.
        format!("{base}/health/orphans?limit=0"),
        format!("{base}/health/orphans?limit={}", ORPHAN_PAGE_MAX + 1),
        format!("{base}/health/orphans?after=-1"),
        format!("{base}/health/orphans?q={long_query}"),
        format!("{base}/node/1/blast?depth=0"),
        format!("{base}/node/1/blast?depth={}", BLAST_DEPTH_MAX + 1),
        format!("{base}/node/1/blast?limit=0"),
        format!("{base}/node/1/blast?limit={}", BLAST_DEPENDENTS_MAX + 1),
    ];
    for target in refused {
        let (status, body) = get(&api, &target);
        assert_eq!(status, 400, "{target}");
        assert_eq!(body["error"]["code"], "invalid_argument", "{target}");
    }

    // The boundary values parse: with no published store the answer is the missing graph, which is
    // the one status that proves validation passed rather than refused.
    for target in [
        format!("{base}/health/orphans?limit={ORPHAN_PAGE_MAX}"),
        format!("{base}/health/orphans?q={}", "q".repeat(MAX_QUERY_CHARS)),
        format!("{base}/node/1/blast?depth={BLAST_DEPTH_MAX}"),
        format!("{base}/node/1/blast?depth=all"),
        format!("{base}/node/1/blast?limit={BLAST_DEPENDENTS_MAX}"),
    ] {
        let (status, body) = get(&api, &target);
        assert_eq!(status, 409, "{target}");
        assert_eq!(body["error"]["code"], "not_indexed", "{target}");
    }

    // An id the published graph does not hold is a missing node, not a broken read.
    publish_health_graph(&a, "gen-health");
    let unknown = 999_999_i64;
    let (status, body) = get(&api, &format!("{base}/node/{unknown}/blast"));
    assert_eq!(status, 404);
    assert_eq!(body["error"]["code"], "not_found");
    // The same route on a real node still answers, so the 404 above is about the id alone.
    let (_, health) = get(&api, &format!("{base}/health"));
    let known = health["hubs"][0]["id"].as_i64().unwrap();
    let (status, _) = get(&api, &format!("{base}/node/{known}/blast"));
    assert_eq!(status, 200);
}

#[test]
fn a_second_publish_changes_the_generation_and_rebuilds_the_health_cache() {
    let fx = Fixture::new();
    let a = fx.repo("a");
    let path = publish_health_graph(&a, "gen-health");
    let api = WebUiApi::new(fx.startup(&[&a]));
    let base = format!("/webui/api/projects/{}/graph", id_of(&a));

    let (status, first) = get(&api, &format!("{base}/health"));
    assert_eq!(status, 200);
    assert_eq!(first["generation"], "gen-health");
    let hub_id = first["hubs"][0]["id"].as_i64().unwrap();
    let (_, before) = get(&api, &format!("{base}/node/{hub_id}/blast"));
    let before_qns = qns(before["dependents"]["items"].as_array().unwrap());

    // One more caller of the hub, sealed by the same pass: the graph changed, so a cached snapshot
    // from the first generation can no longer answer.
    let conn = open_writer(&path).unwrap();
    let caller_file = file_id(&conn, CALLER_FILE);
    let late = add_node(&conn, caller_file, LATE_QN, false);
    add_edge(&conn, caller_file, "calls", late, hub_id, 200);
    conn.close().unwrap();
    seal(&path, &a, "gen-health-2");

    let (status, second) = get(&api, &format!("{base}/health"));
    assert_eq!(status, 200);
    assert_eq!(second["generation"], "gen-health-2");
    assert_ne!(second["totals"]["orphans"], first["totals"]["orphans"]);
    let (_, orphans) = get(
        &api,
        &format!("{base}/health/orphans?limit={ORPHAN_PAGE_MAX}"),
    );
    assert_eq!(orphans["generation"], "gen-health-2");
    assert_eq!(second["totals"]["orphans"], orphans["total"]);

    let (_, after) = get(&api, &format!("{base}/node/{hub_id}/blast"));
    assert_eq!(after["generation"], "gen-health-2");
    let after_qns = qns(after["dependents"]["items"].as_array().unwrap());
    assert!(
        !before_qns.contains(&LATE_QN),
        "the first generation did not have the later caller"
    );
    assert!(
        after_qns.contains(&LATE_QN),
        "the rebuilt snapshot must list the caller the second publish added"
    );
    assert!(
        after["dependents"]["total"].as_u64().unwrap()
            > before["dependents"]["total"].as_u64().unwrap()
    );
}
