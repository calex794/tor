'use strict';
// Exact-source V8 range evidence from existing disposable Chromium tests.
// Keep only tracked asset paths, source digests and executed ranges, never
// script contents, URLs, page data, credentials or anonymous script text.
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const { createHash, randomUUID } = require('node:crypto');

const ROOT = path.resolve(__dirname, '..');
const active = new WeakSet();
const origins = new Set(['http://127.0.0.1:3098', 'http://127.0.0.1:3099']);
const SCHEMA = 'tor_browser_asset_ranges_v1';

function sha256(bytes) {
  return createHash('sha256').update(bytes).digest('hex');
}

function head(root) {
  const sha = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: root, encoding: 'utf8' }).trim();
  assert.match(sha, /^[0-9a-f]{40}$/);
  return sha;
}

function assetInventory(root = ROOT) {
  const files = execFileSync('git', ['ls-files', '-z', '--', 'crates/web/assets/'],
    { cwd: root, encoding: 'utf8' }).split('\0').filter(name => /\.(?:js|mjs|cjs)$/.test(name));
  const result = new Map();
  for (const name of files.sort()) {
    assert.match(name, /^crates\/web\/assets\/(?:[a-zA-Z0-9_.-]+\/)*[a-zA-Z0-9_.-]+\.(?:js|mjs|cjs)$/);
    const file = path.join(root, name);
    assert.ok(fs.lstatSync(file).isFile());
    assert.equal(fs.realpathSync(file), path.resolve(file));
    const bytes = fs.readFileSync(file);
    const source = bytes.toString('utf8');
    assert.ok(Buffer.from(source, 'utf8').equals(bytes));
    assert.ok(source.length > 0 && source.length <= 1_000_000);
    assert.ok(!result.has(name));
    result.set(name, { sha256: sha256(bytes), units: source.length, source });
  }
  assert.ok(result.size > 0);
  return result;
}

function unionRanges(ranges, length) {
  for (const range of ranges) {
    assert.ok(Array.isArray(range) && range.length === 2);
    assert.ok(range.every(Number.isSafeInteger));
    assert.ok(0 <= range[0] && range[0] < range[1] && range[1] <= length);
  }
  const result = [];
  for (const [start, end] of ranges.map(range => [...range]).sort((a, b) => a[0] - b[0] || a[1] - b[1])) {
    const last = result[result.length - 1];
    if (last && last[1] >= start) last[1] = Math.max(last[1], end);
    else result.push([start, end]);
  }
  return result;
}

// V8 reports nested function/block ranges. An executed outer script
// does NOT cover a zero-count inner function or branch. Sweep all
// endpoints, using the narrowest active range (conservative on ties).
function executedRanges(functions, length) {
  assert.ok(Array.isArray(functions));
  const events = new Map();
  let total = 0;
  for (const fn of functions) {
    assert.ok(Array.isArray(fn.ranges));
    for (const { startOffset: start, endOffset: end, count } of fn.ranges) {
      assert.ok([start, end, count].every(Number.isSafeInteger));
      assert.ok(0 <= start && start <= end && end <= length && count >= 0);
      assert.ok(++total <= 50_000, 'too many V8 ranges');
      if (start === end) continue;
      const item = { start, end, count };
      for (const [point, type] of [[start, 'open'], [end, 'close']]) {
        if (!events.has(point)) events.set(point, { open: [], close: [] });
        events.get(point)[type].push(item);
      }
    }
  }
  const points = [...events.keys()].sort((a, b) => a - b);
  const current = new Set(), ranges = [];
  for (let index = 0; index + 1 < points.length; index++) {
    const point = points[index], event = events.get(point);
    for (const item of event.close) current.delete(item);
    for (const item of event.open) current.add(item);
    assert.ok(current.size <= 1024, 'excessive V8 range nesting');
    let narrowest = Infinity, hit = false;
    for (const item of current) {
      const width = item.end - item.start;
      if (width < narrowest) { narrowest = width; hit = item.count > 0; }
      else if (width === narrowest) hit = hit && item.count > 0;
    }
    if (hit) ranges.push([point, points[index + 1]]);
  }
  return unionRanges(ranges, length);
}

// Match exact Rust include_str! concatenations. Generated wrapper text
// and separators have no tracked-source attribution.
const assetPath = name => 'crates/web/assets/' + name;
// Public URL names no longer necessarily equal the tracked file names.
// Match the current route to exact source bytes, never the URL alone.
const publicFiles = new Map([
  ['/assets/appearance.js', 'tor-appearance.js'],
  ['/assets/auth-dialog.js', 'tor-auth-dialog.js'],
  ['/assets/home-order.js', 'tor-home-order.js'],
  ['/assets/chapter-import.js', 'newboo-chapter-import.js'],
  ['/assets/cover-picker.js', 'newboo-cover-picker.js'],
  ['/assets/free-s3-reader.js', 'newboo-free-s3-reader.js'],
  ['/assets/layer-free-reader.mjs', 'newboo-layer-free-reader.mjs'],
  ['/assets/layer-reader.mjs', 'newboo-layer-reader.mjs'],
  ['/assets/odmen-reader.mjs', 'newboo-admin-reader.mjs'],
  ['/assets/odmen-support.js', 'newboo-admin-support.js'],
  ['/assets/paid-reader.mjs', 'newboo-paid-reader.mjs'],
  ['/assets/support-widget.js', 'newboo-support-widget.js'],
  ['/assets/text-issues.js', 'newboo-text-issues.js'],
]);
const toc = name => [
  '\n(() => {\n"use strict";\n', ['newboo-toc-dialog.js'], '\n', [name], '\n})();\n',
];
const bundles = new Map([
  ['/assets/free-reader.js', [
    ['newboo-free-progress.js'], '\n',
    ...toc('newboo-free-toc.js'), '\n', ['newboo-free-issues.js'], '\n',
    ['newboo-free-comments.js'],
  ]],
  ['/assets/paid-reader.mjs', [
    ['newboo-paid-reader.mjs'], '\n', ['newboo-paid-source.mjs'], '\n',
    ...toc('newboo-paid-toc.js'),
  ]],
  ['/assets/free-progress-s3.js', [
    ['newboo-free-progress.js'], '\n', ['newboo-free-issues.js'], '\n',
    ['newboo-free-comments.js'],
  ]],
]);

function bundleLayout(parts, assets) {
  let source = '';
  const segments = [];
  for (const part of parts) {
    if (typeof part === 'string') { source += part; continue; }
    const name = assetPath(part[0]), asset = assets.get(name);
    assert.ok(asset, 'missing tracked bundle component: ' + name);
    segments.push({ name, start: source.length, end: source.length + asset.units });
    source += asset.source;
  }
  return { source, segments };
}

function pageEvidence(entries, assets) {
  const files = new Map(), unresolved = new Set();
  for (const entry of entries) {
    let url;
    try { url = new URL(entry.url); } catch { continue; }
    if (!origins.has(url.origin)) continue;
    // Mirror appearance_script's RawQuery policy, including the release suffix.
    // Parsing searchParams would also accept reordered or encoded lookalikes.
    const readerAppearance = url.pathname === '/assets/appearance.js'
      && /^\?reader=1(?:&v=[0-9a-fA-F]{40})?$/.test(url.search);
    const mapped = readerAppearance ? 'newboo-free-reader.js' : publicFiles.get(url.pathname);
    const name = mapped ? assetPath(mapped) : 'crates/web' + url.pathname;
    const asset = assets.get(name), parts = bundles.get(url.pathname);
    if (!asset && !parts) continue;
    if (typeof entry.source !== 'string') {
      if (asset) unresolved.add(name);
      for (const part of parts || []) {
        if (Array.isArray(part)) {
          const component = assetPath(part[0]);
          assert.ok(assets.has(component), 'missing tracked bundle component: ' + component);
          unresolved.add(component);
        }
      }
      continue;
    }
    let layout;
    // Isolated mock fixtures can serve a single original asset directly.
    // Accept that only when its entire source is also an exact match.
    if (asset && entry.source === asset.source) {
      layout = { source: asset.source, segments: [{ name, start: 0, end: asset.units }] };
    } else if (parts) {
      layout = bundleLayout(parts, assets);
    } else {
      layout = { source: asset.source, segments: [{ name, start: 0, end: asset.units }] };
    }
    assert.equal(sha256(Buffer.from(entry.source, 'utf8')), sha256(Buffer.from(layout.source, 'utf8')),
      'browser asset differs from tracked source or reviewed bundle: ' + name);
    assert.equal(entry.source.length, layout.source.length);
    const hits = executedRanges(entry.functions, layout.source.length);
    for (const segment of layout.segments) {
      const component = assets.get(segment.name);
      const local = hits.filter(([a, b]) => a < segment.end && b > segment.start)
        .map(([a, b]) => [Math.max(a, segment.start) - segment.start,
          Math.min(b, segment.end) - segment.start]);
      const previous = files.get(segment.name)?.ranges || [];
      files.set(segment.name, { path: segment.name, sha256: component.sha256, units: component.units,
        ranges: unionRanges([...previous, ...local], component.units) });
    }
  }
  return { files: [...files.values()].sort((a, b) => a.path.localeCompare(b.path)),
    unresolved: [...unresolved].sort() };
}

function outputDirectory() {
  const directory = process.env.TOR_BROWSER_COVERAGE_DIR;
  if (!directory) return null;
  assert.equal(process.env.GITHUB_ACTIONS, 'true', 'browser coverage is disposable CI only');
  const resolved = path.resolve(directory);
  assert.ok(resolved.startsWith(path.resolve(process.env.RUNNER_TEMP) + path.sep));
  assert.ok(fs.lstatSync(resolved).isDirectory());
  assert.equal(fs.realpathSync(resolved), resolved);
  return resolved;
}

async function start(page, { javascriptEnabled = true } = {}) {
  // A deliberately script-disabled fallback remains an acceptance test,
  // but Chromium forbids Debugger.enable in that context.
  if (!javascriptEnabled || !outputDirectory()) return;
  assert.ok(!active.has(page));
  await page.coverage.startJSCoverage({ resetOnNavigation: false, reportAnonymousScripts: false });
  active.add(page);
}

async function stop(page) {
  if (!active.has(page)) return;
  active.delete(page);
  const directory = outputDirectory();
  const data = pageEvidence(await page.coverage.stopJSCoverage(), assetInventory());
  const scenario = path.basename(process.argv[1]);
  assert.match(scenario, /^[a-zA-Z0-9_.-]+\.cjs$/);
  fs.writeFileSync(path.join(directory, randomUUID() + '.json'),
    JSON.stringify({ schema: SCHEMA, source_sha: head(ROOT), scenario, ...data }), { flag: 'wx' });
}

async function stopContext(context) {
  for (const page of context.pages()) await stop(page);
}

async function stopBrowser(browser) {
  if (!outputDirectory()) return;
  try {
    for (const context of browser.contexts()) await stopContext(context);
  } catch (error) {
    await browser.close();
    throw error;
  }
}

function combine(snapshots, assets, sourceSha) {
  const records = new Map(), missing = new Set(), scenarios = new Set();
  assert.ok(snapshots.length > 0 && snapshots.length <= 1024);
  for (const snapshot of snapshots) {
    assert.equal(snapshot.schema, SCHEMA);
    assert.equal(snapshot.source_sha, sourceSha);
    assert.match(snapshot.scenario, /^[a-zA-Z0-9_.-]+\.cjs$/);
    scenarios.add(snapshot.scenario);
    const seen = new Set();
    for (const row of snapshot.files) {
      const asset = assets.get(row.path);
      assert.ok(asset && !seen.has(row.path));
      seen.add(row.path);
      assert.equal(row.sha256, asset.sha256);
      assert.equal(row.units, asset.units);
      assert.deepEqual(unionRanges(row.ranges, row.units), row.ranges, 'noncanonical ranges');
      records.set(row.path, unionRanges([...(records.get(row.path) || []), ...row.ranges], row.units));
    }
    for (const name of snapshot.unresolved) {
      assert.ok(assets.has(name));
      missing.add(name);
    }
  }
  const files = [];
  for (const [name, asset] of assets) {
    const ranges = records.get(name);
    const covered = ranges ? ranges.reduce((sum, [a, b]) => sum + b - a, 0) : null;
    files.push({ path: name, sha256: asset.sha256, units: asset.units, covered,
      status: ranges ? 'observed_exact_source' : missing.has(name) ? 'source_unavailable' : 'not_observed',
      ranges: ranges || [] });
  }
  const observed = files.filter(row => row.covered !== null);
  const covered = observed.reduce((sum, row) => sum + row.covered, 0);
  assert.ok(observed.length > 0 && covered > 0, 'no executed exact-source assets');
  return { schema: 'tor_browser_coverage_report_v1', source_sha: sourceSha,
    scenarios: [...scenarios].sort(), snapshots: snapshots.length,
    assets: files.length, observed_assets: observed.length,
    unobserved_assets: files.length - observed.length,
    covered_utf16_units: covered,
    observed_source_utf16_units: observed.reduce((sum, row) => sum + row.units, 0),
    limitations: ['V8 source-range metric, not Rust line or branch coverage',
      'Only explicitly instrumented JS-enabled pages and tracked external JS assets',
      'Reviewed server bundles are matched in full; wrapper units are not attributed',
      'Navigation may reset Chromium coverage even with resetOnNavigation false',
      'Missing/unobserved sources remain unresolved, not measured 0%'], files };
}

function report(directory, destination) {
  const names = fs.readdirSync(directory).sort();
  const snapshots = names.map(name => {
    assert.match(name, /^[0-9a-f-]{36}\.json$/);
    const file = path.join(directory, name), stat = fs.lstatSync(file);
    assert.ok(stat.isFile() && stat.size <= 8 * 1024 * 1024);
    return JSON.parse(fs.readFileSync(file, 'utf8'));
  });
  const result = combine(snapshots, assetInventory(), head(ROOT));
  fs.writeFileSync(destination, JSON.stringify(result, null, 2) + '\n', { flag: 'wx' });
  console.log('GLOBAL_BROWSER_COVERAGE ' + JSON.stringify({
    source_sha: result.source_sha, assets: result.assets, observed_assets: result.observed_assets,
    covered_utf16_units: result.covered_utf16_units,
    observed_source_utf16_units: result.observed_source_utf16_units, scenarios: result.scenarios,
  }));
}

module.exports = { start, stop, stopContext, stopBrowser, executedRanges, unionRanges, pageEvidence, combine };
if (require.main === module) {
  assert.equal(process.argv.length, 5);
  assert.equal(process.argv[2], 'report');
  report(process.argv[3], process.argv[4]);
}
