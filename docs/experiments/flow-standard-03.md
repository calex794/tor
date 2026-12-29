# FLOW-STANDARD-03 — source-specific durable coverage

COMPACT uses the common durable epoch fence with its own immutable
measurement authority. The additive migration assigns all historical
epochs to legacy; there is no retroactive compact certification.

A closed compact hour requires coverage from compact epochs through the
hour end plus 900 seconds of witness TTL, 30 seconds of reap grace and
two seconds of safety margin. A retained witness issued in that hour
keeps it unsettled, even when other hours are complete. Error/loss flags
are source-specific. A failed drain cannot retire a compact epoch cleanly.
Legacy/compact read authorities remain separate.

Compact admission/renderer failures are recorded in the existing worker
health counters. Health retention runs every 60 seconds instead of on
each five-second renewal in compact mode. No increase in pool size or
registration deadline. Reports and policy consumers read the same
source-aware health within their aggregate snapshot.

The short isolated 180-second profile on 755ad7cd independently matched
4107/4107 opportunities and rendered occurrences and 1253/1253 views;
358/358 binary acknowledgements, zero legacy rows/requests, but 179/180
page registrations due to pool acquisition and a failed heartbeat
locator. This is not a successful acceptance. Repeat short and full CI
before the standalone 30-minute profile or production switch.

The coverage certificate is collector coverage, not proof of all site
traffic, human attention, or delivery of every possible client event.
Crash gaps and unconfirmed hours stay unknown. Tests use synthetic closed
epochs and a retained witness in a disposable schema.
