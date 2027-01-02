//! Adapt private queue metadata to a presentation-only data structure.
use crate::pages::admin_shell::queue_card::QueueCardMetadata;
use tor_accounts::repositories::moderation_card_info::ModerationCardInfo;

impl<'a> From<&'a ModerationCardInfo> for QueueCardMetadata<'a> {
    fn from(info: &'a ModerationCardInfo) -> Self {
        Self {
            actor_id: info.actor_id,
            actor_exists: info.actor_exists,
            actor_label: info.actor_label.as_deref(),
            access_level: info.access_level.as_deref(),
            waiting_seconds: info.waiting_seconds,
        }
    }
}
