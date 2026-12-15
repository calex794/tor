-- One request-local snapshot of live session, tier and exact bounded exclusions.
-- Topic/owner exclusions are deliberately not approximated by a partial ID set.
SELECT e.revision,
 floor(extract(epoch FROM now())*1000000)::bigint,
 $1::bigint IS NULL OR EXISTS(
   SELECT 1 FROM users u JOIN sessions s ON s.user_id=u.id
   WHERE u.id=$1 AND u.account_state='active' AND s.token_hash=$2
     AND s.revoked_at IS NULL AND s.expires_at>now()),
 CASE WHEN EXISTS(
   SELECT 1 FROM users u JOIN user_level_grants g ON g.user_id=u.id
   WHERE u.id=$1 AND u.account_state='active' AND g.level='pro_adult' AND g.is_active)
   THEN 2 WHEN EXISTS(
   SELECT 1 FROM users u WHERE u.id=$1 AND u.account_state='active' AND u.adult_enabled)
   THEN 1 ELSE 0 END,
 floor(extract(epoch FROM now())/300)::bigint,
 ARRAY(
   SELECT book_id FROM (
     SELECT book_id FROM rec_book_preferences
      WHERE user_id=$1 AND hidden AND expires_at>now()
     UNION
     SELECT book_id FROM reader_book_positions WHERE user_id=$1
     UNION
     SELECT book_id FROM reader_chapter_starts WHERE user_id=$1
     UNION
     SELECT book_id FROM reader_chapter_completions WHERE user_id=$1
   ) excluded ORDER BY book_id LIMIT 4097
 ),
 EXISTS(SELECT 1 FROM rec_topic_preferences p WHERE p.user_id=$1 AND (
    cardinality(p.excluded_genres)>0 OR cardinality(p.excluded_tags)>0
    OR cardinality(p.excluded_fandoms)>0 OR cardinality(p.excluded_owner_ids)>0
 ))
FROM public.home_rank_epoch e WHERE e.singleton
