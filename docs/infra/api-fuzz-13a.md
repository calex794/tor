# FUZZ-13A — import and media

Stacked on consolidated #1788 at 5afd807b689d6189667ec98577fa1acf0d86ebbd. Preserve thirteen targets
and add media_decode, 23 new deterministic starter inputs (130 total).
Close four observed import survivors with independent filename policy,
exact title scalar limits and real ZIP/DOCX entry counts. Also exercise
the 500 chapter limit in libFuzzer. Same existing 25-mutation catalogue,
no expansion. Add actual tor-ingest raster container validation and
bounded decode, small valid PNG/JPEG/WebP sources and explicit MIME,
metadata, animation, truncation and dimensional checks. Exact byte
bound and cover recipe geometry are ordinary release controls. No
filesystem extraction, network, multipart, live media, database or
production source changes.

The proposed isolated lock retains all 284 old package versions,
adds 19 exact root-lock package records with optional S3 omitted,
and disambiguates three duplicate package names; direct image pinned
to root version 0.25.10. The proposed lock passed the independent strict metadata check and
fourteen-target locked build in run 49101667077 (job 151040962523).
The temporary branch-only diagnostic is removed in the consolidated
candidate; retain strict locked build and unchanged main lock. New media
dependencies are confined to fuzz workspace.

No claims of complete codec/transform or authenticated asset opener
coverage. Existing isolated HTTP/PG/S3 integration remains separate.
Exact-head smoke, coverage, calibration and integration required;
continue the original roadmap without new mutation catalogues.
