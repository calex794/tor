# G-05 / H-09 / S025 — COVER-AUTOREPAIR-01

Book-cover uploads resolve missing/generic browser MIME hints from JPEG, PNG
or WebP magic bytes; an explicitly conflicting MIME remains rejected. The
existing byte limit, owner/session/CSRF checks, strict validation, decoded
pixel limits, independent moderation and verified private storage are unchanged.

The existing preparation strips known ordinary metadata. An otherwise simple
opaque lossy WebP containing only a redundant, cleared VP8X header and one VP8
chunk is normalized to its simple RIFF representation without recompression.
Canvas and frame dimensions must agree, the chunk must occupy the entire
remaining container, and all normalized bytes must pass strict validation and
bounded Rust decode before storage. Alpha, animation, unknown chunks,
inconsistent dimensions, trailing data and malformed image streams are never
silently discarded by this repair. No automatic resizing of over-limit uploads.

Failure diagnostics use fixed TOR_COVER_REJECTED reason codes independent of the
SQLx-only tracing subscriber. No filenames, remote URLs, raw image data or
decoder error strings are logged. TOR_COVER_REPAIRED identifies a successfully
normalized source. The owner receives a specific fixed message;
the existing import-feedback path and moderation behavior remain unchanged.

Acceptance: real lossy VP8 plus ICC/VP8X fixture, equality with original simple
VP8 bytes, explicit MIME mismatch/animation/trailing data/canvas negatives,
authenticated PostgreSQL upload with generic MIME and stripped PNG metadata,
and native Chromium upload of a synthetic VP8X/ICCP WebP with generic MIME
through storage and moderation. The original user image is not retained.
