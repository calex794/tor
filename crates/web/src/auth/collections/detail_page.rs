//! Collection detail rendering; mutations and access checks stay in the route.
use super::{escape_html, generate_session_token};
use std::fmt::Write;
use tor_social::repositories::{
    book_collections::{CollectionBook, CollectionDetail, CollectionPresentation},
    collection_feedback::CollectionFeedback,
};

pub(super) fn detail_html(
    data: &CollectionDetail,
    appearance: &CollectionPresentation,
    csrf: &str,
    q: &str,
    candidates: &[CollectionBook],
    viewer: Option<i64>,
    feedback: Option<&CollectionFeedback>,
) -> String {
    let c = &data.collection;
    let title = escape_html(&c.title);
    let description = escape_html(&c.description);
    let visibility = if c.visibility == "private" {
        "Личная коллекция"
    } else {
        "Публичная коллекция"
    };
    let mut fan = String::new();
    for book in data.books.iter().take(5) {
        let cover = crate::pages::book_card_parts::mini_cover(
            book.id,
            appearance.cover_book_ids.contains(&book.id),
        );
        write!(fan, r#"<span class="tor-public-fan__item">{cover}</span>"#).expect("HTML");
    }
    let owner = match appearance.owner_name.as_deref() {
        Some(name) => format!(
            r#"<span class="tor-public-meta">{}</span>"#,
            escape_html(name)
        ),
        None => String::new(),
    };
    let rating = match feedback.and_then(|value| value.average_rating) {
        Some(average) => format!(
            r##"<a class="tor-public-rating" href="#collection-feedback" aria-label="Оценка {average:.1} из 5">★ {average:.1}</a>"##
        ),
        None => String::new(),
    };
    let mut html = format!(
        r#"<nav class="tor-public-breadcrumbs" aria-label="Навигация"><a href="/collections">Все подборки</a></nav>
        <header class="tor-public-hero"><div class="tor-public-fan" aria-hidden="true">{fan}</div>
        <div class="tor-public-heading"><p class="tor-public-kicker">{visibility}</p>
        <h1>{title}</h1><p class="tor-public-description">{description}</p>
        <div class="tor-public-meta-row">{owner}{rating}<span>Книг: {count}</span></div></div></header>
        <section class="tor-public-panel" aria-labelledby="collection-books"><h2 id="collection-books">Книги коллекции</h2>
        <div class="tor-public-books">"#,
        count = data.books.len(),
    );
    if data.books.is_empty() {
        html.push_str(r#"<p class="ui-empty-state">В коллекции пока нет доступных книг.</p>"#);
    }
    for book in &data.books {
        let book_title = escape_html(&book.title);
        let cover = crate::pages::book_card_parts::mini_cover(
            book.id,
            appearance.cover_book_ids.contains(&book.id),
        );
        write!(
            html,
            r#"<article class="tor-public-book"><a class="tor-public-book__link" href="/books/{id}">{cover}<span class="tor-public-book__title" title="{book_title}">{book_title}</span></a>"#,
            id = book.id,
        )
        .expect("HTML");
        if data.viewer_is_owner {
            write!(
                html,
                r#"<form method="post" action="/collections/{collection}/books/{book}/remove"><input type="hidden" name="expected_revision" value="{revision}"><input type="hidden" name="csrf_token" value="{token}"><button type="submit" class="ui-button ui-button--ghost" aria-label="Убрать {book_title}">Убрать</button></form>"#,
                collection = c.id,
                book = book.id,
                revision = c.revision,
                token = escape_html(csrf),
            )
            .expect("HTML");
        }
        html.push_str("</article>");
    }
    html.push_str("</div></section>");
    if data.viewer_is_owner {
        let open = if q.is_empty() { "" } else { " open" };
        write!(
            html,
            r#"<details class="tor-public-panel tor-collection-manage"{open}><summary>Управление коллекцией</summary>"#
        )
        .expect("HTML");
        let private_selected = if c.visibility == "private" {
            "selected"
        } else {
            ""
        };
        let public_selected = if c.visibility == "public" {
            "selected"
        } else {
            ""
        };
        write!(
            html,
            r#"<h2>Изменить подборку</h2>
            <form method="post" action="/collections/{}/edit">
            <label>Название<input class="ui-input" name="title" required maxlength="160" value="{}"></label>
            <label>Видимость<select class="ui-select" name="visibility">
              <option value="private" {}>Личная</option>
              <option value="public" {}>Публичная</option></select></label>
            <input type="hidden" name="expected_revision" value="{}">
            <input type="hidden" name="csrf_token" value="{}">
            <button class="ui-button" type="submit">Сохранить</button></form>"#,
            c.id,
            escape_html(&c.title),
            private_selected,
            public_selected,
            c.revision,
            escape_html(csrf)
        )
        .expect("HTML");
        write!(
            html,
            r#"<h2>Найти книгу</h2><form method="get" action="/collections/{}">
            <label>Название книги<input class="ui-input" name="q" value="{}" minlength="2" maxlength="80" required></label>
            <button class="ui-button" type="submit">Найти</button></form>"#,
            c.id, escape_html(q)
        ).expect("HTML");
        if !candidates.is_empty() {
            write!(
                html,
                r#"<form method="post" action="/collections/{}/books">
                <label>Книга<select class="ui-select" name="book_id" required>"#,
                c.id
            )
            .expect("HTML");
            for book in candidates {
                write!(
                    html,
                    r#"<option value="{}">{}</option>"#,
                    book.id,
                    escape_html(&book.title)
                )
                .expect("HTML");
            }
            write!(
                html,
                r#"</select></label>
                <input type="hidden" name="expected_revision" value="{}">
                <input type="hidden" name="csrf_token" value="{}">
                <button class="ui-button" type="submit">Добавить</button></form>"#,
                c.revision,
                escape_html(csrf)
            )
            .expect("HTML");
        } else if !q.is_empty() {
            html.push_str("<p>По запросу не найдено доступных книг.</p>");
        }
        html.push_str(r#"<details class="tor-collection-delete"><summary>Удалить коллекцию</summary><p>Коллекция будет скрыта. Сами книги и приобретённые главы не удаляются.</p>"#);
        write!(html,
            "<form method=\"post\" action=\"/collections/{}/delete\">             <input type=\"hidden\" name=\"expected_revision\" value=\"{}\">             <input type=\"hidden\" name=\"csrf_token\" value=\"{}\">             <button class=\"ui-button ui-button--ghost\" type=\"submit\">Удалить подборку</button></form>",
            c.id,c.revision,escape_html(csrf)
        ).expect("HTML");
        html.push_str("</details></details>");
    }
    if let Some(feedback) = feedback {
        html.push_str(r#"<section class="tor-public-panel" id="collection-feedback"><h2>Оценки и обсуждение</h2>"#);
        let average = feedback
            .average_rating
            .map(|avg| format!("{avg:.1} из 5"))
            .unwrap_or_else(|| "Нет оценок".to_owned());
        write!(
            html,
            "<p>{} (оценок: {})</p>",
            escape_html(&average),
            feedback.rating_count
        )
        .expect("HTML");
        if viewer.is_some() {
            write!(
                html,
                r#"<form class="tor-collection-stars" method="post" action="/collections/{}/rate" aria-label="Оценить подборку"><input type="hidden" name="csrf_token" value="{}">"#,
                c.id,
                escape_html(csrf),
            )
            .expect("HTML");
            for score in 1..=5 {
                let selected = feedback.viewer_rating.is_some_and(|rating| score <= rating);
                write!(
                    html,
                    r#"<button type="submit" name="rating" value="{score}" aria-label="Оценить на {score} из 5" aria-pressed="{}" class="tor-collection-star{}">★</button>"#,
                    feedback.viewer_rating == Some(score),
                    if selected { " is-selected" } else { "" },
                )
                .expect("HTML");
            }
            write!(
                html,
                r#"</form>
                <form method="post" action="/collections/{}/comments">
                <label>Комментарий<textarea class="ui-textarea" name="body" maxlength="2000" required></textarea></label>
                <input type="hidden" name="request_key" value="{}">
                <input type="hidden" name="csrf_token" value="{}">
                <button class="ui-button" type="submit">Отправить комментарий</button></form>"#,
                c.id,
                generate_session_token(),
                escape_html(csrf)
            )
            .expect("HTML");
        } else {
            html.push_str(
                r#"<p><a href="/login">Войти, чтобы оценить или оставить комментарий</a></p>"#,
            );
        }
        html.push_str(r#"<ul class="collection-comments">"#);
        for comment in &feedback.comments {
            write!(
                html,
                "<li><strong>{}</strong><p>{}</p>",
                escape_html(&comment.author_name),
                escape_html(&comment.body)
            )
            .expect("HTML");
            if viewer == Some(comment.author_user_id) || viewer == Some(c.owner_user_id) {
                write!(
                    html,
                    r#"<form method="post" action="/collections/{}/comments/{}/delete">
                    <input type="hidden" name="csrf_token" value="{}">
                    <button class="ui-button ui-button--ghost" type="submit">Удалить комментарий</button></form>"#,
                    c.id,
                    comment.id,
                    escape_html(csrf)
                )
                .expect("HTML");
            }
            html.push_str("</li>");
        }
        html.push_str("</ul></section>");
    }
    if data.viewer_is_owner {
        crate::pages::account_workspace(
            "/collections/detail",
            csrf,
            "tor-public-surface tor-collection",
            &html,
        )
    } else {
        format!(
            r#"<section class="section tor-public-surface tor-collection"><div class="container">{html}</div></section>"#
        )
    }
}
