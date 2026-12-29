use super::*;

fn ip(n: u8) -> Option<IpAddr> {
    Some([192, 0, 2, n].into())
}

#[test]
fn shared_ip_is_never_an_identity_and_network_changes_keep_the_session() {
    let gate = Admission::default();
    let digest = [1; 32];
    gate.verified(digest, Some(41), ip(1));
    let rank = |key, ip| gate.enter(Work::Read, Some(&key), ip).0;
    assert_eq!(rank([2; 32], ip(1)), Reputation::Unknown);
    assert_eq!(rank(digest, ip(1)), Reputation::Familiar);
    assert_eq!(rank(digest, ip(2)), Reputation::ChangedNetwork);
    assert_eq!(rank(digest, None), Reputation::Confirmed);
    gate.verified(digest, None, ip(1));
    assert_eq!(rank(digest, ip(1)), Reputation::Unknown);
}

#[test]
fn expiry_is_not_extended_by_requests_and_rotation_has_a_hard_bound() {
    let mut state = State::default();
    let start = Instant::now();
    for index in 0..=MAX_SESSIONS {
        let mut key = [0; 32];
        key[..8].copy_from_slice(&(index as u64).to_be_bytes());
        state.remember(key, 1, None, start);
    }
    assert_eq!(state.sessions.len(), MAX_SESSIONS);
    assert_eq!(state.expiry.len(), MAX_SESSIONS);
    assert!(!state.sessions.contains_key(&[0; 32]));
    let key = state.expiry.last().unwrap().1;
    assert_eq!(state.lookup(Some(&key), None, start).1, Some(1));
    assert_eq!(state.lookup(Some(&key), None, start + TTL).1, None);
}

#[test]
fn ordinary_saturation_preserves_browsing_then_reading_and_drops_release_slots() {
    let gate = Admission::default();
    let mut held = Vec::new();
    for _ in 0..ORDINARY {
        held.push(gate.enter(Work::Read, None, ip(1)).1.unwrap());
    }
    let guest = gate.enter(Work::Browse, None, ip(2));
    assert_eq!(guest.1.err(), Some(Refusal::Capacity));
    for n in 1..=4 {
        gate.verified([n; 32], Some(i64::from(n)), ip(1));
    }
    for n in [1, 2] {
        held.push(gate.enter(Work::Browse, Some(&[n; 32]), ip(1)).1.unwrap());
    }
    let browse = gate.enter(Work::Browse, Some(&[3; 32]), None);
    assert_eq!(browse.1.err(), Some(Refusal::Capacity));
    for n in [1, 2] {
        held.push(gate.enter(Work::Read, Some(&[n; 32]), ip(2)).1.unwrap());
    }
    let reader = gate.enter(Work::Read, Some(&[4; 32]), None);
    assert_eq!(reader.1.err(), Some(Refusal::Capacity));
    drop(held);
    assert_eq!(gate.state().active, 0);
    assert!(gate.state().accounts.is_empty());
}

#[test]
fn one_account_cannot_multiply_slots_by_changing_sessions() {
    let gate = Admission::default();
    let mut held = Vec::new();
    for n in 1..=5 {
        gate.verified([n; 32], Some(78), ip(n));
    }
    for n in 1..=4 {
        held.push(gate.enter(Work::Read, Some(&[n; 32]), ip(n)).1.unwrap());
    }
    let fifth = gate.enter(Work::Read, Some(&[5; 32]), ip(5));
    assert_eq!(fifth.1.err(), Some(Refusal::Account));
    gate.forget_account(78);
    assert!(gate.state().sessions.is_empty());
    assert!(gate.state().expiry.is_empty());
    drop(held);
    assert!(gate.state().accounts.is_empty());
}
