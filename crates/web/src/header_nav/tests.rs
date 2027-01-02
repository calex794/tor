use super::*;

#[test]
fn marker_replacement_matches_string_replace() {
    let marker = "<!--HEADER_MOBILE_AUTH-->";
    for source in [
        "plain text".to_owned(),
        format!("before{marker}after"),
        format!("{marker}{marker}"),
        format!("{marker}文字{marker}"),
    ] {
        for replacement in ["", "новый текст", marker] {
            let expected = source.replace(marker, replacement);
            let mut actual = source.clone();
            replace_marker(&mut actual, marker, replacement);
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn verified_header_is_neutral_and_limited_to_the_success_page() {
    let template = include_str!("../../templates/layout.html");
    let guest = render(template.to_owned());
    assert!(guest.contains(r#"href="/login">Войти</a>"#));
    let receipt = with_verified_header(|| render(template.to_owned()));
    assert!(receipt.contains(r#"href="/me">Кабинет</a>"#));
    assert!(!receipt.contains("csrf_token"));
    for forbidden in ["/login", "/logout", "/me/books/new", "/odmen"] {
        assert!(!receipt.contains(forbidden), "{forbidden}");
    }
    let current = Visitor {
        authenticated: true,
        display_name: Some("Читатель".to_owned()),
        ..Visitor::default()
    };
    VISITOR.sync_scope(current, || {
        let before = render(template.to_owned());
        assert!(before.contains("Читатель"));
        assert_eq!(with_verified_header(|| render(template.to_owned())), before);
    });
    assert_eq!(render(template.to_owned()), guest);
}

#[test]
fn navigation_is_scoped_to_html_gets() {
    assert!(html_route(&Method::GET, "/me/books/2"));
    assert!(html_route(&Method::GET, "/catalog"));
    assert!(!html_route(&Method::POST, "/me/books"));
    assert!(!html_route(&Method::GET, "/api/v1/books"));
    assert!(!html_route(&Method::GET, "/assets/site.css"));
}

#[test]
fn admin_reports_remain_cookie_free_without_a_preexisting_csrf_token() {
    assert!(may_issue_header_csrf("/me/books/new"));
    assert!(!may_issue_header_csrf("/odmen"));
    assert!(!may_issue_header_csrf("/odmen/audience/reading"));
    assert!(!may_issue_header_csrf("/odmen/mail/book-rooms"));
    let html = render_for(
        include_str!("../../templates/layout.html").to_owned(),
        &Visitor {
            authenticated: true,
            can_create_books: true,
            can_manage_layers: false,
            account_sections: AccountSections::default(),
            administrator: false,
            display_name: None,
            search_scope: None,
            search_enabled: false,
            csrf: None,
            auth_dialog: false,
        },
    );
    assert!(html.contains("href=\"/me/books\">Мои книги</a>"));
    assert!(!html.contains("action=\"/logout\""));
    assert!(!html.contains("href=\"/login\">Войти</a>"));
}

#[test]
fn csrf_renewal_uses_exactly_one_token_in_header_and_form() {
    let policy = CookiePolicy {
        secure: false,
        origin: "https://tor.example".to_owned(),
    };
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_static("tor-dev-session=abc; tor-dev-csrf=invalid"),
    );
    assert!(!policy.valid_csrf(&headers, "invalid"));
    let (token, issued) = policy.csrf_for_page(&headers);
    assert_eq!(issued.len(), 1);
    install_page_csrf(&mut headers, policy.csrf_name(), &token).unwrap();
    let (downstream, extra) = policy.csrf_for_page(&headers);
    assert_eq!(downstream, token);
    assert!(extra.is_empty());
    assert!(policy.valid_csrf(&headers, &token));
}

#[test]
fn dialog_is_guest_public_only() {
    for path in ["/", "/catalog", "/books/1", "/reader/101"] {
        assert!(auth_dialog_route(path), "{path}");
    }
    for path in ["/login", "/register", "/me", "/odmen", "/read/101"] {
        assert!(!auth_dialog_route(path), "{path}");
    }
    let template = include_str!("../../templates/layout.html");
    let guest = render_for(
        template.to_owned(),
        &Visitor {
            auth_dialog: true,
            ..Visitor::default()
        },
    );
    assert_eq!(guest.matches("id=\"tor-auth-dialog\"").count(), 1);
    assert!(guest.contains("/assets/auth-dialog.js"));
    assert!(guest.contains(&format!("integrity=\"{}\"", dialog_integrity())));
    assert!(!guest.contains("<!--AUTH_DIALOG_INTEGRITY-->"));
    let signed_in = render_for(
        template.to_owned(),
        &Visitor {
            authenticated: true,
            can_create_books: true,
            auth_dialog: true,
            ..Visitor::default()
        },
    );
    assert!(!signed_in.contains("id=\"tor-auth-dialog\""));
    assert!(!signed_in.contains("/assets/auth-dialog.js"));
}

#[test]
fn strict_guest_policy_allows_only_the_integrity_pinned_dialog() {
    let mut reply = crate::auth_cookies::private_response("guest", &[]);
    let before = reply.headers()["content-security-policy"].clone();
    allow_pinned_dialog(&mut reply);
    let policy = reply.headers()["content-security-policy"].to_str().unwrap();
    let expected = before.to_str().unwrap().replacen(
        "script-src 'none';",
        &format!("script-src '{}'; connect-src 'self';", dialog_integrity()),
        1,
    );
    assert_eq!(policy, expected);
    assert!(!policy.contains("script-src 'self'"));
    assert!(!policy.contains("unsafe-inline"));
    assert!(!policy.contains("unsafe-eval"));
    assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
    let pinned = reply.headers()["content-security-policy"].clone();
    allow_pinned_dialog(&mut reply);
    assert_eq!(reply.headers()["content-security-policy"], pinned);
    let mut free = crate::auth_cookies::private_response("free", &[]);
    let existing = HeaderValue::from_static("script-src 'self'; connect-src 'self';");
    free.headers_mut()
        .insert("content-security-policy", existing.clone());
    allow_pinned_dialog(&mut free);
    assert_eq!(free.headers()["content-security-policy"], existing);
}

#[test]
fn search_enables_only_exact_pinned_asset_without_relaxing_other_sources() {
    let mut reply = crate::auth_cookies::private_response("guest", &[]);
    allow_pinned_dialog(&mut reply);
    allow_pinned_search(&mut reply);
    let policy = reply.headers()["content-security-policy"].to_str().unwrap();
    assert!(policy.contains(&format!(
        "'{}' '{}'",
        dialog_integrity(),
        search_integrity()
    )));
    assert!(!policy.contains("script-src 'self'"));
    assert!(!policy.contains("unsafe-inline"));
    assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
    let visitor = Visitor {
        search_enabled: true,
        search_scope: Some("example-scope".to_owned()),
        ..Visitor::default()
    };
    let html = render_for(
        include_str!("../../templates/layout.html").to_owned(),
        &visitor,
    );
    assert!(html.contains(&format!("integrity=\"{}\"", search_integrity())));
    assert!(html.contains("data-search-scope=\"example-scope\""));
}

#[test]
fn header_name_is_escaped_and_not_taken_from_guest_context() {
    let template = include_str!("../../templates/layout.html");
    let name = "<script>alert(1)</script>";
    let visitor = Visitor {
        authenticated: true,
        can_create_books: true,
        display_name: Some(name.to_owned()),
        ..Visitor::default()
    };
    let html = render_for(template.to_owned(), &visitor);
    assert!(html.contains("site-header__profile-name"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(!html.contains(name));
    let guest = render_for(
        template.to_owned(),
        &Visitor {
            display_name: Some(name.to_owned()),
            ..Visitor::default()
        },
    );
    assert!(!guest.contains("alert(1)"));
    assert!(guest.contains("action=\"/catalog\""));
}

#[test]
fn guest_and_verified_headers_are_mutually_exclusive() {
    let template = include_str!("../../templates/layout.html");
    let guest = render_for(template.to_owned(), &Visitor::default());
    assert!(guest.contains("href=\"/login\">Войти</a>"));
    assert!(!guest.contains("href=\"/register\">Регистрация</a>"));
    assert!(!guest.contains("action=\"/logout\""));
    let guest_header = guest.split("</header>").next().unwrap();
    assert!(!guest_header.contains("href=\"/me/books/new\""));
    assert!(!guest_header.contains("href=\"/me/library\""));
    assert!(!guest_header.contains("href=\"/me\""));
    assert!(!guest_header.contains("href=\"/me/books\""));
    assert_eq!(guest_header.matches("href=\"/catalog\"").count(), 2);
    let signed_in = render_for(
        template.to_owned(),
        &Visitor {
            authenticated: true,
            can_create_books: true,
            can_manage_layers: false,
            account_sections: AccountSections::default(),
            administrator: false,
            display_name: None,
            search_scope: None,
            search_enabled: false,
            csrf: Some("csrf-token".to_owned()),
            auth_dialog: false,
        },
    );
    assert!(!signed_in.contains("href=\"/login\">Войти</a>"));
    assert!(!signed_in.contains("href=\"/register\">Регистрация</a>"));
    assert!(signed_in.contains("href=\"/me/books\">Мои книги</a>"));
    assert!(signed_in.contains("name=\"csrf_token\" value=\"csrf-token\""));
    assert!(signed_in.contains("action=\"/logout\""));
    let signed_in_header = signed_in.split("</header>").next().unwrap();
    assert!(!signed_in_header.contains(r#"class="site-nav__link" href="/me/books""#));
    assert_eq!(
        signed_in_header.matches("id=\"tor-account-menu\"").count(),
        1
    );
    assert_eq!(
        signed_in_header
            .matches("popovertarget=\"tor-account-menu\"")
            .count(),
        1
    );
    assert!(!signed_in_header.contains("site-account-menu__chevron"));
    assert!(!guest_header.contains("tor-account-menu"));
    let menu = signed_in_header
        .split("id=\"tor-account-menu\"")
        .nth(1)
        .unwrap()
        .split("</nav>")
        .next()
        .unwrap();
    for path in [
        "/me/books/new",
        "/me/library",
        "/me",
        "/me/books",
        "/me/library?view=saved",
        "/me/library?view=purchased",
        "/me/creators",
        "/notifications",
        "/me/settings",
        "/support",
    ] {
        assert_eq!(
            menu.matches(&format!("href=\"{path}\"")).count(),
            1,
            "{path}"
        );
    }
    assert!(menu.contains("method=\"post\" action=\"/logout\""));
    assert!(menu.contains("popover=\"auto\""));
    assert_eq!(signed_in_header.matches("href=\"/catalog\"").count(), 2);
    assert!(!signed_in.contains("<!--HEADER_"));
    assert!(!guest.contains("<!--HEADER_"));
}

#[test]
fn book_header_reuses_the_account_popover_without_nested_disclosures() {
    let template = include_str!("../../templates/layout.html");
    let html = render_for(
        template.replace(
            "<body>",
            "<body class=\"book-detail-page book-detail-v14\">",
        ),
        &Visitor {
            authenticated: true,
            can_create_books: true,
            display_name: Some("Читатель".to_owned()),
            csrf: Some("csrf-token".to_owned()),
            ..Visitor::default()
        },
    );
    assert!(html.contains("class=\"site-account-menu book-v14-account\""));
    assert_eq!(html.matches("id=\"tor-account-menu\"").count(), 1);
    assert!(!html.contains("<details class=\"book-v14-account\""));
    assert_eq!(html.matches("action=\"/logout\"").count(), 2);
}

#[test]
fn administrator_has_one_desktop_entry_but_no_admin_tools_in_account_menu() {
    let template = include_str!("../../templates/layout.html");
    let regular = render_for(
        template.to_owned(),
        &Visitor {
            authenticated: true,
            can_create_books: true,
            ..Visitor::default()
        },
    );
    assert!(!regular.contains(r#"href="/odmen""#));
    let administrator = render_for(
        template.to_owned(),
        &Visitor {
            authenticated: true,
            can_create_books: true,
            administrator: true,
            ..Visitor::default()
        },
    );
    assert_eq!(
        administrator
            .matches(r#"class="site-account-menu__item" href="/odmen""#)
            .count(),
        1
    );
    assert!(!administrator.contains(r#"href="/odmen/security/traffic""#));
}

#[test]
fn create_links_require_an_explicit_grant_or_administrator_role() {
    let template = include_str!("../../templates/layout.html");
    for administrator in [false, true] {
        let visitor = Visitor {
            authenticated: true,
            administrator,
            ..Visitor::default()
        };
        let without_grant = render_for(template.to_owned(), &visitor);
        assert_eq!(
            without_grant.contains(r#"href="/me/books/new""#),
            administrator
        );
        let granted = render_for(
            template.to_owned(),
            &Visitor {
                can_create_books: true,
                ..visitor
            },
        );
        assert!(granted.contains(r#"href="/me/books/new""#));
    }
}

#[test]
fn layer_capability_projection_skips_public_pages_and_binary_requests() {
    let mut headers = HeaderMap::new();
    for path in [
        "/me",
        "/me/books",
        "/mail/groups",
        "/collections/1",
        "/personal-books",
    ] {
        assert!(account_navigation_route(path, &headers));
    }
    for path in [
        "/catalog",
        "/meerkat",
        "/me/books/2/cover/card.webp",
        "/assets/appearance.js",
    ] {
        assert!(!account_navigation_route(path, &headers));
    }
    headers.insert("sec-fetch-dest", HeaderValue::from_static("image"));
    assert!(!account_navigation_route("/me/books", &headers));
}
