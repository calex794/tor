-- CORE-002: one independently revocable service credential per configured bot.
-- The application sees only digests of operator-generated random credentials.
-- Neither migration nor HTTP startup provisions or enables a principal.
CREATE TABLE public.panda_service_principals (
    bot_id bigint PRIMARY KEY REFERENCES public.panda_poll_streams(bot_id) ON DELETE RESTRICT,
    credential_sha256 bytea NOT NULL UNIQUE
        CHECK (octet_length(credential_sha256) = 32),
    enabled boolean NOT NULL DEFAULT false,
    changed_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
