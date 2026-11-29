//! Fixed registration-confirmation MIME template; no network or queue.
use super::{
    password_reset::valid_proof, PostboxTransport, PrepareFailure, PreparedPostboxMessage,
    ResetOrigin,
};
use zeroize::Zeroizing;

fn body(origin: &ResetOrigin, token: &str) -> Option<Zeroizing<String>> {
    if !valid_proof(token) {
        return None;
    }
    Some(Zeroizing::new(format!(
        "Подтвердите адрес электронной почты для своей учётной записи NEwBOO.\n\n\
         Откройте ссылку для подтверждения адреса (ссылка и код действуют 30 минут):\n\
         {}/confirm-email#{token}\n\n\
         Если ссылка не открывается, введите код на странице подтверждения:\n\
         {token}\n\n\
         Если вы не регистрировались на NEwBOO, проигнорируйте это письмо.\n",
        origin.as_str()
    )))
}

impl PostboxTransport {
    /// The caller must commit the exact proof and correlation under the
    /// common dispatcher grant before composing this message.
    /// No account lookup, reservation, persistence or SMTP submission.
    pub fn prepare_registration_message(
        &self,
        origin: &ResetOrigin,
        recipient: &str,
        token: &str,
        marker: &str,
    ) -> Result<PreparedPostboxMessage, PrepareFailure> {
        let body = body(origin, token).ok_or(PrepareFailure::InvalidRegistrationProof)?;
        self.prepare(
            recipient,
            "NEwBOO — подтверждение электронной почты",
            body.as_str(),
            marker,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_uses_fixed_https_fragment_and_never_a_reset_link() {
        let origin = ResetOrigin::new("https://books.example").unwrap();
        let token = "A".repeat(43);
        let rendered = body(&origin, &token).unwrap();
        assert!(rendered.contains(&format!("https://books.example/confirm-email#{token}")));
        assert!(!rendered.contains('?'));
        assert!(!rendered.contains("reset-password"));
        assert_eq!(rendered.matches(&token).count(), 2);
        assert!(rendered.contains("30 минут"));
        for invalid in ["short", &format!("{}\n", "A".repeat(42)), &"A".repeat(44)] {
            assert!(body(&origin, invalid).is_none());
        }
    }

    #[test]
    fn registration_reuses_common_mime_validation() {
        let transport = PostboxTransport::new("sender@example.invalid").unwrap();
        let origin = ResetOrigin::new("https://books.example").unwrap();
        let token = "A".repeat(43);
        let marker = format!("<tor-{}@pandaolate.ru>", "a".repeat(64));
        assert!(transport
            .prepare_registration_message(&origin, "reader@example.invalid", &token, &marker)
            .is_ok());
        assert!(matches!(
            transport.prepare_registration_message(
                &origin,
                "reader@example.invalid",
                "short",
                &marker,
            ),
            Err(PrepareFailure::InvalidRegistrationProof)
        ));
        assert!(matches!(
            transport.prepare_registration_message(&origin, "invalid", &token, &marker),
            Err(PrepareFailure::InvalidRecipient)
        ));
        assert!(matches!(
            transport.prepare_registration_message(
                &origin,
                "reader@example.invalid",
                &token,
                "invalid",
            ),
            Err(PrepareFailure::InvalidMarker)
        ));
    }
}
