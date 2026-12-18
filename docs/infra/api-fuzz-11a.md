# FUZZ-11A — pure finance commands and allocation

Stacked on FUZZ-10B at 138f147cebf5488cfb38b2cf10fc41db3aadbff9. Add finance_commands and
finance_allocation to the same pinned libFuzzer/ASan workspace. Reuse
already locked tor-commerce and tor-storage; no dependency or production
source changes. Thirteen targets and 98 deterministic starter samples.
The smoke input cap, seed, iteration and time budgets are unchanged.

The independent i128 arithmetic and pairwise rank model validate money,
ledger deltas, exact micros, canonical command keys and intent hashes,
single/batch/Layer commands, volume discounts and revision binding,
swap differences, revenue allocation, hold deadlines and non-posting
Layer attribution/reversal. Fixed release controls supplement generated
valid and invalid cases. SHA-256 uses the existing standard helper on
independently assembled canonical bytes, not a second hash algorithm.

Pure typed commands and mathematical previews are not proof of SQL
atomicity, actual authorization, replay persistence, policy authenticity
or real financial settlement. FUZZ-11B/14 must use disposable PG controls
for purchase/refund/payout transitions, exposure and concurrency.
No additional mutation catalogue, new engine or deployment. CI and
coverage on this exact head are required before acceptance.
