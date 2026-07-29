const test = require('node:test');
const assert = require('node:assert/strict');
const {
  buildGraphModel,
  projectGraph,
  zoomTier,
  freshnessStatus,
  analyzeHealth,
  communityColor,
  communityTarget,
  shortestPath,
  qualityVisual,
} = require('../assets/brain-graph-model.js');

const nodes = [
  { path: 'Beyin.md', title: 'Beyin' },
  { path: 'A.md', title: 'Alpha' },
  { path: 'A1.md', title: 'Alpha detail' },
  { path: 'B.md', title: 'Beta' },
  { path: 'B1.md', title: 'Beta detail' },
  { path: 'Orphan.md', title: 'Orphan' },
];
const links = [
  ['Beyin.md', 'A.md'],
  ['A.md', 'A1.md'],
  ['Beyin.md', 'B.md'],
  ['B.md', 'B1.md'],
];

test('preserves typed directed edges in the graph model', () => {
  const model = buildGraphModel(nodes, [{ source: 'A.md', target: 'A1.md', relation: 'references' }]);
  assert.deepEqual(model.links[0], { source: 'A.md', target: 'A1.md', relation: 'references' });
});

test('builds deterministic root-separated communities and bounded importance', () => {
  const model = buildGraphModel(nodes, links);
  assert.equal(model.root.path, 'Beyin.md');
  assert.notEqual(model.byPath.get('A.md').community, model.byPath.get('B.md').community);
  assert.notEqual(model.byPath.get('Orphan.md').community, model.byPath.get('A.md').community);
  assert.equal(model.byPath.get('A.md').community, model.byPath.get('A1.md').community);
  assert.ok(model.byPath.get('Beyin.md').importance > model.byPath.get('A1.md').importance);
  assert.ok(model.nodes.every(node => node.importance >= 6 && node.importance <= 18));
});

test('projects a real two-hop focus subgraph', () => {
  const view = projectGraph(buildGraphModel(nodes, links), { focusPath: 'A1.md', hops: 2 });
  assert.deepEqual(new Set(view.nodes.map(node => node.path)), new Set(['A1.md', 'A.md', 'Beyin.md']));
  assert.equal(view.links.length, 2);
});

test('collapses one community into an aggregate node without mutating canonical nodes', () => {
  const model = buildGraphModel(nodes, links);
  const community = model.byPath.get('A.md').community;
  const view = projectGraph(model, { collapsed: new Set([community]) });
  const aggregate = view.nodes.find(node => node.aggregate && node.community === community);
  assert.equal(aggregate.count, 2);
  assert.equal(model.nodes.length, 6);
  assert.equal(view.nodes.filter(node => node.community === community).length, 1);
});

test('projects only health-filter paths when an allow-list is active', () => {
  const model = buildGraphModel(nodes, links);
  const view = projectGraph(model, { includePaths: new Set(['Orphan.md']) });
  assert.deepEqual(view.nodes.map(node => node.path), ['Orphan.md']);
  assert.equal(view.links.length, 0);
});

test('assigns deterministic high-contrast colors and separate spatial targets to communities', () => {
  const colors = Array.from({ length: 19 }, (_, index) => communityColor(`c${index}`));
  assert.equal(new Set(colors).size, 19);
  assert.ok(colors.every(value => /^#[0-9a-f]{6}$/i.test(value)));
  const pathTarget = communityTarget('community:Bilgi-Tabani/API-Notlari/mcp-provider-auth-transport-github-cloudflare-hostinger.md');
  assert.ok(Math.hypot(pathTarget.x, pathTarget.y) <= 570, 'path-based community targets stay inside the bounded three-ring layout');
  assert.deepEqual(communityTarget('root'), { x: 0, y: 0, z: 0 });
  const alpha = communityTarget('c0');
  const beta = communityTarget('c1');
  assert.notDeepEqual(alpha, beta);
  assert.ok(Math.hypot(alpha.x, alpha.y) > 100);
  assert.ok([alpha, beta].every(target =>
    Number.isFinite(target.x) && Number.isFinite(target.y) && Number.isFinite(target.z)
  ));
});

test('classifies freshness and derives honest graph-health categories', () => {
  const reference = new Date('2026-07-28T00:00:00Z');
  assert.equal(freshnessStatus('2026-07-20', reference), 'fresh');
  assert.equal(freshnessStatus('2026-03-01', reference), 'current');
  assert.equal(freshnessStatus('2025-01-01', reference), 'stale');
  assert.equal(freshnessStatus(undefined, reference), 'unknown');

  const healthNodes = [
    { path: 'Beyin.md', title: 'Beyin', updated: '2026-07-28', provenance: 'user', confidence: 1 },
    { path: 'Fresh.md', title: 'Fresh', updated: '2026-07-20', provenance: 'source', confidence: 0.9 },
    { path: 'Stale.md', title: 'Stale', updated: '2025-01-01', provenance: 'source', confidence: 0.7 },
    { path: 'Orphan.md', title: 'Orphan' },
  ];
  const model = buildGraphModel(
    healthNodes,
    [['Beyin.md', 'Fresh.md'], ['Fresh.md', 'Stale.md']],
    [{ source_path: 'Orphan.md', target_reference: 'Missing Note' }],
  );
  const health = analyzeHealth(model, reference);
  assert.deepEqual(health.orphan, ['Orphan.md']);
  assert.deepEqual(health.leaf, ['Beyin.md', 'Stale.md']);
  assert.deepEqual(health.stale, ['Stale.md']);
  assert.deepEqual(health.missingMetadata, ['Orphan.md']);
  assert.deepEqual(health.brokenLinkSources, ['Orphan.md']);
  assert.deepEqual(health.brokenLinks, [{ sourcePath: 'Orphan.md', targetReference: 'Missing Note' }]);
  assert.equal(health.componentCount, 2);
});

test('maps node metadata to non-color-only quality classes', () => {
  const reference = new Date('2026-07-28T00:00:00Z');
  assert.equal(qualityVisual({ updated: '2025-01-01' }, 'freshness', reference), 'stale');
  assert.equal(qualityVisual({ confidence: 0.9 }, 'confidence', reference), 'high');
  assert.equal(qualityVisual({ confidence: 0.6 }, 'confidence', reference), 'medium');
  assert.equal(qualityVisual({ confidence: 0.3 }, 'confidence', reference), 'low');
  assert.equal(qualityVisual({ provenance: 'user-confirmed' }, 'provenance', reference), 'verified');
  assert.equal(qualityVisual({}, 'confidence', reference), 'unknown');
  assert.equal(qualityVisual({}, 'none', reference), 'none');
});

test('finds the shortest undirected exploration path and reports disconnected nodes', () => {
  const model = buildGraphModel(nodes, links);
  assert.deepEqual(shortestPath(model, 'A1.md', 'B1.md'), ['A1.md', 'A.md', 'Beyin.md', 'B.md', 'B1.md']);
  assert.equal(shortestPath(model, 'A1.md', 'Orphan.md'), null);
});

test('maps zoom scale to overview, context and detail tiers', () => {
  assert.equal(zoomTier(0.4), 'overview');
  assert.equal(zoomTier(0.8), 'context');
  assert.equal(zoomTier(1.6), 'detail');
});
