# Sangkar WebUI

The dashboard is served by the daemon. `sangkar daemon run` binds one loopback listener that answers
the static dashboard, `/healthz`, and the JSON API under `/webui/api/`. The telemetry verb and its
HTML report are gone; the dashboard's Telemetry page replaces them. With `SANGKAR_PASSWORD` set the
same listener also answers any tunnel hostname in front of it and wants a session token on every API
call; §Network rules is the whole policy, and unset is the no-auth loopback behaviour.

## Running it

```sh
npm --prefix webui run build                              # Vite output into webui/dist
(cd rust && cargo build -p sangkar-cli --features webui-assets)   # bundle dist/ into the binary
sangkar daemon start                                       # or: sangkar daemon run
sangkar daemon status --json                               # report.url is the dashboard URL
```

`webui-assets` is opt-in (`rust/crates/sangkar-cli/Cargo.toml:49-50`; `rust/crates/sangkar-cli/build.rs:1-4`).
Cargo never runs npm. Without the feature, `/` answers `503` with `WebUI assets are not bundled in this build. Build with --features webui-assets.`,
and `/healthz` and the API still work. Plain `sangkar daemon status` prints `running, pid N` and one line per registered repo, with no URL; the URL
comes from `--json` (`report.url`, `rust/crates/sangkar-daemon/src/types.rs:63-68`) or the `daemon.ready`
log line (`rust/crates/sangkar-daemon/src/main.rs:196-200`).

The default address is `http://127.0.0.1:7317` (`rust/crates/sangkar-core/src/global_config.rs:36`), read
from `daemon.host` / `daemon.port` in `<home>/config.json`. `--host` and `--port` on `daemon run` override
it; `--port 0` asks the kernel for a free port, and `report.url` shows the port actually bound.

## Network rules

The listener runs in one of two modes, decided once at startup by `SANGKAR_PASSWORD`. No request can
change the mode: the environment is read in `rust/crates/sangkar-core/src/config.rs` and carried on
the config.

### Default: no password

Today's behaviour, unchanged byte for byte.

- **Loopback only.** `--host` accepts `127.0.0.1`, `localhost` (bound as IPv4 loopback) and `::1`.
  Any other host is refused before the socket binds
  (`rust/crates/sangkar-cli/src/webui/server.rs:61-69,121-123`).
- **Host check.** The `Host` header must equal the bound authority exactly (`127.0.0.1:7317`, or
  `[::1]:7317` for IPv6). This runs before routing on every request, static and API alike. Otherwise
  `400 invalid_argument` (`server.rs:228-233,242-256`).
- **Origin and type check on POST.** The `Origin` header must be `http://<authority>` and the body
  must be `application/json`; otherwise `400 invalid_argument` (`server.rs:300-303`).
- **No authentication.** An `Authorization` header is ignored, and a token cannot widen the Host
  rule: with no password configured nothing is gated, and `GET /webui/api/session` answers
  `{"required":false}`.

### Password mode: `SANGKAR_PASSWORD` set

The listener is meant to sit behind a tunnel that terminates TLS and forwards one public name to
this loopback port.

- **Any tunnel host.** A single, non-empty, decodable `Host` is accepted whatever it names
  (`server.rs:248-253`), so `abc.trycloudflare.com` reaches the dashboard without a second listener
  or a rebind. The cost is that the name is no longer a check: the session token is the only access
  control, which is why the mode is opt-in and an unset variable keeps the exact match.
- **Every API call needs a token.** Anything under `/webui/api/` or `/api/graph/`, except the login
  route itself, needs `Authorization: Bearer <token>` (scheme case-insensitive, one header only).
  Missing, malformed or expired answers `401 unauthorized` before routing and before admission, so
  an unauthenticated caller cannot probe a route or occupy a slot (`server.rs:289-299,345-353`).
- **Static assets and `/healthz` stay open.** The dashboard has to load before anyone can log in, and
  `/healthz` is the liveness check a tunnel or a supervisor polls (`server.rs:264-287`).
- **Origin is derived from the request.** A POST's `Origin` must be `http://<Host>` or
  `https://<Host>`, with the scheme's default port written in on both sides and the authority
  compared case-insensitively; a missing `Origin`, a path, a query, userinfo or another scheme is
  `400 invalid_argument` (`server.rs:380-448`). The default-mode exact compare is what it replaces;
  it is not weakened, because the name the tunnel forwards is not known before the request arrives.
- **No TLS at the origin.** The listener is plain HTTP on loopback. The tunnel terminates TLS and is
  the only safe place to expose it; `https://` in an `Origin` is accepted for that reason.

### What a session token is

- **Format.** `v1.<expires_at>.<hmac>`, where the MAC is
  `HMAC-SHA256(password, "sangkar-session|v1|<expires_at>")` in lowercase hex
  (`rust/crates/sangkar-core/src/session.rs`).
- **Seven days.** `SESSION_TTL_SECS` is 7 × 24 × 60 × 60, fixed for the whole product so the client's
  re-login prompt and the server's refusal cannot drift.
- **Stateless, so not individually revocable.** No token table exists. Nobody can sign one client out;
  changing `SANGKAR_PASSWORD` signs everyone out at once, because the MAC can no longer be
  recomputed, and nothing else does.
- **Survives a restart.** For the same reason: there is no server state to lose, so a daemon restart
  keeps every unexpired token working.
- **A captured token is an offline password check.** The MAC key is the password, so whoever holds a
  token can test guesses against it without this server, as fast as their hardware allows. That is
  why the password has to be long and random, and why the delay below is not a defence for the
  operator's choice of password.
- **A token in `localStorage` is XSS-readable.** The dashboard stores it there, because a session cookie
  would need a secret the tunnel does not give this process. Any script running on that origin can
  read it, so a cross-site-scripting flaw in the dashboard is a leaked session.
- **250 ms is a delay, not a rate limiter.** A wrong password sleeps 250 ms before the 401
  (`server.rs:474-505`). Nothing is counted or remembered, so parallel guesses each pay it separately;
  it buys a slower single-threaded guess, not a bounded attempt count.
- **What each check buys.** The Host rule stops DNS rebinding, the Origin rule stops a cross-site
  write, the token stops an unauthenticated caller, and the password stops everyone who does not know
  it. None of them is a per-route role: one password, one session, every route the same, `index`
  writes included.

### Both modes

- **Body cap.** A declared `Content-Length` above 64 KiB (65,536 bytes) gets `413 body_too_large`
  before the body is read (`server.rs:304`). Reading also has a 10 s deadline.
- **Admission.** Four API operations run at once (`MAX_IN_FLIGHT`). One index run at a time. Past either
  bound the request gets `503 busy`; nothing queues. The login route is outside both bounds, so its
  failed-login delay never holds a slot.
- **No CORS.** No `Access-Control-Allow-*` header is ever sent, in either mode.

## Routes

Static routes (`rust/crates/sangkar-cli/src/webui/server.rs:264-287`):

| Method | Path | Response |
|---|---|---|
| GET, HEAD | `/` and dashboard asset paths | `200` with the bundled asset; `no-cache`. HEAD has an empty body. `503` text/plain without the bundle |
| GET, HEAD | `/healthz` | `200` `text/plain` `ok`, `Cache-Control: no-store`. Works without the bundle |
| any other method | any static path | `405`, `Allow: GET, HEAD` |
| GET, HEAD | unknown path | `404` `not_found` |

API routes (`rust/crates/sangkar-cli/src/webui/api.rs:455-501`), all under `/webui/api`. Success and error bodies are JSON
with `Cache-Control: no-store`:

| Method | Path | 200 response |
|---|---|---|
| GET | `/webui/api/session` | `{"required":true}` or `{"required":false}` — never needs a token, never reveals the password |
| POST | `/webui/api/session` | `{"required":true,"token":"v1.…","expires_at":<unix seconds>}` for the right password; `{"required":false}` when no password is set. A wrong password is `401 unauthorized` after 250 ms; a body that is not one JSON object with exactly the key `password` (a string) is `400 invalid_argument`. Any `Authorization` header on this route is ignored, so an expired token never blocks a re-login |
| GET | `/webui/api/projects` | `{"projects":[{"id","name","root"}]}` |
| GET | `/webui/api/tools` | `{"tools":[{"name","description","inputSchema"}]}` |
| GET | `/webui/api/projects/:id/telemetry?since=7d` | `{"project_id","recording_enabled","report"}` |
| GET | `/webui/api/projects/:id/tree` | `{"project_id","generation","entries","next"}` |
| GET | `/webui/api/projects/:id/graph` | `{"project_id","generation","nodes","edges","next"}` (legacy) |
| GET | `/webui/api/projects/:id/graph/viewport` | Visible nodes with `x`, `y`, `degree`; directed edges with `source`, `target`, `kind`, `weight` |
| GET | `/webui/api/projects/:id/graph/projection` | The whole published graph in one object: every laid-out node (`id`, `kind`, `name`, `qn`, `path`, `start_line`, `end_line`, `x`, `y`, `degree`), every aggregated edge (`source`, `target`, `kind`, `weight`), `nodes_truncated`, `edges_truncated`, and the `generation` of `/graph/stats` |
| GET | `/webui/api/projects/:id/graph/node/:node_id/neighbors` | Selected symbol and its strongest incoming/outgoing relation per neighbour (`kind`, `weight`, symbol metadata); each carries `x`, `y`, `degree` when it is in the layout, so a 1-hop line reaches a node outside the viewport |
| GET | `/webui/api/projects/:id/graph/stats` | `total_nodes`, `total_edges`, and global `bounds` (`null` for an empty graph) |
| GET | `/webui/api/projects/:id/graph/health` | `generation`, `basis`, `totals`, `relations`, `limits`, `cycles`, `hubs`: the cycles, coupled hubs and orphan census the publish measured |
| GET | `/webui/api/projects/:id/graph/health/orphans?q=&after=&limit=` | `generation`, `total`, `relation`, `items`, `next`: one page of orphan candidates, filtered and paged in memory |
| GET | `/webui/api/projects/:id/graph/node/:node_id/blast?depth=&limit=` | `generation`, `node`, `metrics`, `dependents`, `tests`, `entry_points`, `absence`: the reverse `calls`/`imports` closure of one node |
| POST | `/webui/api/projects/:id/tools/:tool` | `{"envelope":<Envelope<Value>>,"toon":"<the payload as TOON>"}`, whatever the envelope status |

Project IDs are 64 lowercase hex digits: SHA-256 of the exact UTF-8 registry `root`. Tool names are ASCII
letters, digits, `-` or `_`. The POST body must be one JSON object (`{}` is valid). Tool calls take no
`repo` argument; the project in the path selects the repository. The `index` tool is the only write route
and is the only one that takes the index permit.

Every POST, the login route included, must carry `Content-Type: application/json`; a login without it
is `400 invalid_argument`. The rule forces a cross-site attempt through a preflight, since with a
password set a rebinding page's `Origin` matches its own `Host` and the Origin check alone would not
stop a simple form post.

`since` is optional and defaults to `7d` (`webui/src/pages/telemetry/helper.ts`; `rust/crates/sangkar-cli/src/webui/telemetry.rs`).
It accepts `YYYY-MM-DD` or a positive `Nd`. An invalid value, or any other query key, is `400 invalid_argument`.
`Nd` is floored to the host's local midnight. `recording_enabled` reports the current setting, not whether records exist.
`report` carries aggregates for the window; execution and index-run detail rows are capped at the latest 200 each.

The tree route takes `?file=<path>` to list one file's symbols; without it, it lists files. Both modes take
`?after=<cursor>`. The `file` value is an exact graph-relative path with `/` separators and no empty, `.`
or `..` segments. Query keys and values are percent-decoded once as UTF-8; `+` means space, so write a literal plus as `%2B`.
Unknown or duplicate fields, empty keys or values, invalid encoding and control characters are rejected.

The legacy `/graph` route accepts only `?after=<cursor>`. Pages carry indexed nodes (`id`, `kind`, `qn`, `name`,
`file`) and resolved links (`src`, `dst` node IDs), including disconnected components. Pages list nodes
first, then links, with up to 500 nodes and 2,000 links per response. The cursor is bound to the project,
page phase and published generation; `next: null` marks the last page. Unresolved links have no
destination node and are not drawn.

`/graph/viewport` requires finite `min_x`, `max_x`, `min_y`, `max_y`, with each min ≤ max.
It accepts comma-separated `types` and `limit` (default 2,000, maximum 5,000). Nodes sort by degree,
which counts every drawn relation; at most 10,000 edges are returned — `calls` first, then heaviest
first — and both endpoints must be in the response. A neighbour named by two relations (a call and an
import, say) appears once, with the heavier relation; `kind` names it.
`/graph/projection` takes no arguments and serves the same graph unfiltered, so a client can filter and
lay it out itself. The dashboard uses it and no longer polls the viewport, which stays for API consumers.
The new endpoints include the graph generation. They are also available under `/api/graph/`
with a required `project_id` query parameter. Reindex an existing project once to publish its layout.

The three health routes report what the publish measured, and the only walk they add is the blast
radius (`rust/crates/sangkar-cli/src/webui/health.rs`). `/graph/health` accepts no query key and answers
`generation`, `basis`, `totals`, `relations`, `limits`, `cycles` and `hubs`. `basis` names what the
answer was read from: schema `"0004"`, `cycle_source: "scc_id"`, `coupling_source: "ca/ce"`, the hub
predicate (`min_fan_in` 25, `max_instability` 0.30) and the adjacency a blast radius walks (`nodes`,
`edges`, `complete`, which is `false` once either read hit its cap of 60,000 nodes or 400,000 edges).
`totals` counts the census (`cycles`, `cycle_nodes`, `orphans`, `hubs`) and `relations` says whether
each list is that whole total: `"eq"` when it is, `"gte"` when a cap bit or the census is itself a
floor. `limits` publishes the caps it applied. `cycles` lists the largest components first, up to
100 of them, each with `scc_id`, `size`, `crosses_files` and up to 12 `members` (`members_truncated`
when the component is larger than that), each member carrying `id`, `qn`, `kind`, `path` and
`start_line`; `hubs` lists up to 50 nodes with `ca >= 25` and `instability <= 0.30`, each with its
identity, `path`, `start_line`, degrees, `ca`, `ce`, `instability` and `blast_size`.

`/graph/health/orphans` filters the 2,000 published candidates in memory and pages the result.
`q` is trimmed and matched case-insensitively against `qn` or `path`; a value over 200 characters,
an empty value, or an unknown or duplicate key is `400 invalid_argument`. `after` is a plain decimal
offset into the filtered list, not a signed cursor, and `limit` defaults to 100 with a maximum of
200. `total` counts the filtered candidates, and `relation` is `"gte"` only when the candidate scan
filled its 2,000-row cap. `next` is the next offset as a string, or `null` on the last page. `items`
carries `id`, `qn`, `kind`, `path`, `start_line` and `end_line`; `end_line` is `null` when the
generation's snapshot does not hold that id.

`/graph/node/:node_id/blast` is the one number the dashboard computes for itself: a reverse walk over
`calls` and `imports` (`rust/crates/sangkar-domain/src/blast.rs`), never over `contains` or
`tested_by`. `depth` is `all` (the default, every hop) or 1 to 64; `limit` is 1 to 500, default 500,
and bounds both `dependents.items` and `tests`. `node` carries the symbol's identity, path, lines and
`is_test`. `metrics` is `null` when the publish has no `node_metrics` row for the node; otherwise it
holds the degrees, `ca`, `ce`, `instability`, `tested_depth` and `cycle`, with `instability` `null` at
`ca + ce == 0` and `cycle` (`{scc_id, size}`) `null` unless the publish marked the node `in_cycle`
and named its component. `dependents.items` lists `id`, `qn`, `kind`, `path`, `start_line`, `hop`,
`via` and `is_test`, where `hop` is the shortest distance and `via` the edge kind that first reached
the row (`calls` outranks `imports`). `total` counts the whole closure with the seed excluded,
`truncated` is `true` whenever the rows are fewer than `total` (a `depth` cut sets it too),
`relation` is `"eq"` only when both adjacency reads were complete, `max_hop` is the largest hop the
page shows (`0` for an empty page) and `kinds` is `["calls","imports"]`. `tests` lists the tests among
those reached rows, under the same `depth` and `limit`. `entry_points` is always `[]`, and
`absence.entry_points` carries the reason: `no decorated entry handler was found: entry points are
detected for Python route/task/command decorators only`. A node id that is not decimal digits is `400 invalid_argument`; an id
the published graph does not hold is `404 not_found`; a store with no published generation is
`409 not_indexed`.

`ca`, `ce`, `scc_id`, `in_cycle`, the cycle list, the orphan candidates and the hub predicate are the
published `node_metrics` columns [DATABASE.md](DATABASE.md) §3.4 describes (migration
`raw/0004_graph_health`, plan `.ppm/graph-health`), read through the store's `read::health` and
`read::blast`. These routes derive none of it again and add no migration; a database migrated from
v4 answers the column defaults until its next publish, so reindex once for real numbers. The
dashboard computes only the blast radius: one reverse walk per `(project, generation)` over a
snapshot it caches for at most four generations, and the same snapshot resolves every path, line and
`is_test` the payloads print. The three health routes are canonical only: none has an `/api/graph`
alias.

## Errors

Errors use `{"error":{"code":"...","message":"..."}}` (`rust/crates/sangkar-cli/src/webui/api.rs:220-236,259-289`).

| HTTP | Code | When |
|---|---|---|
| 400 | `invalid_argument` | Bad Host or Origin, non-JSON POST, bad path, query or JSON object, invalid cursor token, bad `since`, a login body that is not one `{"password":"…"}` object |
| 401 | `unauthorized` | No usable `Authorization: Bearer` token on an API route in password mode (`Authentication required.`), or a wrong password on `POST /webui/api/session` (`Incorrect password.`, after 250 ms) |
| 404 | `not_found` | Unknown endpoint, unknown static path, or a node id the published graph does not hold |
| 404 | `project_not_found` | Project ID is not in the current registry (`projects.rs:42-50`) |
| 405 | `method_not_allowed` | Wrong method on an API route, checked before argument validation; `Allow` names the accepted method |
| 409 | `not_indexed` | No published index for the project |
| 409 | `stale_cursor` | Cursor belongs to another generation, project, route, or tree mode/path |
| 413 | `body_too_large` | Body exceeds 64 KiB |
| 500 | `internal` | Server could not produce a valid response |
| 503 | `busy` | Admission bound reached; retry later |
| 503 | text/plain | No bundle in this build (`/` only) |

## Dashboard behaviour

- **Authentication gate.** On load the dashboard asks `GET /webui/api/session`. `required:false` goes
  straight through with no token and no prompt. `required:true` shows the password form: `POST` the
  password once, keep the returned token in `localStorage` under one key, and send
  `Authorization: Bearer <token>` on every `/webui/api` call. A `401 unauthorized` on any call clears
  the stored token and returns to the form, which is also what happens after the seven-day expiry or
  after `SANGKAR_PASSWORD` changes. The form never sees the configured password, only "incorrect".
- **Pages and project selection.** Sangkar opens at `/` (also `/#sangkar`); the header links to
  Telemetry at `/#telemetry`. `GET /projects` fills the selector. Changing projects discards the
  previous project's in-flight requests and any pending index confirmation.
- **Telemetry page.** Polls `GET /webui/api/projects/:id/telemetry?since=<window>` every 5000 ms
  (`POLL_INTERVAL_MS`, `webui/src/pages/telemetry/helper.ts`). One request is in flight at a time; the next
  is scheduled after the previous settles, and the header's "Refreshes in Ns" counts down to that instant
  from the poll's `nextRefreshAt`. Windows are 1 day, 7 days (default) and 30 days, each a local
  calendar range starting at midnight (the daemon host's zone, which is where the buckets are folded),
  and each preset prints the `since` date the window floors to. A failed poll
  keeps the last snapshot and marks it stale instead of blanking the page; errors show "Retrying every
  5 seconds." (`webui/src/pages/telemetry/telemetry.jsx`). The page only reads the JSONL files (see
  [TELEMETRY.md](TELEMETRY.md)); it does not change recording consent.
  The page owns a wide container of its own (`max-w-[100rem]`) instead of the shared 6xl dashboard frame
  (`webui/src/main.jsx:70`). Its header carries the project's initial, the "Telemetry" title, a "Live"
  badge while the poll is `ready` or `stale`, the three presets with their `since` dates, and — once a
  snapshot exists — `Updated <local clock>` beside the countdown. Four KPI cards follow: **Execution
  Events** (`totals.execution_records` for the whole window, with a parsed/unparsed line count and a delta
  chip), **Success Rate** (`ok` over every execution status, with `ok` / `not_found` / `error` chips),
  **Median Latency (p50)** with p95 and max in its footer, and **Active Days**, the number of local days
  with execution calls over the days the window spans, drawn as a per-day sparkline. **Surface
  Distribution** splits the window's execution calls by the prefix before the first `.` of the recorded
  function name (`other` when a name has none — the rule the recorder applies), and **Execution
  Breakdown** is one row per function with calls, ok / not found / error, and p50, p95 and max duration in
  milliseconds (each column header carries the unit), sorted in the
  browser: a header click toggles the direction, a new key opens on descending, and ties fall back to the
  function name. Chips above it split the table by the same surface rule — All, WebUI, MCP and CLI, plus
  Other only when a recorded name has a prefix the page has no chip for — and each chip carries how many
  functions it holds, so a click narrows the rows without another request. A collapsed **Tools · Relations & Coverage · Index History** panel holds the call-record
  detail the cards do not — per-tool calls, statuses, error codes and latency with the truncated count and
  the `eq`/`gte` split, the relation totals with coverage and truncation rates, and the index runs.
  **Execution Events** is the execution log: newest first, one row per event with time (local), function,
  status, exit code, error code, duration and argument names, chips for All / Errors & Not Found / MCP /
  WebUI / CLI with their counts, a search over function and argument names, and a row click that opens the
  args, exit code, error code and exit message. With recording off the page says so above the cards and
  still shows the records already in the window.
  Two totals differ on purpose. The cards and the distribution fold the whole window, while the events
  table shows only the newest 200 rows the server keeps (`DETAIL_LIMIT`,
  `rust/crates/sangkar-cli/src/webui/telemetry.rs`), saying "Showing the newest 200 of N execution events in
  this window" once it has truncated. The delta chip comes from one extra request for the doubled window
  (`2d`, `14d`, `60d`) issued once per window selection, not on every poll: the previous period is that
  total minus this window's, and a comparison that fails leaves the chip an em dash rather than a number.
- **Workspace.** On desktop (64 rem and wider), Sangkar fills the space below the dashboard header
  without page scrolling. The left and right columns each take 20% of the width; the project graph
  fills the rest. Its header is a two-row filter toolbar (title, presets and the graph counter, then the
  relation chips, the "Hide disconnected nodes" checkbox, the census toggle and a line-style help
  disclosure), the canvas fills the body edge to edge, and the legend, the focus crumb and the index
  status float on the canvas instead of taking header rows. Narrower screens stack the panels and allow
  page scrolling. Inside
  `webui/src/pages/sangkar/components/`, panel children live in `left_panel/` (files and symbols),
  `main_panel/` (graph header and body), and `right_panel/` (workbench and one-hop detail).
- **Tree.** `IndexTree.jsx` follows `next` as `after` automatically until it has loaded all indexed
  files. The filter searches the full list. A `stale_cursor` restarts the load once without `after`.
  With no published index it shows "Refresh tree". The files and symbols panes split the sidebar
  height evenly and scroll independently. A selection made outside the Tree (a graph node click or a
  neighbour) opens that symbol's file once and marks the row, scrolling it into view; the pane is not
  pinned there, so browsing to another file afterwards stays on that file.
- **Project graph.** `ProjectGraph.jsx` owns the filter — `{ families, hideDisconnected }`, default All
  Relations with disconnected nodes hidden. `main_panel/GraphHeader.jsx` renders `main_panel/GraphFilters.jsx`:
  four one-click presets (`GRAPH_PRESETS` — All Relations, Execution Flow, Architecture & Hierarchy, Module
  Dependencies), four multi-select relation chips drawn with the same colour and thickness the canvas
  gives each family, and a "Hide disconnected nodes" checkbox; the empty selection is allowed. The canvas
  (`main_panel/GraphBody.jsx`) fetches the whole `/graph/projection` once per generation. Every filter change
  re-extracts the subgraph client-side (`subgraph()` in `helper.ts`), paints it at once on the published
  coordinates, and posts only those nodes and edges to `pages/sangkar/graph-layout.worker.ts` — never an edge
  the filter dropped. The worker runs `pages/sangkar/layout.ts`, the weighted force layout (containment 1.0,
  inheritance 0.6, calls 0.4, imports 0.15, and 2.5× on any edge whose endpoints share a file or a parent
  directory) warm-started from the published coordinates and normalized into the same `0..10000` world, so a
  panned camera stays valid across filters. A subgraph with more than one connected component lays each
  component out in its own frame, scales the frames into the world and spiral-packs their padded bounding
  circles — each padded by `max(32, radius * 0.25)`, placed by cumulative area with the size ends
  alternating, and for a small mixed pack by scanning the spiral from the centre so small islands fill the
  gaps around the big ones — so disconnected pieces float as separate islands across the whole canvas with
  visible whitespace instead of settling on a shared radius, a rectangular shelf, or a rim around an empty
  middle; a single
  component keeps the one global pass. After normalization, up to eight deterministic collision sweeps nudge
  nearby nodes apart according to the sum of their drawn radii at the canvas fit zoom, with 80% padding.
  The density cap (`1.15 * 10000 / sqrt(n)` on the root-mean-square diameter) preserves cluster shapes,
  so tightly packed clusters may still overlap. The result is translated or scaled back inside the frame.
  The fit frames the nodes actually drawn, so a filter that keeps one cluster fills the canvas. Resizing
  the canvas updates spacing while keeping the previous layout visible; pan and zoom do not recompute it.
  Only the latest request's answer is installed: a superseded reply is dropped, and after a filter change
  the canvas keeps the active subgraph on its published coordinates with an "Updating layout…" status
  until the worker answers. The header counter
  pairs the active graph with the published totals ("X / T nodes · Y / E edges", comma-grouped, with the
  published totals in its `title`), the node-type legend floats at the canvas's bottom left, the focus crumb
  and the generation/coverage badges along its top edge, the long line-style explanation sits behind the
  toolbar's help button, and the canvas discloses `nodes_truncated`/`edges_truncated` and reloads the stats on
  a generation mismatch. A filter that keeps no node says "No nodes match this filter. Enable disconnected nodes
  to see all N."; kept nodes with no selected relation say so instead of leaving a blank canvas.
  Drag to pan, scroll to zoom around the pointer, or use the zoom controls; the pointer becomes a hand over a node. Arrow keys move between nodes,
  while Enter or a click opens details without hiding the overview. Each node is labelled with its own name
  — a file by basename, a callable with `()` — and its kind by colour, keyed by the legend. The base radius
  at fit zoom is 1 px regardless of graph density. Zoom scales both circle radii and distances between nodes
  by the same factor. Nodes with zero or one edge keep the base radius. Above one edge, doubling the number
  of incoming and outgoing edges kept by the filter adds 40% of the base radius. Edge weights are ignored,
  and a self-loop counts once. At 32 edges the radius caps at three times the base radius (3 px at fit).
  The pointer can select the full circle, with a hit radius of at least 8 px for smaller nodes. Labels are
  claimed greedily in `degree` order (then y, x, id), so a crowded view drops low-degree names instead of
  overprinting them; the hovered node, its one-hop neighbours, the keyboard-active node and the focused node with
  its neighbours are placed first and painted last over a panel patch, so the name the pointer is on is always
  readable even when the in-view budget is exceeded. The
  canvas draws every relation the filter keeps as a solid line, encoding the family twice: `calls` green and
  thickest, then `inheritance` amber, `imports` blue, and `containment` grey and thinnest, with a relation the
  canvas does not know (the `other` family) neutral and lightest of all. Colour and width are the whole
  distinction, and both come from `EDGE_STYLES` against the `--color-edge-*` tokens in `src/theme.css`; every
  family blends to at least 3:1 against the canvas, so the skeleton stays visible. Width is the second channel
  on purpose: it survives a reader who cannot separate the hues. `other` is painted first and `calls` last, so a
  call line stays readable where two relations connect the same pair, and a file and its symbols stay
  connected even when nothing calls across them. It holds the whole projection, so the draw loop culls nodes and
  edges to the canvas and the label budget counts the in-view nodes.
  Clicking a node selects the same symbol in the Symbols pane, and choosing a symbol in the Explorer, or a
  neighbour, recentres the graph on that node at eight times the fit zoom — including the symbol already focused.
  A node the filter removed keeps its detail card but draws no ring and no hop line.
  A recentre glides the camera over 320 ms (eased, zoom interpolated geometrically) instead of jumping, so the
  move stays traceable; a drag or a wheel notch takes the camera over immediately, and `prefers-reduced-motion`
  lands it in one frame.
- **One-hop detail.** `right_panel/RelationshipGraph.jsx` calls `trace` only after a graph or Explorer selection, with
  the exact qualified name, file path, and `depth: 1`. It sits at the bottom of the right column, under the
  workbench, and the column is three rows: the workbench, the panel's heading, and the body that heading
  discloses. The heading is a disclosure — its title is the button, `aria-expanded` and `aria-controls` state
  the body it owns — and the body's row holds a static half of what the heading leaves (a 30 rem block once
  the columns stack); the workbench scrolls in the other half. Collapsing the body takes its row to nothing
  and hands that half to the workbench, leaving the heading as the column's last row: the two states keep the
  same three tracks in the same kinds, so `.right-column` in `src/style.css` transitions
  `grid-template-rows` and the browser interpolates them instead of snapping. A collapsed body is `inert` and
  `aria-hidden`, not `hidden`, because `display: none` cannot animate the row it sits in. The canvas fills the rest of the panel and never scrolls: the map is
  laid out at the panel's width and a camera (`translate`/`scale`, the same model as the overview) pans it by
  drag and zooms it around the pointer by wheel, with zoom-in, zoom-out and fit buttons for a trackpad or a
  keyboard. A `ResizeObserver` measures the map and the fit frames its whole height, so a wide neighbourhood
  opens as one small, readable map rather than a clipped column; rows beyond ten are reported as
  "N more relationships in Structured List." The visual graph and structured list show incoming and outgoing
  relationships; selecting a neighbor navigates to it. Clear focus returns to the overview.
- **Tools.** The workbench lists the seven tools from `GET /tools`. "Analyze file impact" selects
  `impact` and pre-fills the focused symbol's file without running it. `index` asks for confirmation
  before the POST, and actual index-lock errors are shown in the workspace. The Output block's
  `JSON` / `TOON` toggle switches between the payload as pretty JSON and the daemon's TOON rendering of
  the same payload, so a toggle never re-runs the tool.

## The seven tools

Names come from [TOOLS-SPEC.md](TOOLS-SPEC.md): `status`, `trace`, `summary`, `search`, `impact`, `expand`, `index`.
The dashboard reaches them through `POST /webui/api/projects/:id/tools/:tool`. The MCP server and the CLI call
the same tool layer; the WebUI does not add a second protocol.

## Data and privacy

- The dashboard reads the registry, each project's graph through the read handles, and the telemetry
  JSONL files. Nothing in it opens SQLite, MCP, or the JSONL files from the browser.
- Browser requests use `mode: 'same-origin'`, `redirect: 'error'` and `cache: 'no-store'`
  (`webui/src/lib/helper.ts`). Cross-origin pages cannot read responses or write through the listener.
- Telemetry records keep argument names only, never values. See [TELEMETRY.md](TELEMETRY.md) §5.
  `bun_version` in records now carries the rustc version (`rust/crates/sangkar-core/src/runtime.rs:28-29`).
