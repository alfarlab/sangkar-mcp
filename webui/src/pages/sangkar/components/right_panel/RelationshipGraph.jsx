import { ArrowRight, ChevronDown, List, Maximize, Minus, Plus, Share2 } from 'lucide-preact';
import { useEffect, useMemo, useRef, useState } from 'preact/hooks';
import { api, projectPath } from '../../../../lib/helper.ts';
import { GRAPH_DEPTH, graphState, symbolName, traceArguments, zoomAt } from '../../helper.ts';

const MAX_DRAWN = 10;
const BODY_ID = 'relationship-graph-body';
// Row geometry the map draws with, in px. CARD_HEIGHT mirrors the h-[3.25rem] card class below and
// ROW_GAP mirrors the gap-1.5 of a branch, so the connectors meet the cards.
const CARD_HEIGHT = 52;
const ROW_GAP = 6;
const ROW_HEIGHT = CARD_HEIGHT + ROW_GAP;
const PAGE_ROWS = 2;
const ZOOM_STEP = 1.6;
const MIN_ZOOM = 0.5; // Fraction of the fit zoom.
const MAX_ZOOM = 4;
const MIN_FIT_ZOOM = 0.05; // Keeps fit positive when the viewport is shorter than the map.
const ZOOM_BAR = 34; // Height of the overlaid zoom controls, inset included.
const WHEEL_ZOOM_RATE = 0.0015; // Per pixel of wheel delta; a 100 px notch is about 16%.
const DRAG_THRESHOLD = 4;
const FIT_PAD = 8;
const clamp = (value, min, max) => Math.min(max, Math.max(min, value));
const text = value => String(value ?? '');
// Trace neighbour rows carry no `file`; the qualified name's prefix is the declaration path.
const pathOf = item => text(item?.qn).split('::')[0];

const KIND = 'rounded px-1.5 py-0.5 font-mono text-[0.625rem] bg-accent-soft text-accent';
const KIND_CLASS = 'rounded px-1.5 py-0.5 font-mono text-[0.625rem] bg-warning-soft text-warning';
const STAT = 'inline-flex items-center gap-1 rounded border border-border bg-panel px-1 text-[0.6875rem] whitespace-nowrap';
const PAGE_CONTROL = 'dashboard-control min-h-6 px-1.5 text-xs whitespace-nowrap';
const ZOOM_CONTROL = 'dashboard-control grid size-6 min-h-0 place-items-center';
const CARD = 'grid h-[3.25rem] min-w-0 content-center gap-0.5 rounded-[0.625rem] border border-border bg-control px-2 py-1.5 font-mono text-xs text-start';
const CARD_FOCUSED = 'grid min-h-14 min-w-0 content-center gap-1 self-center rounded-[0.625rem] border border-accent-border bg-accent-soft px-2 py-1.5 font-mono text-xs text-start';
const GRID_DOT = 'bg-[radial-gradient(var(--color-grid-dot)_1px,var(--color-panel)_1px)] bg-size-[18px_18px]';
const PLACEHOLDER = `grid min-h-0 flex-1 place-content-center rounded-xl border border-border p-3 text-center text-sm text-muted ${GRID_DOT}`;
const HEADING_TOGGLE = 'flex min-w-0 items-center gap-1 rounded px-1 py-0.5 text-[0.9375rem] font-semibold text-foreground hover:bg-hover';

function GraphCard({ symbol, focused = false, onSelect }) {
  const path = pathOf(symbol);
  const detail = (
    <>
      <span class="flex items-center justify-between gap-2 text-[10px] text-muted">
        <span class={symbol.kind === 'class' ? KIND_CLASS : KIND}>{focused && 'FOCUSED · '}{symbol.kind}</span>
        {(symbol.line ?? symbol.lines?.[0]) != null && <span>L{symbol.line ?? symbol.lines[0]}</span>}
      </span>
      <span class={focused ? 'wrap-anywhere whitespace-normal font-semibold text-foreground' : 'truncate font-semibold text-foreground'}>{symbolName(symbol)}</span>
      <span class="truncate text-[11px] text-muted" title={path}>{path}</span>
    </>
  );

  return focused || symbol.external ? (
    <div class={focused ? CARD_FOCUSED : CARD} title={symbol.qn}>{detail}</div>
  ) : (
    <button type="button" class={CARD + ' hover:border-accent-border hover:bg-hover'} title={symbol.qn}
      aria-label={'Open ' + symbol.qn} onClick={() => onSelect(symbol)}>{detail}</button>
  );
}

function Branch({ rows, incoming, onSelect }) {
  return (
    <section class="relative grid min-w-0 content-center gap-1.5">
      <h4 class={'absolute bottom-[calc(100%+0.5rem)] font-mono text-[0.625rem] tracking-[0.06em] text-accent uppercase'}>
        {incoming ? 'Incoming (upstream)' : 'Outgoing (downstream)'}
      </h4>
      {rows.length ? rows.map(({ item, edge, tier }, index) => (
        <GraphCard key={item.qn + ':' + edge + ':' + tier + ':' + index} symbol={item} onSelect={onSelect} />
      )) : <p class="text-[0.6875rem] text-muted">{incoming ? 'No incoming rows on this page' : 'No outgoing rows on this page'}</p>}
    </section>
  );
}

function Connections({ count, incoming }) {
  if (!count) return <div />;
  const height = count * ROW_HEIGHT;
  const mid = height / 2;
  return (
    <svg aria-hidden="true" viewBox={'0 0 24 ' + height} preserveAspectRatio="none"
      class="w-full overflow-visible fill-none stroke-accent-border [stroke-width:1.5]" style={{ height }}>
      {Array.from({ length: count }, (_, index) => {
        const y = index * ROW_HEIGHT + ROW_HEIGHT / 2;
        const [start, end] = incoming ? [y, mid] : [mid, y];
        return <path key={index} d={'M0 ' + start + ' C12 ' + start + ', 12 ' + end + ', 24 ' + end} />;
      })}
    </svg>
  );
}

function Graph({ node, inbound, outbound, onSelect }) {
  const viewportRef = useRef(null);
  const mapRef = useRef(null);
  const drag = useRef(null);
  const suppressClick = useRef(false);
  const wheel = useRef(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  const [world, setWorld] = useState({ width: 0, height: 0 });
  const [camera, setCamera] = useState(null);
  const [panning, setPanning] = useState(false);
  const { width, height } = size;
  // Fit is vertical only: the map is laid out at the viewport's width, so zoom 1 already fills it.
  // The map is centred in the strip above the zoom bar, so no card sits under the controls.
  const fit = useMemo(() => {
    const reserved = Math.min(ZOOM_BAR, height / 2);
    const zoom = world.height && height
      ? Math.max(MIN_FIT_ZOOM, Math.min(1, (height - reserved - FIT_PAD) / world.height))
      : 1;
    return { zoom, cx: world.width / 2, cy: world.height / 2 + reserved / 2 / zoom };
  }, [world.width, world.height, height]);
  const view = camera ?? fit;

  // The canvas is static and never scrolls; the camera moves the map instead. Both boxes are measured:
  // the viewport for the camera math, the map for the world it frames.
  useEffect(() => {
    const viewport = viewportRef.current;
    const map = mapRef.current;
    if (!viewport || !map || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(entries => {
      for (const entry of entries) {
        if (entry.target === viewport) setSize({ width: entry.contentRect.width, height: entry.contentRect.height });
        else setWorld({ width: map.offsetWidth, height: map.offsetHeight });
      }
    });
    observer.observe(viewport);
    observer.observe(map);
    return () => observer.disconnect();
  }, []);

  // Wheel listeners are passive by default in some browsers, so register one that can preventDefault.
  useEffect(() => {
    const viewport = viewportRef.current;
    const onWheel = event => wheel.current?.(event);
    viewport.addEventListener('wheel', onWheel, { passive: false });
    return () => viewport.removeEventListener('wheel', onWheel);
  }, []);

  // Reassigned every render so the listener always reads the current camera.
  useEffect(() => {
    wheel.current = event => {
      if (!width || !height) return;
      event.preventDefault();
      const { left, top } = viewportRef.current.getBoundingClientRect();
      // Firefox reports lines (1) or pages (2) instead of pixels.
      const delta = event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? height : 1);
      const next = clamp(view.zoom * Math.exp(-delta * WHEEL_ZOOM_RATE), fit.zoom * MIN_ZOOM, fit.zoom * MAX_ZOOM);
      if (next === view.zoom) return;
      setCamera(zoomAt(view, width, height, event.clientX - left, event.clientY - top, next));
    };
  });

  const zoomBy = factor => {
    const next = clamp(view.zoom * factor, fit.zoom * MIN_ZOOM, fit.zoom * MAX_ZOOM);
    if (next !== view.zoom) setCamera({ zoom: next, cx: view.cx, cy: view.cy });
  };

  const left = inbound.slice(0, MAX_DRAWN);
  const right = outbound.slice(0, MAX_DRAWN);
  const hidden = inbound.length + outbound.length - left.length - right.length;
  const offset = { x: width / 2 - view.cx * view.zoom, y: height / 2 - view.cy * view.zoom };

  return (
    <div class={`flex min-h-0 flex-1 flex-col gap-2 overflow-clip rounded-xl border border-border p-2 ${GRID_DOT}`}>
      <div class="flex shrink-0 flex-wrap items-center gap-x-3.5 gap-y-1.5 text-[0.6875rem] text-muted">
        <span class="flex items-center gap-1.5"><i class="inline-block size-2 rounded-full border border-accent-border bg-accent-soft" /> Incoming</span>
        <span class="flex items-center gap-1.5"><i class="inline-block size-2 rounded-full border border-accent-border bg-accent-solid" /> Focused</span>
        <span class="flex items-center gap-1.5"><i class="inline-block size-2 rounded-full border border-accent-border bg-panel" /> Outgoing</span>
      </div>
      <div class="relative min-h-0 flex-1 cursor-grab overflow-clip" ref={viewportRef} tabIndex={0} aria-label="Relationship graph"
        title="Drag to pan, scroll to zoom" style={panning ? { cursor: 'grabbing' } : undefined}
        onPointerDown={event => {
          if (event.button !== 0) return;
          drag.current = { x: event.clientX, y: event.clientY, view, moved: false, id: event.pointerId };
        }}
        onPointerMove={event => {
          const start = drag.current;
          if (!start) return;
          const dx = event.clientX - start.x;
          const dy = event.clientY - start.y;
          if (!start.moved) {
            if (Math.hypot(dx, dy) < DRAG_THRESHOLD) return;
            // Capture only once this is a drag: capturing on pointerdown would retarget the click and
            // swallow the card under the pointer.
            start.moved = true;
            event.currentTarget.setPointerCapture(start.id);
            setPanning(true);
          }
          setCamera({ zoom: start.view.zoom, cx: start.view.cx - dx / start.view.zoom, cy: start.view.cy - dy / start.view.zoom });
        }}
        onPointerUp={() => {
          // A drag that ended over a card must not also open that card.
          if (drag.current?.moved) suppressClick.current = true;
          drag.current = null;
          setPanning(false);
        }}
        onPointerCancel={() => { drag.current = null; setPanning(false); }}
        onLostPointerCapture={() => { drag.current = null; setPanning(false); }}
        onClickCapture={event => {
          if (!suppressClick.current) return;
          suppressClick.current = false;
          event.preventDefault();
          event.stopPropagation();
        }}>
        <div class="absolute top-0 left-0 grid w-full min-w-0 origin-top-left grid-cols-[minmax(0,1fr)_1.5rem_minmax(0,1fr)_1.5rem_minmax(0,1fr)] items-center pt-6 will-change-transform"
          ref={mapRef} style={{ transform: `translate(${offset.x}px, ${offset.y}px) scale(${view.zoom})` }}>
          <span role="img" class="sr-only" aria-label={inbound.length + ' incoming and ' + outbound.length + ' outgoing neighbours of ' + node.qn} />
          <Branch rows={left} incoming onSelect={onSelect} />
          <Connections count={left.length} incoming />
          <GraphCard symbol={node} focused />
          <Connections count={right.length} />
          <Branch rows={right} onSelect={onSelect} />
        </div>
        <div class="absolute right-1 bottom-1 flex gap-1 rounded-lg border border-border bg-panel p-0.5" onPointerDown={event => event.stopPropagation()}>
          <button type="button" class={ZOOM_CONTROL} aria-label="Zoom out relationships" disabled={view.zoom <= fit.zoom * MIN_ZOOM} onClick={() => zoomBy(1 / ZOOM_STEP)}><Minus class="size-3.5" /></button>
          <button type="button" class={ZOOM_CONTROL} aria-label="Zoom in relationships" disabled={view.zoom >= fit.zoom * MAX_ZOOM} onClick={() => zoomBy(ZOOM_STEP)}><Plus class="size-3.5" /></button>
          <button type="button" class={ZOOM_CONTROL} aria-label="Fit relationships" onClick={() => setCamera(null)}><Maximize class="size-3.5" /></button>
        </div>
      </div>
      {hidden > 0 && <p class="shrink-0 text-xs text-muted">{hidden} more relationships in Structured List.</p>}
      <p class="shrink-0 truncate rounded-md bg-control px-1.5 font-mono text-[0.6875rem] text-muted" title={[node.signature, node.file].filter(Boolean).join("  ")}>
        {node.signature && <span class="text-foreground">{node.signature}{'  '}</span>}{node.file}
      </p>
    </div>
  );
}

// ponytail: use two compact rows per page. Measure capacity if denser rows need to fit.
function Paged({ items, label, render }) {
  const [page, setPage] = useState(0);
  const pages = Math.ceil(items.length / PAGE_ROWS);
  const current = Math.min(page, Math.max(0, pages - 1));
  const start = current * PAGE_ROWS;
  return (
    <>
      {render(items.slice(start, start + PAGE_ROWS), start)}
      {pages > 1 && (
        <div role="group" aria-label={label} class="flex shrink-0 items-center justify-between gap-2 text-xs text-muted">
          <button type="button" class={PAGE_CONTROL} disabled={current === 0} onClick={() => setPage(current - 1)}>Previous rows</button>
          <span>{start + 1}–{Math.min(start + PAGE_ROWS, items.length)} of {items.length}</span>
          <button type="button" class={PAGE_CONTROL} disabled={current >= pages - 1} onClick={() => setPage(current + 1)}>Next rows</button>
        </div>
      )}
    </>
  );
}

function EdgeList({ rows, onSelect }) {
  return (
    <Paged items={rows} label="Relationship rows" render={(page, start) => (
      <ol class="grid shrink-0 gap-1.5" aria-label="Relationships">
        {page.map(({ side, edge, tier, item }, index) => {
          const path = pathOf(item);
          return (
            <li key={start + index} class="dashboard-surface grid px-1.5 py-0.5">
              <span class="truncate text-xs text-muted" title={`${path}:${item.line}`}>
                {side === 'in' ? 'Incoming' : 'Outgoing'} {edge} ({tier}) · {path}:{item.line}
              </span>
              {item.external ? <span class="truncate font-mono text-xs" title={item.qn}>{item.qn} (external)</span> : (
                <button type="button" class="block w-full truncate text-left font-mono text-xs text-accent hover:underline" title={item.qn}
                  onClick={() => onSelect(item)}>{item.qn}</button>
              )}
            </li>
          );
        })}
      </ol>
    )} />
  );
}

function CandidateList({ label, candidates, shown, total, onPick }) {
  return (
    <div class="grid gap-2">
      <p class="text-sm">
        {label}
        {total !== undefined && ` Showing ${shown ?? candidates.length} of ${total}.`}
      </p>
      <Paged items={candidates} label="Candidate rows" render={(page, start) => (
        <ul class="grid gap-1.5">
          {page.map((candidate, index) => (
            <li key={`${candidate.qn}-${start + index}`}>
              <button
                type="button"
                class="dashboard-control block w-full truncate px-2 py-1 text-left font-mono text-xs"
                title={text(candidate.qn)}
                onClick={() => onPick(candidate)}
              >
                {text(candidate.qn)}
              </button>
              <span class="block truncate text-xs text-muted" title={`${text(candidate.kind)} ${text(candidate.file)}:${text(candidate.lines?.[0])}`}>
                {`${text(candidate.kind)} ${text(candidate.file)}:${text(candidate.lines?.[0])}`}
              </span>
            </li>
          ))}
        </ul>
      )} />
    </div>
  );
}

function TraceResult({ project, symbol, mode, onSelect, onImpact }) {
  const request = symbol ? traceArguments(symbol) : null;
  const query = request?.query;
  const path = request?.path;
  const [result, setResult] = useState({ status: 'loading' });
  const [attempt, setAttempt] = useState(0);
  const [cursor, setCursor] = useState(null);

  useEffect(() => {
    if (!query) return;
    const controller = new AbortController();
    setResult({ status: 'loading' });
    (async () => {
      try {
        const answer = await api(projectPath(project.id, '/tools/trace'), {
          method: 'POST',
          body: { query, path, depth: GRAPH_DEPTH, ...(cursor ? { cursor } : {}) },
          signal: controller.signal,
        });
        if (controller.signal.aborted) return;
        if (!answer?.envelope || typeof answer.envelope.status !== 'string') throw new TypeError('Trace response is not an envelope.');
        setResult({ status: 'done', envelope: answer.envelope });
      } catch (error) {
        if (controller.signal.aborted) return;
        setResult({ status: 'failed', code: error.code, message: error.message });
      }
    })();
    return () => controller.abort();
  }, [project.id, query, path, attempt, cursor]);

  if (result.status === 'loading') {
    return <p role="status" class="text-sm text-muted">Loading relationships for {symbolName(symbol)}…</p>;
  }
  if (result.status === 'failed') {
    if (result.code === 'not_indexed') {
      return <p role="status" class="text-sm">No published index for this project. Index the repository, then select the symbol again.</p>;
    }
    return (
      <div role="alert" class="grid gap-2 text-sm text-danger">
        <p>Could not load relationships: {result.message}</p>
        <button type="button" class="dashboard-control w-fit px-3 text-foreground" onClick={() => setAttempt(value => value + 1)}>
          Retry
        </button>
        {cursor && <button type="button" class="dashboard-control w-fit px-3 text-foreground" onClick={() => setCursor(null)}>First page</button>}
      </div>
    );
  }

  const state = graphState(result.envelope);
  const notes = state.notes.map(note => <p key={note} role="status" class="text-sm text-warning">{note}</p>);

  if (state.kind === 'bootstrapping') {
    return <div class="grid gap-2"><p role="status" class="text-sm">{state.summary}</p>{notes}</div>;
  }
  if (state.kind === 'error') {
    return <div class="grid gap-2"><p role="alert" class="text-sm text-danger">{state.summary}</p>{notes}</div>;
  }
  if (state.kind === 'ambiguous' || state.kind === 'not_found') {
    const label = state.kind === 'ambiguous'
      ? `${state.totals.candidates_total ?? state.candidates.length} candidates matched; none preferred.`
      : 'No symbol matched. Near misses:';
    return (
      <div class="grid gap-3">
        {state.candidates.length === 0
          ? <p role="status" class="text-sm">No candidates returned.</p>
          : (
            <CandidateList
              label={label}
              candidates={state.candidates}
              shown={state.totals.candidates_shown}
              total={state.kind === 'ambiguous' ? state.totals.candidates_total : undefined}
              onPick={candidate => onSelect(candidate)}
            />
          )}
        {notes}
      </div>
    );
  }

  const { node, rows } = state;
  if (!node) return <div class="grid gap-2"><p role="alert" class="text-sm text-danger">Trace returned no node.</p>{notes}</div>;
  const inbound = rows.filter(row => row.side === 'in');
  const outbound = rows.filter(row => row.side === 'out');

  return (
    <>
      <div class="flex shrink-0 items-center gap-1.5">
        <span class={KIND}>{node.kind}</span>
        <h3 class="min-w-0 flex-1 truncate font-mono text-sm font-semibold" title={node.qn}>{symbolName(node)}</h3>
        <span class="font-mono text-xs text-muted">L{node.lines?.[0]}</span>
      </div>
      <div class="flex shrink-0 flex-wrap gap-1">
        <span class={STAT} title="Incoming relationships">In: {inbound.length}{state.totals.callers_total > inbound.length && ' / ' + state.totals.callers_total}</span>
        <span class={STAT} title="Outgoing relationships">Out: {outbound.length}{state.totals.callees_total > outbound.length && ' / ' + state.totals.callees_total}</span>
        <button type="button" aria-label="Analyze file impact" class={STAT + ' text-accent hover:bg-hover'} onClick={() => onImpact(node)}>
          File impact <ArrowRight aria-hidden="true" class="size-3" />
        </button>
      </div>
      {(cursor || result.envelope.next) && (
        <div class="flex shrink-0 flex-wrap gap-1" role="group" aria-label="Relationship pages">
          {cursor && <button type="button" class={PAGE_CONTROL} onClick={() => setCursor(null)}>First page</button>}
          {result.envelope.next && (
            <button type="button" class={PAGE_CONTROL} onClick={() => setCursor(result.envelope.next)}>Next relationships</button>
          )}
        </div>
      )}
      {notes.length > 0 && <p role="status" class="shrink-0 truncate text-xs text-warning" title={state.notes.join(' ')}>{state.notes.join(' ')}</p>}
      {mode === 'graph' ? <Graph node={node} inbound={inbound} outbound={outbound} onSelect={onSelect} /> : (
        rows.length
          ? <EdgeList rows={rows} onSelect={onSelect} />
          : <p role="status" class={PLACEHOLDER}>No indexed relationships on this page.</p>
      )}
    </>
  );
}

// The heading is its own row of the right column so it survives the collapse; the body below it keeps the
// region, named by this heading, and animates its track to nothing. The chevron turns while the track
// shrinks: the button states the disclosure, the transition shows it.
export function NodeRelationshipsHeading({ symbol, mode, onMode, open, onToggle }) {
  return (
    <div data-slot="relationships-heading"
      class="flex shrink-0 flex-wrap items-center justify-between gap-x-2 gap-y-1 border-b border-border px-2 py-1">
      <h2 id="relationship-graph-title" class="min-w-0">
        <button type="button" class={HEADING_TOGGLE} aria-expanded={open} aria-controls={BODY_ID} onClick={onToggle}
          title={open ? 'Collapse the one-hop relationships' : 'Expand the one-hop relationships'}>
          <ChevronDown aria-hidden="true" class={'size-3.5 shrink-0 transition-transform' + (open ? '' : ' -rotate-90')} />
          One-hop relationships
        </button>
      </h2>
      {symbol && (
        <div class="flex flex-wrap gap-1">
          <button type="button" class="dashboard-tab inline-flex min-h-6 items-center gap-1 px-1.5 text-xs" aria-label="Graph, 1-Hop Visual Graph" aria-pressed={mode === 'graph'} onClick={() => onMode('graph')}>
            <Share2 aria-hidden="true" class="size-3.5" /> Graph
          </button>
          <button type="button" class="dashboard-tab inline-flex min-h-6 items-center gap-1 px-1.5 text-xs" aria-label="List, Structured List" aria-pressed={mode === 'list'} onClick={() => onMode('list')}>
            <List aria-hidden="true" class="size-3.5" /> List
          </button>
        </div>
      )}
    </div>
  );
}

// The parent owns the height; this section fills the body row and clips, so nothing in the pane scrolls.
// Collapsed, the row is zero tall: the section is inert and out of the accessibility tree rather than
// `hidden`, because a display of none cannot animate the row it sits in.
export default function NodeRelationshipComponent({ project, symbol, mode, selectionKey, onSelect, onImpact, open }) {
  return (
    <section data-slot="node-relationships" aria-labelledby="relationship-graph-title" id={BODY_ID}
      aria-hidden={open ? undefined : 'true'} inert={open ? undefined : true}
      class="flex min-h-0 min-w-0 flex-col overflow-clip">
      <div class="flex min-h-0 flex-1 flex-col gap-1 overflow-clip p-2">
        {symbol
          ? (
            <TraceResult key={selectionKey} project={project} symbol={symbol} mode={mode}
              onSelect={onSelect} onImpact={onImpact} />
          )
          : <p role="status" class={PLACEHOLDER}>Select a symbol to see its incoming and outgoing relationships.</p>}
      </div>
    </section>
  );
}
