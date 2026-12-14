-- The runner verifies the exact disposable DSN, role and PR head.
DO $guard$
BEGIN
 IF current_database()<>'tor_ci' OR current_user<>'tor_app' THEN
   RAISE EXCEPTION 'wrong topic fixture database or role';
 END IF;
END
$guard$;
-- Rare: 0.01%; medium: 1%; ten: 10%; dense: 80%.
-- Overlap between dimensions and mixed access/owner/Hide/hold policies.
UPDATE books SET
 tags=array_remove(ARRAY[
   CASE WHEN id%10000=0 THEN 'diag-rare' END,
   CASE WHEN id%100=0 THEN 'diag-medium' END,
   CASE WHEN id%10=0 THEN 'diag-ten' END,
   CASE WHEN id%5<>0 THEN 'diag-dense' END,
   CASE WHEN id%13=0 THEN 'diag-banned' END,
   CASE WHEN id%7=0 THEN 'diag-overlap' END
 ],NULL),
 genres=CASE WHEN id%3=0 THEN ARRAY['diag-genre'] ELSE ARRAY[]::text[] END,
 fandoms=CASE WHEN id%11=0 THEN ARRAY['diag-fandom'] ELSE ARRAY[]::text[] END,
 access_level=CASE WHEN id%31=0 THEN 'pro_adult' WHEN id%29=0 THEN 'adult' ELSE access_level END,
 owner_user_id=CASE WHEN id%23=0 THEN
    (SELECT id FROM users WHERE email_normalized='home-load-admin@example.invalid')
    ELSE owner_user_id END
WHERE id BETWEEN :lo AND :hi;
