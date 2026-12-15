"""Independent synthetic reference: Python random 64-bit values, not Rust hashes."""
import math
import random
import statistics

for p in (12, 14):
    m = 1 << p
    limit = m * 3 // 4 // 8
    ns = [64, 512, 2000, 10000, 50000, 100000]
    errs = {n: [] for n in ns}
    for seed in range(32):
        rng = random.Random(seed)
        regs = [0] * m
        seen = set()
        for i in range(1, ns[-1] + 1):
            x = rng.getrandbits(64)
            seen.add(x)
            bucket = x >> (64 - p)
            rank = (64 - p) - (x & ((1 << (64 - p)) - 1)).bit_length() + 1
            regs[bucket] = max(regs[bucket], rank)
            if i in errs:
                exact = len(seen)
                assert exact == i
                if i <= limit:
                    estimate = exact
                else:
                    raw = (0.7213 / (1 + 1.079 / m)) * m * m / math.fsum(
                        2.0 ** (-r) for r in regs
                    )
                    zeros = regs.count(0)
                    estimate = m * math.log(m / zeros) if zeros and raw <= 2.5 * m else raw
                errs[i].append((estimate - exact) / exact)
    for n, es in errs.items():
        rmse = math.sqrt(statistics.mean(e * e for e in es))
        worst = max(map(abs, es))
        print(f"p={p} n={n:6} seeds=32 rmse={rmse * 100:.3f}% worst={worst * 100:.3f}%")
