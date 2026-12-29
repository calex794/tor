# DROP-U-SCALE-01: million-book planner acceptance

This is a test-only stacked change over DROP-U-QUEUE (#1936), not a rollout.
The ordinary final 100k/1024/4 witness is retained. The opt-in profile runs
after it on the disposable foundation PostgreSQL service, before passive
coverage collection. Trigger by a PR head containing the token
`-drop-u-scale-million-`, or the manual input `drop_u_scale_million`.
The regular scheduled-release suite excludes the final million test.

## Fixture and acceptance

- Seed exactly 1,000,000 public book metadata rows, with owner membership,
  and 10,240 configured books. Enable 256 policies in two dense bands:
  the first 128 and last 128 of the configured settings.
- Hold the first book row lock while sweeping ready candidates. Require
  all other 255 policies to prepare once, exact ascending scan coverage,
  a maximum of 32 preparations per page, no receipts and no cap spending.
  Release the lock and require recovery of the first book.
- Compare identical warm state in baseline/ready/ready/baseline order.
  Require 321 baseline pages versus 41 ready pages (including terminal
  page), identical slot/cap snapshots, 256 authorizations/slots/caps and
  zero receipts. Timings are observations, not fragile CI thresholds.
- Retire fixture policies, require no live slot and retain exact book,
  membership and setting counts. No production database is contacted.
- Report seed duration, database-size delta and WAL deltas for seeding,
  cold preparation and warm A/B. WAL is instance-wide; the disposable
  witness does not isolate other background WAL or measure RSS/CPU.

Mandatory output markers: DROP_U_TARIFF_MILLION_FRONTIER_OK,
DROP_U_TARIFF_MILLION_AB_OK and DROP_U_TARIFF_MILLION_RESOURCE_OK.
Results remain unmeasured until exact-head CI actually executes the test.

## Remaining scale gates

This is a planner workload, not one million schedules or a million books
with actual encrypted chapters. Execution throughput with S3 and
concurrent real reader HTTP load, CPU/RSS and PostgreSQL resource
measurements, saturation and production rollout remain separate gates.
