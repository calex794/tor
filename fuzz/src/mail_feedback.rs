//! Authenticated synthetic provider bytes; never send mail or contact a provider.
use tor_mail::domain::postbox::{PostboxEvent,relay::{RelayVerifier,RelayError}};
use tor_storage::services::crypto::sha256_bytes;
use serde_json::json;

fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b|format!("{b:02x}")).collect() }

// Independent HMAC composition using the standard SHA-256 primitive.
fn sign(body: &[u8], timestamp: &str) -> String {
    let mut inner = [0x36;64].to_vec();
    let mut outer = [0x5c;64].to_vec();
    for i in 0..32 { inner[i]^=0xa5; outer[i]^=0xa5; }
    inner.extend_from_slice(b"tor/postbox/relay/v1\n");
    inner.extend_from_slice(timestamp.as_bytes());
    inner.push(b'\n');
    inner.extend_from_slice(body);
    outer.extend_from_slice(&sha256_bytes(&inner));
    hex(&sha256_bytes(&outer))
}
fn verifier() -> RelayVerifier {
    RelayVerifier::from_hex(&"a5".repeat(32),"identity-fixture").unwrap()
}
fn category(result: Result<Option<PostboxEvent>,RelayError>) -> Result<bool,RelayError> {
    result.map(|event|event.is_some())
}
fn authenticated(body: &[u8], clock: u64, sent: u64) {
    let v=verifier();
    let timestamp=sent.to_string();
    let signature=sign(body,&timestamp);
    let actual=v.authenticate(&timestamp,&signature,body,clock);
    if body.len()>65_536 {
        assert_eq!(category(actual),Err(RelayError::InvalidPayload));return;
    }
    let expected=if i128::from(clock).abs_diff(i128::from(sent))>300 {Err(RelayError::Unauthorized)}
        else {match PostboxEvent::parse(body) {
            Err(_)=>Err(RelayError::InvalidPayload),
            Ok(None)=>Ok(false),
            Ok(Some(event)) if event.identity_id()=="identity-fixture"=>Ok(true),
            Ok(Some(_))=>Err(RelayError::ForeignIdentity),
        }};
    assert_eq!(category(actual),expected);
    let mut bad=signature.into_bytes();bad[0]=if bad[0]==b'0'{b'1'}else{b'0'};
    assert_eq!(category(v.authenticate(&timestamp,std::str::from_utf8(&bad).unwrap(),body,clock)),Err(RelayError::Unauthorized));
}
fn structured(mode:u8, payload:&str) {
    let mut event=json!({"eventType":"Complaint","eventId":"event-1",
        "mail":{"identityId":"identity-fixture","messageId":"message-1"},
        "complaint":{"complaintFeedbackType":"abuse","complainedRecipients":[{"emailAddress":"reader@example.invalid"}]},
        "synthetic":payload});
    let expected=match mode%6 {
        0=>Ok(true),
        1=>{event["mail"]["identityId"]=json!("foreign");Err(RelayError::ForeignIdentity)},
        2=>{event["complaint"]["complaintFeedbackType"]=json!("other");Ok(false)},
        3=>{event["complaint"]["complainedRecipients"]=json!([]);Err(RelayError::InvalidPayload)},
        4=>{event["eventType"]=json!("Delivery");Ok(false)},
        _=>{event["complaint"]["complainedRecipients"][0]["emailAddress"]=json!("bad\naddress");Err(RelayError::InvalidPayload)},
    };
    let body=serde_json::to_vec(&event).unwrap();
    let sent="1700000000";let signature=sign(&body,sent);let v=verifier();
    assert_eq!(category(v.authenticate(sent,&signature,&body,1_700_000_300)),expected);
    assert_eq!(category(v.authenticate(sent,&signature,&body,1_700_000_301)),Err(RelayError::Unauthorized));
    assert_eq!(category(v.authenticate("01700000000",&signature,&body,1_700_000_000)),Err(RelayError::Unauthorized));
}
pub fn check_mail_feedback(data:&[u8]) {
    let mode=data.first().copied().unwrap_or_default();
    if let Some(spec)=data.strip_prefix(b"FZM:") {
        let size=65_535+usize::from(spec.first().copied().unwrap_or_default()%3);
        let mut body=br#"{"eventType":"Delivery"}"#.to_vec();
        body.resize(size,b' ');
        let actual=verifier().authenticate("1",&sign(&body,"1"),&body,1);
        assert_eq!(category(actual),if size<=65_536 {Ok(false)}else{Err(RelayError::InvalidPayload)});
        return;
    }
    let clock=1_700_000_000+u64::from(mode);
    authenticated(data,clock,1_700_000_000);
    let payload=String::from_utf8_lossy(&data[..data.len().min(128)]);
    structured(mode,&payload);
    assert!(RelayVerifier::from_hex(&"00".repeat(32),"identity-fixture").is_none());
    assert!(RelayVerifier::from_hex(&"a5".repeat(32),"foreign\n").is_none());
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_mail_controls() {
        assert_eq!(sign(br#"{"eventType":"Delivery"}"#,"1700000000"),
            "6c2eb55dcb191904155f2beac2f4629402dc8d7115fad6598a229d1d8076751f");
        for mode in 0..6 {structured(mode,"fixture");}
        for delta in 0..3 {check_mail_feedback(&[b'F',b'Z',b'M',b':',delta]);}
        authenticated(b"invalid",u64::MAX,0);
    }
}
