-- Operator-only, reviewed AUTH-READ general admission. No book rows modified.
-- Execute under the release lock with serving/worker processes stopped,
-- only after accepting the compatible current binary and installed rollback
-- interlock. Never run this as an application startup or ordinary migration.
BEGIN;
SET LOCAL lock_timeout = '4s';
SET LOCAL statement_timeout = '30s';
LOCK TABLE public.books IN ACCESS EXCLUSIVE MODE;
DO $scope$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_catalog.pg_constraint c
        WHERE c.conrelid='public.books'::regclass
          AND c.conname='books_guest_read_rollout_closed'
          AND c.contype='c' AND c.convalidated AND c.conenforced
          AND NOT c.connoinherit
          AND pg_catalog.pg_get_expr(c.conbin,c.conrelid) =
              '(guest_read_mode = ''open''::text)'
    ) OR EXISTS (
        SELECT 1 FROM pg_catalog.pg_constraint c
        WHERE c.conrelid='public.books'::regclass
          AND c.conname IN ('books_guest_read_pilot_scope','books_guest_read_general_scope')
    ) THEN
        RAISE EXCEPTION 'AUTH-READ general admission requires exact closed scope';
    END IF;
END
$scope$;
ALTER TABLE public.books ADD CONSTRAINT books_guest_read_general_scope
    CHECK (guest_read_mode = 'open' OR guest_read_mode = 'login_preview');
ALTER TABLE public.books DROP CONSTRAINT books_guest_read_rollout_closed;
COMMIT;
