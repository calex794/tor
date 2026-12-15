//! REC semantics on synthetic identity and clock values.
use crate::finance_model::{byte, signed, word};
use tor_recommendations::{
    domain::feedback::{book_id, token_digest, valid_token, rollout_allowed, observation, ImpressionClaim, Observation, Choice},
    services::feedback::{validate_actor, validate_revision},
};
use tor_storage::services::crypto::sha256_bytes;

fn check_token(raw: &str) {
    let expected = raw.len() == 43 && raw.bytes().all(|b| b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_".contains(&b));
    assert_eq!(valid_token(raw), expected);
    assert_eq!(token_digest(raw).ok(), expected.then(|| sha256_bytes(raw.as_bytes())));
}

fn check_book(raw: &str) {
    let expected = if raw.is_empty() || raw.starts_with('0') || raw.len() > 19 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        None
    } else {
        raw.parse::<i128>().ok().and_then(|n| i64::try_from(n).ok()).filter(|n| *n > 0)
    };
    assert_eq!(book_id(raw).ok(), expected);
}

fn check_observation(now: i64, clicked: Option<i64>, flags: u8) {
    let started = flags & 1 != 0;
    let readable = flags & 2 != 0;
    let complete = flags & 4 != 0;
    let elapsed = clicked.map(|c| i128::from(now) - i128::from(c));
    let expected = match (started, readable, complete, elapsed) {
        (true, _, _, _) => Observation::Positive,
        (false, true, true, Some(n)) if n >= 259_200 => Observation::NoVerifiedStart,
        (false, true, true, Some(n)) if n >= 0 => Observation::Pending,
        _ => Observation::Censored,
    };
    assert_eq!(observation(now, clicked, started, readable, complete), expected);
}

pub fn check_recommendation_feedback(data: &[u8]) {
    let raw = String::from_utf8_lossy(data);
    check_token(&raw);
    check_book(&raw);
    let token: String = (0..43).map(|i| char::from(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"[usize::from(byte(data,i)%64)])).collect();
    check_token(&token);
    let n = signed(data, 0);
    for value in [n, 0, 1, i64::MAX, i64::MIN] {
        check_book(&value.to_string());
        assert_eq!(validate_actor(value).is_ok(), value > 0);
        assert_eq!(validate_revision(value).is_ok(), value >= 0 && value < i64::MAX);
    }
    let fraction = u16::from_le_bytes(word(data, 8));
    let ms = u32::from_le_bytes(word(data, 10));
    let visible = byte(data, 14) & 1 != 0;
    for (fraction, ms) in [(fraction,ms),(499,1000),(500,999),(500,1000),(1000,60000),(1001,60001)] {
        let claim = ImpressionClaim { ticket: token.clone(), visible_fraction_per_mille: fraction, continuous_visible_ms: ms, document_visible: visible };
        assert_eq!(claim.validate().is_ok(), fraction <= 1000 && ms <= 60_000);
        assert_eq!(claim.qualified(), visible && fraction >= 500 && ms >= 1000);
    }
    let digest = sha256_bytes(format!("rec13-rollout-v1:{raw}").as_bytes());
    let bucket = (usize::from(digest[0])*256+usize::from(digest[1]))%100;
    for percent in [0_i16,1,5,10,25,50,100,i16::from_le_bytes(word(data, 15))] {
        let expected = [0,1,5,10,25,50,100].contains(&percent) && bucket < percent as usize;
        assert_eq!(rollout_allowed(&raw,percent),expected);
    }
    let flags = byte(data,17);
    check_observation(n,Some(signed(data,18)),flags);
    check_observation(n,None,flags);
    for age in [-1,0,259_199,259_200,259_201] {
        check_observation(age,Some(0),flags);
    }
    assert!(Choice::NotInterested.hidden());
    assert!(!Choice::Clear.hidden());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_feedback_controls() {
        for flags in 0..8 {
            for age in [-1,0,259_199,259_200,i64::MAX] {
                check_observation(age,Some(0),flags);
                check_observation(age,None,flags);
            }
            check_observation(i64::MAX,Some(i64::MIN),flags);
        }
        check_recommendation_feedback(&[0;64]);
        check_recommendation_feedback(&[255;64]);
    }
}
