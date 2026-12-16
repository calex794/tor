# CLIENT-PERF-06b authenticated HOME and real covers

H-02/H-11. The prior 1,000-book guest workload measured 61 unique cards and zero actual cover images. Instrument two established real acceptance lanes with no HTTP mocks and no production changes.

- REC13: existing two signed-in readers, different reading histories, 130 additional candidates, real native recommendations, hide/restore and separate-account isolation. Capture their actual HOME resource/DOM/heap measurements at the existing pre-hide checkpoint, with original functional assertions intact.
- H-web-11: existing real author upload, private loopback MinIO, PostgreSQL worker, moderation and verified public WebP. For each of four desktop/mobile light/dark cases, sample the existing authenticated HOME visit, then scroll to the real cover and require its decoded raster witness.
- Numeric-only reports include exact SHA, Chromium, card/link counts, loaded cover dimensions as total pixels, cover-specific resource timing aggregates, DOM/JS heap and diagnostic network/LCP. Existing screenshot artifacts also retain reports. All observations use existing browser contexts; cold cache is not claimed. No session data is read, transferred or exported by the added probe.
- The two lanes are independent: real covers with an authenticated owner do not prove a large personalized HOME populated with dozens of real covers. Dense REC with few/no images does not measure large cover memory. Use the resulting evidence before designing a joint workload. Large protected S3 media and headed long soak remain separate acceptance work.
