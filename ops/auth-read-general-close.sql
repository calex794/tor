-- Operator-only return to closed admission, never silently reopen a book.
-- Use the same release lock and stopped serving/worker processes.
BEGIN;
SET LOCAL lock_timeout = '4s';
SET LOCAL statement_timeout = '30s';
LOCK TABLE public.books IN ACCESS EXCLUSIVE MODE;
DO $scope$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_catalog.pg_constraint c
        WHERE c.conrelid='public.books'::regclass
          AND c.conname='books_guest_read_general_scope'
          AND c.contype='c' AND c.convalidated AND c.conenforced
          AND NOT c.connoinherit
          AND pg_catalog.pg_get_expr(c.conbin,c.conrelid) =
              '((guest_read_mode = ''open''::text) OR (guest_read_mode = ''login_preview''::text))'
    ) OR EXISTS (
        SELECT 1 FROM pg_catalog.pg_constraint c
        WHERE c.conrelid='public.books'::regclass
          AND c.conname IN ('books_guest_read_rollout_closed','books_guest_read_pilot_scope')
    ) THEN
        RAISE EXCEPTION 'AUTH-READ close requires exact general scope';
    END IF;
END
$scope$;
-- Validation aborts this transaction if any restricted row remains.
ALTER TABLE public.books ADD CONSTRAINT books_guest_read_rollout_closed
    CHECK (guest_read_mode = 'open');
ALTER TABLE public.books DROP CONSTRAINT books_guest_read_general_scope;
COMMIT;
