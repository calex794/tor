//! A/I: reuse the established actor and positive ID; no second identity stack.
pub use crate::paid_delivery::{Actor, PositiveId as UserId};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountRole {
    Author,
    Moderator,
    Administrator,
}
impl AccountRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Author => "author",
            Self::Moderator => "moderator",
            Self::Administrator => "administrator",
        }
    }
}

/// Produced by the account session port, never deserialized from browser claims.
/// Global roles carry no book membership or reading/purchase entitlement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionActor {
    pub actor: Actor,
    pub author: bool,
    pub moderator: bool,
    pub administrator: bool,
}

/// One-use proof for saving the singleton encrypted S3 profile, not activation.
pub const S3_CONNECTION_STEP_UP_SCOPE: &str = "storage.s3.connection.save.v1";

/// Exact-intent, one-use proof for replacing an encrypted Postbox candidate.
pub const POSTBOX_PROFILE_STEP_UP_SCOPE: &str = "mail.postbox.profile.save.v1";

/// Separate exact-intent password proof for activating the mail launch gate.
pub const MAIL_ACTIVATION_STEP_UP_SCOPE: &str = "mail.launch.activate.v1";

/// Separate proof for reviewing an exact S3 generation, not live activation.
pub const S3_GENERATION_SELECTION_STEP_UP_SCOPE: &str = "storage.s3.generation.select.v1";

/// Separate one-use proof for recording an approved FREE S3 activation.
pub const S3_FREE_ACTIVATION_STEP_UP_SCOPE: &str = "storage.s3.free.activate.v1";
