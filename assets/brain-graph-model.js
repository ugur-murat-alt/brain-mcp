(function (rootScope, factory) {
  const api = factory();
  if (typeof module === 'object' && module.exports) module.exports = api;
  rootScope.BrainGraphModel = api;
})(typeof globalThis !== 'undefined' ? globalThis : this, function () {
  const clamp = (value, min, max) => Math.max(min, Math.min(max, value));

  function buildGraphModel(inputNodes, inputLinks, inputUnresolvedLinks = []) {
    const nodes = inputNodes.map(node => ({ ...node }));
    const byPath = new Map(nodes.map(node => [node.path, node]));
    const adjacency = new Map(nodes.map(node => [node.path, new Set()]));
    const links = inputLinks
      .map(link => Array.isArray(link) ? { source: link[0], target: link[1], relation: 'references' } : {
        source: typeof link.source === 'object' ? link.source.path : link.source,
        target: typeof link.target === 'object' ? link.target.path : link.target,
        relation: link.relation || 'references',
      })
      .filter(link => adjacency.has(link.source) && adjacency.has(link.target));
    for (const link of links) {
      adjacency.get(link.source).add(link.target);
      adjacency.get(link.target).add(link.source);
    }

    const root = nodes.find(node => node.title === 'Beyin') || nodes[0];
    const visited = new Set(root ? [root.path] : []);
    const communities = new Map();
    if (root) {
      root.community = 'root';
      communities.set('root', { id: 'root', title: root.title, paths: [root.path], hubPath: root.path });
    }

    const starts = nodes.filter(node => !visited.has(node.path)).sort((a, b) => a.path.localeCompare(b.path, 'tr'));
    for (const start of starts) {
      if (visited.has(start.path)) continue;
      const stack = [start.path], paths = [];
      visited.add(start.path);
      while (stack.length) {
        const path = stack.pop();
        paths.push(path);
        for (const next of adjacency.get(path)) {
          if (root && next === root.path) continue;
          if (!visited.has(next)) {
            visited.add(next);
            stack.push(next);
          }
        }
      }
      paths.sort((a, b) => a.localeCompare(b, 'tr'));
      const id = `community:${paths[0]}`;
      const hubPath = [...paths].sort((a, b) => {
        const degreeDifference = adjacency.get(b).size - adjacency.get(a).size;
        return degreeDifference || a.localeCompare(b, 'tr');
      })[0];
      for (const path of paths) byPath.get(path).community = id;
      communities.set(id, { id, title: byPath.get(hubPath).title, paths, hubPath });
    }

    const unresolvedLinks = inputUnresolvedLinks
      .map(link => ({
        sourcePath: link.sourcePath || link.source_path,
        targetReference: link.targetReference || link.target_reference,
      }))
      .filter(link => byPath.has(link.sourcePath) && link.targetReference);
    let componentCount = 0;
    const componentVisited = new Set();
    for (const node of nodes) {
      if (componentVisited.has(node.path)) continue;
      componentCount += 1;
      const stack = [node.path];
      componentVisited.add(node.path);
      while (stack.length) {
        for (const next of adjacency.get(stack.pop())) {
          if (!componentVisited.has(next)) {
            componentVisited.add(next);
            stack.push(next);
          }
        }
      }
    }
    for (const node of nodes) {
      node.degree = adjacency.get(node.path).size;
      node.importance = node === root ? 18 : clamp(6 + Math.sqrt(node.degree) * 3, 6, 16);
    }
    return { nodes, links, unresolvedLinks, componentCount, byPath, adjacency, root, communities };
  }

  function hopPaths(model, focusPath, hops) {
    if (!focusPath || !model.byPath.has(focusPath) || !hops) return new Set(model.nodes.map(node => node.path));
    const distance = new Map([[focusPath, 0]]), queue = [focusPath];
    for (let index = 0; index < queue.length; index += 1) {
      const path = queue[index], current = distance.get(path);
      if (current >= hops) continue;
      for (const next of model.adjacency.get(path)) {
        if (!distance.has(next)) {
          distance.set(next, current + 1);
          queue.push(next);
        }
      }
    }
    return new Set(distance.keys());
  }

  function projectGraph(model, options = {}) {
    const collapsed = options.collapsed || new Set();
    let allowed = hopPaths(model, options.focusPath, Number(options.hops || 0));
    if (options.includePaths) {
      allowed = new Set([...allowed].filter(path => options.includePaths.has(path)));
    }
    const projectedNodes = [], aggregates = new Map(), endpoint = new Map();
    for (const node of model.nodes) {
      if (!allowed.has(node.path)) continue;
      const shouldCollapse = node.community !== 'root' && collapsed.has(node.community) && node.path !== options.focusPath;
      if (!shouldCollapse) {
        projectedNodes.push(node);
        endpoint.set(node.path, node.path);
        continue;
      }
      const aggregatePath = `aggregate:${node.community}`;
      endpoint.set(node.path, aggregatePath);
      if (!aggregates.has(node.community)) {
        const community = model.communities.get(node.community);
        const aggregate = {
          path: aggregatePath,
          title: community.title,
          community: node.community,
          aggregate: true,
          count: 0,
          importance: 16,
          aliases: [],
          tags: [],
        };
        aggregates.set(node.community, aggregate);
        projectedNodes.push(aggregate);
      }
      aggregates.get(node.community).count += 1;
    }

    const seen = new Set(), projectedLinks = [];
    for (const link of model.links) {
      if (!allowed.has(link.source) || !allowed.has(link.target)) continue;
      const source = endpoint.get(link.source), target = endpoint.get(link.target);
      if (!source || !target || source === target) continue;
      const key = `${link.relation}\u0000${source < target ? `${source}\u0000${target}` : `${target}\u0000${source}`}`;
      if (!seen.has(key)) {
        seen.add(key);
        projectedLinks.push({ source, target, relation: link.relation });
      }
    }
    return { nodes: projectedNodes, links: projectedLinks, allowed };
  }

  function freshnessStatus(updated, reference = new Date()) {
    if (!updated) return 'unknown';
    const timestamp = Date.parse(updated);
    if (!Number.isFinite(timestamp)) return 'unknown';
    const days = Math.max(0, (reference.getTime() - timestamp) / 86400000);
    if (days <= 30) return 'fresh';
    if (days <= 180) return 'current';
    return 'stale';
  }

  function analyzeHealth(model, reference = new Date()) {
    const brokenLinks = model.unresolvedLinks || [];
    const health = {
      orphan: [],
      leaf: [],
      stale: [],
      missingMetadata: [],
      brokenLinks,
      brokenLinkSources: [...new Set(brokenLinks.map(link => link.sourcePath))].sort((a, b) => a.localeCompare(b, 'tr')),
      componentCount: model.componentCount,
    };
    for (const node of model.nodes) {
      const degree = model.adjacency.get(node.path).size;
      if (degree === 0) health.orphan.push(node.path);
      if (degree === 1) health.leaf.push(node.path);
      if (freshnessStatus(node.updated, reference) === 'stale') health.stale.push(node.path);
      if (!node.provenance || !Number.isFinite(node.confidence)) health.missingMetadata.push(node.path);
    }
    return health;
  }

  function shortestPath(model, sourcePath, targetPath) {
    if (!model.byPath.has(sourcePath) || !model.byPath.has(targetPath)) return null;
    if (sourcePath === targetPath) return [sourcePath];
    const previous = new Map([[sourcePath, null]]), queue = [sourcePath];
    for (let index = 0; index < queue.length; index += 1) {
      const path = queue[index];
      for (const next of model.adjacency.get(path)) {
        if (previous.has(next)) continue;
        previous.set(next, path);
        if (next === targetPath) {
          const result = [targetPath];
          for (let cursor = path; cursor !== null; cursor = previous.get(cursor)) result.push(cursor);
          return result.reverse();
        }
        queue.push(next);
      }
    }
    return null;
  }

  function qualityVisual(node, mode, reference = new Date()) {
    if (mode === 'freshness') return freshnessStatus(node.updated, reference);
    if (mode === 'confidence') {
      if (!Number.isFinite(node.confidence)) return 'unknown';
      if (node.confidence >= 0.8) return 'high';
      if (node.confidence >= 0.5) return 'medium';
      return 'low';
    }
    if (mode === 'provenance') return node.provenance ? 'verified' : 'unknown';
    return 'none';
  }

  const COMMUNITY_PALETTE = Object.freeze([
    '#2563eb', '#dc2626', '#16a34a', '#9333ea',
    '#ea580c', '#0891b2', '#ca8a04', '#db2777',
    '#4f46e5', '#059669', '#be123c', '#7c3aed',
    '#0f766e', '#c2410c', '#0369a1', '#a21caf',
    '#65a30d', '#b45309', '#0e7490', '#6d28d9',
  ]);

  function communityIndex(communityId) {
    const numeric = /^c(\d+)$/.exec(String(communityId));
    if (numeric) return Number(numeric[1]);
    let hash = 0;
    for (const character of String(communityId)) hash = (hash * 31 + character.charCodeAt(0)) >>> 0;
    return hash;
  }

  function communityColor(communityId) {
    if (communityId === 'root') return '#c2410c';
    return COMMUNITY_PALETTE[communityIndex(communityId) % COMMUNITY_PALETTE.length];
  }

  function communityTarget(communityId) {
    if (communityId === 'root') return { x: 0, y: 0, z: 0 };
    const index = communityIndex(communityId) % 24;
    const ring = 1 + Math.floor(index / 8);
    const angle = index * 2.399963229728653;
    const radius = 190 * ring;
    return {
      x: Math.cos(angle) * radius,
      y: Math.sin(angle) * radius,
      z: ((index % 5) - 2) * 70,
    };
  }

  function zoomTier(scale) {
    if (scale < 0.55) return 'overview';
    if (scale < 1.2) return 'context';
    return 'detail';
  }

  return { buildGraphModel, projectGraph, zoomTier, hopPaths, freshnessStatus, analyzeHealth, shortestPath, qualityVisual, communityColor, communityTarget };
});
