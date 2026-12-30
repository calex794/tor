-- TEAM-03B / S028: canonical eligibility for named public Team projects.
-- This is NOT a chapter entitlement and does not replace viewer age checks.
-- Existing explicit Team publication and Book-owner consent stay in force.
-- Roster visibility is intentionally independent of project placement.
CREATE VIEW translation_team_public_books AS
SELECT t.id AS team_id, b.id AS book_id, b.title,
       b.owner_user_id, b.access_level
FROM translation_team_books tb
JOIN translation_teams t ON t.id=tb.team_id AND t.public_profile_enabled
JOIN users team_owner ON team_owner.id=t.owner_user_id
    AND team_owner.account_state='active'
JOIN books b ON b.id=tb.book_id
JOIN users book_owner ON book_owner.id=b.owner_user_id
    AND book_owner.account_state='active'
WHERE tb.is_active AND NOT tb.team_hidden
    AND tb.public_credit_owner_user_id=b.owner_user_id
    AND (t.owner_user_id=b.owner_user_id OR EXISTS (
        SELECT 1 FROM translation_team_members m
        WHERE m.team_id=t.id AND m.user_id=b.owner_user_id))
    AND EXISTS (
        SELECT 1 FROM book_members bm
        WHERE bm.book_id=b.id AND bm.user_id=b.owner_user_id
            AND bm.role='owner' AND bm.is_active)
    AND b.visibility='public' AND b.visibility_status='active'
    AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
    AND NOT b.admin_hold AND NOT b.is_deleted;
