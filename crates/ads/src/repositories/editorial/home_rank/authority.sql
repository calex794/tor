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
 ARRAY(SELECT book_id FROM rec_book_preferences
 WHERE user_id=$1 AND hidden AND expires_at>now() ORDER BY book_id LIMIT 4097)
FROM public.home_rank_epoch e WHERE e.singleton
