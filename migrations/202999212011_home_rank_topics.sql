-- Publish labels and numeric state under one epoch. The row lock acquired by
-- home_rank_append is held until commit, including the writes of preimages.
LOCK TABLE public.books, public.book_recommendation_audiences,
    public.editorial_campaigns IN SHARE ROW EXCLUSIVE MODE;

ALTER TABLE public.home_rank_delta
    ADD COLUMN old_genres text[],
    ADD COLUMN old_tags text[],
    ADD COLUMN old_fandoms text[],
    ADD CONSTRAINT home_rank_preimage_complete CHECK (
        num_nonnulls(old_genres,old_tags,old_fandoms) IN (0,3)
    );

-- Older writers never tracked taxonomy changes. A full capture is mandatory
-- across this boundary. The reader also references the marker on cold start.
SELECT public.home_rank_append(ARRAY[0::bigint]);
ALTER TABLE public.home_rank_retention ADD COLUMN topics_since bigint;
UPDATE public.home_rank_retention
SET topics_since=(SELECT revision FROM public.home_rank_epoch WHERE singleton);
ALTER TABLE public.home_rank_retention ALTER COLUMN topics_since SET NOT NULL;

CREATE OR REPLACE FUNCTION public.home_rank_bump()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
DECLARE
    keys bigint[];
BEGIN
    IF TG_OP='TRUNCATE' THEN
        keys:=ARRAY[0::bigint];
    ELSIF TG_TABLE_NAME='books' THEN
        keys:=ARRAY(SELECT DISTINCT id FROM rank_rows ORDER BY id LIMIT 1025);
    ELSE
        keys:=ARRAY(SELECT DISTINCT book_id FROM rank_rows ORDER BY book_id LIMIT 1025);
    END IF;
    PERFORM public.home_rank_append(keys);
    IF TG_TABLE_NAME='books' AND TG_OP='DELETE' AND cardinality(keys) BETWEEN 1 AND 1024 THEN
        UPDATE public.home_rank_delta d
           SET old_genres=coalesce(o.genres,'{}'),old_tags=coalesce(o.tags,'{}'),
               old_fandoms=coalesce(o.fandoms,'{}')
          FROM rank_rows o
         WHERE d.revision=(SELECT revision FROM public.home_rank_epoch WHERE singleton)
           AND d.book_id=o.id;
    END IF;
    RETURN NULL;
END $$;

CREATE OR REPLACE FUNCTION public.home_rank_books_changed()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
DECLARE
    keys bigint[];
BEGIN
    keys:=ARRAY(
        SELECT coalesce(o.id,n.id)
        FROM old_rank_rows o FULL JOIN new_rank_rows n USING (id)
        WHERE ROW(o.id,o.created_at,o.visibility,o.visibility_status,o.lifecycle_status,
                  o.admin_hold,o.is_deleted,o.access_level,o.genres,o.tags,o.fandoms)
              IS DISTINCT FROM
              ROW(n.id,n.created_at,n.visibility,n.visibility_status,n.lifecycle_status,
                  n.admin_hold,n.is_deleted,n.access_level,n.genres,n.tags,n.fandoms)
        ORDER BY 1 LIMIT 1025
    );
    PERFORM public.home_rank_append(keys);
    IF cardinality(keys) BETWEEN 1 AND 1024 THEN
        UPDATE public.home_rank_delta d
           SET old_genres=coalesce(o.genres,'{}'),old_tags=coalesce(o.tags,'{}'),
               old_fandoms=coalesce(o.fandoms,'{}')
          FROM old_rank_rows o
         WHERE d.revision=(SELECT revision FROM public.home_rank_epoch WHERE singleton)
           AND d.book_id=o.id;
    END IF;
    RETURN NULL;
END $$;
