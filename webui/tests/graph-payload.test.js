import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { graphState, isGraphNeighbors, isGraphProjection } from '../src/pages/sangkar/helper.ts';

const node = (id, x, y, extra = {}) => ({
  id, kind: 'function', name: id, qn: `src/main.ts::${id}`, path: 'src/main.ts',
  start_line: 1, end_line: 2, x, y, degree: 1, ...extra,
});
const projection = (edges, overrides = {}) => ({
  generation: 'g1', nodes: [node('1', 0, 0), node('2', 100, 0)], edges,
  nodes_truncated: false, edges_truncated: false, ...overrides,
});

describe('graph payload contract', () => {
  it('accepts a projection whose nodes and edges carry every field the canvas reads', () => {
    // The projection is filtered client-side, so a missing field is a contract violation, not a
    // render state. A file node has no single line span, which is why those two may be null.
    const file = { id: '3', kind: 'file', qn: 'src/main.ts', path: 'src/main.ts', start_line: null, end_line: null, x: 50, y: 40, degree: 2 };
    assert.equal(isGraphProjection(projection(
      [{ source: '1', target: '2', kind: 'contains', weight: 1 }],
      { nodes: [node('1', 0, 0), node('2', 100, 0), file] },
    )), true);
    assert.equal(isGraphProjection(projection([{ source: '1', target: '2', kind: 'calls', weight: 3 }])), true);
  });

  it('rejects a projection without its generation or without boolean truncation flags', () => {
    const edges = [{ source: '1', target: '2', kind: 'calls', weight: 3 }];
    assert.equal(isGraphProjection(projection(edges, { generation: undefined })), false);
    assert.equal(isGraphProjection(projection(edges, { nodes_truncated: undefined })), false);
    assert.equal(isGraphProjection(projection(edges, { edges_truncated: 'no' })), false);
  });

  it('rejects an edge that lost its kind and a node without a finite position', () => {
    assert.equal(isGraphProjection(projection([{ source: '1', target: '2', weight: 1 }])), false);
    assert.equal(isGraphProjection(projection([{ source: '1', target: '2', kind: 4, weight: 1 }])), false);
    assert.equal(isGraphProjection(projection([], { nodes: [node('1', 0, 0), node('2', Number.NaN, 0)] })), false);
    assert.equal(isGraphProjection(projection([], { nodes: [node('1', 0, 0), node('2', '100', 0)] })), false);
  });

  it('accepts one-hop neighbours with the strongest relation kind and rejects a kindless pair', () => {
    const fresh = {
      generation: 'g1', node: node('2', 100, 0),
      incoming: [{ node: node('1', 0, 0), kind: 'calls', weight: 3 }],
      outgoing: [{ node: node('3', 200, 0), kind: 'contains', weight: 1 }],
    };
    assert.equal(isGraphNeighbors(fresh), true);
    assert.equal(isGraphNeighbors({ ...fresh, incoming: [{ node: node('1', 0, 0), weight: 3 }] }), false);
  });

  it('counts not-indexed symbols from the skipped total when coverage rows are grouped', () => {
    const state = graphState({
      status: 'ok',
      totals: {},
      coverage: {
        complete: false,
        skipped: 35,
        not_indexed: [{ path: '.ppm/', reason: 'size_limit', count: 35 }],
        failed: 0,
      },
      payload: { node, in: [], out: [] },
    });
    assert.ok(state.notes.some(note => note.includes('35 not indexed')));
  });
});
