-- S060: authoritative changes to the significant, public book metadata.
-- No synthetic backfill. The TOC and cover clocks are separate from the
-- parent row so a chapter edit does not write or invalidate book metadata.
ALTER TABLE public.books ADD COLUMN seo_book_metadata_changed_at timestamptz;
CREATE TABLE public.seo_book_page_clock (
    book_id bigint PRIMARY KEY REFERENCES public.books(id) ON DELETE CASCADE,
    toc_changed_at timestamptz,
    cover_changed_at timestamptz
);
CREATE INDEX seo_indexnow_book_history ON public.seo_indexnow_urls(numeric_id)
    WHERE path LIKE '/books/%';

CREATE FUNCTION public.seo_stamp_book_metadata_change()
RETURNS trigger LANGUAGE plpgsql
SET search_path = pg_catalog, public, pg_temp AS $$
BEGIN
    IF TG_OP='INSERT' THEN
        NEW.seo_book_metadata_changed_at := statement_timestamp();
    ELSIF ROW(NEW.title,NEW.description,NEW.author_name,NEW.target_language,
              NEW.original_title,NEW.alt_titles,NEW.original_language,NEW.release_year,
              NEW.catalog_section,NEW.project_status,NEW.genres,NEW.tags,NEW.fandoms,
              NEW.visibility,NEW.visibility_status,NEW.access_level,NEW.lifecycle_status,
              NEW.admin_hold,NEW.is_deleted,NEW.seo_index_owner,NEW.shadow_enabled,
              NEW.owner_user_id)
       IS DISTINCT FROM
          ROW(OLD.title,OLD.description,OLD.author_name,OLD.target_language,
              OLD.original_title,OLD.alt_titles,OLD.original_language,OLD.release_year,
              OLD.catalog_section,OLD.project_status,OLD.genres,OLD.tags,OLD.fandoms,
              OLD.visibility,OLD.visibility_status,OLD.access_level,OLD.lifecycle_status,
              OLD.admin_hold,OLD.is_deleted,OLD.seo_index_owner,OLD.shadow_enabled,
              OLD.owner_user_id) THEN
        NEW.seo_book_metadata_changed_at := statement_timestamp();
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER seo_stamp_book_metadata_change
BEFORE INSERT OR UPDATE OF title,description,author_name,target_language,
    original_title,alt_titles,original_language,release_year,catalog_section,
    project_status,genres,tags,fandoms,visibility,visibility_status,access_level,
    lifecycle_status,admin_hold,is_deleted,seo_index_owner,shadow_enabled,owner_user_id
ON public.books FOR EACH ROW EXECUTE FUNCTION public.seo_stamp_book_metadata_change();

CREATE FUNCTION public.seo_mark_book_page_change(target_book bigint, change_kind text)
RETURNS void LANGUAGE sql VOLATILE
SET search_path = pg_catalog, public, pg_temp AS $$
    INSERT INTO public.seo_book_page_clock(book_id,toc_changed_at,cover_changed_at)
    SELECT b.id,CASE WHEN $2='toc' THEN statement_timestamp() END,
                CASE WHEN $2='cover' THEN statement_timestamp() END
    FROM public.books b WHERE b.id=$1
    ON CONFLICT(book_id) DO UPDATE SET
        toc_changed_at=GREATEST(seo_book_page_clock.toc_changed_at,EXCLUDED.toc_changed_at),
        cover_changed_at=GREATEST(seo_book_page_clock.cover_changed_at,EXCLUDED.cover_changed_at)
$$;

-- Public TOC membership includes paid metadata, never a paid body.
CREATE FUNCTION public.seo_toc_visible(c public.chapters)
RETURNS boolean LANGUAGE sql STABLE
SET search_path = pg_catalog, public, pg_temp AS $$
    SELECT (c).visibility='public' AND NOT (c).admin_hold AND NOT (c).is_deleted
       AND ((c).reader_released_at IS NULL OR (c).reader_released_at<=now())
$$;

CREATE FUNCTION public.seo_stamp_chapter_toc_change()
RETURNS trigger LANGUAGE plpgsql
SET search_path = pg_catalog, public, pg_temp AS $$
BEGIN
    IF NOT EXISTS(SELECT 1 FROM public.chapter_publications WHERE chapter_id=OLD.id) THEN
        RETURN OLD;
    END IF;
    IF TG_OP='DELETE' THEN
        IF public.seo_toc_visible(OLD) THEN
            PERFORM public.seo_mark_book_page_change(OLD.book_id,'toc');
        END IF;
        RETURN OLD;
    END IF;
    IF public.seo_toc_visible(OLD) OR public.seo_toc_visible(NEW) THEN
        IF ROW(NEW.book_id,NEW.title,NEW.chapter_no,NEW.display_order_key,NEW.access_level,
                NEW.price_amount,public.seo_toc_visible(NEW))
           IS DISTINCT FROM
           ROW(OLD.book_id,OLD.title,OLD.chapter_no,OLD.display_order_key,OLD.access_level,
                OLD.price_amount,public.seo_toc_visible(OLD)) THEN
            IF public.seo_toc_visible(OLD) THEN
                PERFORM public.seo_mark_book_page_change(OLD.book_id,'toc');
            END IF;
            IF public.seo_toc_visible(NEW)
               AND (NOT public.seo_toc_visible(OLD) OR NEW.book_id<>OLD.book_id) THEN
                PERFORM public.seo_mark_book_page_change(NEW.book_id,'toc');
            END IF;
        END IF;
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER seo_stamp_chapter_toc_update
AFTER UPDATE OF book_id,title,chapter_no,display_order_key,visibility,access_level,
    price_amount,admin_hold,is_deleted,reader_released_at ON public.chapters
FOR EACH ROW EXECUTE FUNCTION public.seo_stamp_chapter_toc_change();
CREATE TRIGGER seo_stamp_chapter_toc_delete
BEFORE DELETE ON public.chapters
FOR EACH ROW EXECUTE FUNCTION public.seo_stamp_chapter_toc_change();

CREATE FUNCTION public.seo_stamp_publication_toc_change()
RETURNS trigger LANGUAGE plpgsql
SET search_path = pg_catalog, public, pg_temp AS $$
BEGIN
    -- Both statement triggers give their transition table the same name.
    -- Aggregate a batch by book and lock clock rows in ascending ID order.
    INSERT INTO public.seo_book_page_clock(book_id,toc_changed_at)
    SELECT DISTINCT b.id,statement_timestamp()
    FROM seo_changed_publications p
    JOIN public.chapters c ON c.id=p.chapter_id
    JOIN public.books b ON b.id=c.book_id
    WHERE public.seo_toc_visible(c)
    ORDER BY b.id
    ON CONFLICT(book_id) DO UPDATE SET
        toc_changed_at=GREATEST(seo_book_page_clock.toc_changed_at,EXCLUDED.toc_changed_at);
    RETURN NULL;
END;
$$;
-- Pointer changes alone are not new book TOC items.
CREATE TRIGGER seo_stamp_publication_toc_insert
AFTER INSERT ON public.chapter_publications
REFERENCING NEW TABLE AS seo_changed_publications
FOR EACH STATEMENT EXECUTE FUNCTION public.seo_stamp_publication_toc_change();
CREATE TRIGGER seo_stamp_publication_toc_delete
AFTER DELETE ON public.chapter_publications
REFERENCING OLD TABLE AS seo_changed_publications
FOR EACH STATEMENT EXECUTE FUNCTION public.seo_stamp_publication_toc_change();

CREATE FUNCTION public.seo_stamp_book_cover_change()
RETURNS trigger LANGUAGE plpgsql
SET search_path = pg_catalog, public, pg_temp AS $$
BEGIN
    IF TG_OP='INSERT' THEN
        IF NOT NEW.is_withdrawn THEN
            PERFORM public.seo_mark_book_page_change(NEW.book_id,'cover');
        END IF;
    ELSIF TG_OP='DELETE' THEN
        IF NOT OLD.is_withdrawn THEN
            PERFORM public.seo_mark_book_page_change(OLD.book_id,'cover');
        END IF;
    ELSIF (CASE WHEN NOT NEW.is_withdrawn THEN NEW.job_id END)
       IS DISTINCT FROM (CASE WHEN NOT OLD.is_withdrawn THEN OLD.job_id END) THEN
        PERFORM public.seo_mark_book_page_change(NEW.book_id,'cover');
    END IF;
    RETURN NULL;
END;
$$;
CREATE TRIGGER seo_stamp_book_cover_change
AFTER INSERT OR UPDATE OF job_id,is_withdrawn OR DELETE ON public.book_cover_slots
FOR EACH ROW EXECUTE FUNCTION public.seo_stamp_book_cover_change();

-- Include time-driven releases only once due and still actually published.
-- The old unknown history is not substituted with a migration/run timestamp.
CREATE FUNCTION public.seo_book_lastmod(target_book bigint, metadata_changed timestamptz)
RETURNS timestamptz LANGUAGE sql STABLE
SET search_path = pg_catalog, public, pg_temp AS $$
    SELECT CASE WHEN $2 IS NOT NULL OR clock.toc_changed_at IS NOT NULL
                                  OR clock.cover_changed_at IS NOT NULL THEN
        GREATEST($2,clock.toc_changed_at,clock.cover_changed_at,
           (SELECT max(c.reader_released_at)
            FROM public.chapters c
            JOIN public.chapter_publications p ON p.chapter_id=c.id
            JOIN public.chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
            WHERE c.book_id=$1 AND c.reader_released_at IS NOT NULL
              AND public.seo_toc_visible(c)))
        END
    FROM (VALUES (1)) seed(dummy)
    LEFT JOIN public.seo_book_page_clock clock ON clock.book_id=$1
$$;
