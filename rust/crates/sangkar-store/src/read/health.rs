//! The graph's health answers: dependency cycles, the symbols nothing calls, and the census a
//! `summary` health section quotes (`DATABASE.md` §3.4).
//!
//! There is no `src/shared/store/read/health.ts` to port. The TypeScript reader never computed
//! coupling, components or orphans, so these four statements are new and every column they read is
//! written once per publish by the indexer's health pass
//! (`crates/sangkar-index/src/persist/health.rs`). That is also why they are absent from
//! `tests/reader_golden.rs`'s method list, whose oracle is the reference's own answers.
//!
//! The definitions are restated here once, because a reader that re-derived them would answer a
//! different question:
//!
//! - **Coupling** is `('calls','imports','inherits','implements')` only. `contains` is containment
//!   and `tested_by` is derived, so neither is a dependency (`migrations/raw/0004_graph_health.sql`).
//! - **A cycle** is a component of more than one member, or a single member with a self-loop. The
//!   census counts both, and [`cycles`] lists both: a self-loop is a cycle the caller asked about,
//!   and a list that silently stopped at the multi-member ones would disagree with its own total.
//! - **An orphan candidate** is public surface nothing calls: a `function`/`method`, not a test,
//!   with `ca = 0`, and not one of the names a framework or a runtime calls for you. It is a
//!   candidate, not a fact, because a name-based graph cannot see a call made by reflection or by
//!   configuration.
//! - **Unmeasured stays unmeasured.** Every statement here joins `node_metrics`, so a node the
//!   publish never measured is in none of the lists rather than in the zero column.
//!
//! The row structs carry no `serde` derives: this crate does not depend on `serde`, so the crate
//! that serialises a payload adds the attributes it needs for these rows.

use rusqlite::{Row, params, params_from_iter};
use sangkar_core::errors::AppError;

use crate::db::Conn;
use crate::read::coverage::collect;
use crate::read::nodes::{placeholders, query_failed};

/// One dependency component: a cycle of two or more members, or one member that calls itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleRow {
    /// `node_metrics.scc_id`; one id per component, stable within a publish.
    pub scc_id: i64,
    /// The component's member count, read off the same statement that listed the members.
    pub size: i64,
    /// The members, ordered by `qn`.
    pub members: Vec<CycleMember>,
}

/// One symbol inside a [`CycleRow`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleMember {
    pub id: i64,
    pub qn: String,
    pub kind: String,
    /// `file.path` of the defining file.
    pub file: String,
    /// The line the declaration starts on.
    pub line: i64,
}

/// One symbol nothing calls: the candidate a reviewer asks "is this dead?" about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrphanRow {
    pub id: i64,
    pub qn: String,
    pub kind: String,
    /// `file.path` of the defining file.
    pub file: String,
    /// The line the declaration starts on.
    pub line: i64,
}

/// The four totals a health section reports, counted by one statement so they cannot answer about
/// different graphs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthCensus {
    /// Components that are a cycle, self-loops included: identical to the number of distinct
    /// `scc_id`s the publish marked `in_cycle`.
    pub cycles: i64,
    /// Symbols inside those components.
    pub cycle_nodes: i64,
    /// [`orphan_candidates`]' own predicate, counted rather than listed.
    pub orphans: i64,
    /// Symbols with a measured coupling (`ca + ce > 0`), so the rest are "not measured".
    pub coupling_nodes: i64,
}

/// "Nothing calls this", the predicate both [`HealthCensus::orphans`] and [`orphan_candidates`]
/// read, in one copy so a total and the list it counts cannot drift.
///
/// The six names are the entry points every runtime, package manager or test framework calls on its
/// own: reporting them as dead is the false positive that makes a reviewer stop reading the list.
macro_rules! orphan_where {
    () => {
        concat!(
            "n.kind IN ('function', 'method') AND n.is_test = 0 AND m.ca = 0",
            " AND n.name NOT IN ('main', 'index', 'init', 'setup', 'run', 'new')"
        )
    };
}

const CENSUS_KEY: &str = "reader.health.census";
const CENSUS_SQL: &str = concat!(
    "SELECT",
    " (SELECT COUNT(*) FROM (SELECT scc_id FROM node_metrics WHERE in_cycle = 1",
    " AND scc_id IS NOT NULL GROUP BY scc_id)) AS cycles,",
    " (SELECT COUNT(*) FROM node_metrics WHERE in_cycle = 1) AS cycle_nodes,",
    " (SELECT COUNT(*) FROM node_metrics m JOIN node n ON n.id = m.node_id WHERE ",
    orphan_where!(),
    ") AS orphans,",
    " (SELECT COUNT(*) FROM node_metrics WHERE ca > 0 OR ce > 0) AS coupling_nodes"
);

const CYCLES_KEY: &str = "reader.health.cycles";
/// The component list is chosen by `size`/`first_id` and fetched after, so `?1` bounds *components*
/// rather than rows: a component with forty members is one entry, not forty.
/// `MATERIALIZED` evaluates the ranked list once; inline, SQLite would recompute the ranking for
/// every node joined below (36,045,076 VM steps for 1,000 nodes).
const CYCLES_SQL: &str = concat!(
    "WITH comp AS MATERIALIZED (",
    " SELECT m.scc_id AS scc_id, COUNT(*) AS size, MIN(m.node_id) AS first_id",
    " FROM node_metrics m WHERE m.scc_id IS NOT NULL",
    " GROUP BY m.scc_id HAVING MAX(m.in_cycle) = 1",
    " ORDER BY size DESC, first_id ASC LIMIT ?1",
    ")",
    " SELECT comp.scc_id AS scc_id, comp.size AS size, n.id AS id, n.qn AS qn,",
    " n.kind AS kind, f.path AS path, n.start_line AS line",
    " FROM comp JOIN node_metrics m ON m.scc_id = comp.scc_id",
    " JOIN node n ON n.id = m.node_id JOIN file f ON f.id = n.file_id",
    " ORDER BY comp.size DESC, comp.first_id ASC, n.qn ASC"
);

const ORPHANS_KEY: &str = "reader.health.orphans";
const ORPHANS_SQL: &str = concat!(
    "SELECT n.id AS id, n.qn AS qn, n.kind AS kind, f.path AS path, n.start_line AS line",
    " FROM node_metrics m JOIN node n ON n.id = m.node_id JOIN file f ON f.id = n.file_id",
    " WHERE ",
    orphan_where!(),
    " ORDER BY n.qn LIMIT ?1"
);

/// One key for the whole `scc_ids` family: the id list is the caller's, so its `IN (…)` arity is
/// part of the SQL text and cannot be part of a `&'static str` key. The driver's own cache holds the
/// texts and is capped at [`crate::db::STATEMENT_CACHE_CAPACITY`], the same call
/// [`crate::read::coverage::unresolved_for_files`] and `test_gaps` make — the ladder in `nodes.rs`
/// is for kind filters, where "no filter" is a shape of its own.
const SCC_IDS_KEY: &str = "reader.health.sccIds";
const SCC_IDS_SQL: &str = concat!(
    "SELECT m.node_id AS node_id, m.scc_id AS scc_id FROM node_metrics m",
    " WHERE m.node_id IN ("
);

fn cycle_member_row(row: &Row<'_>) -> rusqlite::Result<(i64, i64, CycleMember)> {
    Ok((
        row.get("scc_id")?,
        row.get("size")?,
        CycleMember {
            id: row.get("id")?,
            qn: row.get("qn")?,
            kind: row.get("kind")?,
            file: row.get("path")?,
            line: row.get("line")?,
        },
    ))
}

fn orphan_row(row: &Row<'_>) -> rusqlite::Result<OrphanRow> {
    Ok(OrphanRow {
        id: row.get("id")?,
        qn: row.get("qn")?,
        kind: row.get("kind")?,
        file: row.get("path")?,
        line: row.get("line")?,
    })
}

fn scc_pair(row: &Row<'_>) -> rusqlite::Result<(i64, Option<i64>)> {
    Ok((row.get("node_id")?, row.get("scc_id")?))
}

/// The four health totals in one statement.
pub fn health_census(conn: &Conn) -> Result<HealthCensus, AppError> {
    let mut statement = conn.prepared(CENSUS_KEY, |connection| {
        connection.prepare_cached(CENSUS_SQL)
    })?;
    // Four scalar subqueries and no `FROM`: exactly one row, always.
    statement
        .query_row([], |row| {
            Ok(HealthCensus {
                cycles: row.get("cycles")?,
                cycle_nodes: row.get("cycle_nodes")?,
                orphans: row.get("orphans")?,
                coupling_nodes: row.get("coupling_nodes")?,
            })
        })
        .map_err(|error| query_failed(CENSUS_KEY, &error))
}

/// Dependency components that are a cycle — two or more members, or one member that calls itself —
/// `limit` of them: `size` descending, ties by the smallest member id ascending (so the order is
/// stable within a publish that recomputes `scc_id`s). Members are ordered by `qn`, which is unique.
pub fn cycles(conn: &Conn, limit: i64) -> Result<Vec<CycleRow>, AppError> {
    let flat = collect(
        conn.prepared(CYCLES_KEY, |connection| {
            connection.prepare_cached(CYCLES_SQL)
        })?,
        params![limit],
        CYCLES_KEY,
        cycle_member_row,
    )?;

    // The statement orders every row of a component together, so one pass folds the members back
    // onto their component without a map keyed by `scc_id`.
    let mut components: Vec<CycleRow> = Vec::new();
    for (scc_id, size, member) in flat {
        match components.last_mut() {
            Some(component) if component.scc_id == scc_id => component.members.push(member),
            _ => components.push(CycleRow {
                scc_id,
                size,
                members: vec![member],
            }),
        }
    }
    Ok(components)
}

/// Functions and methods with no dependency edge into them, `limit` of them, ordered by `qn`.
///
/// A node with no `node_metrics` row is not a candidate: "not measured" is not "nothing calls it".
pub fn orphan_candidates(conn: &Conn, limit: i64) -> Result<Vec<OrphanRow>, AppError> {
    collect(
        conn.prepared(ORPHANS_KEY, |connection| {
            connection.prepare_cached(ORPHANS_SQL)
        })?,
        params![limit],
        ORPHANS_KEY,
        orphan_row,
    )
}

/// The component id of every *measured* node in `ids`, ordered by node id.
///
/// `None` inside a pair means the node was measured and lies outside the coupling subgraph; a node
/// absent from the result has no `node_metrics` row at all, which is a different answer. An empty
/// `ids` slice returns nothing without touching the connection: `IN ()` is not SQL, and the honest
/// answer to "no ids were asked about" is the empty list.
pub fn scc_ids(conn: &Conn, ids: &[i64]) -> Result<Vec<(i64, Option<i64>)>, AppError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "{SCC_IDS_SQL}{}) ORDER BY m.node_id",
        placeholders(ids.len())
    );
    collect(
        conn.prepared(SCC_IDS_KEY, |connection| connection.prepare_cached(&sql))?,
        params_from_iter(ids),
        SCC_IDS_KEY,
        scc_pair,
    )
}

#[cfg(test)]
mod tests {
    use rusqlite::{Connection, StatementStatus, params};

    use super::CYCLES_SQL;
    use crate::migrate::migrate;

    #[test]
    fn cycle_query_bounds_sqlite_work() {
        let mut conn = Connection::open_in_memory().expect("open an in-memory database");
        migrate(&mut conn).expect("apply the schema");

        conn.execute(
            "INSERT INTO file (id, path, language, sha256, size, line_count, parse_status,\n                 indexed_generation)\n             VALUES (1, 'src/a.ts', 'rust', ?1, 1, 1000, 'ok', 'g1')",
            params!["0".repeat(64)],
        )
        .expect("insert the file");

        let tx = conn.transaction().expect("begin the fixture transaction");
        for id in 1..=1000_i64 {
            let (scc_id, in_cycle, qn) = match id {
                1 => (1, 1, "src/a.ts::pair_a".to_string()),
                2 => (1, 1, "src/a.ts::pair_b".to_string()),
                3 => (2, 1, "src/a.ts::self_loop".to_string()),
                _ => (id, 0, format!("src/a.ts::solo_{id:04}")),
            };
            tx.execute(
                "INSERT INTO node (id, file_id, kind, name, qn, start_line, end_line)\n                 VALUES (?1, 1, 'function', ?2, ?3, ?4, ?5)",
                params![id, format!("solo_{id:04}"), qn, id, id + 2],
            )
            .expect("insert a node");
            tx.execute(
                "INSERT INTO node_metrics (node_id, scc_id, in_cycle) VALUES (?1, ?2, ?3)",
                params![id, scc_id, in_cycle],
            )
            .expect("insert node metrics");
        }
        tx.commit().expect("commit the fixture");

        let mut statement = conn.prepare(CYCLES_SQL).expect("prepare CYCLES_SQL");
        let observed: Vec<(i64, i64, String)> = {
            let rows = statement
                .query_map(params![5], |row| {
                    Ok((row.get("scc_id")?, row.get("size")?, row.get("qn")?))
                })
                .expect("run CYCLES_SQL");
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .expect("collect CYCLES_SQL rows")
        };
        let vm_steps = statement.get_status(StatementStatus::VmStep);

        assert_eq!(
            observed,
            vec![
                (1, 2, "src/a.ts::pair_a".to_string()),
                (1, 2, "src/a.ts::pair_b".to_string()),
                (2, 1, "src/a.ts::self_loop".to_string()),
            ],
            "the cyclic pair and self-loop are the selected components, members by qn"
        );
        assert!(
            vm_steps < 1_000_000,
            "CYCLES_SQL took {vm_steps} VM steps; materialize the ranked components once"
        );
    }
}
