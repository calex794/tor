use super::*;

#[test]
fn exact_search_and_legacy_detail_are_distinct() {
    let legacy = Lookup {
        q: Some("42".into()),
        ..Default::default()
    };
    assert_eq!(legacy.target(), Some(42));
    assert_eq!(legacy.tab().unwrap(), "rights");
    let list = Lookup {
        q: Some("42".into()),
        size: Some(20),
        ..Default::default()
    };
    assert_eq!(list.target(), None);
    assert_eq!(list.filters().unwrap().search, Some("42"));
}

#[test]
fn account_links_retain_only_typed_local_return_state() {
    let query = Lookup {
        q: Some("A&b/#".into()),
        cursor_key: Some("name +".into()),
        cursor_id: Some(8),
        direction: Some("next".into()),
        size: Some(50),
        ..Default::default()
    };
    assert_eq!(
        query.path(Some((42, "main"))),
        "/odmen/users?q=A%26b%2F%23&size=50&cursor_key=name%20%2B&cursor_id=8&direction=next&user_id=42&tab=main"
    );
    let invalid = Lookup {
        cursor_id: Some(1),
        ..Default::default()
    };
    assert!(invalid.filters().is_err());
}

#[test]
fn embedded_session_return_cannot_switch_account() {
    let query = Lookup {
        user_id: Some(42),
        tab: Some("sessions".into()),
        size: Some(50),
        ..Default::default()
    };
    assert_eq!(
        query.session_return(42).unwrap().as_deref(),
        Some("/odmen/users?size=50&user_id=42&tab=sessions")
    );
    assert!(query.session_return(43).is_err());
    assert_eq!(Lookup::default().session_return(42).unwrap(), None);
    let invalid = Lookup {
        user_id: Some(42),
        tab: Some("sessions".into()),
        book_before: Some(1),
        ..Default::default()
    };
    assert!(invalid.filters().is_err());
}

#[test]
fn mail_cursors_and_account_paths_are_typed() {
    let query = Lookup {
        user_id: Some(42),
        tab: Some("messages".into()),
        conversation: Some(17),
        mail_before: Some(21),
        message_before: Some(88),
        q: Some("a&b".into()),
        size: Some(50),
        ..Default::default()
    };
    assert!(query.filters().is_ok());
    assert_eq!(
        query.mail_path(42, Some(17), Some(21), Some(88)),
        "/odmen/users?q=a%26b&size=50&user_id=42&tab=messages&conversation=17&mail_before=21&message_before=88"
    );
    let invalid = Lookup {
        message_before: Some(9),
        user_id: Some(42),
        tab: Some("messages".into()),
        ..Default::default()
    };
    assert!(invalid.filters().is_err());
    let wrong_tab = Lookup {
        conversation: Some(17),
        user_id: Some(42),
        tab: Some("rights".into()),
        ..Default::default()
    };
    assert!(wrong_tab.filters().is_err());
}


#[test]
fn finance_and_history_cursors_are_restricted_to_their_own_tabs() {
    let finance = Lookup {
        user_id: Some(42),
        tab: Some("finance".into()),
        purchase_before: Some(7),
        ..Default::default()
    };
    assert_eq!(finance.purchase_cursor().unwrap(), Some(7));
    assert!(finance.filters().is_ok());
    let history = Lookup {
        user_id: Some(42),
        tab: Some("history".into()),
        history_before: Some("123.3.8".into()),
        ..Default::default()
    };
    let cursor = history.history_cursor().unwrap().unwrap();
    assert_eq!((cursor.micros, cursor.kind, cursor.id), (123, 3, 8));
    assert!(history.filters().is_ok());
    for invalid in ["123.4.8", "123.3.0", "123.3.8.extra", "-1.2.3"] {
        let query = Lookup {
            user_id: Some(42),
            tab: Some("history".into()),
            history_before: Some(invalid.into()),
            ..Default::default()
        };
        assert!(query.filters().is_err());
    }
    let wrong = Lookup {
        user_id: Some(42),
        tab: Some("main".into()),
        purchase_before: Some(1),
        ..Default::default()
    };
    assert!(wrong.filters().is_err());
}

#[test]
fn finance_return_rebuilds_local_tab_and_preserves_filters() {
    let raw = "q=A%26b%2F%23&sort=name&size=50&cursor_key=name%20%2B&cursor_id=8&direction=next&user_id=42&tab=finance&purchase_before=7";
    assert_eq!(
        parse_finance_return(raw, Some(42)).unwrap(),
        format!("/odmen/users?{raw}")
    );
    assert!(parse_finance_return(raw, Some(43)).is_err());
    for invalid in [
        "https://evil.invalid",
        "user_id=42&tab=rights",
        "user_id=42&tab=finance&purchase_before=0",
        "user_id=42&tab=finance&user_id=43",
        "user_id=42&tab=finance&return_url=https://evil.invalid",
        "user_id=42&tab=finance#outside",
    ] {
        assert!(parse_finance_return(invalid, None).is_err(), "{invalid}");
    }
}
