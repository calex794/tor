-- Disposable fixture only, after existing dense 100k catalogue stages.
BEGIN;
DO $$
BEGIN
 IF current_database()<>'tor_ci' OR current_user<>'tor_migrator' THEN
   RAISE EXCEPTION 'wrong disposable database/role';
 END IF;
 IF (SELECT count(*) FROM books WHERE id BETWEEN 10001 AND 40000
      AND visibility='public' AND access_level='basic' AND NOT admin_hold
      AND NOT is_deleted)<>30000 THEN
   RAISE EXCEPTION 'missing representative books';
 END IF;
END $$;
CREATE SCHEMA tor_home_release_probe;
REVOKE ALL ON SCHEMA tor_home_release_probe FROM PUBLIC;
CREATE TABLE tor_home_release_probe.facts (
 chapter_id bigint PRIMARY KEY,
 book_id bigint NOT NULL,
 released_at timestamptz NOT NULL
);
CREATE INDEX release_probe_order_idx ON tor_home_release_probe.facts
(released_at DESC,book_id DESC,chapter_id DESC);
GRANT USAGE ON SCHEMA tor_home_release_probe TO tor_app;
GRANT SELECT ON tor_home_release_probe.facts TO tor_app;

-- Maintain the candidate fact projection transactionally for new events.
-- This is an evidence-only implementation, not a production migration.
CREATE FUNCTION tor_home_release_probe.on_fact()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
BEGIN
 IF TG_OP='DELETE' THEN
   DELETE FROM tor_home_release_probe.facts WHERE chapter_id=OLD.chapter_id;
   RETURN NULL;
 END IF;
 IF TG_OP='UPDATE' AND NEW.chapter_id<>OLD.chapter_id THEN
   DELETE FROM tor_home_release_probe.facts WHERE chapter_id=OLD.chapter_id;
 END IF;
 INSERT INTO tor_home_release_probe.facts(chapter_id,book_id,released_at)
 SELECT NEW.chapter_id,c.book_id,NEW.created_at FROM public.chapters c WHERE c.id=NEW.chapter_id
 ON CONFLICT(chapter_id) DO UPDATE SET book_id=excluded.book_id,released_at=excluded.released_at;
 RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION tor_home_release_probe.on_fact() FROM PUBLIC;
CREATE TRIGGER release_probe_fact
AFTER INSERT OR UPDATE OR DELETE ON public.chapter_first_release_events
FOR EACH ROW EXECUTE FUNCTION tor_home_release_probe.on_fact();
CREATE FUNCTION tor_home_release_probe.on_chapter_move()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
BEGIN
 UPDATE tor_home_release_probe.facts SET book_id=NEW.book_id WHERE chapter_id=NEW.id;
 RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION tor_home_release_probe.on_chapter_move() FROM PUBLIC;
CREATE TRIGGER release_probe_chapter_move
AFTER UPDATE OF book_id ON public.chapters
FOR EACH ROW WHEN(OLD.book_id IS DISTINCT FROM NEW.book_id)
EXECUTE FUNCTION tor_home_release_probe.on_chapter_move();
INSERT INTO tor_home_release_probe.facts(chapter_id,book_id,released_at)
SELECT e.chapter_id,c.book_id,e.created_at FROM chapter_first_release_events e
JOIN chapters c ON c.id=e.chapter_id;

INSERT INTO users(email_normalized,display_name,password_hash)
VALUES('home-release-probe@example.invalid','Isolated release owner','$argon2id$fixture');
COMMIT;
