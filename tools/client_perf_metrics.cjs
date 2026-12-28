'use strict';
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');

function summarizeResources(entries) {
  const sums = {};
  for (const entry of entries) {
    const key = entry.initiatorType || 'other';
    const group = sums[key] ||= { count: 0, transferBytes: 0, encodedBodyBytes: 0, decodedBodyBytes: 0, zeroTransfer: 0 };
    group.count++;
    group.transferBytes += entry.transferSize;
    group.encodedBodyBytes += entry.encodedBodySize;
    group.decodedBodyBytes += entry.decodedBodySize;
    if (entry.transferSize === 0) group.zeroTransfer++;
  }
  return sums;
}

function parseSmaps(text) {
  const field = name => {
    const match = text.match(new RegExp('^' + name + ':\\s+(\\d+)\\s+kB$', 'm'));
    return match ? Number(match[1]) * 1024 : null;
  };
  return { rssBytes: field('Rss'), pssBytes: field('Pss') };
}

async function processSnapshot(session) {
  const { processInfo } = await session.send('SystemInfo.getProcessInfo');
  const groups = {};
  for (const proc of processInfo) {
    const group = groups[proc.type] ||= { count: 0, measured: 0, rssBytes: 0, pssBytes: 0, cpuSeconds: 0 };
    group.count++;
    group.cpuSeconds += proc.cpuTime;
    try {
      const memory = parseSmaps(fs.readFileSync('/proc/' + proc.id + '/smaps_rollup', 'utf8'));
      if (memory.rssBytes !== null && memory.pssBytes !== null) {
        group.measured++;
        group.rssBytes += memory.rssBytes;
        group.pssBytes += memory.pssBytes;
      }
    } catch { /* OS permissions or a process exited; report missing coverage. */ }
  }
  for (const group of Object.values(groups)) {
    if (group.measured !== group.count) {
      group.rssBytes = null;
      group.pssBytes = null;
    }
  }
  return groups;
}

async function attachPageProbe(page) {
  await page.addInitScript(() => {
    performance.setResourceTimingBufferSize(2000);
    const data = { lcpMs: null, cls: 0, longTasks: 0, longTaskMs: 0,
      maxObservedEventMs: null, supported: [] };
    let lastShift = 0, firstShift = 0, shiftWindow = 0;
    for (const type of ['largest-contentful-paint', 'layout-shift', 'longtask', 'event']) {
      if (!PerformanceObserver.supportedEntryTypes.includes(type)) continue;
      const observer = new PerformanceObserver(list => {
        for (const entry of list.getEntries()) {
          if (type === 'largest-contentful-paint') data.lcpMs = entry.startTime;
          if (type === 'layout-shift' && !entry.hadRecentInput) {
            if (entry.startTime - lastShift > 1000 || entry.startTime - firstShift > 5000) {
              firstShift = entry.startTime;
              shiftWindow = 0;
            }
            lastShift = entry.startTime;
            shiftWindow += entry.value;
            data.cls = Math.max(data.cls, shiftWindow);
          }
          if (type === 'longtask') {
            data.longTasks++;
            data.longTaskMs += entry.duration;
          }
          if (type === 'event' && entry.interactionId) {
            data.maxObservedEventMs = Math.max(data.maxObservedEventMs || 0, entry.duration);
          }
        }
      });
      observer.observe({ type, buffered: true, ...(type === 'event' ? { durationThreshold: 16 } : {}) });
      data.supported.push(type);
    }
    window.__torClientPerf = data;
  });
  const session = await page.context().newCDPSession(page);
  await session.send('Performance.enable');
  await session.send('Network.enable');
  let wireBytes = 0, finished = 0, failed = 0;
  session.on('Network.loadingFinished', event => {
    wireBytes += event.encodedDataLength;
    finished++;
  });
  session.on('Network.loadingFailed', () => { failed++; });
  return {
    resetNetwork() { wireBytes = 0; finished = 0; failed = 0; },
    async snapshot(label, { gc = false } = {}) {
      if (gc) await session.send('HeapProfiler.collectGarbage');
      const [perf, heap, dom, pageData] = await Promise.all([
        session.send('Performance.getMetrics'),
        session.send('Runtime.getHeapUsage'),
        session.send('Memory.getDOMCounters'),
        page.evaluate(() => {
          const navigation = performance.getEntriesByType('navigation')[0];
          const resource = entry => ({
            initiatorType: entry.initiatorType,
            transferSize: entry.transferSize,
            encodedBodySize: entry.encodedBodySize,
            decodedBodySize: entry.decodedBodySize,
          });
          return {
            navigation: navigation ? { ...resource(navigation),
              ttfbMs: navigation.responseStart, domInteractiveMs: navigation.domInteractive,
              dclMs: navigation.domContentLoadedEventEnd, loadMs: navigation.loadEventEnd } : null,
            resources: performance.getEntriesByType('resource').map(resource),
            elements: document.getElementsByTagName('*').length,
            images: document.images.length,
            loadedImagePixels: Array.from(document.images).reduce((sum, image) =>
              sum + (image.complete ? image.naturalWidth * image.naturalHeight : 0), 0),
            tocRows: document.querySelectorAll('[data-free-toc-list] li').length,
            visibility: document.visibilityState,
            webVitalsDiagnostic: window.__torClientPerf || null,
          };
        }),
      ]);
      const selected = Object.fromEntries(perf.metrics
        .filter(metric => ['TaskDuration', 'ScriptDuration', 'LayoutDuration', 'RecalcStyleDuration',
          'LayoutCount', 'RecalcStyleCount', 'JSHeapUsedSize', 'JSHeapTotalSize'].includes(metric.name))
        .map(metric => [metric.name, metric.value]));
      assert(Number.isFinite(heap.usedSize) && dom.nodes > 0, 'missing CDP memory evidence');
      assert(pageData.navigation && pageData.webVitalsDiagnostic, 'missing navigation/observer evidence');
      return { label, forcedGc: gc, heap, dom, metrics: selected,
        network: { cdpEncodedBytes: wireBytes, finished, failed },
        page: { ...pageData, resources: summarizeResources(pageData.resources) } };
    },
  };
}

function writeReport(dir, filename, data) {
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, filename), JSON.stringify(data, null, 2) + '\n');
}

module.exports = { attachPageProbe, processSnapshot, parseSmaps, summarizeResources, writeReport };
