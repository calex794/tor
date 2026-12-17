#!/usr/bin/env python3
"""Advisory 30-minute headed Chromium resource budgets; no default CI gate."""
import argparse
import json
import math
from pathlib import Path
import sys
import zipfile

MIB = 1024 * 1024
# Deliberately coarse provisional budgets from two independent real runs.
LIMITS = {
    'warm_heap_peak_mib': 6,
    'warm_heap_growth_mib': 1,
    'renderer_pss_20_tabs_mib': 650,
    'renderer_pss_idle_mib': 550,
    'total_pss_idle_mib': 850,
    'late_idle_pss_range_mib': 64,
    'renderer_pss_after_close_mib': 125,
    'renderer_after_close_fraction': 0.30,
    'heap_after_close_mib': 2.5,
    'idle_cpu_seconds': 18,
    'late_idle_cpu_seconds': 6,
}
REFERENCE_RUNS = [49952282481, 50055397329]


def require(condition, message):
    if not condition:
        raise ValueError(message)


def nonnegative(value):
    require(type(value) in (int, float) and math.isfinite(value) and value >= 0,
            'missing or invalid numeric evidence')
    return value


def pss(group):
    require(group['count'] > 0 and group['measured'] == group['count'],
            'incomplete process PSS coverage')
    return nonnegative(group['pssBytes']) / MIB


def cpu(interval):
    require(bool(interval['cpu']['groups']), 'missing matched CPU groups')
    return sum(nonnegative(g['cpuSeconds']) for g in interval['cpu']['groups'].values())


def evaluate(a, s):
    require(a['schema'] == 'tor.client-perf-acceptance.v1' and
            s['schema'] == 'tor.client-perf-session.v1', 'unexpected evidence schema')
    require(a['complete'] is True and s['complete'] is True and a['sha'] == s['sha'],
            'incomplete or mixed-commit evidence')
    require(a['headed'] is True and s['headed'] is True and
            a['idleMs'] == s['idleMs'] == 1800000 and a['privateCount'] == 10000,
            'expected extended 30-minute headed profile')
    require(s['fixture'] == {'publicBooks': 1000, 'publicChapters': 1099, 'longChapters': 100},
            'different fixture')
    life, tabs = s['lifecycle'], s['tabs']
    require(life['distinctChapters'] == 100 and life['sourceCharsPerChapter'] == 20000,
            'different reading workload')
    require([r['number'] for r in life['checkpoints']] == [1, *range(10, 101, 10)],
            'missing reading checkpoints')
    require(all(r['sample']['forcedGc'] is True for r in life['checkpoints']),
            'missing forced-GC witness')
    require([t['count'] for t in tabs['scale']] == [1, 5, 10, 20], 'different tab scale')
    require(all(tabs[k] == {'visible': 1, 'hidden': 19} for k in
                ('visibilityBeforeIdle', 'visibilityAfterIdle', 'visibilityAfterResume')),
            'missing actual background witness')
    require(tabs['afterClose']['remaining'] == 1, 'tab cleanup failed')
    idle = tabs['idle']
    require(len(idle) == 30 and idle[-1]['elapsedMs'] >= 1800000 and
            all(0 < i['intervalMs'] <= 65000 for i in idle) and
            all(x['elapsedMs'] < y['elapsedMs'] for x, y in zip(idle, idle[1:])),
            'missing or discontinuous 30-minute sampling')
    warm = [nonnegative(c['sample']['heap']['usedSize']) / MIB for c in life['checkpoints'][1:]]
    late = [pss(i['processes']['renderer']) for i in idle[-10:]]
    final = idle[-1]['processes']
    end = pss(final['renderer'])
    require(end > 0, 'zero idle renderer PSS')
    closed = pss(tabs['afterClose']['processes']['renderer'])
    values = {
        'warm_heap_peak_mib': max(warm),
        'warm_heap_growth_mib': max(warm) - warm[0],
        'renderer_pss_20_tabs_mib': pss(tabs['scale'][-1]['processes']['renderer']),
        'renderer_pss_idle_mib': end,
        'total_pss_idle_mib': sum(pss(g) for g in final.values()),
        'late_idle_pss_range_mib': max(late) - min(late),
        'renderer_pss_after_close_mib': closed,
        'renderer_after_close_fraction': closed / end,
        'heap_after_close_mib': nonnegative(tabs['afterClose']['sample']['heap']['usedSize']) / MIB,
        'idle_cpu_seconds': sum(cpu(i) for i in idle),
        'late_idle_cpu_seconds': sum(cpu(i) for i in idle[-10:]),
    }
    runner = a['runner']
    comparable = (a['chromium'] == ['141.0.7390.37'] and s['chromium'] == '141.0.7390.37'
                  and runner['image'] == 'ubuntu24' and runner['imageVersion'] == '20261129.29.1'
                  and runner['arch'] == 'x64' and runner['platform'] == 'linux'
                  and runner['cpus'] == 4 and 15 * 1024**3 <= runner['memoryBytes'] <= 17 * 1024**3)
    metrics = {k: {'value': round(v, 6), 'limit': LIMITS[k], 'within': v <= LIMITS[k]}
               for k, v in values.items()}
    return {'schema': 'tor.client-perf-budget-advisory.v1', 'sha': s['sha'],
            'referenceRuns': REFERENCE_RUNS, 'comparable': comparable,
            'runner': runner, 'chromium': s['chromium'], 'metrics': metrics,
            'withinAll': all(m['within'] for m in metrics.values()),
            'processStarts': sum(i['cpu']['started'] for i in idle),
            'processExits': sum(i['cpu']['exited'] for i in idle)}


def load(source):
    names = ('acceptance.json', 'session-scale.json')
    if source.is_dir():
        return [json.loads((source / n).read_text(encoding='utf-8')) for n in names]
    with zipfile.ZipFile(source) as archive:
        return [json.loads(archive.read(n)) for n in names]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path, help='CI artifact ZIP or extracted report directory')
    parser.add_argument('--strict', action='store_true', help='opt-in failure on exceeded budgets or noncomparable runner')
    args = parser.parse_args()
    try:
        result = evaluate(*load(args.source))
    except (OSError, ValueError, KeyError, TypeError, zipfile.BadZipFile) as exc:
        print(f'Invalid evidence: {exc}', file=sys.stderr)
        return 2
    print(json.dumps(result, indent=2, allow_nan=False))
    return int(args.strict and not (result['comparable'] and result['withinAll']))


if __name__ == '__main__':
    sys.exit(main())
