//! A-04: owner-scoped Team commands; membership never grants Book access.
#![forbid(unsafe_code)]
pub use crate::repositories::translation_team_books::ManagedTeamMember;
pub use crate::repositories::translation_team_books::{
    OwnedBookTeamOptions, OwnedTeamBatchPreview, TeamAssignmentChange, TeamBookChoice, TeamBookEdit,
};
pub use crate::repositories::translation_team_invites::{TeamApplication, TeamRecruitment};
pub use crate::repositories::translation_teams::{TeamError, TranslationTeam};
use crate::repositories::{
    translation_team_books::PgTeamBooks,
    translation_team_invites::PgTeamInvites,
    translation_teams::{validate_team, PgTranslationTeams},
};

#[derive(Clone)]
pub struct TeamService {
    repository: PgTranslationTeams,
}

impl TeamService {
    pub fn new(repository: PgTranslationTeams) -> Self {
        Self { repository }
    }

    /// The HTTP boundary supplies the verified session owner exactly once.
    pub fn for_owner(&self, actor: i64) -> Result<OwnedTeamService<'_>, TeamError> {
        check_actor(actor)?;
        Ok(OwnedTeamService {
            repository: &self.repository,
            actor,
        })
    }
}

fn check_actor(actor: i64) -> Result<(), TeamError> {
    if actor <= 0 {
        Err(TeamError::Missing)
    } else {
        Ok(())
    }
}

pub struct OwnedTeamService<'a> {
    repository: &'a PgTranslationTeams,
    actor: i64,
}

impl OwnedTeamService<'_> {
    pub async fn list(&self) -> Result<Vec<TranslationTeam>, TeamError> {
        self.repository.list_owned(self.actor).await
    }

    pub async fn create(
        &self,
        name: &str,
        description: &str,
    ) -> Result<TranslationTeam, TeamError> {
        // Service handles input rules; the PG adapter independently rechecks
        // the active owner in the same transaction as INSERT.
        let (name, description) = validate_team(name, description)?;
        self.repository
            .create(self.actor, &name, &description)
            .await
    }

    pub async fn get(&self, id: i64) -> Result<TranslationTeam, TeamError> {
        self.repository.owned(self.actor, id).await
    }
}

/// Team admissions never grant Book permissions.
pub struct TeamApplicationService {
    repository: PgTeamInvites,
}

impl TeamApplicationService {
    pub fn new(repository: PgTeamInvites) -> Self {
        Self { repository }
    }

    pub async fn recruitment(
        &self,
        identity: Option<(i64, &[u8; 32])>,
        team: i64,
    ) -> Result<TeamRecruitment, TeamError> {
        self.repository.recruitment(identity, team).await
    }

    pub async fn incoming(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        before: Option<i64>,
    ) -> Result<Vec<TeamApplication>, TeamError> {
        self.repository
            .incoming_applications(actor, digest, team, before)
            .await
    }

    pub async fn outgoing(
        &self,
        actor: i64,
        digest: &[u8; 32],
        before: Option<i64>,
    ) -> Result<Vec<TeamApplication>, TeamError> {
        self.repository
            .outgoing_applications(actor, digest, before)
            .await
    }

    pub async fn apply(&self, actor: i64, digest: &[u8; 32], team: i64) -> Result<i64, TeamError> {
        self.repository.apply(actor, digest, team).await
    }

    pub async fn set_enabled(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        enabled: bool,
    ) -> Result<(), TeamError> {
        self.repository
            .set_applications_enabled(actor, digest, team, enabled)
            .await
    }

    pub async fn decide(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        id: i64,
        accept: bool,
    ) -> Result<(), TeamError> {
        self.repository
            .decide_application(actor, digest, team, id, accept)
            .await
    }

    pub async fn withdraw(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        id: i64,
    ) -> Result<(), TeamError> {
        self.repository
            .withdraw_application(actor, digest, team, id)
            .await
    }
}

/// Team membership commands are independent of Book ownership.
pub struct TeamMembershipService {
    repository: PgTeamBooks,
}

impl TeamMembershipService {
    pub fn new(repository: PgTeamBooks) -> Self {
        Self { repository }
    }

    pub async fn managed_roster(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        after: i64,
        limit: i64,
    ) -> Result<Vec<ManagedTeamMember>, TeamError> {
        check_actor(actor)?;
        self.repository
            .managed_roster(actor, digest, team, after, limit)
            .await
    }

    pub async fn leave_team(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
    ) -> Result<(), TeamError> {
        check_actor(actor)?;
        self.repository.leave_team(actor, digest, team).await
    }
}

/// Shared Book-owner Team assignment use case for settings and bulk selection.
#[derive(Clone)]
pub struct TeamAssignmentService {
    repository: PgTeamBooks,
}

impl TeamAssignmentService {
    pub fn new(repository: PgTeamBooks) -> Self {
        Self { repository }
    }

    pub async fn owned_picker(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
        team: i64,
        search: &str,
        before: Option<i64>,
        limit: i64,
    ) -> Result<Vec<TeamBookChoice>, TeamError> {
        check_actor(actor)?;
        self.repository
            .owned_picker(actor, session_digest, team, search, before, limit)
            .await
    }

    pub async fn owned_team_options(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
        book: i64,
    ) -> Result<OwnedBookTeamOptions, TeamError> {
        check_actor(actor)?;
        self.repository
            .owned_team_options(actor, session_digest, book)
            .await
    }

    pub async fn preview_owned_team_batch(
        &self,
        actor: i64,
        digest: &[u8; 32],
        ids: &[i64],
    ) -> Result<OwnedTeamBatchPreview, TeamError> {
        check_actor(actor)?;
        self.repository
            .preview_owned_team_batch(actor, digest, ids)
            .await
    }

    pub async fn save_owned_picker(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
        team: i64,
        edits: &[TeamBookEdit],
    ) -> Result<(), TeamError> {
        check_actor(actor)?;
        self.repository
            .save_owned_picker(actor, session_digest, team, edits)
            .await
    }

    pub async fn assign_owned(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
        book_id: i64,
        change: TeamAssignmentChange,
    ) -> Result<(), TeamError> {
        check_actor(actor)?;
        if book_id <= 0 {
            return Err(TeamError::Invalid);
        }
        change.validate()?;
        self.repository
            .assign_owned(actor, session_digest, book_id, change)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a04_rejects_invalid_owner_without_database() {
        assert_eq!(check_actor(0), Err(TeamError::Missing));
        assert_eq!(check_actor(-1), Err(TeamError::Missing));
        assert_eq!(check_actor(7), Ok(()));
    }

    #[test]
    fn a04_service_reuses_team_validation_before_create() {
        assert_eq!(validate_team(" \n", ""), Err(TeamError::Invalid));
        assert_eq!(
            validate_team(" Team ", " Description "),
            Ok(("Team".to_owned(), "Description".to_owned()))
        );
    }
}
