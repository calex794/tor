//! Fixed support-reply notification. Never accepts private conversation data.
use super::{PostboxTransport, PrepareFailure, PreparedPostboxMessage, ResetOrigin};

const SUBJECT: &str = "NEwBOO — ответ службы поддержки";

fn body(origin: &ResetOrigin) -> String {
    format!(
        "Служба поддержки NEwBOO ответила на ваше обращение.\n\n\
         Чтобы прочитать ответ, откройте страницу поддержки и войдите в свою учётную запись:\n\
         {}/support\n\n\
         Текст обращения и ответа доступен только на сайте.\n",
        origin.as_str()
    )
}

impl PostboxTransport {
    /// Compose only after the common dispatch preparation authorizes the
    /// exact event and current verified mailbox. No arbitrary body, title,
    /// identifiers, authentication proof or external link is accepted here.
    pub fn prepare_support_reply_message(
        &self,
        origin: &ResetOrigin,
        recipient: &str,
        marker: &str,
    ) -> Result<PreparedPostboxMessage, PrepareFailure> {
        self.prepare(recipient, SUBJECT, &body(origin), marker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn support_reply_uses_only_fixed_private_site_entry() {
        let origin = ResetOrigin::new("https://books.example:443").unwrap();
        let rendered = body(&origin);
        assert!(rendered.contains("https://books.example:443/support\n"));
        assert_eq!(rendered.matches("https://").count(), 1);
        assert!(!rendered.contains('?'));
        assert!(!rendered.contains('#'));
        assert!(!rendered.contains("reset-password"));
        assert!(!rendered.contains("confirm-email"));
        assert_eq!(SUBJECT, "NEwBOO — ответ службы поддержки");
    }

    #[test]
    fn support_reply_reuses_common_mime_validation() {
        let transport = PostboxTransport::new("sender@example.invalid").unwrap();
        let origin = ResetOrigin::new("https://books.example").unwrap();
        let marker = format!("<tor-{}@pandaolate.ru>", "a".repeat(64));
        assert!(transport
            .prepare_support_reply_message(&origin, "reader@example.invalid", &marker)
            .is_ok());
        assert!(matches!(
            transport.prepare_support_reply_message(&origin, "invalid", &marker),
            Err(PrepareFailure::InvalidRecipient)
        ));
        assert!(matches!(
            transport.prepare_support_reply_message(&origin, "reader@example.invalid", "invalid"),
            Err(PrepareFailure::InvalidMarker)
        ));
    }
}
