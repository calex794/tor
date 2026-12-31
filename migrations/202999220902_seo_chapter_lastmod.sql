-- S060 / SEO-SCALE-01. Record authoritative reader-visible changes at
-- their owning SQL writes, not at sitemap generation or SEO receipt refresh.
-- Existing rows deliberately start NULL: their change history is not known.
-- Metadata-only writes to the same B-owned row, no extra tables or parent
-- locks on chapter publication, no backfill or external I/O.
ALTER TABLE public.books ADD COLUMN seo_reader_changed_at timestamptz;
ALTER TABLE public.chapters ADD COLUMN seo_reader_changed_at timestamptz;
ALTER TABLE public.chapter_publications ADD COLUMN seo_content_changed_at timestamptz;

CREATE FUNCTION public.seo_stamp_book_reader_change()
RETURNS trigger LANGUAGE plpgsql
SET search_path = pg_catalog, public, pg_temp AS $$
BEGIN
    IF TG_OP='INSERT' THEN
        NEW.seo_reader_changed_at := statement_timestamp();
    ELSIF NEW.title IS DISTINCT FROM OLD.title
       OR (NEW.lifecycle_status='completed') IS DISTINCT FROM (OLD.lifecycle_status='completed') THEN
        NEW.seo_reader_changed_at := statement_timestamp();
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER seo_stamp_book_reader_change
BEFORE INSERT OR UPDATE OF title,lifecycle_status ON public.books
FOR EACH ROW EXECUTE FUNCTION public.seo_stamp_book_reader_change();

CREATE FUNCTION public.seo_stamp_chapter_reader_change()
RETURNS trigger LANGUAGE plpgsql
SET search_path = pg_catalog, public, pg_temp AS $$
BEGIN
    IF TG_OP='INSERT' THEN
        NEW.seo_reader_changed_at := statement_timestamp();
    ELSIF ROW(NEW.title,NEW.chapter_no,NEW.visibility,NEW.access_level,NEW.price_amount,
              NEW.admin_hold,NEW.is_deleted,NEW.reader_released_at)
       IS DISTINCT FROM
          ROW(OLD.title,OLD.chapter_no,OLD.visibility,OLD.access_level,OLD.price_amount,
              OLD.admin_hold,OLD.is_deleted,OLD.reader_released_at) THEN
        NEW.seo_reader_changed_at := statement_timestamp();
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER seo_stamp_chapter_reader_change
BEFORE INSERT OR UPDATE OF title,chapter_no,visibility,access_level,price_amount,
    admin_hold,is_deleted,reader_released_at ON public.chapters
FOR EACH ROW EXECUTE FUNCTION public.seo_stamp_chapter_reader_change();

CREATE FUNCTION public.seo_stamp_publication_content_change()
RETURNS trigger LANGUAGE plpgsql
SET search_path = pg_catalog, public, pg_temp AS $$
DECLARE
    old_hash bytea;
    new_hash bytea;
BEGIN
    IF TG_OP='INSERT' THEN
        NEW.seo_content_changed_at := statement_timestamp();
    ELSIF NEW.version_id IS DISTINCT FROM OLD.version_id THEN
        -- Only pointer changes need this indexed metadata lookup. A legacy
        -- PG body without a recorded digest can be hashed at the owning write,
        -- never during a sitemap scan. Unknown bodyless hashes omit lastmod.
        SELECT COALESCE(v.content_sha256,sha256(convert_to(v.body_markdown,'UTF8')))
          INTO old_hash FROM public.chapter_versions v
          WHERE v.chapter_id=OLD.chapter_id AND v.id=OLD.version_id;
        SELECT COALESCE(v.content_sha256,sha256(convert_to(v.body_markdown,'UTF8')))
          INTO new_hash FROM public.chapter_versions v
          WHERE v.chapter_id=NEW.chapter_id AND v.id=NEW.version_id;
        IF old_hash IS NULL OR new_hash IS NULL THEN
            NEW.seo_content_changed_at := NULL;
        ELSIF old_hash IS DISTINCT FROM new_hash THEN
            NEW.seo_content_changed_at := statement_timestamp();
        END IF;
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER seo_stamp_publication_content_change
BEFORE INSERT OR UPDATE OF version_id ON public.chapter_publications
FOR EACH ROW EXECUTE FUNCTION public.seo_stamp_publication_content_change();
