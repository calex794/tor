-- TEAM-03A / S026-S028: roster visibility and Book placement are independent.
-- Do not infer consent to publish a roster from existing Book credits.
ALTER TABLE translation_teams
    ADD COLUMN owner_is_public boolean NOT NULL DEFAULT false;
ALTER TABLE translation_team_members
    ADD COLUMN is_public boolean NOT NULL DEFAULT false;
-- Preserve existing unnamed recommendation eligibility. This flag is a
-- separate opt-out from Team placement, not a Book visibility/ACL change.
ALTER TABLE translation_team_books
    ADD COLUMN team_hidden boolean NOT NULL DEFAULT false;

CREATE INDEX translation_team_members_public_idx
    ON translation_team_members(team_id, user_id) WHERE is_public;

-- This projection is for public roster and counter only. Books belonging
-- to hidden participants are deliberately NOT filtered by this projection.
-- Keep the existing named-Team publication gate until storefront integration.
CREATE VIEW translation_team_public_members AS
SELECT t.id AS team_id, u.id AS user_id, u.display_name, true AS is_owner
FROM translation_teams t
JOIN users u ON u.id=t.owner_user_id AND u.account_state='active'
WHERE t.public_profile_enabled AND t.owner_is_public
UNION ALL
SELECT t.id, u.id, u.display_name, false
FROM translation_team_members m
JOIN translation_teams t ON t.id=m.team_id AND t.public_profile_enabled
JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
JOIN users u ON u.id=m.user_id AND u.account_state='active'
WHERE m.is_public AND m.user_id<>t.owner_user_id;
