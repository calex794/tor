-- TEAM-04C1 / S026: separate, immutable Team artwork candidates.
-- An uploading/pending candidate is never eligible for public delivery.
-- Keep the previous approved image while a replacement is being reviewed.
CREATE TABLE translation_team_media_candidates (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    team_id bigint NOT NULL REFERENCES translation_teams(id) ON DELETE RESTRICT,
    uploaded_by_user_id bigint NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    kind text NOT NULL CHECK (kind IN ('cover','banner')),
    object_nonce text NOT NULL CHECK (
        object_nonce COLLATE "C" ~ '^[A-Za-z0-9_-]{32,128}$'),
    storage_key text NOT NULL UNIQUE CHECK (
        storage_key = 'staging/covers/variants/teams/' || team_id::text || '/' ||
                      kind || '/' || object_nonce || '/main.webp'),
    sha256 bytea NOT NULL CHECK (octet_length(sha256)=32),
    size_bytes bigint NOT NULL CHECK (size_bytes BETWEEN 1 AND 8388608),
    recipe text NOT NULL CHECK (recipe='tor-team-art-webp-q85-v1'),
    status text NOT NULL DEFAULT 'uploading'
        CHECK (status IN ('uploading','pending','approved','rejected','superseded','failed')),
    submitted_at timestamptz NOT NULL DEFAULT now(),
    reviewed_at timestamptz,
    reviewed_by_user_id bigint REFERENCES users(id) ON DELETE RESTRICT,
    review_reason text NOT NULL DEFAULT '' CHECK (char_length(review_reason)<=2000),
    terminal_at timestamptz,
    CHECK (
        (status IN ('uploading','pending','failed') AND reviewed_at IS NULL
            AND reviewed_by_user_id IS NULL)
        OR (status IN ('approved','rejected','superseded') AND reviewed_at IS NOT NULL
            AND reviewed_by_user_id IS NOT NULL
            AND reviewed_by_user_id<>uploaded_by_user_id)
    ),
    CHECK (status<>'rejected' OR char_length(btrim(review_reason))>0),
    CHECK ((status IN ('rejected','superseded','failed')) = (terminal_at IS NOT NULL))
);
CREATE UNIQUE INDEX translation_team_media_inflight
    ON translation_team_media_candidates(team_id,kind)
    WHERE status IN ('uploading','pending');
CREATE UNIQUE INDEX translation_team_media_approved
    ON translation_team_media_candidates(team_id,kind)
    WHERE status='approved';
CREATE INDEX translation_team_media_review_queue
    ON translation_team_media_candidates(submitted_at,id)
    WHERE status='pending';
CREATE INDEX translation_team_media_history
    ON translation_team_media_candidates(team_id,kind,id DESC);
