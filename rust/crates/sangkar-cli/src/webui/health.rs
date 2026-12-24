//! The health view: dependency cycles, coupled hubs, orphan candidates and one node's blast radius,
//! read from the columns `.ppm/graph-health` publishes.
//!
//! Nothing here derives a graph number. `ca`, `ce`, `scc_id` and `in_cycle` come from
//! `node_metrics` through [`sangkar_store::read::health`] and [`sangkar_store::read::blast`], the
//! store owns every statement, and this module only maps rows onto the JSON contract beside the caps
//! it applied:
//!
//! - **The one algorithm is the walk.** The blast radius is the reverse BFS in
//!   [`sangkar_domain::blast`], over the `calls`/`imports` adjacency the store publishes whole. It
//!   is the only place a `calls`/`imports` edge is traversed, so cycles, coupling and orphans stay
//!   exactly what the publish measured instead of a second opinion computed here.
//! - **One generation per payload.** `meta.generation` is read first and the blast facts are cached
//!   under `(project, generation)`, so the census, the cycles and the walk cannot answer about
//!   three different publishes. A generation the store no longer serves is never answered from the
//!   cache, and there is no published generation at all → `409 not_indexed`.
//! - **Absence over zero.** A cap that bit is `"gte"` in `relations`/`relation` and `complete:
//!   false` in `basis.blast`; an unmeasured coupling is `instability: null`; a cycle member or an
//!   orphan whose node the snapshot does not hold keeps whatever the row itself published. The
//!   entry-point list says in `absence` why it is empty rather than showing an empty list that reads
//!   like "none exist".
//! - **One adjacency read per generation.** [`HealthSnapshot`] is built outside the cache lock, so a
//!   dashboard asking for health, orphans and a blast radius of one publish pays for one node read
//!   and one edge read in total.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use sangkar_core::config::AppConfig;
use sangkar_core::errors::{AppError, ErrorCode};
use sangkar_domain::blast::{BLAST_KINDS, EdgeFact, Fact, Snapshot};
use sangkar_store::read::blast::{
    BlastEdgeRow, BlastEdges, BlastNodeRow, BlastNodes, HUB_MAX_INSTABILITY, HUB_MIN_FAN_IN, HubRow,
};
use sangkar_store::read::health::{CycleMember, CycleRow, HealthCensus, OrphanRow};
use sangkar_store::read::metrics::NodeMetrics;
use sangkar_store::read::reader::{GraphReader, SqliteReader};
use serde_json::{Value, json};

use super::api::{ApiError, BlastQuery, OrphansQuery, ProjectId};
use crate::mcp::{Opened, opened};

/// The most components `graph/health` lists. A list cut here still reports the census total beside
/// it, with `relations.cycles: "gte"`.
const CYCLES_LIMIT: usize = 100;
/// The most members one cycle lists; `members_truncated` says the component is larger than that.
const MEMBERS_PER_CYCLE: usize = 12;
/// The most hubs `graph/health` lists, each costing one bounded walk for its `blast_size`.
const HUBS_LIMIT: usize = 50;
/// The orphan candidates one request scans in memory; `after`/`limit` page the result.
const ORPHAN_CANDIDATES: usize = 2_000;
/// `(project, generation)` pairs the cache keeps. A dashboard reads one generation, and neither a
/// publish landing mid-session nor a second project may evict the adjacency currently in use.
const CACHE_CAPACITY: usize = 4;
/// The raw migration that published `ca`, `ce`, `scc_id` and `in_cycle`, which is what the payload
/// says its numbers were read from.
const HEALTH_SCHEMA: &str = "0004";
/// Why `entry_points` is empty. No decorated handler matched, so any list would be an invented one.
const ENTRY_POINTS_ABSENCE: &str = "no decorated entry handler was found: entry points are detected for Python route/task/command decorators only";

/// Store reports an old or unpublished layout as `BOOTSTRAPPING`; the API answers 409 `not_indexed`.
fn map_error(error: AppError) -> ApiError {
    if error.code == ErrorCode::BOOTSTRAPPING {
        ApiError::NotIndexed
    } else {
        ApiError::Internal
    }
}

/// Opens the published store the same way [`super::graph`] does; anything but a ready store is not
/// indexed. A copy of `graph.rs`'s private helper, kept small on purpose: this module and that one
/// differ only in the payloads they build.
fn with_store<T>(
    config: &AppConfig,
    read: impl FnOnce(&SqliteReader) -> Result<T, AppError>,
) -> Result<T, ApiError> {
    match opened(config) {
        Opened::Ready { store, .. } => read(store.reader()).map_err(map_error),
        Opened::Absent(_) => Err(ApiError::NotIndexed),
        Opened::Refused { .. } => Err(ApiError::Internal),
    }
}

/// One publish's blast facts: the adjacency, the node facts every payload resolves locations from,
/// and the edge rows `via` is read out of.
///
/// Built once per generation and shared behind an [`Arc`], because the two reads behind it are the
/// whole graph — 60 000 nodes and 400 000 edges at the caps — and a dashboard asks three questions
/// about the same publish.
struct HealthSnapshot {
    /// The reverse walk over `calls`/`imports`.
    adjacency: Snapshot,
    /// Id → published fact, so no payload needs a statement per row to answer a path or a line.
    by_id: BTreeMap<i64, BlastNodeRow>,
    /// The adjacency rows, ordered by `(src_id, dst_id, kind)` as the store publishes them.
    edges: Vec<BlastEdgeRow>,
    /// `false` when the node read stopped at [`sangkar_store::read::blast::MAX_BLAST_NODES`].
    nodes_complete: bool,
    /// `false` when the edge read stopped at [`sangkar_store::read::blast::MAX_BLAST_EDGES`].
    edges_complete: bool,
}

impl HealthSnapshot {
    /// Freezes one publish into the shapes the payloads need. Both caps are carried through, so a
    /// reader can tell a short answer from a truncated graph.
    fn new(nodes: BlastNodes, edges: BlastEdges) -> Self {
        let BlastNodes {
            rows,
            complete: nodes_complete,
        } = nodes;
        let BlastEdges {
            rows: edge_rows,
            complete: edges_complete,
        } = edges;
        let facts = rows
            .iter()
            .map(|row| Fact {
                id: row.id,
                is_test: row.is_test,
            })
            .collect();
        let adjacency = edge_rows
            .iter()
            .map(|row| EdgeFact {
                src: row.src_id,
                dst: row.dst_id,
                kind: row.kind.clone(),
            })
            .collect();
        Self {
            adjacency: Snapshot::new(facts, adjacency),
            by_id: rows.into_iter().map(|row| (row.id, row)).collect(),
            edges: edge_rows,
            nodes_complete,
            edges_complete,
        }
    }

    /// The published fact for `id`; `None` means this generation's snapshot does not hold the node.
    fn node(&self, id: i64) -> Option<&BlastNodeRow> {
        self.by_id.get(&id)
    }

    /// Whether the cached adjacency is the whole graph's: both reads stopped short of their caps.
    fn complete(&self) -> bool {
        self.nodes_complete && self.edges_complete
    }

    /// Every `calls`/`imports` row whose source is `src`.
    ///
    /// [`BlastEdges`] orders by `(src_id, dst_id, kind)`, so one source's rows are a contiguous run
    /// and two partitions find them — no index of 400 000 entries per generation.
    fn edges_from(&self, src: i64) -> &[BlastEdgeRow] {
        let start = self.edges.partition_point(|edge| edge.src_id < src);
        let end = self.edges.partition_point(|edge| edge.src_id <= src);
        &self.edges[start..end]
    }

    /// The edge kind that first reached `member` at `hop`.
    ///
    /// The domain walk keeps the hop and not the edge behind it, so it is recovered here from the
    /// cached adjacency: an edge `(src = member, dst = x)` where `x` sits one hop nearer the seed.
    /// The order is fixed so two identical requests cannot disagree — [`BLAST_KINDS`] order first
    /// (`calls` outranks `imports`), then the lowest `x` — and `None` when no cached edge explains
    /// the hop (an adjacency cut at its cap) rather than a guessed kind.
    fn via(&self, hops: &BTreeMap<i64, u16>, member: i64, hop: u16) -> Option<&str> {
        let nearer = hop.checked_sub(1)?;
        let mut best: Option<(usize, i64, &str)> = None;
        for edge in self.edges_from(member) {
            if hops.get(&edge.dst_id).copied() != Some(nearer) {
                continue;
            }
            let Some(rank) = BLAST_KINDS.iter().position(|kind| *kind == edge.kind) else {
                continue;
            };
            let candidate = (rank, edge.dst_id, edge.kind.as_str());
            if best.is_none_or(|best| candidate < best) {
                best = Some(candidate);
            }
        }
        best.map(|(_, _, kind)| kind)
    }
}

/// At most [`CACHE_CAPACITY`] generations of blast facts, oldest evicted first.
///
/// Keyed by `(project, generation)` and never by project alone: a publish landing between two
/// requests must produce a new entry, so the previous graph can never be served under the new
/// generation's name.
pub struct HealthCache {
    entries: VecDeque<CachedGeneration>,
}

struct CachedGeneration {
    project: ProjectId,
    generation: String,
    snapshot: Arc<HealthSnapshot>,
}

impl HealthCache {
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: VecDeque::new(),
        }
    }

    /// The snapshot for exactly this `(project, generation)`, or `None`.
    fn get(&self, project: &ProjectId, generation: &str) -> Option<Arc<HealthSnapshot>> {
        self.entries
            .iter()
            .find(|entry| &entry.project == project && entry.generation == generation)
            .map(|entry| Arc::clone(&entry.snapshot))
    }

    /// Insert one generation, replacing an identical key and evicting the oldest beyond the cap.
    fn insert(&mut self, project: ProjectId, generation: String, snapshot: Arc<HealthSnapshot>) {
        self.entries
            .retain(|entry| entry.project != project || entry.generation != generation);
        self.entries.push_back(CachedGeneration {
            project,
            generation,
            snapshot,
        });
        while self.entries.len() > CACHE_CAPACITY {
            self.entries.pop_front();
        }
    }
}

impl Default for HealthCache {
    fn default() -> Self {
        Self::new()
    }
}

/// The cache mutex, recovered rather than unwrapped.
///
/// A panicking request poisons the lock, and answering every later request with a 500 would turn
/// one failure into an outage. A poisoned cache is a miss: its entries are dropped, so the next
/// request rebuilds them from the store instead of trusting a snapshot a panic may have left half
/// inserted.
fn lock(cache: &Mutex<HealthCache>) -> MutexGuard<'_, HealthCache> {
    match cache.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            let mut guard = poisoned.into_inner();
            guard.entries.clear();
            guard
        }
    }
}

/// The generation the store currently serves and its blast facts, or `None` when the store serves
/// no generation at all.
///
/// The build happens outside the lock — a whole-graph read must not stall the other routes — and
/// the key is re-checked before the insert, so two requests racing on one publish end up sharing
/// the first snapshot instead of answering from two copies of it.
fn load(
    reader: &SqliteReader,
    cache: &Mutex<HealthCache>,
    project: &ProjectId,
) -> Result<Option<(String, Arc<HealthSnapshot>)>, AppError> {
    let Some(generation) = reader.meta_for()?.generation else {
        return Ok(None);
    };
    if let Some(hit) = lock(cache).get(project, &generation) {
        return Ok(Some((generation, hit)));
    }
    let nodes = reader.blast_nodes()?;
    let edges = reader.blast_edges()?;
    let built = Arc::new(HealthSnapshot::new(nodes, edges));
    let mut entries = lock(cache);
    let snapshot = match entries.get(project, &generation) {
        Some(inserted) => inserted,
        None => {
            entries.insert(project.clone(), generation.clone(), Arc::clone(&built));
            built
        }
    };
    Ok(Some((generation, snapshot)))
}

/// `graph/health`: cycles, hubs and orphans from the published columns, plus the census they are
/// counted against.
pub fn health(
    config: &AppConfig,
    cache: &Mutex<HealthCache>,
    project: &ProjectId,
) -> Result<Value, ApiError> {
    let page = with_store(config, |reader| {
        let Some((generation, snapshot)) = load(reader, cache, project)? else {
            return Ok(None);
        };
        let census = reader.health_census()?;
        let cycles = reader.cycles(CYCLES_LIMIT as i64)?;
        let hubs = reader.hub_rows(HUBS_LIMIT as i64)?;
        let hub_total = reader.hub_count()?;
        Ok(Some(health_json(
            &generation,
            &snapshot,
            &census,
            &cycles,
            &hubs,
            hub_total,
        )))
    })?;
    page.ok_or(ApiError::NotIndexed)
}

/// `graph/health/orphans`: one page of the candidate list, filtered in memory by `q`.
pub fn orphans(
    config: &AppConfig,
    cache: &Mutex<HealthCache>,
    project: &ProjectId,
    query: &OrphansQuery,
) -> Result<Value, ApiError> {
    let page = with_store(config, |reader| {
        let Some((generation, snapshot)) = load(reader, cache, project)? else {
            return Ok(None);
        };
        let candidates = reader.orphan_candidates(ORPHAN_CANDIDATES as i64)?;
        Ok(Some(orphans_json(
            &generation,
            &candidates,
            &snapshot,
            query,
        )))
    })?;
    page.ok_or(ApiError::NotIndexed)
}

/// `graph/node/:id/blast`: who depends on one node, how far away, and which tests that change
/// reaches.
pub fn blast(
    config: &AppConfig,
    cache: &Mutex<HealthCache>,
    project: &ProjectId,
    id: i64,
    query: &BlastQuery,
) -> Result<Value, ApiError> {
    // The inner `Result` keeps two layers apart: a failed read is an `AppError` (409 when the store
    // has no generation, 500 otherwise), while an id the published graph does not hold is a 404 and
    // not a failure to read at all.
    let page = with_store(config, |reader| {
        blast_page(reader, cache, project, id, query)
    })?;
    page?.ok_or(ApiError::NotIndexed)
}

fn blast_page(
    reader: &SqliteReader,
    cache: &Mutex<HealthCache>,
    project: &ProjectId,
    id: i64,
    query: &BlastQuery,
) -> Result<Result<Option<Value>, ApiError>, AppError> {
    let Some((generation, snapshot)) = load(reader, cache, project)? else {
        return Ok(Ok(None));
    };
    let Some(node) = snapshot.node(id) else {
        return Ok(Err(ApiError::NotFound));
    };
    // The node facts carry no `name`, so the one name this payload needs is one statement by the
    // unique `qn` — never a lookup per row.
    let name = reader.find_by_qn(&node.qn)?.map(|row| row.name);
    let metrics = reader.metrics_for(id)?;
    let cycle_size = match &metrics {
        Some(metrics) if metrics.in_cycle => match metrics.scc_id {
            Some(scc_id) => Some(reader.cycle_size(scc_id)?),
            None => None,
        },
        _ => None,
    };
    Ok(Ok(Some(blast_json(
        &generation,
        &snapshot,
        node,
        name.as_deref(),
        metrics.as_ref(),
        cycle_size,
        query,
    ))))
}

/// `"eq"` only when a list reached its whole total, so the total beside it is not a floor.
///
/// Every caller passes the rows it can see and the census it was drawn from, so a cap that bit
/// answers `"gte"` without a second count.
fn relation(listed: usize, total: i64) -> &'static str {
    if listed as i64 == total { "eq" } else { "gte" }
}

/// `"eq"` only when a capped scan returned fewer rows than its cap — the same claim as [`relation`]
/// for a list whose total is a census rather than a length.
fn scan_relation(scanned: usize, cap: usize) -> &'static str {
    if scanned < cap { "eq" } else { "gte" }
}

/// `ce / (ca + ce)` for a hub row.
///
/// The hub predicate's `ca >= HUB_MIN_FAN_IN` bound is what makes the denominator non-zero, so the
/// ratio is total over every row the list contains and is never a `0.0` standing in for unmeasured.
fn hub_instability(hub: &HubRow) -> f64 {
    hub.ce as f64 / (hub.ca + hub.ce) as f64
}

/// Where a cycle member is published: the cached fact when this snapshot holds it, else the row's
/// own `file`/`line`.
///
/// A member is never reported as having no location when the store published one, and the cached
/// fact wins so a member's path agrees with the `dependents` and `orphans` payloads of the same
/// generation.
fn member_location<'a>(snapshot: &'a HealthSnapshot, member: &'a CycleMember) -> (&'a str, i64) {
    match snapshot.node(member.id) {
        Some(fact) => (fact.path.as_str(), fact.start_line),
        None => (member.file.as_str(), member.line),
    }
}

fn health_json(
    generation: &str,
    snapshot: &HealthSnapshot,
    census: &HealthCensus,
    cycles: &[CycleRow],
    hubs: &[HubRow],
    hub_total: i64,
) -> Value {
    let cycle_items: Vec<Value> = cycles
        .iter()
        .map(|cycle| cycle_json(snapshot, cycle))
        .collect();
    let hub_items: Vec<Value> = hubs.iter().map(|hub| hub_json(snapshot, hub)).collect();
    json!({
        "generation": generation,
        "basis": {
            "schema": HEALTH_SCHEMA,
            "cycle_source": "scc_id",
            "coupling_source": "ca/ce",
            "hub_filter": {"min_fan_in": HUB_MIN_FAN_IN, "max_instability": HUB_MAX_INSTABILITY},
            "blast": {
                "nodes": snapshot.by_id.len(),
                "edges": snapshot.edges.len(),
                "complete": snapshot.complete(),
            },
        },
        "totals": {
            "cycles": census.cycles,
            "cycle_nodes": census.cycle_nodes,
            "orphans": census.orphans,
            "hubs": hub_total,
        },
        "relations": {
            "cycles": relation(cycle_items.len(), census.cycles),
            "hubs": relation(hub_items.len(), hub_total),
            // The candidate list is not read here: its predicate is the census's, so a total within
            // the cap is exactly the list the other route would return.
            "orphans": scan_relation(usize::try_from(census.orphans).unwrap_or(usize::MAX), ORPHAN_CANDIDATES),
        },
        "limits": {
            "cycles": CYCLES_LIMIT,
            "hubs": HUBS_LIMIT,
            "members_per_cycle": MEMBERS_PER_CYCLE,
            "orphan_candidates": ORPHAN_CANDIDATES,
        },
        "cycles": cycle_items,
        "hubs": hub_items,
    })
}

fn cycle_json(snapshot: &HealthSnapshot, cycle: &CycleRow) -> Value {
    let members: Vec<Value> = cycle
        .members
        .iter()
        .take(MEMBERS_PER_CYCLE)
        .map(|member| {
            let (path, start_line) = member_location(snapshot, member);
            json!({
                "id": member.id, "qn": member.qn, "kind": member.kind,
                "path": path, "start_line": start_line,
            })
        })
        .collect();
    // A component's files are what its members' paths say: "this cycle lives in one file" reads
    // very differently from "this cycle crosses four", and the count comes from rows already read.
    let mut files: Vec<&str> = cycle
        .members
        .iter()
        .map(|member| member_location(snapshot, member).0)
        .collect();
    files.sort_unstable();
    files.dedup();
    json!({
        "scc_id": cycle.scc_id,
        "size": cycle.size,
        "crosses_files": files.len() > 1,
        "members": members,
        "members_truncated": cycle.members.len() > MEMBERS_PER_CYCLE,
    })
}

fn hub_json(snapshot: &HealthSnapshot, hub: &HubRow) -> Value {
    json!({
        "id": hub.id, "qn": hub.qn, "kind": hub.kind, "path": hub.path,
        "start_line": hub.start_line,
        "in_degree": hub.in_degree, "out_degree": hub.out_degree,
        "ca": hub.ca, "ce": hub.ce,
        "instability": hub_instability(hub),
        // `total` is exact whatever `members` does, and a limit of 0 keeps fifty hubs' worth of
        // members from being materialised just to be counted.
        "blast_size": snapshot.adjacency.blast(hub.id, 0).total,
    })
}

fn orphans_json(
    generation: &str,
    candidates: &[OrphanRow],
    snapshot: &HealthSnapshot,
    query: &OrphansQuery,
) -> Value {
    // Trimming before matching is what makes a filter typed with a stray space still useful; an
    // empty pattern is not a filter at all.
    let needle = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_lowercase);
    let filtered: Vec<&OrphanRow> = candidates
        .iter()
        .filter(|row| match &needle {
            None => true,
            Some(needle) => {
                row.qn.to_lowercase().contains(needle) || row.file.to_lowercase().contains(needle)
            }
        })
        .collect();
    let total = filtered.len();
    let offset = query.after.unwrap_or(0);
    let items: Vec<Value> = filtered
        .iter()
        .skip(offset)
        .take(query.limit)
        .map(|row| orphan_json(row, snapshot))
        .collect();
    let next = offset.saturating_add(query.limit);
    json!({
        "generation": generation,
        "total": total,
        "relation": scan_relation(candidates.len(), ORPHAN_CANDIDATES),
        "items": items,
        "next": (next < total).then(|| next.to_string()),
    })
}

/// One orphan candidate. `end_line` is the only field the row does not carry, so it comes from the
/// same generation's node facts and stays `null` — never a repeated `start_line` — when this
/// snapshot does not hold that id.
fn orphan_json(row: &OrphanRow, snapshot: &HealthSnapshot) -> Value {
    json!({
        "id": row.id, "qn": row.qn, "kind": row.kind,
        "path": row.file, "start_line": row.line,
        "end_line": snapshot.node(row.id).map(|fact| fact.end_line),
    })
}

fn blast_json(
    generation: &str,
    snapshot: &HealthSnapshot,
    node: &BlastNodeRow,
    name: Option<&str>,
    metrics: Option<&NodeMetrics>,
    cycle_size: Option<i64>,
    query: &BlastQuery,
) -> Value {
    // One member past the page, plus the seed the walk always includes: that is what tells an exact
    // page from a truncated one without materialising the whole closure.
    let raw = snapshot
        .adjacency
        .blast(node.id, query.limit.saturating_add(2));
    let hops: BTreeMap<i64, u16> = raw.members.iter().copied().collect();
    // Members are ordered by hop, so a `depth` cut is a prefix and the last row kept carries
    // `max_hop` for what the payload actually shows.
    let mut kept: Vec<(i64, u16)> = raw
        .members
        .iter()
        .copied()
        .filter(|&(id, hop)| id != node.id && query.depth.is_none_or(|depth| hop <= depth))
        .collect();
    kept.truncate(query.limit);
    // `total` counts every dependant the walk reached, so the page is short of it whenever the cap
    // bit *or* `depth` cut a deeper hop. Reporting `truncated: false` beside "40 dependants, 3 rows"
    // is the one shape a reader cannot tell from a complete answer.
    let truncated = raw.total > kept.len();
    let max_hop = kept.last().map_or(0, |&(_, hop)| hop);
    let items: Vec<Value> = kept
        .iter()
        .filter_map(|&(id, hop)| {
            // A member the snapshot does not hold cannot occur — the walk only reports ids it was
            // built from — so this is the fact lookup, not a filter.
            snapshot.node(id).map(|fact| {
                json!({
                    "id": fact.id, "qn": fact.qn, "kind": fact.kind, "path": fact.path,
                    "start_line": fact.start_line, "hop": hop,
                    "via": snapshot.via(&hops, id, hop),
                    "is_test": fact.is_test,
                })
            })
        })
        .collect();
    let tests: Vec<Value> = snapshot
        .adjacency
        .reachable_tests(&raw, raw.members.len())
        .into_iter()
        .filter(|&(_, hop)| query.depth.is_none_or(|depth| hop <= depth))
        .take(query.limit)
        .filter_map(|(id, hop)| {
            snapshot.node(id).map(|fact| {
                json!({
                    "id": fact.id, "qn": fact.qn, "path": fact.path,
                    "start_line": fact.start_line, "hop": hop,
                })
            })
        })
        .collect();
    json!({
        "generation": generation,
        "node": {
            "id": node.id, "qn": node.qn, "kind": node.kind, "name": name,
            "path": node.path, "start_line": node.start_line, "end_line": node.end_line,
            "is_test": node.is_test,
        },
        "metrics": metrics.map_or(Value::Null, |metrics| {
            metrics_json(metrics, cycle_of(metrics, cycle_size))
        }),
        "dependents": {
            "items": items,
            // `total` already excludes the seed and is exact whatever the cap did to `members`.
            "total": raw.total,
            // The count is the whole graph's only when both adjacency reads were.
            "relation": if snapshot.complete() { "eq" } else { "gte" },
            "truncated": truncated,
            "max_hop": max_hop,
            "kinds": BLAST_KINDS,
        },
        "tests": tests,
        "entry_points": [],
        "absence": {"entry_points": ENTRY_POINTS_ABSENCE},
    })
}

fn metrics_json(metrics: &NodeMetrics, cycle: Value) -> Value {
    json!({
        "in_degree": metrics.in_degree,
        "out_degree": metrics.out_degree,
        "ca": metrics.ca,
        "ce": metrics.ce,
        "instability": metrics.instability(),
        "tested_depth": metrics.tested_depth,
        "cycle": cycle,
    })
}

/// `{scc_id, size}` for a node the publish marked `in_cycle`, `null` otherwise.
///
/// The size is [`sangkar_store::read::blast::cycle_size`]'s count, so the payload never has to list
/// a component to say how big it is; `null` rather than `0` when the row names no component.
fn cycle_of(metrics: &NodeMetrics, size: Option<i64>) -> Value {
    match (metrics.in_cycle, metrics.scc_id, size) {
        (true, Some(scc_id), Some(size)) => json!({"scc_id": scc_id, "size": size}),
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webui::api::BLAST_DEPENDENTS_MAX;
    use sangkar_store::read::blast::{BlastEdgeRow, BlastEdges, BlastNodeRow, BlastNodes};
    use sangkar_store::read::health::{CycleMember, CycleRow, HealthCensus};

    fn node(id: i64, path: &str) -> BlastNodeRow {
        BlastNodeRow {
            id,
            qn: format!("{path}::symbol_{id}"),
            kind: "function".to_owned(),
            path: path.to_owned(),
            start_line: id * 10,
            end_line: id * 10 + 5,
            is_test: id == 4,
        }
    }

    fn edge(src: i64, dst: i64, kind: &str) -> BlastEdgeRow {
        BlastEdgeRow {
            src_id: src,
            dst_id: dst,
            kind: kind.to_owned(),
        }
    }

    fn snapshot(nodes: Vec<BlastNodeRow>, edges: Vec<BlastEdgeRow>) -> HealthSnapshot {
        HealthSnapshot::new(
            BlastNodes {
                rows: nodes,
                complete: true,
            },
            BlastEdges {
                rows: edges,
                complete: true,
            },
        )
    }

    /// `2` calls `1`, `3` imports `1`, `4` calls `2`, `5` checks `2` by `imports` and `3` by
    /// `calls`: one diamond whose `via` must answer the `calls` edge, not the lowest id.
    fn diamond() -> HealthSnapshot {
        snapshot(
            vec![
                node(1, "src/a.rs"),
                node(2, "src/a.rs"),
                node(3, "src/b.rs"),
                node(4, "tests/t.rs"),
                node(5, "src/b.rs"),
            ],
            vec![
                edge(2, 1, "calls"),
                edge(3, 1, "imports"),
                edge(4, 2, "calls"),
                edge(5, 2, "imports"),
                edge(5, 3, "calls"),
            ],
        )
    }

    fn member(id: i64, file: &str) -> CycleMember {
        CycleMember {
            id,
            qn: format!("{file}::m{id}"),
            kind: "function".to_owned(),
            file: file.to_owned(),
            line: id,
        }
    }

    fn cycle(scc_id: i64, size: i64, members: Vec<CycleMember>) -> CycleRow {
        CycleRow {
            scc_id,
            size,
            members,
        }
    }

    fn census(cycles: i64, cycle_nodes: i64, orphans: i64) -> HealthCensus {
        HealthCensus {
            cycles,
            cycle_nodes,
            orphans,
            coupling_nodes: 0,
        }
    }

    fn hub(id: i64, ca: i64, ce: i64) -> HubRow {
        let fact = node(id, "src/a.rs");
        HubRow {
            id,
            qn: fact.qn,
            kind: fact.kind,
            path: fact.path,
            start_line: fact.start_line,
            in_degree: ca,
            out_degree: ce,
            ca,
            ce,
        }
    }

    fn metrics(in_degree: i64, out_degree: i64, ca: i64, ce: i64) -> NodeMetrics {
        NodeMetrics {
            node_id: 1,
            in_degree,
            out_degree,
            is_entry: false,
            tested_depth: None,
            reachable_count: None,
            ca,
            ce,
            scc_id: None,
            in_cycle: false,
        }
    }

    fn query(depth: Option<u16>, limit: usize) -> BlastQuery {
        BlastQuery { depth, limit }
    }

    fn orphans_query(q: Option<&str>, after: Option<usize>, limit: usize) -> OrphansQuery {
        OrphansQuery {
            q: q.map(str::to_owned),
            after,
            limit,
        }
    }

    #[test]
    fn cycles_slice_members_and_report_crossing_files() {
        let crossing: Vec<CycleMember> = (1..=14)
            .map(|id| member(id, if id % 2 == 0 { "src/a.rs" } else { "src/b.rs" }))
            .collect();
        let single = vec![member(21, "src/c.rs"), member(22, "src/c.rs")];
        let page = health_json(
            "gen-1",
            &diamond(),
            &census(2, 16, 0),
            &[cycle(7, 14, crossing), cycle(8, 2, single)],
            &[],
            0,
        );
        let first = &page["cycles"][0];
        assert_eq!(first["size"], 14);
        assert_eq!(
            first["members"].as_array().unwrap().len(),
            MEMBERS_PER_CYCLE
        );
        assert_eq!(first["members_truncated"], true);
        assert_eq!(first["crosses_files"], true);
        assert_eq!(first["members"][0]["id"], 1);
        // The cached fact wins, so a member's location agrees with the rest of the generation.
        assert_eq!(first["members"][0]["path"], "src/a.rs");
        assert_eq!(first["members"][0]["start_line"], 10);
        let second = &page["cycles"][1];
        assert_eq!(second["members_truncated"], false);
        assert_eq!(second["crosses_files"], false);
        // A member the snapshot does not hold keeps the location its own row published.
        assert_eq!(second["members"][0]["path"], "src/c.rs");
        assert_eq!(second["members"][0]["start_line"], 21);
        assert_eq!(page["limits"]["members_per_cycle"], MEMBERS_PER_CYCLE);
    }

    #[test]
    fn relation_flags_are_eq_only_when_the_cap_did_not_bite() {
        let cycles: Vec<CycleRow> = (0..3)
            .map(|id| cycle(id, 1, vec![member(1, "a")]))
            .collect();
        let exact = health_json("gen-1", &diamond(), &census(3, 3, 7), &cycles, &[], 0);
        assert_eq!(exact["relations"]["cycles"], "eq");
        assert_eq!(exact["relations"]["hubs"], "eq");
        assert_eq!(exact["relations"]["orphans"], "eq");
        assert_eq!(exact["totals"]["cycles"], 3);

        let filled: Vec<CycleRow> = (0..CYCLES_LIMIT as i64)
            .map(|id| cycle(id, 1, vec![member(1, "a")]))
            .collect();
        let capped = health_json(
            "gen-1",
            &diamond(),
            &census(CYCLES_LIMIT as i64 + 40, 140, ORPHAN_CANDIDATES as i64),
            &filled,
            &[],
            0,
        );
        assert_eq!(capped["relations"]["cycles"], "gte");
        assert_eq!(capped["relations"]["orphans"], "gte");
        assert_eq!(capped["relations"]["hubs"], "eq");
        assert_eq!(relation(50, 120), "gte");
        assert_eq!(relation(120, 120), "eq");
        assert_eq!(
            scan_relation(ORPHAN_CANDIDATES - 1, ORPHAN_CANDIDATES),
            "eq"
        );
        assert_eq!(scan_relation(ORPHAN_CANDIDATES, ORPHAN_CANDIDATES), "gte");
    }

    #[test]
    fn hubs_carry_instability_and_an_exact_blast_size() {
        let page = health_json(
            "gen-1",
            &diamond(),
            &census(0, 0, 0),
            &[],
            &[hub(1, 3, 1), hub(99, 25, 0)],
            2,
        );
        let first = &page["hubs"][0];
        assert_eq!(first["instability"], 0.25);
        // `5` reaches `1` through `2`, so the seed's closure is `2`, `3`, `4` and `5`.
        assert_eq!(first["blast_size"], 4);
        // A hub with no fact in the snapshot still reports the size the walk found: zero.
        assert_eq!(page["hubs"][1]["instability"], 0.0);
        assert_eq!(page["hubs"][1]["blast_size"], 0);
        assert_eq!(page["relations"]["hubs"], "eq");
        assert_eq!(page["basis"]["hub_filter"]["min_fan_in"], HUB_MIN_FAN_IN);
        assert_eq!(page["basis"]["schema"], HEALTH_SCHEMA);
        assert_eq!(page["basis"]["blast"]["nodes"], 5);
        assert_eq!(page["basis"]["blast"]["edges"], 5);
        assert_eq!(page["basis"]["blast"]["complete"], true);
    }

    #[test]
    fn orphans_filter_page_and_resolve_end_line_from_the_snapshot() {
        let candidates = vec![
            OrphanRow {
                id: 1,
                qn: "src/a.rs::symbol_1".to_owned(),
                kind: "function".to_owned(),
                file: "src/a.rs".to_owned(),
                line: 10,
            },
            OrphanRow {
                id: 2,
                qn: "src/other.rs::lonely".to_owned(),
                kind: "method".to_owned(),
                file: "src/other.rs".to_owned(),
                line: 4,
            },
            OrphanRow {
                id: 99,
                qn: "src/gone.rs::absent".to_owned(),
                kind: "function".to_owned(),
                file: "src/gone.rs".to_owned(),
                line: 7,
            },
        ];
        let all = orphans_json(
            "gen-1",
            &candidates,
            &diamond(),
            &orphans_query(None, None, 100),
        );
        assert_eq!(all["total"], 3);
        assert_eq!(all["relation"], "eq");
        assert_eq!(all["items"][0]["path"], "src/a.rs");
        assert_eq!(all["items"][0]["end_line"], 15);
        assert_eq!(all["items"][2]["end_line"], Value::Null);
        assert_eq!(all["next"], Value::Null);

        let filtered = orphans_json(
            "gen-1",
            &candidates,
            &diamond(),
            &orphans_query(Some("  LONELY "), None, 1),
        );
        assert_eq!(filtered["total"], 1);
        assert_eq!(filtered["items"].as_array().unwrap().len(), 1);
        assert_eq!(filtered["items"][0]["id"], 2);

        let paged = orphans_json(
            "gen-1",
            &candidates,
            &diamond(),
            &orphans_query(Some("src/"), Some(2), 1),
        );
        assert_eq!(paged["total"], 3);
        assert_eq!(paged["items"][0]["id"], 99);
        assert_eq!(paged["next"], Value::Null);

        let first_page = orphans_json(
            "gen-1",
            &candidates,
            &diamond(),
            &orphans_query(None, None, 2),
        );
        assert_eq!(first_page["next"], "2");
    }

    #[test]
    fn blast_lists_dependents_without_the_seed_and_names_the_absence() {
        let snapshot = diamond();
        let seed = snapshot.node(1).unwrap();
        let body = blast_json(
            "gen-1",
            &snapshot,
            seed,
            Some("symbol_1"),
            Some(&metrics(5, 0, 1, 0)),
            None,
            &query(None, BLAST_DEPENDENTS_MAX),
        );
        assert_eq!(body["generation"], "gen-1");
        assert_eq!(body["node"]["name"], "symbol_1");
        assert_eq!(body["node"]["end_line"], 15);
        let items = body["dependents"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 4);
        assert!(items.iter().all(|item| item["id"] != 1));
        assert_eq!(items[0]["id"], 2);
        assert_eq!(items[0]["via"], "calls");
        assert_eq!(items[1]["id"], 3);
        assert_eq!(items[1]["via"], "imports");
        assert_eq!(items[2]["id"], 4);
        assert_eq!(items[2]["hop"], 2);
        assert_eq!(items[2]["is_test"], true);
        assert_eq!(items[3]["id"], 5);
        assert_eq!(body["dependents"]["total"], 4);
        assert_eq!(body["dependents"]["relation"], "eq");
        assert_eq!(body["dependents"]["truncated"], false);
        assert_eq!(body["dependents"]["max_hop"], 2);
        assert_eq!(body["dependents"]["kinds"], json!(BLAST_KINDS));
        assert_eq!(body["tests"].as_array().unwrap().len(), 1);
        assert_eq!(body["tests"][0]["hop"], 2);
        assert_eq!(body["entry_points"], json!([]));
        assert_eq!(body["absence"]["entry_points"], ENTRY_POINTS_ABSENCE);
        assert_eq!(body["metrics"]["instability"], 0.0);
        assert_eq!(body["metrics"]["cycle"], Value::Null);
    }

    #[test]
    fn blast_honours_depth_page_and_via_tie_break() {
        let snapshot = diamond();
        let seed = snapshot.node(1).unwrap();
        let shallow = blast_json(
            "gen-1",
            &snapshot,
            seed,
            None,
            None,
            None,
            &query(Some(1), BLAST_DEPENDENTS_MAX),
        );
        assert_eq!(shallow["dependents"]["items"].as_array().unwrap().len(), 2);
        assert_eq!(shallow["dependents"]["max_hop"], 1);
        // `total` is the whole closure, not the part the depth cut kept.
        assert_eq!(shallow["dependents"]["total"], 4);
        // Two rows against a total of four is a short page whatever cut it, so the flag says so.
        assert_eq!(shallow["dependents"]["truncated"], true);
        assert_eq!(shallow["metrics"], Value::Null);

        // Exactly the page's worth of dependents is not a truncation; one fewer is.
        let exact = blast_json("gen-1", &snapshot, seed, None, None, None, &query(None, 4));
        assert_eq!(exact["dependents"]["truncated"], false);
        let cut = blast_json("gen-1", &snapshot, seed, None, None, None, &query(None, 3));
        assert_eq!(cut["dependents"]["truncated"], true);
        assert_eq!(cut["dependents"]["items"].as_array().unwrap().len(), 3);
        assert_eq!(cut["dependents"]["max_hop"], 2);

        // `5` reaches `2` by `imports` and `3` by `calls`: the kind decides, not the lower id.
        let tie = blast_json(
            "gen-1",
            &snapshot,
            snapshot.node(1).unwrap(),
            None,
            None,
            None,
            &query(None, BLAST_DEPENDENTS_MAX),
        );
        let five = tie["dependents"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == 5)
            .unwrap();
        assert_eq!(five["via"], "calls");
        assert_eq!(five["hop"], 2);
    }

    #[test]
    fn a_cut_adjacency_makes_every_total_a_lower_bound() {
        // The same graph, read with both caps bitten: the counts are floors, not totals.
        let cut = HealthSnapshot::new(
            BlastNodes {
                rows: (1..=5).map(|id| node(id, "src/a.rs")).collect(),
                complete: false,
            },
            BlastEdges {
                rows: vec![edge(2, 1, "calls")],
                complete: false,
            },
        );
        let body = blast_json(
            "gen-1",
            &cut,
            cut.node(1).unwrap(),
            None,
            None,
            None,
            &query(None, BLAST_DEPENDENTS_MAX),
        );
        assert_eq!(body["dependents"]["relation"], "gte");
        let page = health_json("gen-1", &cut, &census(0, 0, 0), &[], &[], 0);
        assert_eq!(page["basis"]["blast"]["complete"], false);
        assert_eq!(page["relations"]["cycles"], "eq");
    }

    #[test]
    fn unmeasured_coupling_is_null_and_a_cycle_carries_its_size() {
        let snapshot = diamond();
        let mut in_cycle = metrics(2, 2, 0, 0);
        in_cycle.in_cycle = true;
        in_cycle.scc_id = Some(11);
        in_cycle.tested_depth = Some(0);
        let body = blast_json(
            "gen-1",
            &snapshot,
            snapshot.node(1).unwrap(),
            None,
            Some(&in_cycle),
            Some(4),
            &query(None, 1),
        );
        assert_eq!(body["metrics"]["instability"], Value::Null);
        assert_eq!(body["metrics"]["tested_depth"], 0);
        assert_eq!(body["metrics"]["cycle"], json!({"scc_id": 11, "size": 4}));
        assert_eq!(
            blast_json(
                "gen-1",
                &snapshot,
                snapshot.node(1).unwrap(),
                None,
                Some(&in_cycle),
                None,
                &query(None, 1),
            )["metrics"]["cycle"],
            Value::Null
        );
    }

    #[test]
    fn a_cache_keeps_four_generations_and_a_poisoned_lock_is_a_miss() {
        let project = ProjectId::from_canonical_root("/fixtures/cache");
        let other = ProjectId::from_canonical_root("/fixtures/other");
        let mut cache = HealthCache::new();
        for generation in ["g1", "g2", "g3", "g4"] {
            cache.insert(project.clone(), generation.to_owned(), Arc::new(diamond()));
        }
        assert!(cache.get(&project, "g1").is_some());
        cache.insert(project.clone(), "g5".to_owned(), Arc::new(diamond()));
        assert!(cache.get(&project, "g1").is_none());
        assert!(cache.get(&project, "g5").is_some());
        assert!(cache.get(&other, "g5").is_none());

        let cache = Mutex::new(HealthCache::new());
        cache
            .lock()
            .unwrap()
            .insert(project.clone(), "g1".to_owned(), Arc::new(diamond()));
        let poisoned = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let _guard = cache.lock().unwrap();
                    panic!("poison the cache");
                })
                .join()
                .unwrap_err();
            cache.lock().is_err()
        });
        assert!(
            poisoned,
            "the lock must be poisoned for this test to mean anything"
        );
        // A poisoned cache answers a miss and stays usable instead of failing every request.
        assert!(lock(&cache).get(&project, "g1").is_none());
        assert_eq!(lock(&cache).entries.len(), 0);
    }
}
