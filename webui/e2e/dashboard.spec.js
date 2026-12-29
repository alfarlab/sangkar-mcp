import { expect, test } from './fixtures.js';

const HOSTILE = '<img src=x onerror="window.__pwned=1">';
const SEVEN_TOOLS = ['status', 'trace', 'summary', 'search', 'impact', 'expand', 'index'];
const MAIN_QN = 'src/main.rs::helper';

// Records requests, API error responses, and page failures for one test.
function observe(page) {
  const seen = { requests: [], problems: [], apiErrors: [], resourceErrors: 0, pending: [], navigations: 0 };
  page.on('request', request => seen.requests.push(request.url()));
  page.on('dialog', dialog => seen.problems.push(`dialog: ${dialog.message()}`));
  page.on('pageerror', error => seen.problems.push(`pageerror: ${error.message}`));
  page.on('console', message => {
    if (message.type() !== 'error') return;
    // A browser may still ask for /favicon.ico; index.html declares the Sangkar mark instead.
    if (message.location().url.endsWith('/favicon.ico')) return;
    if (message.text().startsWith('Failed to load resource')) seen.resourceErrors += 1;
    else seen.problems.push(`console error: ${message.text()}`);
  });
  page.on('response', response => {
    if (!response.url().includes('/webui/api/') || response.status() < 400) return;
    seen.pending.push(
      response.json().then(
        body => seen.apiErrors.push({ status: response.status(), code: body?.error?.code, url: response.url() }),
        () => seen.apiErrors.push({ status: response.status(), code: null, url: response.url() }),
      ),
    );
  });
  page.on('framenavigated', frame => {
    if (frame === page.mainFrame()) seen.navigations += 1;
  });
  return seen;
}

// Clean means: no page errors or dialogs, and every failed resource load is an expected not_indexed 409 API answer.
async function assertClean(seen) {
  await Promise.all(seen.pending);
  const unexpected = seen.apiErrors.filter(error => !(error.status === 409 && error.code === 'not_indexed'));
  expect(unexpected, `unexpected API errors: ${JSON.stringify(unexpected)}`).toEqual([]);
  expect(seen.resourceErrors, 'failed resource loads without a matching API error').toBe(seen.apiErrors.length);
  expect(seen.problems).toEqual([]);
}

async function openSangkar(page, origin, repo) {
  await page.goto(`${origin}/#sangkar`);
  await page.locator('#project-select').selectOption(repo.id);
  await expect(page.locator('#project-root')).toHaveText(repo.root);
  await expect(page.getByRole('heading', { name: 'Sangkar', exact: true })).toBeVisible();
}

async function runTool(page, name) {
  await page.locator('#tool-select').selectOption(name);
  await page.getByRole('button', { name: `Run ${name}`, exact: true }).click();
}

test('routing: every request is same-origin under /webui/api and the document is served by the daemon', async ({ page, daemon }) => {
  const seen = observe(page);
  await openSangkar(page, daemon.origin, daemon.repos.a);
  await expect(page.locator('button[aria-label="src/main.rs"]')).toBeVisible();
  await page.locator('#tool-select').selectOption('search');
  await page.locator('#tool-field-query').fill('helper');
  await page.getByRole('button', { name: 'Run search', exact: true }).click();
  await expect(page.getByText("Found 1 declaration for 'helper'")).toBeVisible();

  const offOrigin = seen.requests.filter(url => !url.startsWith(`${daemon.origin}/`));
  expect(offOrigin, `off-origin requests (CDN, font, remote API): ${offOrigin.join(', ')}`).toEqual([]);
  const outsidePrefix = seen.requests.filter(url => {
    const path = new URL(url).pathname;
    return !(path === '/' || path.startsWith('/webui/api/') || path.startsWith('/assets/') || path === '/favicon.ico');
  });
  expect(outsidePrefix, `same-origin requests outside /webui/api: ${outsidePrefix.join(', ')}`).toEqual([]);
  expect(seen.requests.some(url => url.startsWith(`${daemon.origin}/webui/api/`))).toBe(true);
  await assertClean(seen);

  // Browser-origin proof: the page's host:port is the daemon URL the fixture read from `daemon status --json`.
  expect(await page.evaluate(() => location.host)).toBe(new URL(daemon.origin).host);
});

test('live append: a telemetry record written to the project appears without reload', async ({ page, daemon }) => {
  const seen = observe(page);
  await page.goto(`${daemon.origin}/`);
  await page.getByRole('link', { name: 'Telemetry', exact: true }).click();
  await page.locator('#project-select').selectOption(daemon.repos.a.id);
  // Scoped to the region: the KPI card carries an 'Execution Events' label of its own, and strict mode
  // refuses an unscoped heading locator that matches both.
  const events = page.getByRole('region', { name: 'Execution Events' });
  await expect(events.getByRole('heading', { name: 'Execution Events', exact: true })).toBeVisible();
  const navigationsBefore = seen.navigations;

  await daemon.appendTelemetry('a', { function: 'live-append-probe' });

  // Telemetry polls every 5s; allow two poll intervals.
  await expect(events.getByRole('cell', { name: 'live-append-probe', exact: true })).toBeVisible({ timeout: 15_000 });
  expect(seen.navigations, 'page navigated (reloaded) during live append').toBe(navigationsBefore);
  await assertClean(seen);
});

test('telemetry: sections render, the chips narrow the events, and the detail panel opens', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  // Appended before the page loads, so the first snapshot already carries the record: the fixture writes
  // function 'search' with status 'ok', so no dotted name, no not_found row, and an '—' delta is fine.
  await daemon.appendTelemetry('a', { duration_ms: 5 });
  await page.goto(`${daemon.origin}/#telemetry`);
  await page.locator('#project-select').selectOption(a.id);

  // The KPI labels are h3 inside the cards and the section headings are h2, so the level keeps the two
  // 'Execution Events' apart without an unscoped strict-mode collision.
  const kpi = label => page.getByRole('heading', { name: label, exact: true, level: 3 });
  for (const label of ['Execution Events', 'Success Rate', 'Median Latency (p50)', 'Active Days']) {
    await expect(kpi(label), `KPI card ${label}`).toBeVisible();
  }

  await expect(page.getByRole('region', { name: 'Surface Distribution' })).toBeVisible();

  const breakdown = page.getByRole('region', { name: 'Execution Breakdown' });
  await expect(breakdown).toBeVisible();
  await expect(breakdown.getByRole('cell', { name: 'search', exact: true })).toBeVisible();
  expect(await breakdown.getByRole('row').count(), 'breakdown rows, header included').toBeGreaterThan(1);

  // The surface chips split the table client-side. The fixture's surfaces are whatever it wrote, so the
  // assertions follow each chip's own count: a chip shows exactly its rows, every one of them on its
  // surface, and a chip with no rows shows the filtered-empty sentence instead of the window's.
  const chip = label => breakdown.getByRole('button', { name: new RegExp(`^${label} \\(`) });
  const countOf = async target => Number((await target.textContent()).match(/\(([\d,]+)\)/)[1].replaceAll(',', ''));
  const bodyRows = breakdown.locator('tbody tr');
  const functionCells = breakdown.locator('tbody tr td:first-child');
  for (const label of ['All', 'WebUI', 'MCP', 'CLI']) await expect(chip(label)).toBeVisible();
  await expect(breakdown.getByRole('cell', { name: 'search', exact: true })).toHaveCount(1);
  await chip('CLI').click();
  await expect(chip('CLI')).toHaveAttribute('aria-pressed', 'true');
  await expect(bodyRows).toHaveCount(await countOf(chip('CLI')));
  for (const name of await functionCells.allTextContents()) expect(name.startsWith('cli.')).toBe(true);
  await chip('WebUI').click();
  await expect(breakdown.getByRole('cell', { name: 'search', exact: true })).toHaveCount(0);
  if ((await countOf(chip('WebUI'))) === 0) {
    await expect(breakdown.getByText('No execution events match this filter.')).toBeVisible();
  }
  await chip('All').click();
  await expect(breakdown.getByRole('cell', { name: 'search', exact: true })).toHaveCount(1);

  // The disclosure is shut on first paint, and its content only enters the accessibility tree once open.
  const detail = page.getByRole('heading', { name: 'Tools · Per-tool latency', exact: true });
  const summary = page.locator('summary').filter({ hasText: 'Tools' });
  await expect(summary).toBeVisible();
  await expect(detail).toBeHidden();
  await summary.click();
  await expect(detail).toBeVisible();

  const events = page.getByRole('region', { name: 'Execution Events' });
  await expect(events).toBeVisible();
  // One expandable button per execution row: the empty-filter row has none, so the count is the row count.
  const rows = events.locator('tbody tr button[aria-expanded]');
  const all = events.getByRole('button', { name: /^All \(/ });
  const problems = events.getByRole('button', { name: /^Errors & Not Found \(/ });
  await expect(all).toBeVisible();
  await expect(problems).toBeVisible();
  const chipCount = async chip => Number((await chip.textContent()).match(/\(([\d,]+)\)/)[1].replaceAll(',', ''));
  await expect(rows).toHaveCount(await chipCount(all));

  // Filtering is client-side. Only the 5s poll and the load-time comparison ask for `since=`, so the
  // comparison is limited to those URLs and taken immediately around the click.
  const narrowed = await chipCount(problems);
  const sinceRequests = () => seen.requests.filter(url => url.includes(`/webui/api/projects/${a.id}/telemetry?since=`));
  const before = sinceRequests();
  await problems.click();
  expect(sinceRequests(), 'a chip click refetched telemetry').toEqual(before);
  await expect(problems).toHaveAttribute('aria-pressed', 'true');
  await expect(rows).toHaveCount(narrowed);
  if (narrowed === 0) await expect(events.getByText('No execution events match this filter.')).toBeVisible();
  await assertClean(seen);
});

test('selector isolation: switching project shows only that project content', async ({ page, daemon }) => {
  const seen = observe(page);
  await openSangkar(page, daemon.origin, daemon.repos.a);
  await expect(page.locator('button[aria-label="src/main.rs"]')).toBeVisible();
  await expect(page.locator('button[aria-label="src/lib.rs"]')).toHaveCount(0);

  await page.locator('#project-select').selectOption(daemon.repos.b.id);
  await expect(page.locator('#project-root')).toHaveText(daemon.repos.b.root);
  await expect(page.locator('button[aria-label="src/lib.rs"]')).toBeVisible();
  await expect(page.locator('button[aria-label="src/main.rs"]')).toHaveCount(0);
  await assertClean(seen);
});

test('empty index: a registered repo with no published graph shows the empty state, not an error', async ({ page, daemon }) => {
  const seen = observe(page);
  await openSangkar(page, daemon.origin, daemon.repos.c);
  await expect(page.getByRole('status').filter({ hasText: 'No published index for this project' }).first()).toBeVisible();
  // main.jsx always renders an empty role=alert; only a non-empty one is an error.
  await expect(page.getByRole('alert').filter({ hasText: /\S/ })).toHaveCount(0);
  await assertClean(seen);
});

test('tree: indexed files and symbols render for the project', async ({ page, daemon }) => {
  const seen = observe(page);
  await openSangkar(page, daemon.origin, daemon.repos.a);
  await page.locator('button[aria-label="src/main.rs"]').click();
  await expect(page.locator('button[title="src/main.rs::run"]')).toBeVisible();
  await expect(page.locator('button[title="src/main.rs::helper"]')).toBeVisible();
  await assertClean(seen);
});

test('tree: automatically loads every file page and filters the full list', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  const cursors = [];
  await page.route(`**/projects/${a.id}/tree**`, route => {
    const query = new URL(route.request().url()).searchParams;
    if (query.has('file')) return route.continue();
    const after = query.get('after');
    cursors.push(after);
    const entries = after === 'page-2' ? [{ path: 'z-last/target.rs', language: 'rust' }]
      : Array.from({ length: 100 }, (_, i) => ({ path: `src/file-${i}.rs`, language: 'rust' }));
    return route.fulfill({ json: { entries, generation: 'test-gen', next: after ? null : 'page-2' } });
  });
  await openSangkar(page, daemon.origin, a);
  const file = page.getByRole('button', { name: 'z-last/target.rs', exact: true });
  await expect(file).toBeVisible();
  expect(cursors).toEqual([null, 'page-2']);
  await expect(page.getByRole('button', { name: 'Load more files' })).toHaveCount(0);
  await page.getByRole('searchbox', { name: 'Filter indexed files' }).fill('target.rs');
  await expect(file).toBeVisible();
  await expect(page.getByText('1 of 101 indexed files shown.')).toBeVisible();
});

test('tree: file and symbol panes stay equal with independent scrolling', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  await page.route(`**/projects/${a.id}/tree**`, route => {
    const isOutline = new URL(route.request().url()).searchParams.has('file');
    const entries = isOutline
      ? Array.from({ length: 60 }, (_, i) => ({ id: i + 1, qn: `src/main.rs::f${i}`, name: `f${i}`, kind: 'function', line: i + 1 }))
      : [{ path: 'src/main.rs', language: 'rust' }, ...Array.from({ length: 59 }, (_, i) => ({ path: `src/page-${i}.rs`, language: 'rust' }))];
    return route.fulfill({ json: { entries, generation: 'test-gen', next: null } });
  });
  await page.setViewportSize({ width: 1600, height: 900 });
  await openSangkar(page, daemon.origin, a);
  const explorer = page.getByRole('region', { name: 'Explorer', exact: true });
  const symbols = page.getByRole('region', { name: /^Symbols/ });
  const paneHeights = async () => [(await explorer.boundingBox()).height, (await symbols.boundingBox()).height];
  const before = await paneHeights();
  expect(Math.abs(before[0] - before[1])).toBeLessThanOrEqual(1);
  await page.getByRole('button', { name: 'src/main.rs', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Symbols in src/main.rs' })).toBeVisible();
  const files = page.getByLabel('Indexed files', { exact: true });
  const outline = page.getByLabel('Symbols', { exact: true });
  for (const viewport of [{ width: 1600, height: 900 }, { width: 390, height: 844 }]) {
    await page.setViewportSize(viewport);
    await expect(outline.getByRole('button', { name: /f59/ })).toBeVisible();
    const [fileHeight, symbolHeight] = await paneHeights();
    expect(Math.abs(fileHeight - symbolHeight)).toBeLessThanOrEqual(1);
    if (viewport.width === 1600) expect([fileHeight, symbolHeight]).toEqual(before);
    expect(await files.evaluate(el => el.scrollHeight - el.clientHeight)).toBeGreaterThan(0);
    expect(await outline.evaluate(el => el.scrollHeight - el.clientHeight)).toBeGreaterThan(0);
    await outline.evaluate(el => { el.scrollTop = el.scrollHeight; });
    expect(await outline.evaluate(el => el.scrollTop)).toBeGreaterThan(0);
    expect(await files.evaluate(el => el.scrollTop)).toBe(0);
  }
});

test('workspace: fixed desktop panels leave the full center body for the project canvas', async ({ page, daemon }) => {
  await page.setViewportSize({ width: 1280, height: 720 });
  await openSangkar(page, daemon.origin, daemon.repos.a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  await expect(overview.getByRole('application', { name: 'Project graph canvas' })).toBeVisible();
  await expect(overview.getByLabel('Graph status')).toContainText('Coverage:');
  await expect(overview.getByRole('list', { name: 'Node types' })).toBeVisible();
  await expect(overview.locator('[data-slot="graph-body"]').getByRole('list', { name: 'Node types' })).toBeVisible();

  await page.locator('button[aria-label="src/main.rs"]').click();
  await page.locator(`button[title="${MAIN_QN}"]`).click();
  await expect(page.getByRole('button', { name: 'Analyze file impact' })).toBeInViewport();
  await page.locator('#tool-select').selectOption('expand');

  const layout = await page.evaluate(() => {
    const measure = slot => {
      const el = document.querySelector(`[data-slot="${slot}"]`);
      const { x, y, width, height, bottom } = el.getBoundingClientRect();
      const style = getComputedStyle(el);
      return { x, y, width, height, bottom, overflow: style.overflowY, scroll: el.scrollHeight - el.clientHeight };
    };
    const body = document.querySelector('[data-slot="graph-body"]');
    const style = getComputedStyle(body);
    return {
      documentHeight: document.documentElement.scrollHeight, viewportHeight: window.innerHeight,
      workspace: measure('base-panel'), left: measure('left-panel'), center: measure('main-panel'), right: measure('right-panel'),
      files: measure('file-explorer'), symbols: measure('symbols-explorer'), workbench: measure('tool-console'),
      heading: measure('relationships-heading'), relationships: measure('node-relationships'),
      body: measure('graph-body'), canvas: measure('project-canvas'),
      bodyInsets: [style.padding, style.margin, style.borderWidth],
    };
  });
  const { workspace, left, center, right, files, symbols, workbench, heading, relationships, body, canvas } = layout;
  expect(layout.documentHeight).toBe(layout.viewportHeight);
  expect(workspace.bottom).toBe(layout.viewportHeight);
  for (const panel of [left, center, right]) expect(panel.height).toBe(workspace.height);
  expect(left.width).toBeCloseTo(workspace.width * 0.2);
  expect(center.width).toBeCloseTo(workspace.width * 0.6);
  expect(right.width).toBeCloseTo(workspace.width * 0.2);
  for (const pane of [files, symbols]) expect(pane.height).toBeCloseTo(workspace.height / 2);
  // The right column is three rows: the workbench, the one-hop heading, and the body that heading
  // discloses. The workbench and the body share what the heading leaves, so each is a half less a
  // heading's worth, and the three stack without a seam.
  expect(workbench.y).toBeCloseTo(right.y);
  expect(heading.y).toBeCloseTo(workbench.bottom);
  expect(relationships.y).toBeCloseTo(heading.bottom);
  expect(relationships.bottom).toBeCloseTo(right.bottom);
  expect(workbench.height).toBeCloseTo(relationships.height);
  expect(workbench.height).toBeLessThan(workspace.height / 2);
  expect(workbench.overflow).toBe('auto');
  expect(workbench.scroll).toBeGreaterThan(0);
  expect(relationships.overflow).toBe('clip');
  expect(layout.bodyInsets).toEqual(['0px', '0px', '0px']);
  expect([canvas.x, canvas.y, canvas.width, canvas.height]).toEqual([body.x, body.y, body.width, body.height]);
});

test('workspace: the one-hop body collapses into its heading and the workbench takes the half', async ({ page, daemon }) => {
  await page.setViewportSize({ width: 1280, height: 720 });
  await openSangkar(page, daemon.origin, daemon.repos.a);
  const column = page.locator('[data-slot="right-panel"]');
  const heading = page.getByRole('heading', { name: 'One-hop relationships' });
  const toggle = page.getByRole('button', { name: 'One-hop relationships', exact: true });
  const body = page.locator('[data-slot="node-relationships"]');
  const workbench = page.locator('[data-slot="tool-console"]');
  const height = locator => locator.evaluate(el => el.getBoundingClientRect().height);

  // Both states list the same three rows in the same kinds, so the browser interpolates the tracks.
  const motion = await column.evaluate(el => {
    const style = getComputedStyle(el);
    return { property: style.transitionProperty, duration: style.transitionDuration };
  });
  expect(motion.property).toContain('grid-template-rows');
  expect(motion.duration).not.toBe('0s');

  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  await expect(body).toHaveJSProperty('inert', false);
  const openBody = await height(body);
  const openWorkbench = await height(workbench);
  expect(openBody).toBeGreaterThan(0);

  // The disclosure is sampled frame by frame: a body that shrinks instead of jumping is all a test can
  // honestly call smooth, and an interpolated frame is the evidence for it.
  const frames = await page.evaluate(async () => {
    const trigger = document.querySelector('#relationship-graph-title button');
    const pane = document.querySelector('[data-slot="node-relationships"]');
    const seen = [];
    trigger.click();
    for (let i = 0; i < 20; i++) {
      await new Promise(resolve => requestAnimationFrame(resolve));
      seen.push(pane.getBoundingClientRect().height);
    }
    return seen;
  });
  for (let i = 1; i < frames.length; i++) expect(frames[i]).toBeLessThanOrEqual(frames[i - 1] + 0.5);
  expect(frames.at(-1)).toBeLessThan(2);
  expect(frames.some(frame => frame > 4 && frame < openBody - 8)).toBe(true);

  // Collapsed, the heading stays as the column's last row and the workbench has the room above it.
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await expect(body).toHaveJSProperty('inert', true);
  await expect(body).toHaveAttribute('aria-hidden', 'true');
  await expect(heading).toBeVisible();
  const collapsed = await page.evaluate(() => {
    const box = slot => document.querySelector(`[data-slot="${slot}"]`).getBoundingClientRect();
    return {
      columnBottom: box('right-panel').bottom,
      headingTop: box('relationships-heading').top,
      headingBottom: box('relationships-heading').bottom,
      workbench: box('tool-console'),
    };
  });
  expect(collapsed.headingBottom).toBeCloseTo(collapsed.columnBottom);
  expect(collapsed.workbench.bottom).toBeCloseTo(collapsed.headingTop);
  expect(collapsed.workbench.height).toBeGreaterThan(openWorkbench);
  expect(await height(body)).toBeLessThan(2);

  // Reopening hands the half back.
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  await expect(body).toHaveJSProperty('inert', false);
  await expect(body).not.toHaveAttribute('aria-hidden', 'true');
  await expect.poll(() => height(body)).toBeCloseTo(openBody);

  // Reduced motion keeps both states and drops the tween.
  await page.emulateMedia({ reducedMotion: 'reduce' });
  expect(await column.evaluate(el => getComputedStyle(el).transitionDuration)).toBe('0s');
  await page.emulateMedia({ reducedMotion: 'no-preference' });
});

test('graph: the header is two compact rows and the legend floats on the canvas', async ({ page, daemon }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await openSangkar(page, daemon.origin, daemon.repos.a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  await expect(overview.getByText(/^\d[\d,]* \/ \d[\d,]* nodes · \d[\d,]* \/ \d[\d,]* edges$/)).toBeVisible();
  const header = overview.locator('header');
  // Two toolbar rows where six stacked lines used to be, each row no taller than its controls.
  expect((await header.boundingBox()).height).toBeLessThanOrEqual(80);
  const rows = await header.evaluate(el => [...el.children].slice(0, 2).map(child => child.getBoundingClientRect().height));
  expect(rows[0]).toBeLessThanOrEqual(30);
  expect(rows[1]).toBeLessThanOrEqual(26);
  await expect(overview.locator('[data-slot="graph-body"]').getByRole('list', { name: 'Node types' })).toBeVisible();

  // The long line-style sentence is a disclosure now, opened by the toolbar's help button.
  await expect(overview.getByText(/Every relation is a solid line/)).toHaveCount(0);
  await overview.getByRole('button', { name: 'Line styles' }).click();
  await expect(overview.getByText(/Every relation is a solid line/)).toBeVisible();
  // The disclosure closes on a `window` keydown that its effect installs after the render that showed
  // the note, so a single Escape can land before the listener exists. Retrying the press keeps the
  // assertion — Escape closes it — while refusing to depend on that scheduling race.
  await expect(async () => {
    await page.keyboard.press('Escape');
    await expect(overview.getByText(/Every relation is a solid line/)).toHaveCount(0);
  }).toPass({ timeout: 10_000 });
});

test('graph: project overview opens one-hop details by keyboard without hiding the overview', async ({ page, daemon }) => {
  const seen = observe(page);
  await openSangkar(page, daemon.origin, daemon.repos.a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  await expect(overview.getByText(/^\d[\d,]* \/ \d[\d,]* nodes · \d[\d,]* \/ \d[\d,]* edges$/)).toBeVisible();
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect(canvas).toBeVisible();
  await expect(page.getByRole('heading', { name: 'helper', exact: true })).toHaveCount(0);
  expect(seen.requests.filter(url => url.endsWith('/tools/trace'))).toEqual([]);

  // Wait for the projection and one painted frame, or the first arrow press lands on an empty node list
  // and is swallowed.
  await expect.poll(() => seen.requests.filter(url => url.includes('/graph/projection')).length).toBeGreaterThan(0);
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));

  // With keyboard focus, arrows traverse circles in layout order and Enter opens the node. The worker
  // computes that order, so the bound is larger than the node count: every node is visited at most once.
  await canvas.focus();
  for (let i = 0; i < 16 && !(await overview.getByText('function: src/main.rs::helper', { exact: true }).count()); i++) {
    await canvas.press('ArrowRight');
  }
  await expect(overview.getByText('function: src/main.rs::helper', { exact: true })).toBeVisible();
  await canvas.press('Enter');
  await expect(page.getByRole('heading', { name: 'helper', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Open src/main.rs::run', exact: true })).toBeVisible();
  await expect(canvas).toBeVisible();
  await page.getByRole('button', { name: 'Clear focus', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'helper', exact: true })).toHaveCount(0);
  await expect(canvas).toBeVisible();
  await assertClean(seen);
});

const GENERATION = 'test-generation';
const FILE_NODE = { id: '1', kind: 'file', name: 'main.rs', qn: 'src/main.rs::main.rs', path: 'src/main.rs', start_line: null, end_line: null, x: -100, y: 0, degree: 1 };
const FN_NODE = { id: '2', kind: 'function', name: 'helper', qn: MAIN_QN, path: 'src/main.rs', start_line: 4, end_line: 4, x: 100, y: 0, degree: 1 };
const CALL_EDGE = { source: '2', target: '1', kind: 'calls', weight: 1 };

const projectionOf = (nodes, edges) => ({ generation: GENERATION, nodes, edges, nodes_truncated: false, edges_truncated: false });

// The nodes the health routes describe, with the two ids the projection above already uses for the same
// entities: 1 is the src/main.rs file node and 2 is src/main.rs::helper, so a health, orphan or blast row
// names a node the canvas draws. helper keeps the projection's lines; the symbols the projection does not
// draw carry the lines the fixture sources give them (run 1-3, sink 7, spare 1).
const HEALTH_NODES = [
  { id: 1, qn: 'src/main.rs::main.rs', kind: 'file', name: 'main.rs', path: 'src/main.rs', start_line: null, end_line: null },
  { id: 2, qn: MAIN_QN, kind: 'function', name: 'helper', path: 'src/main.rs', start_line: 4, end_line: 4 },
  { id: 3, qn: 'src/main.rs::run', kind: 'function', name: 'run', path: 'src/main.rs', start_line: 1, end_line: 3 },
  { id: 4, qn: 'src/main.rs::sink', kind: 'function', name: 'sink', path: 'src/main.rs', start_line: 7, end_line: 7 },
  { id: 5, qn: 'src/extra.rs::extra.rs', kind: 'file', name: 'extra.rs', path: 'src/extra.rs', start_line: null, end_line: null },
  { id: 6, qn: 'src/extra.rs::spare', kind: 'function', name: 'spare', path: 'src/extra.rs', start_line: 1, end_line: 1 },
];
const nodeById = new Map(HEALTH_NODES.map(node => [node.id, node]));

// The orphan candidates an index of those sources reports, in the server's `qn` order: the src/extra.rs
// function first, then the src/main.rs one. `run` is excluded by name and `helper` because `run` calls it.
const orphanRow = id => {
  const { qn, kind, path, start_line, end_line } = nodeById.get(id);
  return { id, qn, kind, path, start_line, end_line };
};
const ORPHAN_CANDIDATES = [6, 4].map(orphanRow);

// Per node: its degrees, the coupling the publish measured and who depends on it. `run` calls `helper`,
// and no test or entry-point row exists to reach.
const BLAST_FACTS = new Map([
  [1, { in_degree: 0, out_degree: 3, ca: 0, ce: 0, instability: null, dependents: [] }],
  [2, { in_degree: 2, out_degree: 0, ca: 1, ce: 0, instability: 0, dependents: [{ id: 3, qn: 'src/main.rs::run', kind: 'function', path: 'src/main.rs', start_line: 1, hop: 1, via: 'calls', is_test: false }] }],
  [3, { in_degree: 1, out_degree: 1, ca: 0, ce: 1, instability: 1, dependents: [] }],
  [4, { in_degree: 1, out_degree: 0, ca: 0, ce: 0, instability: null, dependents: [] }],
  [5, { in_degree: 0, out_degree: 1, ca: 0, ce: 0, instability: null, dependents: [] }],
  [6, { in_degree: 1, out_degree: 0, ca: 0, ce: 0, instability: null, dependents: [] }],
]);

// `graph/health` for that graph: the census an index of the fixture sources reports — six nodes, one
// coupling edge, no cycle and no hub, two orphan candidates — with the caps and the basis the server sends.
const healthOf = () => ({
  generation: GENERATION,
  basis: {
    schema: '0004',
    cycle_source: 'scc_id',
    coupling_source: 'ca/ce',
    hub_filter: { min_fan_in: 25, max_instability: 0.3 },
    blast: { nodes: HEALTH_NODES.length, edges: 1, complete: true },
  },
  totals: { cycles: 0, cycle_nodes: 0, orphans: ORPHAN_CANDIDATES.length, hubs: 0 },
  relations: { cycles: 'eq', hubs: 'eq', orphans: 'eq' },
  limits: { cycles: 100, hubs: 50, members_per_cycle: 12, orphan_candidates: 2000 },
  cycles: [],
  hubs: [],
});

// One page of candidates, filtered and cut where the server cuts it: `q` is matched case-insensitively
// against `qn` or `path`, `after` offsets the filtered list and `limit` caps the page that names it.
const orphansOf = (candidates, url) => {
  const query = url.searchParams;
  const needle = (query.get('q') ?? '').trim().toLowerCase();
  const filtered = candidates.filter(row => !needle || row.qn.toLowerCase().includes(needle) || row.path.toLowerCase().includes(needle));
  const limit = Math.min(Number(query.get('limit') ?? 100) || 100, 200);
  const after = Number(query.get('after') ?? 0) || 0;
  const next = after + limit;
  return {
    generation: GENERATION,
    total: filtered.length,
    // A candidate list shorter than the server's 2 000-row scan is the whole list behind its total.
    relation: candidates.length < 2000 ? 'eq' : 'gte',
    items: filtered.slice(after, next),
    next: next < filtered.length ? String(next) : null,
  };
};

// One node's blast radius in the server's shape, or `null` for an id this graph does not hold.
const blastOf = id => {
  const node = nodeById.get(id);
  if (!node) return null;
  const { in_degree, out_degree, ca, ce, instability, dependents } = BLAST_FACTS.get(id);
  return {
    generation: GENERATION,
    node: { ...node, is_test: false },
    metrics: { in_degree, out_degree, ca, ce, instability, tested_depth: null, cycle: null },
    dependents: {
      items: dependents,
      total: dependents.length,
      relation: 'eq',
      truncated: false,
      max_hop: dependents.at(-1)?.hop ?? 0,
      kinds: ['calls', 'imports'],
    },
    tests: [],
    entry_points: [],
    // The server names why the list is empty instead of letting it read as "none exist".
    absence: { entry_points: 'no published entry-point rows: is_entry is unpopulated and no endpoint pass runs' },
  };
};

// Path plus query, so a spec asserting paging reads the `after` the request actually sent.
const requestTarget = route => {
  const url = new URL(route.request().url());
  return url.pathname + url.search;
};

// Mocks the canonical graph routes. The projection answers with the whole published graph and its laid-out
// coordinates; stats reports its bounds, as the server does. Filtering happens in the browser, so the
// projection is the only graph request the canvas makes. The health, orphan and blast routes answer from
// the fixture repo's own nodes: `health` replaces the whole payload, `orphans` replaces the candidate list
// the stub pages, and `blast` is called with the route and the requested id, as `neighbors` is.
async function mockGraph(page, repo, { stats, projection, neighbors, health, orphans, blast } = {}) {
  const calls = { stats: 0, projection: [], neighbors: [], health: [], orphans: [], blast: [] };
  await page.route(`**/projects/${repo.id}/graph/stats`, route => {
    calls.stats += 1;
    return route.fulfill({ json: stats ?? { total_nodes: 2, total_edges: 1, bounds: { min_x: -100, max_x: 100, min_y: 0, max_y: 0 }, generation: GENERATION } });
  });
  await page.route(`**/projects/${repo.id}/graph/projection`, route => {
    calls.projection.push(new URL(route.request().url()).pathname);
    if (projection) return projection(route);
    return route.fulfill({ json: projectionOf([FILE_NODE, FN_NODE], [CALL_EDGE]) });
  });
  await page.route(`**/projects/${repo.id}/graph/node/*/neighbors`, route => {
    const id = route.request().url().split('/node/')[1].split('/')[0];
    calls.neighbors.push(id);
    if (neighbors) return neighbors(route, id);
    return route.fulfill({ json: { generation: GENERATION, node: FN_NODE, incoming: [{ node: FILE_NODE, kind: 'contains', weight: 1 }], outgoing: [] } });
  });
  await page.route(`**/projects/${repo.id}/graph/health`, route => {
    calls.health.push(requestTarget(route));
    return route.fulfill({ json: health ?? healthOf() });
  });
  await page.route(`**/projects/${repo.id}/graph/health/orphans*`, route => {
    calls.orphans.push(requestTarget(route));
    return route.fulfill({ json: orphansOf(orphans ?? ORPHAN_CANDIDATES, new URL(route.request().url())) });
  });
  await page.route(`**/projects/${repo.id}/graph/node/*/blast*`, route => {
    const id = route.request().url().split('/node/')[1].split('/')[0];
    calls.blast.push(requestTarget(route));
    if (blast) return blast(route, id);
    const answer = blastOf(Number(id));
    // An id the published graph does not hold is a missing resource, not an empty radius.
    if (!answer) return route.fulfill({ status: 404, json: { error: { code: 'not_found', message: 'WebUI API resource not found.' } } });
    return route.fulfill({ json: answer });
  });
  return calls;
}

test('graph: stats initialise the canvas and the projection is fetched once', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a);
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect(overview.getByText('2 / 2 nodes · 1 / 1 edges', { exact: true })).toBeVisible();
  await expect.poll(() => calls.projection.length).toBeGreaterThan(0);
  expect(calls.projection).toEqual([`/webui/api/projects/${a.id}/graph/projection`]);

  // The canvas holds the whole projection, so a wheel notch zooms client-side and asks for nothing.
  const { width, height } = await canvas.boundingBox();
  await canvas.hover({ position: { x: width / 2, y: height / 2 } });
  await page.mouse.wheel(0, -600);
  await page.waitForTimeout(400);
  expect(calls.projection).toHaveLength(1);
  expect(calls.stats).toBe(1);
  expect(await canvas.evaluate(node => getComputedStyle(node).cursor)).toBe('grab');
});

test('graph: empty bounds render the empty state without a projection request', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a, { stats: { total_nodes: 0, total_edges: 0, bounds: null, generation: GENERATION } });
  await openSangkar(page, daemon.origin, a);
  await expect(page.getByRole('region', { name: 'Project graph' }).getByRole('status').filter({ hasText: 'No nodes in the published graph.' })).toBeVisible();
  expect(calls.projection).toEqual([]);
});

test('graph: a projection from a different generation is discarded and the graph reloads stats', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  let served = 0;
  const calls = await mockGraph(page, a, {
    projection: route => {
      served += 1;
      const generation = served === 1 ? 'other-generation' : GENERATION;
      return route.fulfill({ json: { ...projectionOf([FILE_NODE], []), generation } });
    },
  });
  await openSangkar(page, daemon.origin, a);
  await expect(page.getByRole('region', { name: 'Project graph' }).getByRole('alert')).toContainText('Graph changed while loading');
  expect(calls.stats).toBe(1);
});

test('graph: a click on a node inspects its one-hop neighbours and cancels the stale request', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  // One node and no edges: the layout keeps the published place and the fit centres it, so the click lands
  // on the circle whether or not the worker has answered yet.
  const calls = await mockGraph(page, a, { projection: route => route.fulfill({ json: projectionOf([FN_NODE], []) }) });
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect(canvas).toBeVisible();
  // A node with no selected relation is hidden by default; keep it so there is a circle to click.
  await overview.getByRole('checkbox', { name: 'Hide disconnected nodes' }).uncheck();
  await expect.poll(() => calls.projection.length).toBeGreaterThan(0);
  const { width, height } = await canvas.boundingBox();
  await canvas.click({ position: { x: width / 2, y: height / 2 } });
  await expect(page.getByRole('heading', { name: 'helper', exact: true })).toBeVisible();
  expect(calls.neighbors).toEqual(['2']);
  await expect(overview.getByText(/1 in, 0 out/)).toBeVisible();
});

test('graph: a click on a node opens its file and marks the same symbol in the Symbols pane', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  // The mock carries the real node id, so the tree row the graph selects is the one it must mark.
  const tree = await page.request.get(`${daemon.origin}/webui/api/projects/${a.id}/tree?file=src%2Fmain.rs`).then(response => response.json());
  const helper = tree.entries.find(entry => entry.qn === MAIN_QN);
  expect(helper).toBeTruthy();
  const node = { ...FN_NODE, id: String(helper.id) };
  const calls = await mockGraph(page, a, { projection: route => route.fulfill({ json: projectionOf([node], []) }) });
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect(canvas).toBeVisible();
  // The only node has no relation, so it is hidden by default; keep it, then the fit centres it alone.
  await overview.getByRole('checkbox', { name: 'Hide disconnected nodes' }).uncheck();
  await expect.poll(() => calls.projection.length).toBeGreaterThan(0);
  const { width, height } = await canvas.boundingBox();
  await canvas.click({ position: { x: width / 2, y: height / 2 } });

  await expect(page.getByRole('heading', { name: 'helper', exact: true })).toBeVisible();
  const symbols = page.getByRole('region', { name: 'Symbols in src/main.rs' });
  await expect(symbols).toBeVisible();
  await expect(symbols.locator('button[title="src/main.rs::helper"]')).toHaveAttribute('aria-current', 'true');
  await expect(symbols.locator('button[title="src/main.rs::run"]')).not.toHaveAttribute('aria-current', 'true');
});

test('graph: a projection whose symbols share no relation hides the isolated nodes and says why', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  await mockGraph(page, a, {
    stats: { total_nodes: 2, total_edges: 0, bounds: { min_x: -100, max_x: 100, min_y: 0, max_y: 0 }, generation: GENERATION },
    projection: route => route.fulfill({ json: projectionOf([FILE_NODE, FN_NODE], []) }),
  });
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });

  // Defaults hide disconnected nodes, so an edge-free projection has nothing to draw at all.
  await expect(overview.getByText('0 / 2 nodes · 0 / 0 edges', { exact: true })).toBeVisible();
  await expect(overview.getByText('No nodes match this filter. Enable disconnected nodes to see all 2.', { exact: true })).toBeVisible();

  // Keeping them draws both circles and says the selected relations connect none of them.
  await overview.getByRole('checkbox', { name: 'Hide disconnected nodes' }).uncheck();
  await expect(overview.getByText('2 / 2 nodes · 0 / 0 edges', { exact: true })).toBeVisible();
  await expect(overview.getByText('The active nodes share no selected relation.', { exact: true })).toBeVisible();
  const { width, height } = await canvas.boundingBox();
  await canvas.hover({ position: { x: width - 24, y: height / 2 } });
  await expect.poll(() => canvas.evaluate(node => getComputedStyle(node).cursor)).toBe('pointer');
});

test('tree: a graph selection opens its file once and the Explorer stays on the file browsed next', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a);
  await openSangkar(page, daemon.origin, a);
  const canvas = page.getByRole('region', { name: 'Project graph' }).getByRole('application', { name: 'Project graph canvas' });
  await expect(canvas).toBeVisible();
  await expect.poll(() => calls.projection.length).toBeGreaterThan(0);
  const { width, height } = await canvas.boundingBox();
  await canvas.click({ position: { x: width - 24, y: height / 2 } });
  await expect(page.locator('#index-symbols-title')).toHaveText('Symbols in src/main.rs');

  // Following the selection must not pin the pane: a different file stays open and lists its own symbols.
  await page.locator('button[aria-label="src/extra.rs"]').click();
  await expect(page.locator('#index-symbols-title')).toHaveText('Symbols in src/extra.rs');
  await expect(page.locator('button[title="src/extra.rs::spare"]')).toBeVisible();
});

test('graph: the wheel zooms around the pointer without refetching the projection', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a);
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect(overview.getByText('2 / 2 nodes · 1 / 1 edges', { exact: true })).toBeVisible();
  await expect.poll(() => calls.projection.length).toBeGreaterThan(0);
  const { width, height } = await canvas.boundingBox();

  // One of the two nodes sits 24 px from the right edge at the fit zoom; one strong notch around the centre
  // pushes it off the canvas, so the same point stops being a node. Nothing was fetched in between.
  await canvas.hover({ position: { x: width - 24, y: height / 2 } });
  await expect.poll(() => canvas.evaluate(node => getComputedStyle(node).cursor)).toBe('pointer');
  await canvas.hover({ position: { x: width / 2, y: height / 2 } });
  await page.mouse.wheel(0, -600);
  await canvas.hover({ position: { x: width - 24, y: height / 2 } });
  await expect.poll(() => canvas.evaluate(node => getComputedStyle(node).cursor)).toBe('grab');
  expect(calls.projection).toHaveLength(1);
});

test('graph: dense node circles scale with zoom above and below fit', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  const nodes = Array.from({ length: 1000 }, (_, i) => ({
    ...FN_NODE, id: String(i + 3), x: 1000 + (i % 40) * 200, y: 1000 + Math.floor(i / 40) * 320,
  }));
  const hub = nodes[500].id;
  // Self-loops keep the nodes visible without pulling their published coordinates.
  const loop = id => ({ ...CALL_EDGE, source: id, target: id });
  const edges = [...nodes.map(node => loop(node.id)), ...Array.from({ length: 31 }, () => loop(hub))];
  await mockGraph(page, a, {
    stats: { total_nodes: nodes.length, total_edges: edges.length, bounds: { min_x: 1000, max_x: 8800, min_y: 1000, max_y: 8680 }, generation: GENERATION },
    projection: route => route.fulfill({ json: projectionOf(nodes, edges) }),
  });
  await page.addInitScript(() => {
    const proto = CanvasRenderingContext2D.prototype;
    const { arc, clearRect } = proto;
    proto.clearRect = function (...args) {
      if (this.canvas.getAttribute('aria-label') === 'Project graph canvas') this.canvas.nodeRadii = [];
      return clearRect.apply(this, args);
    };
    proto.arc = function (x, y, radius, ...args) {
      this.canvas.nodeRadii?.push(radius);
      return arc.call(this, x, y, radius, ...args);
    };
  });
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect(overview.getByText('1,000 / 1,000 nodes · 1,031 / 1,031 edges', { exact: true })).toBeVisible();
  await expect(overview.getByText('Updating layout…', { exact: true })).toBeHidden();
  const sizes = () => canvas.evaluate(el => {
    const radii = el.nodeRadii ?? [];
    return { leaf: Math.min(...radii), hub: Math.max(...radii) };
  });
  await expect.poll(sizes).toEqual({ leaf: 1, hub: 3 });
  await overview.getByRole('button', { name: 'Zoom in' }).click();
  await expect.poll(sizes).toEqual({ leaf: expect.closeTo(1.6, 6), hub: expect.closeTo(4.8, 6) });
  await overview.getByRole('button', { name: 'Fit graph' }).click();
  await expect.poll(sizes).toEqual({ leaf: 1, hub: 3 });
  await overview.getByRole('button', { name: 'Zoom out' }).click();
  await expect.poll(sizes).toEqual({ leaf: expect.closeTo(0.625, 6), hub: expect.closeTo(1.875, 6) });
});

test('graph: the pointer becomes a hand over a node', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a);
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect.poll(() => calls.projection.length).toBeGreaterThan(0);
  const { width, height } = await canvas.boundingBox();

  // One node sits on the right edge of the fit bounds, 24 px from the canvas edge, whatever the worker's
  // layout puts there.
  await canvas.hover({ position: { x: width - 24, y: height / 2 } });
  await expect.poll(() => canvas.evaluate(node => getComputedStyle(node).cursor)).toBe('pointer');

  // The canvas centre is empty world space: panning, not a node.
  await canvas.hover({ position: { x: width / 2 + 40, y: height / 2 + 40 } });
  await expect.poll(() => canvas.evaluate(node => getComputedStyle(node).cursor)).toBe('grab');
});

test('graph: selecting a symbol in the Explorer focuses its node without a second projection', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a);
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect.poll(() => calls.projection.length).toBeGreaterThan(0);
  const fetched = calls.projection.length;

  await page.locator('button[aria-label="src/main.rs"]').click();
  await page.locator('button[title="src/main.rs::helper"]').click();

  // The selection loads the node's neighbours and recentres the camera on it; the camera move is client-side,
  // so the projection is still the one request the canvas made.
  await expect.poll(() => calls.neighbors.length).toBeGreaterThan(0);
  expect(calls.neighbors).toHaveLength(1);
  await expect(overview.locator('#project-graph-help')).toContainText(`function: ${MAIN_QN}`);
  await expect(page.getByRole('heading', { name: 'helper', exact: true })).toBeVisible();
  expect(calls.projection).toHaveLength(fetched);
  await expect(canvas).toBeVisible();
});

test('graph: a neighbours response from a different generation is ignored', async ({ page, daemon }) => {
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a, {
    stats: { total_nodes: 1, total_edges: 0, bounds: { min_x: 100, max_x: 100, min_y: 0, max_y: 0 }, generation: GENERATION },
    projection: route => route.fulfill({ json: projectionOf([FN_NODE], []) }),
    neighbors: route => route.fulfill({ json: { generation: 'other', node: FN_NODE, incoming: [], outgoing: [] } }),
  });
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect(canvas).toBeVisible();
  // Nodes arrive with the projection; keep the relation-free node, then wait before clicking.
  await overview.getByRole('checkbox', { name: 'Hide disconnected nodes' }).uncheck();
  await expect.poll(() => calls.projection.length).toBeGreaterThan(0);
  await expect(overview.getByText('1 / 1 nodes · 0 / 0 edges', { exact: true })).toBeVisible();
  const { width, height } = await canvas.boundingBox();
  await canvas.click({ position: { x: width / 2, y: height / 2 } });
  await expect(overview.getByRole('alert')).toContainText('Graph changed while loading');
  expect(calls.neighbors).toEqual(['2']);
});

// A file containing two functions that call each other, plus a symbol reachable only by an import.
const PIPELINE_NODES = [
  { id: '10', kind: 'file', name: 'main.rs', qn: 'src/main.rs::main.rs', path: 'src/main.rs', start_line: null, end_line: null, x: 0, y: 0, degree: 3 },
  { id: '11', kind: 'function', name: 'run', qn: 'src/main.rs::run', path: 'src/main.rs', start_line: 1, end_line: 3, x: 100, y: 100, degree: 2 },
  { id: '12', kind: 'function', name: 'helper', qn: MAIN_QN, path: 'src/main.rs', start_line: 4, end_line: 4, x: 200, y: 100, degree: 2 },
  { id: '20', kind: 'module', name: 'ext', qn: 'src/ext.rs::ext', path: 'src/ext.rs', start_line: null, end_line: null, x: 300, y: 0, degree: 1 },
];
const PIPELINE_EDGES = [
  { source: '10', target: '11', kind: 'contains', weight: 1 },
  { source: '10', target: '12', kind: 'contains', weight: 1 },
  { source: '11', target: '12', kind: 'calls', weight: 1 },
  { source: '20', target: '10', kind: 'imports', weight: 1 },
];

test('graph: every filter change re-extracts and re-lays out the subgraph', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a, {
    stats: { total_nodes: 4, total_edges: 4, bounds: { min_x: 0, max_x: 300, min_y: 0, max_y: 100 }, generation: GENERATION },
    projection: route => route.fulfill({ json: projectionOf(PIPELINE_NODES, PIPELINE_EDGES) }),
  });
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });

  // Defaults: All Relations with disconnected nodes hidden keeps the whole published graph.
  await expect(overview.getByText('4 / 4 nodes · 4 / 4 edges', { exact: true })).toBeVisible();
  await expect.poll(() => calls.projection.length).toBe(1);

  // Execution Flow keeps only the call, so the file and the import-only symbol leave the layout.
  await overview.getByRole('button', { name: 'Execution Flow', exact: true }).click();
  await expect(overview.getByRole('button', { name: 'Execution Flow', exact: true })).toHaveAttribute('aria-pressed', 'true');
  await expect(overview.getByText('2 / 4 nodes · 1 / 4 edges', { exact: true })).toBeVisible();

  // Keeping disconnected nodes brings them back without their unselected lines.
  await overview.getByRole('checkbox', { name: 'Hide disconnected nodes' }).uncheck();
  await expect(overview.getByText('4 / 4 nodes · 1 / 4 edges', { exact: true })).toBeVisible();

  await overview.getByRole('button', { name: 'All Relations', exact: true }).click();
  await expect(overview.getByText('4 / 4 nodes · 4 / 4 edges', { exact: true })).toBeVisible();
  await assertClean(seen);
});

test('graph: one-hop relationships render, switch views, and navigate to a neighbor', async ({ page, daemon }) => {
  const seen = observe(page);
  await page.goto(`${daemon.origin}/`);
  await page.locator('#project-select').selectOption(daemon.repos.a.id);
  await expect(page.getByRole('heading', { name: 'Explorer', exact: true })).toBeVisible();
  await page.locator('button[aria-label="src/main.rs"]').click();
  await page.locator(`button[title="${MAIN_QN}"]`).click();
  // Real trace output: run calls helper, and the module contains helper: 2 incoming, 0 outgoing.
  await expect(page.getByRole('img', { name: `2 incoming and 0 outgoing neighbours of ${MAIN_QN}` })).toBeVisible();
  await page.getByRole('button', { name: 'Structured List' }).click();
  await expect(page.getByRole('list', { name: 'Relationships' })).toContainText('src/main.rs::run');
  await page.getByRole('button', { name: '1-Hop Visual Graph' }).click();
  await page.getByRole('button', { name: 'Open src/main.rs::run', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'run', exact: true })).toBeVisible();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
  await assertClean(seen);
});

test('graph row pages and cursors keep later relationships accessible without scrolling', async ({ page, daemon }) => {
  await page.setViewportSize({ width: 1280, height: 720 });
  const cursors = [];
  await page.route('**/tools/trace', async route => {
    const { cursor } = route.request().postDataJSON();
    cursors.push(cursor);
    const input = { ...route.request().postDataJSON() };
    delete input.cursor;
    const upstream = await route.fetch({ postData: input });
    const answer = await upstream.json();
    const { envelope } = answer;
    const [first, ...remaining] = envelope.payload.in;
    const items = [first.items[0], ...['local_second', 'local_third'].map(name => ({
      ...first.items[0], qn: `src/main.rs::${name}`,
    }))];
    envelope.payload.in = cursor ? remaining : [{ ...first, items }];
    envelope.truncated = !cursor;
    envelope.next = cursor ? null : 'trace-page-2';
    await route.fulfill({ response: upstream, json: answer });
  });
  await openSangkar(page, daemon.origin, daemon.repos.a);
  await page.locator('button[aria-label="src/main.rs"]').click();
  await page.locator(`button[title="${MAIN_QN}"]`).click();
  await page.getByRole('button', { name: 'Structured List' }).click();
  const list = page.getByRole('list', { name: 'Relationships' });
  await expect(list.getByRole('listitem')).toHaveCount(2);
  const first = list.getByRole('button', { name: 'src/main.rs::run', exact: true });
  await expect(first).toBeInViewport();
  await page.getByRole('button', { name: 'Next rows' }).click();
  await expect(list.getByRole('button', { name: 'src/main.rs::local_third', exact: true })).toBeInViewport();
  await page.getByRole('button', { name: 'Previous rows' }).click();
  await expect(first).toBeInViewport();
  await page.getByRole('button', { name: 'Next relationships' }).click();
  await expect(list.getByRole('listitem')).toHaveCount(1);
  await expect(first).toHaveCount(0);
  await page.getByRole('button', { name: 'First page' }).click();
  await expect(first).toBeInViewport();
  expect(cursors).toEqual([undefined, 'trace-page-2', undefined]);
});

test('graph impact action primes the file without running the impact tool', async ({ page, daemon }) => {
  const seen = observe(page);
  await openSangkar(page, daemon.origin, daemon.repos.a);
  await page.locator('button[aria-label="src/main.rs"]').click();
  await page.locator(`button[title="${MAIN_QN}"]`).click();
  await page.getByRole('button', { name: 'Analyze file impact' }).click();
  await expect(page.locator('#tool-select')).toHaveValue('impact');
  await expect(page.locator('#tool-field-paths')).toHaveValue('src/main.rs');
  expect(seen.requests.filter(url => url.endsWith('/tools/impact'))).toEqual([]);
  await assertClean(seen);
});

test('search and summary: a search returns rows and the envelope summary renders', async ({ page, daemon }) => {
  const seen = observe(page);
  await openSangkar(page, daemon.origin, daemon.repos.a);
  await runTool(page, 'search');
  await page.locator('#tool-field-query').fill('helper');
  await page.getByRole('button', { name: 'Run search', exact: true }).click();
  await expect(page.getByText("Found 1 declaration for 'helper'")).toBeVisible();
  await expect(page.locator('pre').filter({ hasText: MAIN_QN })).toBeVisible();

  await runTool(page, 'summary');
  await expect(page.getByText('Status:')).toBeVisible();
  await assertClean(seen);
});

test('output toggles between the payload as JSON and as TOON without re-running the tool', async ({ page, daemon }) => {
  const seen = observe(page);
  await openSangkar(page, daemon.origin, daemon.repos.a);
  await runTool(page, 'search');
  await page.locator('#tool-field-query').fill('helper');
  await page.getByRole('button', { name: 'Run search', exact: true }).click();
  const output = page.locator('[data-slot="tool-console"] pre').last();
  await expect(output).toContainText(`{\n  "`);
  const json = await output.textContent();

  await page.getByRole('button', { name: 'TOON', exact: true }).click();
  await expect(page.getByRole('button', { name: 'TOON', exact: true })).toHaveAttribute('aria-pressed', 'true');
  const toon = await output.textContent();
  expect(toon).not.toBe(json);
  expect(toon).not.toContain('\n  "');
  expect(toon).toMatch(/^[a-z_]+: /m);
  expect(seen.requests.filter(url => url.endsWith('/tools/search'))).toHaveLength(1);

  await page.getByRole('button', { name: 'JSON', exact: true }).click();
  await expect(output).toHaveText(json ?? '');
  await assertClean(seen);
});

test('index confirmed: Confirm runs tools/index and shows the result', async ({ page, daemon }) => {
  const seen = observe(page);
  await openSangkar(page, daemon.origin, daemon.repos.c);
  await runTool(page, 'index');
  await expect(page.getByRole('alert').filter({ hasText: 'Index this registered project?' })).toBeVisible();
  await expect(page.getByText(`Root: ${daemon.repos.c.root}`)).toBeVisible();

  const response = page.waitForResponse(res => res.url().endsWith('/tools/index') && res.request().method() === 'POST');
  await page.getByRole('button', { name: 'Confirm index', exact: true }).click();
  const body = await (await response).json();
  expect(body.envelope.status).toBe('ok');
  await expect(page.getByText('Status:')).toBeVisible();
  await assertClean(seen);
});

test('index locked: the graph stays open when a writer already holds the lock', async ({ page, daemon }) => {
  await page.route('**/tools/index', route => route.fulfill({ json: {
    envelope: {
      status: 'error', summary: 'Index is locked.', error: { code: 'index_locked', message: 'Another writer holds the lock.' },
    },
    toon: 'status: error',
  } }));
  await openSangkar(page, daemon.origin, daemon.repos.a);
  await page.locator('button[aria-label="src/main.rs"]').click();
  await page.locator(`button[title="${MAIN_QN}"]`).click();
  await expect(page.getByRole('heading', { name: 'helper', exact: true })).toBeVisible();
  await runTool(page, 'index');
  await page.getByRole('button', { name: 'Confirm index', exact: true }).click();
  await expect(page.getByRole('alert').filter({ hasText: /^Index locked/ })).toBeVisible();
  await expect(page.getByRole('heading', { name: 'helper', exact: true })).toBeVisible();
});

test('index cancelled: Cancel sends no tools/index request', async ({ page, daemon }) => {
  const seen = observe(page);
  await openSangkar(page, daemon.origin, daemon.repos.c);
  await runTool(page, 'index');
  await expect(page.getByRole('alert').filter({ hasText: 'Index this registered project?' })).toBeVisible();
  await page.getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(page.getByRole('alert').filter({ hasText: 'Index this registered project?' })).toHaveCount(0);
  await page.waitForTimeout(500);
  expect(seen.requests.filter(url => url.includes('/tools/index'))).toEqual([]);
  await assertClean(seen);
});

test('descriptor list: the tool console offers all seven tools', async ({ page, daemon }) => {
  const seen = observe(page);
  await openSangkar(page, daemon.origin, daemon.repos.a);
  await expect(page.locator('#tool-select option').first()).toBeAttached();
  const names = await page.locator('#tool-select option').allTextContents();
  expect([...names].sort()).toEqual([...SEVEN_TOOLS].sort());
  await assertClean(seen);
});

test('escape: hostile telemetry text renders as literal text, creates no element, runs no script', async ({ page, daemon }) => {
  const seen = observe(page);
  await daemon.appendTelemetry('a', { function: HOSTILE });
  await page.goto(`${daemon.origin}/#telemetry`);
  await page.locator('#project-select').selectOption(daemon.repos.a.id);

  // The literal characters are visible as text in the events table's Function cell; the breakdown table
  // renders the same function name in a Function cell of its own, so the lookup stays inside the region.
  const events = page.getByRole('region', { name: 'Execution Events' });
  await expect(events.getByRole('heading', { name: 'Execution Events', exact: true })).toBeVisible();
  const cell = events.getByRole('cell', { name: HOSTILE, exact: true });
  await expect(cell).toBeVisible({ timeout: 15_000 });

  // No element or attribute was created from the payload.
  expect(await page.locator('img[src="x"]').count()).toBe(0);
  expect(await page.locator('img[onerror]').count()).toBe(0);
  expect(await cell.locator('img').count()).toBe(0);
  // No script ran.
  expect(await page.evaluate(() => window.__pwned)).toBeUndefined();
  // No dialog or page/console error was raised.
  await assertClean(seen);
});

// One click answers twice, and the two answers describe the same node: the one-hop trace the canvas
// already draws, and the blast radius the inspector card prints. One node and no edges keeps that node
// at the canvas centre whatever the worker's layout does, so the click lands on a circle.
test('graph: clicking a node opens the inspector with its blast metrics and radius caption', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a, { projection: route => route.fulfill({ json: projectionOf([FN_NODE], []) }) });
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect(canvas).toBeVisible();
  // A node with no selected relation is hidden by default; keep it so there is a circle to click.
  await overview.getByRole('checkbox', { name: 'Hide disconnected nodes' }).uncheck();
  await expect.poll(() => calls.projection.length).toBeGreaterThan(0);
  const { width, height } = await canvas.boundingBox();
  await canvas.click({ position: { x: width / 2, y: height / 2 } });

  // node 2 of the fixture: helper, 2 in, 0 out, ca 1 / ce 0 and a single 1-hop dependent (run).
  const card = page.locator('[data-slot="node-inspector"]');
  await expect(card).toBeVisible();
  // A fresh selection opens the disclosure, and the close button is the card's own way out.
  await expect(card.getByRole('button', { name: 'Node inspector', exact: true })).toHaveAttribute('aria-expanded', 'true');
  await expect(card.getByRole('button', { name: 'Close node inspector', exact: true })).toBeVisible();
  await expect(card.getByText('src/main.rs:4', { exact: true })).toBeVisible();
  // The facts are a definition list, so the label and the number it belongs to stay paired.
  const fact = label => card.locator(`dl > dt:text-is("${label}") + dd`);
  await expect(fact('In')).toHaveText('2');
  await expect(fact('Out')).toHaveText('0');
  await expect(fact('I')).toHaveText('0.0000');
  // `tested_depth: null` is the publish saying no test reaches it, and the card says so in words.
  await expect(fact('Tested')).toHaveText('not tested');
  await expect(card.getByText('1 dependent within 1 hop', { exact: true })).toBeVisible();
  await expect(card.getByRole('button', { name: /^src\/main\.rs::run/ })).toBeVisible();

  // The status line states the same closure in words, so the dim is never colour alone.
  const help = overview.locator('#project-graph-help');
  await expect(help).toHaveAttribute('aria-live', 'polite');
  await expect(help).toContainText('Blast radius of helper · 1 dependent within 1 hop · Esc to clear');
  expect(calls.blast).toEqual([`/webui/api/projects/${a.id}/graph/node/2/blast`]);
  await assertClean(seen);
});

test('graph: Esc clears the selection, the caption and the inspector card', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a, { projection: route => route.fulfill({ json: projectionOf([FN_NODE], []) }) });
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect(canvas).toBeVisible();
  await overview.getByRole('checkbox', { name: 'Hide disconnected nodes' }).uncheck();
  await expect.poll(() => calls.projection.length).toBeGreaterThan(0);
  const { width, height } = await canvas.boundingBox();
  await canvas.click({ position: { x: width / 2, y: height / 2 } });

  const card = page.locator('[data-slot="node-inspector"]');
  const help = overview.locator('#project-graph-help');
  await expect(card).toBeVisible();
  await expect(help).toContainText('Blast radius of helper');

  // Esc on the canvas is the way out: the card, the caption and the page's selection all go together.
  await canvas.press('Escape');
  await expect(card).toHaveCount(0);
  await expect(help).not.toContainText('Blast radius');
  await expect(help).toHaveText('Drag to pan, scroll to zoom. Arrow keys move; Enter opens details.');
  // The selection the canvas emitted is cleared too: the header falls back to the project overview.
  await expect(overview.getByText('Project overview', { exact: true })).toBeVisible();
  await expect(overview.getByRole('button', { name: 'Clear focus', exact: true })).toHaveCount(0);
  // Nothing was reloaded to get there, and the canvas is still the graph it drew.
  expect(calls.stats).toBe(1);
  expect(calls.projection).toHaveLength(1);
  await expect(canvas).toBeVisible();
  await assertClean(seen);
});

test('graph: a blast response from a different generation is discarded and the previous canvas state survives', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  // The neighbours reply is the current generation; only the radius is tagged with a publish that
  // happened mid-click, and it carries numbers no card may ever print (41 in, 42 out).
  const calls = await mockGraph(page, a, {
    projection: route => route.fulfill({ json: projectionOf([FN_NODE], []) }),
    blast: (route, id) => route.fulfill({
      json: {
        ...blastOf(Number(id)),
        generation: 'other-generation',
        metrics: { ...blastOf(Number(id)).metrics, in_degree: 41, out_degree: 42 },
      },
    }),
  });
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect(canvas).toBeVisible();
  await overview.getByRole('checkbox', { name: 'Hide disconnected nodes' }).uncheck();
  await expect.poll(() => calls.projection.length).toBeGreaterThan(0);
  const { width, height } = await canvas.boundingBox();
  await canvas.click({ position: { x: width / 2, y: height / 2 } });

  // A publish mid-flight is an alarm, not a radius: the reply is dropped and the page says to retry.
  await expect(overview.getByRole('alert')).toContainText('Graph changed while loading');
  expect(calls.blast).toEqual([`/webui/api/projects/${a.id}/graph/node/2/blast`]);
  // Nothing from the stale payload reached the DOM: no card, no caption, none of its numbers.
  await expect(page.locator('[data-slot="node-inspector"]')).toHaveCount(0);
  await expect(page.getByText(/^Blast radius of /)).toHaveCount(0);
  await expect(overview.getByText('41', { exact: true })).toHaveCount(0);
  await expect(overview.getByText('42', { exact: true })).toHaveCount(0);

  // Nothing is re-derived: one stats, one projection. The error replaces the canvas, so the focus crumb
  // that canvas carried goes with it and the retry is the only way forward.
  expect(calls.stats).toBe(1);
  expect(calls.projection).toEqual([`/webui/api/projects/${a.id}/graph/projection`]);
  await expect(overview.getByRole('button', { name: 'Retry graph', exact: true })).toBeVisible();
  await expect(overview.getByRole('button', { name: 'Clear focus', exact: true })).toHaveCount(0);
  await assertClean(seen);
});

test('graph: one click issues exactly one neighbors request and one blast request for the same node', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a, { projection: route => route.fulfill({ json: projectionOf([FN_NODE], []) }) });
  await openSangkar(page, daemon.origin, a);
  const overview = page.getByRole('region', { name: 'Project graph' });
  const canvas = overview.getByRole('application', { name: 'Project graph canvas' });
  await expect(canvas).toBeVisible();
  await overview.getByRole('checkbox', { name: 'Hide disconnected nodes' }).uncheck();
  await expect.poll(() => calls.projection.length).toBeGreaterThan(0);
  const { width, height } = await canvas.boundingBox();
  await canvas.click({ position: { x: width / 2, y: height / 2 } });

  // The caption only exists once the radius landed, so both counts are settled by the time they are read.
  await expect(overview.locator('#project-graph-help')).toContainText('Blast radius of helper');
  expect(calls.neighbors).toEqual(['2']);
  expect(calls.blast).toEqual([`/webui/api/projects/${a.id}/graph/node/2/blast`]);
  // Both requests name the node that was clicked, and neither was asked twice.
  expect(calls.neighbors[0]).toBe(calls.blast[0].split('/node/')[1].split('/')[0]);
  await assertClean(seen);
});

// The census the drawer lists two views from: one component of run and helper, and helper as the one
// hub the published fan-in and instability bounds keep. Both are `/graph/health` payloads, so they are
// handed to the stub's `health` option rather than to a second route.
const CYCLE_HEALTH = {
  ...healthOf(),
  totals: { cycles: 1, cycle_nodes: 2, orphans: ORPHAN_CANDIDATES.length, hubs: 0 },
  cycles: [{ scc_id: 7, size: 2, crosses_files: false, members_truncated: false, members: [orphanRow(3), orphanRow(2)] }],
};
const HUB_HEALTH = {
  ...healthOf(),
  totals: { cycles: 0, cycle_nodes: 0, orphans: ORPHAN_CANDIDATES.length, hubs: 1 },
  hubs: [{ ...orphanRow(2), in_degree: 2, out_degree: 0, ca: 1, ce: 0, instability: 0, blast_size: 1 }],
};
// The same census with the blast graph the publish cut short: every degree it carries is a lower bound.
const PARTIAL_HEALTH = {
  ...healthOf(),
  basis: { ...healthOf().basis, blast: { nodes: HEALTH_NODES.length, edges: 1, complete: false } },
};

// More candidates than one page holds, so Next has somewhere to go: 120 `spare_n` and 30 `sink_n` in the
// order the route would page them, which is also the needle the debounced search narrows to.
const MANY_ORPHANS = Array.from({ length: 150 }, (_, index) => ({
  id: 400 + index,
  qn: `src/gen.rs::${index < 120 ? 'spare' : 'sink'}_${index}`,
  kind: 'function',
  path: 'src/gen.rs',
  start_line: index + 1,
  end_line: index + 1,
}));

// The sentence the canvas status line rests on when nothing is selected: a draw on an empty status line
// must not read as a highlight caption.
const GRAPH_RESTING_CAPTION = 'Drag to pan, scroll to zoom. Arrow keys move; Enter opens details.';

// The drawer is keyed on the generation the canvas draws, so a health spec opens it only once the header
// counts that publish: opening while the stats read is pending would ask for the pending generation and
// ask again when it landed.
async function openHealthDrawer(page) {
  const overview = page.getByRole('region', { name: 'Project graph' });
  await expect(overview.getByText('2 / 2 nodes · 1 / 1 edges', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Health', exact: true }).click();
  const drawer = page.locator('#health-drawer');
  await expect(drawer).toBeVisible();
  return { overview, drawer };
}

test('health: the toolbar toggle opens the drawer with one census request for the generation', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a);
  await openSangkar(page, daemon.origin, a);
  const toggle = page.getByRole('button', { name: 'Health', exact: true });
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await expect(toggle).toHaveAttribute('aria-controls', 'health-drawer');
  // A closed disclosure is unmounted, and a census nobody asked for is not on the wire.
  await expect(page.locator('#health-drawer')).toHaveCount(0);
  expect(calls.health).toEqual([]);

  const { drawer } = await openHealthDrawer(page);
  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  await expect(drawer.getByRole('heading', { name: 'Health', exact: true })).toBeVisible();
  // The default census: no cycle and no hub in this publish, and the basis it was read from is printed
  // under the lists, so the sentence is tied to the payload rather than to an empty page.
  await expect(drawer.getByText('No dependency cycle in this publish.', { exact: true })).toBeVisible();
  await expect(drawer.locator('#health-drawer-title')).toHaveText('Health');
  await expect(drawer.getByRole('button', { name: 'Close health', exact: true })).toBeVisible();
  await expect(drawer.getByText(/schema 0004/, { exact: false })).toBeVisible();
  expect(calls.health).toEqual([`/webui/api/projects/${a.id}/graph/health`]);
  await assertClean(seen);
});

test('health: the tabs switch without a second request and the arrow keys follow aria-selected', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a);
  await openSangkar(page, daemon.origin, a);
  const { drawer } = await openHealthDrawer(page);
  const cycles = drawer.getByRole('tab', { name: 'Cycles', exact: true });
  const hubs = drawer.getByRole('tab', { name: 'Hubs', exact: true });
  const orphans = drawer.getByRole('tab', { name: 'Orphans', exact: true });
  const census = [`/webui/api/projects/${a.id}/graph/health`];
  await expect(drawer.getByRole('tablist', { name: 'Health views' })).toBeVisible();
  await expect(cycles).toHaveAttribute('aria-selected', 'true');
  await expect(cycles).toHaveAttribute('aria-controls', 'health-panel-cycles');
  await expect(drawer.locator('#health-panel-cycles')).toBeVisible();

  // One click per view: the tab names the panel it controls, and the panel it does not name is not drawn.
  await hubs.click();
  await expect(hubs).toHaveAttribute('aria-selected', 'true');
  await expect(cycles).toHaveAttribute('aria-selected', 'false');
  await expect(drawer.locator('#health-panel-hubs')).toBeVisible();
  await expect(drawer.locator('#health-panel-cycles')).toBeHidden();
  await expect(drawer.getByText('No hub at the published fan-in and instability bounds.', { exact: true })).toBeVisible();
  await orphans.click();
  await expect(orphans).toHaveAttribute('aria-selected', 'true');
  await expect(drawer.locator('#health-panel-orphans')).toBeVisible();
  await expect(drawer.locator('#health-panel-hubs')).toBeHidden();
  await expect(drawer.getByText('2 orphan candidates · 2 shown', { exact: true })).toBeVisible();
  // Three views of one payload: a tab is not a question, so the census was asked for once.
  expect(calls.health).toEqual(census);

  // The arrow keys move the selection and the focus with it; the roving tabIndex follows the selection.
  await cycles.click();
  await expect(cycles).toHaveAttribute('aria-selected', 'true');
  await page.keyboard.press('ArrowRight');
  await expect(hubs).toHaveAttribute('aria-selected', 'true');
  await expect(hubs).toBeFocused();
  await expect(drawer.locator('#health-panel-hubs')).toBeVisible();
  await page.keyboard.press('ArrowRight');
  await expect(orphans).toHaveAttribute('aria-selected', 'true');
  await expect(orphans).toBeFocused();
  await page.keyboard.press('ArrowLeft');
  await expect(hubs).toHaveAttribute('aria-selected', 'true');
  await expect(hubs).toBeFocused();
  await expect(hubs).toHaveAttribute('tabindex', '0');
  await expect(cycles).toHaveAttribute('tabindex', '-1');
  await expect(orphans).toHaveAttribute('tabindex', '-1');
  expect(calls.health).toEqual(census);
  await assertClean(seen);
});

test('health: a cycle row highlights its component without a projection or a symbol request', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a, { health: CYCLE_HEALTH });
  await openSangkar(page, daemon.origin, a);
  const { overview, drawer } = await openHealthDrawer(page);
  // The component run and helper form, listed by the census it was read from.
  await expect(drawer.getByText('1 cycle · 2 symbols in cycles', { exact: true })).toBeVisible();
  const members = drawer.getByRole('list', { name: 'Members of the cycle of 2' });
  await expect(members.locator(`button[title="function ${MAIN_QN} · src/main.rs:4"]`)).toBeVisible();
  await expect(members.locator('button[title="function src/main.rs::run · src/main.rs:1"]')).toBeVisible();
  const highlight = drawer.locator('button[title="scc 7 · highlight and frame the component"]');
  await expect(highlight).toBeVisible();
  // Nothing was fetched for the list beyond the census, and the canvas already holds its projection.
  expect(calls.projection).toEqual([`/webui/api/projects/${a.id}/graph/projection`]);
  expect(calls.neighbors).toEqual([]);
  expect(calls.blast).toEqual([]);

  await highlight.click();

  // The row asks the canvas to dim around the component: no symbol is selected, no projection and no
  // symbol route is asked for, and the drawer stays open over the graph it just framed. The dim is never
  // colour alone: the status line names the component it framed, how many symbols it dimmed around, and
  // the way out, beside the drawer's own census caption.
  await expect(drawer).toBeVisible();
  await expect(drawer.getByText('1 cycle · 2 symbols in cycles', { exact: true })).toBeVisible();
  await expect(overview.locator('#project-graph-help')).toHaveText(
    `${GRAPH_RESTING_CAPTION} · Highlight: Cycle of 2 symbols · 2 symbols · Esc to clear`,
  );
  await expect(overview.getByRole('button', { name: 'Clear focus', exact: true })).toHaveCount(0);
  expect(calls.projection).toEqual([`/webui/api/projects/${a.id}/graph/projection`]);
  expect(calls.neighbors).toEqual([]);
  expect(calls.blast).toEqual([]);
  expect(calls.health).toEqual([`/webui/api/projects/${a.id}/graph/health`]);
  await assertClean(seen);
});

test('health: a hub row selects the symbol and the trace panel names the same qn', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a, { health: HUB_HEALTH });
  await openSangkar(page, daemon.origin, a);
  const { overview, drawer } = await openHealthDrawer(page);
  await drawer.getByRole('tab', { name: 'Hubs', exact: true }).click();
  await expect(drawer.getByText('1 hub · Ca ≥ 25 and I ≤ 0.3', { exact: true })).toBeVisible();
  // helper of the fixture: ca 1, ce 0, so I is the measured 0 and its radius holds one dependent.
  const row = drawer.locator(`button[title="function ${MAIN_QN} · I 0.0000 (Ca 1 · Ce 0) · 1 in its blast radius"]`);
  await expect(row).toBeVisible();
  await expect(row).toContainText('I 0.0000');
  await expect(row).toContainText('blast 1');
  await expect(row).toContainText('Ca 1');

  await row.click();

  // The row is the page's own selection: the header chips it and the right-hand trace panel asks for the
  // same qn, so the drawer row and the panel cannot describe two different symbols.
  await expect(overview.getByRole('button', { name: 'Clear focus', exact: true })).toBeVisible();
  const panel = page.getByRole('region', { name: 'One-hop relationships' });
  await expect(panel.getByRole('img', { name: `2 incoming and 0 outgoing neighbours of ${MAIN_QN}` })).toBeVisible();
  await expect(panel.locator('h3')).toHaveAttribute('title', MAIN_QN);
  await expect(panel.locator('h3')).toHaveText('helper');
  // One selection: one neighbours read and one radius beside it, and the projection is still the first one.
  await expect.poll(() => calls.blast.length).toBe(1);
  await expect.poll(() => calls.neighbors.length).toBe(1);
  expect(calls.neighbors).toEqual(['2']);
  expect(calls.blast).toEqual([`/webui/api/projects/${a.id}/graph/node/2/blast`]);
  expect(calls.projection).toEqual([`/webui/api/projects/${a.id}/graph/projection`]);
  expect(calls.health).toEqual([`/webui/api/projects/${a.id}/graph/health`]);
  await assertClean(seen);
});

test('health: the orphan search debounces to one scoped request, Next pages by after and the total is rendered', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a, { orphans: MANY_ORPHANS });
  await openSangkar(page, daemon.origin, a);
  const { drawer } = await openHealthDrawer(page);
  await drawer.getByRole('tab', { name: 'Orphans', exact: true }).click();
  const caption = drawer.locator('#health-panel-orphans p[aria-live="polite"]');
  const rows = drawer.getByRole('list', { name: 'Orphan candidates' });
  const next = drawer.getByRole('button', { name: 'Next', exact: true });
  const previous = drawer.getByRole('button', { name: 'Previous', exact: true });
  // The route's whole total and the page it returned, not the rows alone.
  await expect(caption).toHaveText('150 orphan candidates · 100 shown');
  await expect(rows.getByRole('listitem')).toHaveCount(100);
  await expect(next).toBeEnabled();

  // Five keystrokes inside the quiet the route waits for: one request, for the needle the last one left.
  const search = drawer.getByRole('searchbox', { name: 'Filter orphan candidates' });
  await search.pressSequentially('sink', { delay: 50 });
  await expect(caption).toHaveText('30 orphan candidates matching "sink" · 30 shown');
  await expect(rows.getByRole('listitem')).toHaveCount(30);
  await expect(next).toBeDisabled();

  // A needle that moves restarts the list at the first page, and Next advances by the payload's cursor.
  await search.fill('');
  await expect(caption).toHaveText('150 orphan candidates · 100 shown');
  await next.click();
  await expect(caption).toHaveText('150 orphan candidates · 50 shown');
  await expect(rows.getByRole('listitem')).toHaveCount(50);
  await expect(next).toBeDisabled();
  await previous.click();
  await expect(caption).toHaveText('150 orphan candidates · 100 shown');
  // An empty needle is not a `q=`: the API refuses an empty query value, so the default page carries no
  // `q` at all and only a live needle does.
  expect(calls.orphans).toEqual([
    `/webui/api/projects/${a.id}/graph/health/orphans?limit=100&after=0`,
    `/webui/api/projects/${a.id}/graph/health/orphans?limit=100&after=0&q=sink`,
    `/webui/api/projects/${a.id}/graph/health/orphans?limit=100&after=0`,
    `/webui/api/projects/${a.id}/graph/health/orphans?limit=100&after=100`,
    `/webui/api/projects/${a.id}/graph/health/orphans?limit=100&after=0`,
  ]);
  await assertClean(seen);
});

test('health: a census whose blast graph was cut short says the census is partial', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a, { health: PARTIAL_HEALTH });
  await openSangkar(page, daemon.origin, a);
  const { drawer } = await openHealthDrawer(page);
  // A short list beside a capped total has to say so, or `complete: false` would render as a measurement.
  await expect(drawer.getByRole('note')).toHaveText(
    'Partial census: the blast graph stopped at 6 nodes and 1 edges, so degrees and blast sizes are lower bounds.',
  );
  await expect(drawer.getByText('No dependency cycle in this publish.', { exact: true })).toBeVisible();
  expect(calls.health).toEqual([`/webui/api/projects/${a.id}/graph/health`]);
  await assertClean(seen);
});

test('health: a 409 not_indexed census renders the missing index sentence', async ({ page, daemon }) => {
  const seen = observe(page);
  const { c } = daemon.repos;
  // The repository the fixture registers and never indexes: the daemon's own 409 not_indexed answers both
  // the census and the orphan page, the same one the graph body already renders, so the drawer's sentence
  // is the product's, not a stub's.
  await openSangkar(page, daemon.origin, c);
  const graph = page.getByRole('region', { name: 'Project graph' });
  await expect(graph.getByRole('status').filter({ hasText: 'No published index for this project.' }).first()).toBeVisible();
  const toggle = page.getByRole('button', { name: 'Health', exact: true });
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await toggle.click();
  const drawer = page.locator('#health-drawer');
  await expect(drawer).toBeVisible();
  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  await expect(drawer.getByRole('status')).toHaveText('No published index for this project.');
  // There is no census to list under it, so no tab strip and no list is drawn either.
  await expect(drawer.getByRole('tablist')).toHaveCount(0);
  await expect(drawer.getByRole('note')).toHaveCount(0);

  // The sentence is the route's own 409: one request, one not_indexed answer, nothing else.
  await expect.poll(() => seen.apiErrors.filter(error => error.url.includes('/graph/health') && !error.url.includes('/orphans')).length).toBe(1);
  const censusFailures = seen.apiErrors.filter(error => error.url.includes('/graph/health') && !error.url.includes('/orphans'));
  expect(censusFailures.map(({ status, code }) => ({ status, code }))).toEqual([{ status: 409, code: 'not_indexed' }]);
  expect(seen.requests.filter(url => url.includes('/graph/health') && !url.includes('/orphans'))).toHaveLength(1);
  // The orphan page is the genuine route too: one request, the default page without the empty `q` the
  // server refuses, and the same 409 the census got. Nothing here is stubbed to look clean.
  await expect.poll(() => seen.apiErrors.filter(error => error.url.includes('/graph/health/orphans')).length).toBe(1);
  const orphanRequests = seen.requests.filter(url => url.includes('/graph/health/orphans'));
  expect(orphanRequests).toHaveLength(1);
  const orphanTarget = new URL(orphanRequests[0]);
  expect(orphanTarget.pathname + orphanTarget.search)
    .toBe(`/webui/api/projects/${c.id}/graph/health/orphans?limit=100&after=0`);
  const orphanFailures = seen.apiErrors.filter(error => error.url.includes('/graph/health/orphans'));
  expect(orphanFailures.map(({ status, code }) => ({ status, code }))).toEqual([{ status: 409, code: 'not_indexed' }]);
  await assertClean(seen);
});

test('health: Esc closes the drawer and drops the highlight it asked for', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  const calls = await mockGraph(page, a, { health: CYCLE_HEALTH });
  await openSangkar(page, daemon.origin, a);
  const { overview, drawer } = await openHealthDrawer(page);
  // Let the orphan page land before the drawer can close, so the close aborts nothing in flight.
  await drawer.getByRole('tab', { name: 'Orphans', exact: true }).click();
  await expect(drawer.getByText('2 orphan candidates · 2 shown', { exact: true })).toBeVisible();
  await drawer.getByRole('tab', { name: 'Cycles', exact: true }).click();
  await drawer.locator('button[title="scc 7 · highlight and frame the component"]').click();
  const toggle = page.getByRole('button', { name: 'Health', exact: true });
  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  await expect(drawer).toBeVisible();
  // The open drawer leaves a sentence on the canvas, not a silent dim: that sentence is what Esc must clear.
  const highlightCaption = `${GRAPH_RESTING_CAPTION} · Highlight: Cycle of 2 symbols · 2 symbols · Esc to clear`;
  await expect(overview.locator('#project-graph-help')).toHaveText(highlightCaption);

  // Escape is the disclosure's way out wherever the focus sits: the drawer closes, the highlight it asked
  // the canvas for goes with it, and nothing is fetched to get back to the resting canvas.
  await page.keyboard.press('Escape');
  await expect(page.locator('#health-drawer')).toHaveCount(0);
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await expect(overview.locator('#project-graph-help')).toHaveText(GRAPH_RESTING_CAPTION);
  await expect(overview.getByRole('button', { name: 'Clear focus', exact: true })).toHaveCount(0);
  expect(calls.health).toEqual([`/webui/api/projects/${a.id}/graph/health`]);
  expect(calls.projection).toEqual([`/webui/api/projects/${a.id}/graph/projection`]);
  expect(calls.neighbors).toEqual([]);
  expect(calls.blast).toEqual([]);
  await assertClean(seen);
});

// The fixture symbols the ranking, the radius and the impact answer are pinned on. `run` calls `helper`
// and `spare` is the orphan, so each is reachable by a needle that names it.
const PARITY_SYMBOLS = ['src/main.rs::run', 'src/main.rs::helper', 'src/extra.rs::spare'];
// The changed file `impact` is asked about, and the one path a radius member may sit on without being
// reached through the closure: `impact` seeds the changed file's own symbols.
const PARITY_CHANGED_FILE = 'src/main.rs';

// The dashboard and the tools answer one published graph, so they must agree about it. Every request
// below is the real daemon's: no route intercepts one, and the census, the radii and the one-hop traces
// are the very payloads the graph page renders.
test('parity: the census, the hub rows and three radii match the tool answers over one graph', async ({ page, daemon }) => {
  const seen = observe(page);
  const { a } = daemon.repos;
  const api = suffix => `${daemon.origin}/webui/api/projects/${a.id}${suffix}`;

  // A tool answer: the body is the args map itself, wrapped by nothing. The daemon answers a POST only
  // for its own Origin and `page.request` sends none of its own, so the header the browser would send is
  // written here; `data` sets the `application/json` the same write gate requires.
  const tool = async (name, args, label) => {
    const response = await page.request.post(api(`/tools/${name}`), {
      headers: { Origin: daemon.origin },
      data: args,
    });
    const text = await response.text();
    expect(response.status(), `tools/${name} (${label}) answered: ${text}`).toBe(200);
    const { envelope } = JSON.parse(text);
    expect(envelope.status, `tools/${name} (${label}): ${envelope.summary}`).toBe('ok');
    return envelope;
  };

  // A read of the page's own routes, so every number below came from the daemon that served the tool
  // answers beside it.
  const readRoute = async suffix => {
    const response = await page.request.get(api(suffix));
    expect(response.status(), `GET ${suffix} answered ${response.status()}`).toBe(200);
    return response.json();
  };

  // Search answers are asked once per needle and reused: two groups read the same three rows.
  const rankings = new Map();
  const rankingOf = async qn => {
    const needle = qn.split('::').pop();
    if (!rankings.has(needle)) {
      rankings.set(needle, await tool('search', { query: needle, detail: 'ranking', budget: 30000 }, `search "${needle}"`));
    }
    const { results } = rankings.get(needle).payload;
    return results.find(result => result.qn === qn) ?? null;
  };

  // Group 1 — the census is `summary`'s health block: the same totals, the same components, the same
  // members. Both answers name the publish they read, so no equality here compares two graphs.
  const census = await readRoute('/graph/health');
  const summary = await tool('summary', { scope: 'repo', detail: 'health', budget: 30000 }, 'detail health');
  expect(summary.read_status.generation, 'summary read a different publish than the census').toBe(census.generation);
  const health = summary.payload.health;
  expect(census.totals.cycles, 'cycle total').toBe(health.cycles);
  expect(census.totals.orphans, 'orphan total').toBe(health.orphans);

  // Components are keyed by the scc id both surfaces publish, and members are compared as names sorted
  // on each side: neither surface promises the order the other wrote.
  const membersByComponent = new Map(
    health.circular_dependencies.map(view => [String(view.scc_id), view.members.map(member => member.qn).sort()]),
  );
  for (const component of census.cycles) {
    const key = String(component.scc_id);
    const members = component.members.map(member => member.qn).sort();
    expect(membersByComponent.has(key), `scc ${key} is missing from summary's circular_dependencies`).toBe(true);
    expect(members, `members of scc ${key}`).toEqual(membersByComponent.get(key));
  }
  // An exact relation claims the list is every component, so the two id sets are equal as well: a
  // publish with no cycle has to be empty on both surfaces, never empty on one.
  if (census.relations.cycles === 'eq') {
    expect([...membersByComponent.keys()].sort(), 'cycle components')
      .toEqual(census.cycles.map(component => String(component.scc_id)).sort());
  }

  // Group 2 — every listed hub is the predicate's, and `search` calls that node a hub when it shows it.
  // The bounds are the contract's, not the payload's own: at least 25 in, at most 0.30 unstable.
  const hubQns = new Set(census.hubs.map(hub => hub.qn));
  for (const hub of census.hubs) {
    expect(hub.ca, `${hub.qn} fan-in`).toBeGreaterThanOrEqual(25);
    expect(hub.instability, `${hub.qn} instability`).toBeLessThanOrEqual(0.30);
    const rank = await rankingOf(hub.qn);
    // The conditional is honest: a page that did not return the node says nothing about it, so a hub
    // the search never showed cannot be failed here.
    if (rank) expect(rank.flags ?? [], `${hub.qn} flags`).toContain('hub');
  }
  // The other direction, so this group still bites on a publish that lists no hub at all: an exact
  // relation claims `hubs` is the whole set, so a symbol the search shows either carries `hub` or is not
  // one. A capped list is not the whole set and is not asked.
  if (census.relations.hubs === 'eq') {
    for (const qn of PARITY_SYMBOLS) {
      const rank = await rankingOf(qn);
      if (!rank) continue;
      if (hubQns.has(qn)) expect(rank.flags ?? [], `${qn} flags`).toContain('hub');
      else expect(rank.flags ?? [], `${qn} flags`).not.toContain('hub');
    }
  }

  // The one impact answer group 5 needs, asked once for the changed file the radii are measured against.
  const impact = await tool('impact', { paths: [PARITY_CHANGED_FILE], depth: 4 }, `impact ${PARITY_CHANGED_FILE}`);
  const impacted = new Set();
  for (const [directory, files] of Object.entries(impact.payload.impacted ?? {})) {
    for (const [basename, rows] of Object.entries(files)) {
      const path = directory === './' ? basename : `${directory}${basename}`;
      for (const row of rows) {
        const name = row.kind === 'file' ? basename : row.name;
        impacted.add(`${path}::${name}`);
      }
    }
  }

  for (const qn of PARITY_SYMBOLS) {
    // Group 3 — the id the graph routes key on is the id the ranking prints, and the radius and the
    // ranking agree on all three numbers both publish: in-degree, out-degree and instability.
    const trace = await tool('trace', { query: qn }, `trace ${qn}`);
    expect(trace.payload.node?.qn, `trace did not resolve ${qn}`).toBe(qn);
    const id = String(trace.payload.node.id);
    const rank = await rankingOf(qn);
    expect(rank, `search did not return ${qn}`).not.toBeNull();
    expect(rank.id, `${qn} id`).toBe(trace.payload.node.id);
    const blast = await readRoute(`/graph/node/${id}/blast?depth=1`);
    expect(blast.generation, `${qn} radius read a different publish than the census`).toBe(census.generation);
    expect(blast.metrics, `${qn} has no measured metrics on the published graph`).not.toBeNull();
    expect(blast.metrics.in_degree, `${qn} in_degree`).toBe(rank.degree.in);
    expect(blast.metrics.out_degree, `${qn} out_degree`).toBe(rank.degree.out);
    // A node the publish never measured reads `null` on the radius and a *missing* `instability` key on
    // the ranking row: the search contract omits the key rather than writing `null`, and both say "not
    // measured". A measured row keeps its own number, so only that absence is read as its meaning.
    expect(blast.metrics.instability, `${qn} instability`).toBe(rank.instability ?? null);

    // Group 4 — the radius is the one-hop trace's incoming set, edge for edge. Radius ids are numbers
    // and neighbours ids are strings, so the neighbours side is normalised to text here; nothing else
    // about either payload is rewritten.
    const neighbors = await readRoute(`/graph/node/${id}/neighbors`);
    const incoming = new Map(neighbors.incoming.map(edge => [String(edge.node.id), edge.kind]));
    for (const dependent of blast.dependents.items.filter(item => item.hop === 1)) {
      expect(incoming.has(String(dependent.id)), `${dependent.qn} is in ${qn}'s radius but not among its incoming neighbours`)
        .toBe(true);
      expect(['calls', 'imports'], `${qn} -> ${dependent.qn} reached by ${dependent.via}`).toContain(dependent.via);
      expect(incoming.get(String(dependent.id)), `${dependent.qn} edge kind`).toBe(dependent.via);
    }

    // Group 5 — a radius is an answer `impact` already gives: every member is one of its impacted rows,
    // or it sits on the changed file itself. `impact` seeds the changed file's own symbols, so a
    // `src/main.rs` symbol can be in a radius without the closure reaching it.
    for (const member of blast.dependents.items) {
      const leaf = member.qn.split('::').pop();
      const reached = impacted.has(`${member.path}::${leaf}`) || member.path === PARITY_CHANGED_FILE;
      expect(reached, `${member.qn} (${member.path}) is in ${qn}'s radius but not among impact's impacted rows`)
        .toBe(true);
    }
  }

  await assertClean(seen);
});
