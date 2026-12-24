// Pure form model for WebUI tool descriptors: schema to fields, defaults, argument building and
// cursor replay. No DOM and no network. `repo` is never a form field (the URL selects the project),
// and `register` is never offered (the WebUI never registers a repository).

export const EXCLUDED_FIELDS = Object.freeze(['repo', 'register']);
const EXCLUDED = new Set(EXCLUDED_FIELDS);
const WHOLE_NUMBER = /^-?\d+$/;

export function fieldsFromSchema(schema) {
  const properties = schema?.properties ?? {};
  const required = new Set(Array.isArray(schema?.required) ? schema.required : []);
  return Object.entries(properties)
    .filter(([name]) => !EXCLUDED.has(name))
    .map(([name, property]) => describeField(name, property ?? {}, required.has(name)));
}

function describeField(name, property, required) {
  const field = {
    name,
    required,
    description: typeof property.description === 'string' ? property.description : '',
    default: property.default,
    min: property.minimum,
    max: property.maximum,
  };
  if (property.type === 'array') {
    const items = property.items ?? {};
    if (Array.isArray(items.enum)) return { ...field, kind: 'enum-list', options: items.enum };
    return { ...field, kind: items.type === 'integer' ? 'integer-list' : 'string-list' };
  }
  if (Array.isArray(property.enum)) return { ...field, kind: 'enum', options: property.enum };
  if (property.type === 'integer') return { ...field, kind: 'integer' };
  if (property.type === 'boolean') return { ...field, kind: 'boolean' };
  return { ...field, kind: 'string' };
}

// Raw UI state per field: text for text-like kinds, boolean, enum string, or string[] for enum-list.
export function initialValues(fields) {
  return Object.fromEntries(fields.map(field => [field.name, initialValue(field)]));
}

function initialValue(field) {
  const { default: value } = field;
  switch (field.kind) {
    case 'boolean':
      return value === true;
    case 'enum-list':
      return Array.isArray(value) ? [...value] : [];
    case 'integer-list':
    case 'string-list':
      return Array.isArray(value) ? value.join(', ') : '';
    default:
      return value === undefined || value === null ? '' : String(value);
  }
}

// Returns { args } with only the fields to send, or { errors } keyed by field name.
// Empty optional fields are omitted so the server applies its own defaults.
export function buildArguments(fields, values) {
  const args = {};
  const errors = {};
  for (const field of fields) {
    if (EXCLUDED.has(field.name)) continue;
    const parsed = parseValue(field, values[field.name]);
    if (parsed.error) errors[field.name] = parsed.error;
    else if (parsed.value !== undefined) args[field.name] = parsed.value;
  }
  return Object.keys(errors).length ? { errors } : { args };
}

function parseValue(field, raw) {
  switch (field.kind) {
    case 'boolean':
      return { value: raw === true };
    case 'integer':
      return parseInteger(field, String(raw ?? '').trim());
    case 'integer-list': {
      const parts = splitList(raw);
      if (!parts.length) return absent(field);
      if (!parts.every(part => WHOLE_NUMBER.test(part))) return { error: 'Enter whole numbers separated by commas.' };
      return { value: parts.map(Number) };
    }
    case 'string-list': {
      const parts = splitList(raw);
      return parts.length ? { value: parts } : absent(field);
    }
    case 'enum': {
      if (raw === '' || raw === undefined || raw === null) return absent(field);
      return field.options.includes(raw) ? { value: raw } : { error: 'Choose a listed value.' };
    }
    case 'enum-list': {
      const picked = Array.isArray(raw) ? raw : [];
      if (!picked.length) return absent(field);
      return picked.every(item => field.options.includes(item)) ? { value: picked } : { error: 'Choose listed values.' };
    }
    default: {
      const text = String(raw ?? '').trim();
      return text ? { value: text } : absent(field);
    }
  }
}

function parseInteger(field, text) {
  if (!text) return absent(field);
  if (!WHOLE_NUMBER.test(text)) return { error: 'Enter a whole number.' };
  const value = Number(text);
  if (!Number.isSafeInteger(value)) return { error: 'Number is too large.' };
  if (field.min !== undefined && value < field.min) return { error: `Must be at least ${field.min}.` };
  if (field.max !== undefined && value > field.max) return { error: `Must be at most ${field.max}.` };
  return { value };
}

function splitList(raw) {
  return String(raw ?? '').split(',').map(part => part.trim()).filter(Boolean);
}

function absent(field) {
  return field.required ? { error: 'Required.' } : {};
}

// Continue a paged result: the original arguments with the new cursor. Null when there is no cursor.
export function replayArguments(args, next) {
  if (typeof next !== 'string' || !next) return null;
  const replay = structuredClone(args);
  for (const name of EXCLUDED_FIELDS) delete replay[name];
  replay.cursor = next;
  return replay;
}

export function isEnvelope(value) {
  return value !== null && typeof value === 'object' &&
    typeof value.status === 'string' && typeof value.summary === 'string';
}

// Pretty-printed JSON for the output's JSON tab. The TOON tab is rendered by the daemon, so the two
// spellings of one payload cannot drift apart.
export function payloadText(payload) {
  return JSON.stringify(payload ?? null, null, 2);
}

// Display groups for the workbench. The daemon publishes no categories, so these are UI-only labels;
// a tool missing from this table lands in "Other" instead of being hidden.
const TOOL_GROUPS = [
  ['Query', ['status', 'summary', 'search', 'trace', 'expand']],
  ['Change impact', ['impact']],
  ['Index', ['index']],
];

export function groupTools(tools) {
  const known = new Map(TOOL_GROUPS.flatMap(([label, names]) => names.map(name => [name, label])));
  const groups = new Map(TOOL_GROUPS.map(([label]) => [label, []]));
  groups.set('Other', []);
  for (const tool of tools) groups.get(known.get(tool.name) ?? 'Other').push(tool);
  return [...groups].filter(([, items]) => items.length > 0).map(([label, items]) => ({ label, tools: items }));
}

export const GRAPH_KINDS = Object.freeze(['file', 'module', 'class', 'function', 'method', 'test', 'endpoint']);
export const GRAPH_MAX_ZOOM = 64;
// A symbol picked outside the canvas centres at this multiple of the fit zoom, past the overview.
export const GRAPH_FOCUS_ZOOM = 8;
export const FIT_PAD = 24;

// The relation families a filter can select. An edge whose kind maps to none of them is `other`.
export const EDGE_FAMILIES = Object.freeze(['calls', 'containment', 'inheritance', 'imports']);
const OTHER_FAMILY = 'other';
// Server edge kinds to display family. Inheritance has two spellings; `contains` is the containment
// relation. An unmapped kind is `other`, so a new relation cannot slip past a filter unnoticed.
const FAMILY_OF_KIND = Object.freeze({
  calls: 'calls',
  contains: 'containment',
  inherits: 'inheritance',
  implements: 'inheritance',
  imports: 'imports',
});

export function edgeFamily(kind) {
  return typeof kind === 'string' && Object.hasOwn(FAMILY_OF_KIND, kind) ? FAMILY_OF_KIND[kind] : OTHER_FAMILY;
}

// One drawn style per family: the `--color-*` token it strokes with, the alpha it is painted at, and the
// line width. Every relation is a solid line, so colour and thickness are the whole encoding, and the
// width order follows the relation's importance: a call over an inheritance, a containment last. Alphas
// keep each family above 3:1 against the canvas at the blended colour `theme.css` defines — a unit test
// recomputes that from the tokens, so a hue edit cannot quietly sink a line below the threshold.
// `other` is the faintest and the most neutral on purpose: no publish writes a kind outside the five the
// canvas knows (`graph_edges` carries only those), so the family exists to keep an unexpected relation
// visible rather than to be told apart from containment.
export const EDGE_STYLES = Object.freeze({
  calls: Object.freeze({ token: 'edge-calls', alpha: 0.85, width: 1.3 }),
  inheritance: Object.freeze({ token: 'edge-inheritance', alpha: 0.65, width: 1.0 }),
  imports: Object.freeze({ token: 'edge-imports', alpha: 0.65, width: 0.85 }),
  containment: Object.freeze({ token: 'edge-containment', alpha: 0.65, width: 0.7 }),
  [OTHER_FAMILY]: Object.freeze({ token: 'edge-other', alpha: 0.7, width: 0.5 }),
});

// Paint order, faintest skeleton first, so a call line stays readable where two relations connect the
// same pair. `other` goes before everything: it is the family a relation the canvas does not know lands
// in, and it must not cover anything known.
export const EDGE_DRAW_ORDER = Object.freeze([
  OTHER_FAMILY, 'containment', 'imports', 'inheritance', 'calls',
]);

// The preset ids are the four family sets the toolbar offers; `all` is also the only set that keeps
// the `other` family, so an unmapped relation is reachable by one click, not by editing the URL.
export const GRAPH_PRESETS = Object.freeze([
  { id: 'all', label: 'All Relations', families: ['calls', 'containment', 'inheritance', 'imports'] },
  { id: 'flow', label: 'Execution Flow', families: ['calls'] },
  { id: 'structure', label: 'Architecture & Hierarchy', families: ['containment', 'inheritance'] },
  { id: 'deps', label: 'Module Dependencies', families: ['imports'] },
]);

// Only the four known families count, so a stale URL value cannot widen the selection.
function activeFamilies(families) {
  const picked = Array.isArray(families) ? families : [];
  return new Set(picked.filter(family => EDGE_FAMILIES.includes(family)));
}

// The preset whose family set equals `families` (order-insensitive), or null for a custom set.
export function presetId(families) {
  const active = activeFamilies(families);
  const match = GRAPH_PRESETS.find(preset => preset.families.length === active.size
    && preset.families.every(family => active.has(family)));
  return match ? match.id : null;
}

// Edge-type filter over a full projection. Edges keep input order and object identity; the caller adds
// the computed coordinates, so the same node objects must come back. An edge with an endpoint outside
// `nodes` cannot be drawn and is dropped, which also decides which nodes are connected.
export function subgraph(nodes, edges, { families = [], hideDisconnected = false } = {}) {
  const active = activeFamilies(families);
  const keepOther = active.size === EDGE_FAMILIES.length;
  const nodeIds = new Set(nodes.map(node => node.id));
  const keptEdges = [];
  const endpoints = new Set();
  for (const edge of edges) {
    const family = edgeFamily(edge.kind);
    if (family === OTHER_FAMILY ? !keepOther : !active.has(family)) continue;
    if (!nodeIds.has(edge.source) || !nodeIds.has(edge.target)) continue;
    keptEdges.push(edge);
    endpoints.add(edge.source);
    endpoints.add(edge.target);
  }
  const keptNodes = hideDisconnected === true ? nodes.filter(node => endpoints.has(node.id)) : nodes.slice();
  return { nodes: keptNodes, edges: keptEdges };
}

const finite = value => typeof value === 'number' && Number.isFinite(value);
const isObject = value => value !== null && typeof value === 'object';

// Shape checks for the canonical graph routes. A failed check is a contract violation, not a render state.
export function isGraphStats(value) {
  return isObject(value) && Number.isInteger(value.total_nodes) && Number.isInteger(value.total_edges)
    && typeof value.generation === 'string'
    && (value.bounds === null || (isObject(value.bounds) && ['min_x', 'max_x', 'min_y', 'max_y'].every(key => finite(value.bounds[key]))));
}

// `start_line` and `end_line` are nullable because a file has no single line span.
function isGraphNode(value) {
  return isObject(value) && typeof value.id === 'string' && typeof value.kind === 'string'
    && typeof value.qn === 'string' && typeof value.path === 'string'
    && finite(value.x) && finite(value.y) && Number.isInteger(value.degree)
    && (value.start_line === null || Number.isInteger(value.start_line))
    && (value.end_line === null || Number.isInteger(value.end_line));
}

// The whole published graph, not a viewport: filtering happens client-side, so a missing node field or
// truncation flag is a contract violation, not a render state.
export function isGraphProjection(value) {
  return isObject(value) && typeof value.generation === 'string' && Array.isArray(value.nodes)
    && value.nodes.every(isGraphNode) && Array.isArray(value.edges)
    && value.edges.every(edge => isObject(edge) && typeof edge.source === 'string'
      && typeof edge.target === 'string' && typeof edge.kind === 'string' && finite(edge.weight))
    && typeof value.nodes_truncated === 'boolean' && typeof value.edges_truncated === 'boolean';
}

export function isGraphNeighbors(value) {
  const symbol = node => isObject(node) && typeof node.id === 'string' && typeof node.qn === 'string'
    && (node.x === undefined || finite(node.x)) && (node.y === undefined || finite(node.y));
  const side = list => Array.isArray(list) && list.every(entry => isObject(entry) && symbol(entry.node)
    && typeof entry.kind === 'string' && finite(entry.weight));
  return isObject(value) && typeof value.generation === 'string' && symbol(value.node)
    && side(value.incoming) && side(value.outgoing);
}

export function edgeCounts(edges) {
  const counts = new Map();
  const add = id => counts.set(id, (counts.get(id) ?? 0) + 1);
  for (const { source, target } of edges) {
    add(source);
    if (target !== source) add(target);
  }
  return counts;
}

// Keep leaves small for contrast, then cap logarithmic growth so hubs cannot hide whole clusters.
export function edgeRadiusScale(count) {
  return 1 + 2 * Math.min(1, Math.log2(Math.max(1, count)) / 5);
}

// Base radius in CSS pixels at fit zoom; shared by the renderer and overlap layout.
export const NODE_RADIUS = 1;

// Camera: `zoom` screen px per world unit, (cx, cy) is the world point at the canvas centre.
// Pan and zoom only move the camera, not node coordinates.
export function fitCamera(bounds, width, height) {
  const spanX = Math.max(bounds.max_x - bounds.min_x, 1);
  const spanY = Math.max(bounds.max_y - bounds.min_y, 1);
  const zoom = Math.min((width - 2 * FIT_PAD) / spanX, (height - 2 * FIT_PAD) / spanY);
  return {
    zoom: zoom > 0 ? zoom : 1,
    cx: (bounds.min_x + bounds.max_x) / 2,
    cy: (bounds.min_y + bounds.max_y) / 2,
  };
}

export function toScreen(view, width, height, x, y) {
  return { x: width / 2 + (x - view.cx) * view.zoom, y: height / 2 + (y - view.cy) * view.zoom };
}

// Zooms to `zoom` while keeping the world point under (px, py) at that same screen position, so a
// wheel event enlarges the graph around the cursor rather than the canvas centre.
export function zoomAt(view, width, height, px, py, zoom) {
  const dx = px - width / 2;
  const dy = py - height / 2;
  return { zoom, cx: view.cx + dx / view.zoom - dx / zoom, cy: view.cy + dy / view.zoom - dy / zoom };
}

// One frame of a camera glide: the centre moves linearly, the zoom geometrically, so a large zoom
// ratio feels even instead of racing at the end. `progress` is 0..1 and eased with a cubic ease-out.
export function glideCamera(from, to, progress) {
  const t = progress <= 0 ? 0 : progress >= 1 ? 1 : progress;
  const eased = 1 - (1 - t) ** 3;
  return {
    zoom: from.zoom * (to.zoom / from.zoom) ** eased,
    cx: from.cx + (to.cx - from.cx) * eased,
    cy: from.cy + (to.cy - from.cy) * eased,
  };
}

// Camera centred on a node at a readable zoom: the fit zoom times `factor`, capped by the max zoom.
export function focusCamera(node, fit, factor = GRAPH_FOCUS_ZOOM) {
  return { zoom: Math.min(fit.zoom * factor, fit.zoom * GRAPH_MAX_ZOOM), cx: node.x, cy: node.y };
}

// The 1-hop segments a focused symbol draws: one per incoming and outgoing call whose far end has a
// published position, so a neighbour outside the current viewport still connects to the centre.
export function hopSegments(focus, positions) {
  if (!focus) return [];
  const centre = positions.get(focus.id) ?? focus.node;
  if (!centre || !Number.isFinite(centre.x) || !Number.isFinite(centre.y)) return [];
  const segments = [];
  for (const { node, source } of [
    ...focus.incoming.map(entry => ({ node: entry.node, source: true })),
    ...focus.outgoing.map(entry => ({ node: entry.node, source: false })),
  ]) {
    const other = positions.get(node.id) ?? (Number.isFinite(node.x) && Number.isFinite(node.y) ? node : null);
    if (!other) continue;
    segments.push({ related: node.id, from: source ? other : centre, to: source ? centre : other });
  }
  return segments;
}

// Nearest node whose hit circle contains the point, or null. Radius is in screen px.
export function hitNode(nodes, view, width, height, px, py, radius = 8) {
  const radiusFor = typeof radius === 'function' ? radius : () => radius;
  let best = null;
  let bestDistance = Infinity;
  for (const node of nodes) {
    const p = toScreen(view, width, height, node.x, node.y);
    const distance = Math.hypot(p.x - px, p.y - py);
    if (distance <= bestDistance && distance <= radiusFor(node)) {
      best = node;
      bestDistance = distance;
    }
  }
  return best;
}

// Parent-side symbol shape: SymbolGraph reads `file` and `line`.
export function graphSymbol(node) {
  return { ...node, file: node.path ?? '', line: node.start_line ?? null };
}

// Callable kinds read as a call, so a label says `main()`, not `main`.
const CALLABLE_KINDS = new Set(['function', 'method', 'test', 'endpoint']);
const LABEL_MAX = 28;

const endpointOf = value => (value === undefined || value === null ? null : String(value));

// Every node one hop from `id` in either direction: the neighbourhood a hovered label has to keep.
// A self edge adds nothing, a half-written edge is skipped, and a missing list answers an empty set.
export function neighbourIds(edges, id): Set<string> {
  const subject = endpointOf(id);
  const found = new Set<string>();
  if (subject === null) return found;
  for (const edge of Array.isArray(edges) ? edges : []) {
    const source = endpointOf(edge?.source);
    const target = endpointOf(edge?.target);
    if (source === null || target === null || source === target) continue;
    if (source === subject) found.add(target);
    else if (target === subject) found.add(source);
  }
  return found;
}

// Degree first, then reading order and finally the id, so two frames of the same view always agree on
// which name is offered the space. A node without a degree ranks last instead of scrambling the sort.
const byLabelPriority = (a, b) => (Number.isFinite(b.degree) ? b.degree : 0) - (Number.isFinite(a.degree) ? a.degree : 0)
  || a.y - b.y || a.x - b.x || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);

// The order the draw loop places labels in: the `forced` nodes come first, so the labels the eye is on
// claim their box before anything else can take it, and the rest compete by degree. A new array: the
// caller's node list, which the culling pass built, is never reordered.
export function labelOrder<T extends { id: string }>(nodes: T[], forced: Set<string> = new Set()): T[] {
  return nodes.slice().sort((a, b) => (forced.has(b.id) ? 1 : 0) - (forced.has(a.id) ? 1 : 0) || byLabelPriority(a, b));
}

// The node's own name on the canvas: a file shows its basename, a callable its name with `()`, any
// other symbol its plain name. The kind stays legible through the colour and the legend.
/**
 * Greedy label placement: claims a box only when it touches no claimed label, so the first (highest
 * degree) name wins the space and a crowded view stays legible instead of overprinting.
 */
export function placeLabel(placed: number[][], rect: number[]): boolean {
  for (const [left, top, right, bottom] of placed) {
    if (rect[0] < right && rect[2] > left && rect[1] < bottom && rect[3] > top) return false;
  }
  placed.push(rect);
  return true;
}

export function graphLabel(node) {
  const kind = String(node?.kind ?? '');
  const raw = String((kind === 'file' ? node?.path ?? node?.name : node?.name ?? node?.qn) ?? '');
  const base = kind === 'file' ? raw.slice(raw.lastIndexOf('/') + 1) : raw;
  if (!base) return kind || 'node';
  const label = CALLABLE_KINDS.has(kind) && !base.endsWith(')') ? base + '()' : base;
  return label.length > LABEL_MAX ? label.slice(0, LABEL_MAX - 1) + '\u2026' : label;
}

export const GRAPH_DEPTH = 1;

// Exact qualified name selects the symbol; the file becomes a repo-relative prefix filter.
export function traceArguments({ qn, file }) {
  return { query: qn, path: file, depth: GRAPH_DEPTH };
}

// Flattens grouped trace rows into one row per neighbour, keeping edge direction and type.
export function neighbourRows(payload) {
  const rows = [];
  for (const [side, groups] of [['in', payload?.in], ['out', payload?.out]]) {
    if (!Array.isArray(groups)) continue;
    for (const group of groups) {
      if (!Array.isArray(group?.items)) continue;
      for (const item of group.items) {
        rows.push({ side, edge: String(group.edge ?? ''), tier: String(group.tier ?? ''), item });
      }
    }
  }
  return rows;
}

// Maps a tool envelope to one display state. Transport failures are handled by the caller.
export function graphState(envelope) {
  const { status, totals = {}, coverage = {}, read_status: read = {}, truncated, truncation_reason: reason } = envelope;
  const notes = [];
  if (coverage.complete === false) {
    notes.push(`Incomplete coverage: ${coverage.skipped ?? coverage.not_indexed?.reduce((n, row) => n + (row.count ?? 1), 0) ?? 0} not indexed, ${coverage.failed ?? 0} failed.`);
  }
  if (truncated) notes.push(`Truncated${reason ? ` (${reason})` : ''}: showing the rows returned.`);
  if (coverage.unresolved_edges > 0) notes.push(String(coverage.unresolved_edges) + ' unresolved edges in scope.');
  if (read.stale) notes.push(`Index is stale${read.stale_reason ? `: ${read.stale_reason}` : '.'}`);
  const candidates = Array.isArray(envelope.payload?.candidates) ? envelope.payload.candidates
    : Array.isArray(envelope.payload?.near_misses) ? envelope.payload.near_misses : [];
  if (status === 'ok') {
    const rows = neighbourRows(envelope.payload);
    return { kind: 'ok', node: envelope.payload?.node ?? null, rows, notes, totals };
  }
  if (status === 'ambiguous') return { kind: 'ambiguous', candidates, notes, totals };
  if (status === 'not_found') return { kind: 'not_found', candidates, notes, totals };
  if (status === 'bootstrapping') return { kind: 'bootstrapping', summary: envelope.summary, notes };
  return { kind: 'error', summary: envelope.error?.message || envelope.summary || 'Trace failed.', notes };
}

export function symbolName(symbol) {
  const name = symbol.qn?.split('::').slice(1).join('::');
  return name || symbol.name || symbol.qn || '';
}

// Directory nodes from exact graph-relative paths. Input order is kept; directories and files stay separate.
export function buildDirectoryTree(files) {
  const root = { name: '', path: '', dirs: new Map(), files: [] };
  for (const file of files) {
    let node = root;
    for (const part of file.path.split('/').slice(0, -1)) {
      if (!node.dirs.has(part)) {
        node.dirs.set(part, { name: part, path: node.path ? `${node.path}/${part}` : part, dirs: new Map(), files: [] });
      }
      node = node.dirs.get(part);
    }
    node.files.push(file);
  }
  return root;
}

// Nested symbols from parent_id across merged pages. A symbol whose parent is absent, or sits in a
// parent cycle, is shown at top level instead of being dropped.
export function buildSymbolTree(symbols) {
  const byId = new Map(symbols.map(symbol => [symbol.id, symbol]));
  const ordered = [...symbols].sort((a, b) => a.line - b.line || a.id - b.id);
  const children = new Map();
  const roots = [];
  for (const symbol of ordered) {
    const parent = symbol.parent_id;
    if (parent !== null && parent !== symbol.id && byId.has(parent)) {
      if (!children.has(parent)) children.set(parent, []);
      children.get(parent).push(symbol);
    } else {
      roots.push(symbol);
    }
  }
  const seen = new Set();
  const build = symbol => {
    seen.add(symbol.id);
    const nested = [];
    for (const child of children.get(symbol.id) ?? []) {
      if (!seen.has(child.id)) nested.push(build(child));
    }
    return { symbol, children: nested };
  };
  const tree = roots.map(build);
  for (const symbol of ordered) {
    if (!seen.has(symbol.id)) tree.push(build(symbol));
  }
  return tree;
}

export function mergeEntries(current, incoming, key) {
  const merged = new Map(current.map(entry => [entry[key], entry]));
  for (const entry of incoming) merged.set(entry[key], entry);
  return [...merged.values()];
}

export function basename(path) {
  return path.slice(path.lastIndexOf('/') + 1);
}
