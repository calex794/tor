//! Native, script-free composition grid and owner-only impact review.
//! All text and posted IDs are escaped or server-validated.
use crate::pages;
use std::fmt::Write;
use tor_commerce::{
    domain::layers::{LayerOwnerOfferState, LayerTermKind, OwnedLayerSummary},
    repositories::{
        layer_composition::{LayerBookTilePage, LayerChangePreview},
        layer_composition_drafts::LayerCompositionDraft,
    },
};

fn cover(id: i64, title: &str, has_cover: bool) -> String {
    if has_cover {
        format!(r#"<img src="/covers/{id}/card.webp" alt="" loading="lazy" decoding="async">"#)
    } else {
        let initial = title.chars().next().unwrap_or('К').to_string();
        format!(
            r#"<span class="package-tile__initial" aria-hidden="true">{}</span>"#,
            pages::escape_html(&initial),
        )
    }
}

#[derive(Default)]
pub(super) struct GridCoverState {
    pub approved: bool,
    pub pending: bool,
    pub upload_enabled: bool,
    pub selected_book_id: Option<i64>,
}

/// All page-navigation state comes from server-validated owner inputs.
pub(super) struct GridOptions<'a> {
    pub csrf: &'a str,
    pub query: &'a str,
    pub filter: &'a str,
    pub after: Option<i64>,
    pub history: &'a [i64],
    pub draft: &'a LayerCompositionDraft,
    pub editable: bool,
    pub cover: GridCoverState,
}

pub(super) fn detail(
    layer: &OwnedLayerSummary,
    books: &LayerBookTilePage,
    offer: &LayerOwnerOfferState,
    options: GridOptions<'_>,
) -> (String, String, String) {
    let GridOptions {
        csrf,
        query,
        filter,
        after,
        history,
        draft,
        editable,
        cover: cover_state,
    } = options;
    let title = pages::escape_html(&layer.title);
    let chosen = cover_state
        .selected_book_id
        .filter(|id| books.hero_cover_id == Some(*id));
    let hero_cover = if let Some(id) = chosen {
        cover(id, "", true)
    } else if cover_state.approved {
        format!(
            r#"<img src="/me/layers/{}/cover/approved" alt="Одобренная обложка пакета">"#,
            layer.layer_id
        )
    } else {
        books
            .hero_cover_id
            .map(|id| cover(id, "", true))
            .unwrap_or_else(|| {
                r#"<span class="package-tile__initial" aria-hidden="true">К</span>"#.to_owned()
            })
    };
    let cover_note = if chosen.is_some() {
        "Показана выбранная обложка книги из пакета."
    } else if cover_state.approved {
        "Показана отдельная одобренная обложка пакета."
    } else {
        "Показана обложка одной из книг пакета."
    };
    let pending_preview = if cover_state.pending {
        format!(
            r#"<p>Новая обложка ожидает проверки модератора.</p>
               <img src="/me/layers/{}/cover/preview"
                 alt="Приватный предпросмотр ожидающей проверки обложки"
                 loading="lazy" width="150" height="220">"#,
            layer.layer_id,
        )
    } else {
        String::new()
    };
    let can_upload_cover =
        cover_state.upload_enabled && !cover_state.pending && layer.status != "blocked";
    let cover_form =
        if can_upload_cover {
            format!(
                r#"<form method="post" action="/me/layers/{}/cover"
                     enctype="multipart/form-data" class="package-cover-upload">
                 <input type="hidden" name="csrf_token" value="{}">
                 <input id="package-cover-file" class="ui-file-input" type="file" name="cover"
                     aria-label="Выбрать обложку пакета (PNG, JPEG, WebP до 8 МиБ)"
                     accept="image/png,image/jpeg,image/webp" required>
                 <button class="ui-button ui-button--ghost" type="submit">
                   Отправить обложку на модерацию
                 </button>
               </form>"#,
                layer.layer_id,
                pages::escape_html(csrf),
            )
        } else if cover_state.pending {
            "<p>Новая загрузка доступна после решения по текущей заявке.</p>".to_owned()
        } else {
            "<p>Загрузка отдельной обложки недоступна без подключённого хранилища S3.</p>"
                .to_owned()
        };
    // The independent form ID lets tile buttons submit without nesting forms.
    // Clearing a choice leaves the independently moderated upload intact.
    let cover_choice_form = if layer.status == "blocked" {
        String::new()
    } else {
        format!(
            r#"<form id="package-cover-choice-{id}" method="post"
                     action="/me/layers/{id}/cover-choice">
                 <input type="hidden" name="csrf_token" value="{csrf}">
                 <input type="hidden" name="expected_revision" value="{revision}">
                 <button type="submit" name="cover_book_id" value="0"
                         class="ui-button ui-button--ghost">
                   Использовать собственную или автоматическую обложку
                 </button>
               </form>"#,
            id = layer.layer_id,
            csrf = pages::escape_html(csrf),
            revision = layer.metadata_revision,
        )
    };
    let tariff = match (offer.price_minor, offer.term_kind) {
        (Some(price), Some(kind)) => format!(
            "{} PC · {}",
            crate::pc_amount::amount(price),
            if kind == LayerTermKind::Lifetime {
                "бессрочно + будущие книги"
            } else {
                "30 дней без автопродления"
            },
        ),
        _ => "Цена ещё не опубликована".to_owned(),
    };
    let status = match layer.status.as_str() {
        "active" => "Опубликован",
        "hidden" => "Скрыт",
        _ => "Заблокирован",
    };
    let reader_link = if layer.status == "active" && offer.current_offer_id.is_some() {
        format!(
            r#"<a class="text-link" href="/layers/{}">Посмотреть страницу для читателей</a>"#,
            layer.layer_id,
        )
    } else {
        "<span class=\"package-hero__note\">Страница для читателей появится после публикации предложения.</span>".to_owned()
    };
    let hero_art = if can_upload_cover {
        format!(
            r#"<label class="package-hero__cover ui-file-art-trigger" for="package-cover-file" title="Выбрать обложку пакета">{hero_cover}</label>"#
        )
    } else {
        format!(r#"<div class="package-hero__cover">{hero_cover}</div>"#)
    };
    let picker_class = if can_upload_cover { " ui-file-picker" } else { "" };
    let hero = format!(
        r#"<section class="package-hero{picker_class}" aria-labelledby="package-title">
            {hero_art}
            <div class="package-hero__copy">
              <p class="author-layer-card__eyebrow">Пакет №{id} · {status}</p>
              <h1 id="package-title">{title}</h1>
              <p>{description}</p>
              <strong>{tariff}</strong>
              <p class="package-hero__note">{cover_note}</p>
              {pending_preview}
              {cover_form}
              {cover_choice_form}
              {reader_link}
              <p><a class="text-link" href="/me/layers/{id}/sales">
                 Настроить ранний или эксклюзивный доступ к платным главам
              </a></p>
            </div>
           </section>"#,
        id = layer.layer_id,
        description = if layer.description.trim().is_empty() {
            "Добавьте описание: какие книги входят в комплект и для кого он создан.".to_owned()
        } else {
            pages::escape_html(&layer.description)
        },
    );
    let metadata = if layer.status == "blocked" {
        "<p>Пакет заблокирован; оформление не редактируется.</p>".to_owned()
    } else {
        let active = if layer.status == "active" {
            " selected"
        } else {
            ""
        };
        let hidden = if layer.status == "hidden" {
            " selected"
        } else {
            ""
        };
        format!(
            r#"<details class="package-section__edit">
              <summary>Редактировать название, описание и видимость</summary>
              <form method="post" action="/me/layers/{id}/metadata" class="author-layer-card__form">
                <div class="author-layer-card__fields">
                  <div class="author-layer-card__field author-layer-card__field--full">
                    <label for="package-title-edit">Название</label>
                    <input id="package-title-edit" name="title" maxlength="120" required value="{title}">
                  </div>
                  <div class="author-layer-card__field author-layer-card__field--full">
                    <label for="package-description">Описание</label>
                    <textarea id="package-description" name="description" maxlength="2000" rows="3">{description}</textarea>
                  </div>
                  <div class="author-layer-card__field">
                    <label for="package-visibility">Видимость</label>
                    <select id="package-visibility" name="status">
                      <option value="active"{active}>Опубликован</option>
                      <option value="hidden"{hidden}>Скрыт для новых покупок</option>
                    </select>
                  </div>
                </div>
                <input type="hidden" name="expected_revision" value="{revision}">
                <input type="hidden" name="csrf_token" value="{csrf}">
                <button class="ui-button ui-button--primary" type="submit">Сохранить оформление</button>
              </form>
            </details>"#,
            id = layer.layer_id,
            description = pages::escape_html(&layer.description),
            revision = layer.metadata_revision,
            csrf = pages::escape_html(csrf),
        )
    };

    if !editable {
        return (
            hero,
            metadata,
            "<p>Пакет скрыт. Состав и цену можно просматривать, но изменить состав пока нельзя.</p>"
                .to_owned(),
        );
    }
    let mut tiles = String::new();
    let mut visible = Vec::new();
    for book in &books.books {
        visible.push(book.id.to_string());
        let staged_selected = if book.included {
            !draft.removals.contains(&book.id)
        } else {
            draft.additions.contains(&book.id)
        };
        let checked = if staged_selected { " checked" } else { "" };
        let included_class = if book.included { " is-included" } else { "" };
        let marker = match (book.included, staged_selected) {
            (true, true) => "В пакете",
            (true, false) => "Будет убрана",
            (false, true) => "Будет добавлена",
            (false, false) => "Не в пакете",
        };
        let cover_choice_button =
            if book.included && book.has_cover && !draft.removals.contains(&book.id) {
                format!(
                    r#"<button type="submit" form="package-cover-choice-{layer}"
                           class="ui-button ui-button--ghost"
                           name="cover_book_id" value="{book}">Выбрать обложкой</button>"#,
                    layer = layer.layer_id,
                    book = book.id,
                )
            } else {
                String::new()
            };
        write!(
            tiles,
            r#"<div class="package-tile-wrapper">
               <label class="package-tile{included_class}">
                <input class="package-tile__checkbox" type="checkbox"
                       name="chosen_{id}" value="1"{checked}>
                <span class="package-tile__cover">{cover}</span>
                <span class="package-tile__title">{name}</span>
                <span class="package-tile__marker">{marker}</span>
               </label>
               {cover_choice_button}
               </div>"#,
            id = book.id,
            cover = cover(book.id, &book.title, book.has_cover),
            name = pages::escape_html(&book.title),
        )
        .expect("write tile");
    }
    if tiles.is_empty() {
        tiles.push_str("<p>Не найдено подходящих книг. Попробуйте другое название.</p>");
    }
    let filter_option = |name: &str, label: &str| {
        let pressed = if filter == name { "true" } else { "false" };
        format!(
            r#"<button type="submit" class="ui-button ui-button--ghost"
                 name="nav" value="filter_{name}" aria-pressed="{pressed}">{label}</button>"#
        )
    };
    let mut navigation = String::new();
    if !history.is_empty() {
        navigation.push_str(
            r#"<button class="ui-button ui-button--ghost" type="submit"
                 name="nav" value="previous">Предыдущие книги</button>"#,
        );
    }
    if let Some(after) = books.next_after {
        write!(
            navigation,
            r#"<input type="hidden" name="next_after" value="{after}">
               <button class="ui-button ui-button--ghost" type="submit"
                       name="nav" value="next">Следующие книги</button>"#,
        )
        .expect("write next page");
    }
    let staged_adds = draft.additions.len();
    let staged_removes = draft.removals.len();
    let grid = format!(
        r#"<div class="package-section__head">
             <div><h2>Выбор книг</h2>
             <p>Выбор сохраняется в черновике при поиске, смене фильтра и переходе между страницами.
                Покупатели не затрагиваются до итогового подтверждения.</p></div>
           </div>
           <form method="post" action="/me/layers/{id}/books" class="package-grid-form">
             <input type="hidden" name="operation" value="stage">
             <input type="hidden" name="expected_version_id" value="{version}">
             <input type="hidden" name="draft_revision" value="{revision}">
             <input type="hidden" name="visible_csv" value="{visible}">
             <input type="hidden" name="after" value="{after}">
             <input type="hidden" name="history_csv" value="{history}">
             <input type="hidden" name="filter" value="{filter}">
             <input type="hidden" name="csrf_token" value="{csrf}">
             <div class="author-layers-page__search">
               <label for="package-grid-search">Поиск по собственным книгам</label>
               <input id="package-grid-search" name="q" type="search" maxlength="100"
                      value="{query}" placeholder="Поиск по названию">
               <button class="ui-button ui-button--ghost" type="submit"
                       name="nav" value="search">Найти и сохранить выбор</button>
               <button class="ui-button ui-button--ghost" type="submit"
                       name="nav" value="clear_search">Сбросить поиск</button>
             </div>
             <div class="package-grid__filters" role="group" aria-label="Фильтр книг">
               {filter_all}
               {filter_included}
               {filter_available}
             </div>
             <p class="package-grid__saved" aria-live="polite">
               В черновике: добавить <strong>{staged_adds}</strong>,
               убрать <strong>{staged_removes}</strong>.
               На текущей странице изменение галочек ещё не сохранено.
             </p>
             <div class="package-grid">{tiles}</div>
             <div class="package-grid__actions">
               <button class="ui-button ui-button--primary" type="submit"
                       name="nav" value="review">Проверить все изменения</button>
               <button class="ui-button ui-button--ghost" type="submit"
                       name="nav" value="save">Сохранить выбор</button>
               <button class="ui-button ui-button--ghost" type="submit"
                       name="nav" value="discard"
                       formnovalidate>Отменить черновик</button>
               <span class="package-grid__live">На странице:
                 добавить <strong class="package-grid__added"></strong> ·
                 убрать <strong class="package-grid__removed"></strong>
               </span>
             </div>
             <nav class="package-grid__pagination" aria-label="Страницы книг">{navigation}</nav>
           </form>"#,
        id = layer.layer_id,
        query = pages::escape_html(query),
        version = offer.current_version_id,
        revision = draft.revision,
        visible = visible.join(","),
        after = after.unwrap_or(0),
        history = history
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(","),
        filter = filter,
        csrf = pages::escape_html(csrf),
        filter_all = filter_option("all", "Все"),
        filter_included = filter_option("included", "В пакете"),
        filter_available = filter_option("available", "Не в пакете"),
    );
    (hero, metadata, grid)
}

pub(super) fn review(
    layer: i64,
    preview: &LayerChangePreview,
    csrf: &str,
    draft_revision: i64,
) -> axum::response::Html<String> {
    let mut adds = String::new();
    let mut removes = String::new();
    for book in &preview.additions {
        write!(adds, "<li>{}</li>", pages::escape_html(&book.title)).expect("add title");
    }
    for book in &preview.removals {
        write!(removes, "<li>{}</li>", pages::escape_html(&book.title)).expect("remove title");
    }
    if adds.is_empty() {
        adds.push_str("<li>Новых книг нет</li>");
    }
    if removes.is_empty() {
        removes.push_str("<li>Ничего не удаляется</li>");
    }
    let (operation, input_payload) = if draft_revision > 0 {
        (
            "apply_draft",
            format!(r#"<input type="hidden" name="draft_revision" value="{draft_revision}">"#),
        )
    } else {
        // Keep previously published review links working during this UI migration.
        let adds = preview
            .additions
            .iter()
            .map(|book| book.id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let removes = preview
            .removals
            .iter()
            .map(|book| book.id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        (
            "apply",
            format!(
                r#"<input type="hidden" name="add_csv" value="{adds}">
                   <input type="hidden" name="remove_csv" value="{removes}">"#
            ),
        )
    };
    let contents = format!(
        r#"<section class="me-page author-workspace author-layers-page">
           <div class="container account-layout">
             <!--ACCOUNT_NAVIGATION-->
             <div class="account-main">
               <div class="package-review__shade" aria-hidden="true"></div>
               <dialog open class="package-review" aria-labelledby="package-review-title">
                 <p class="author-layer-card__eyebrow">Предпросмотр · версия {version}</p>
                 <h1 id="package-review-title">Подтвердить изменения пакета</h1>
                 <div class="package-review__columns">
                   <section><h2>Добавим: {add_count}</h2><ul>{adds}</ul></section>
                   <section><h2>Уберём: {remove_count}</h2><ul>{removes}</ul></section>
                 </div>
                 <h2>Что произойдёт с читателями</h2>
                 <p><strong>{active}</strong> — действующих покупателей пакета.
                 Из них <strong>{lifetime}</strong> имеют бессрочный доступ.</p>
                 <p>При удалении книг <strong>0 существующих оплаченных прав будет отозвано</strong>.
                 Текущие покупатели (до {active} человек) сохранят доступ к уже приобретённым книгам.</p>
                 <p>При добавлении до <strong>{active} действующих покупателей</strong>
                 получат новые права на добавляемые книги через этот пакет без дополнительной оплаты.
                 Реальная доступность чтения зависит от публикации книги и возрастного уровня.</p>
                 <p class="package-review__caution">Изменение затронет будущее предложение для новых покупателей.
                 Если число действующих покупателей изменится до подтверждения, сервер попросит повторить проверку.</p>
                 <form method="post" action="/me/layers/{layer}/books">
                   <input type="hidden" name="operation" value="{operation}">
                   {input_payload}
                   <input type="hidden" name="expected_version_id" value="{version}">
                   <input type="hidden" name="active_buyers" value="{active}">
                   <input type="hidden" name="lifetime_buyers" value="{lifetime}">
                   <input type="hidden" name="csrf_token" value="{csrf}">
                   <label class="author-layers-page__confirm">
                     <input type="checkbox" name="confirm_composition" value="yes" required>
                     Подтверждаю изменение состава и сохранение ранее оплаченных прав
                   </label>
                   <div class="author-layer-card__actions">
                     <button class="ui-button ui-button--primary" type="submit">Подтвердить и сохранить</button>
                     <a class="ui-button ui-button--ghost" href="/me/layers/{layer}/books">Отменить</a>
                   </div>
                 </form>
               </dialog>
             </div>
           </div>
         </section>"#,
        version=preview.version_id,
        add_count=preview.additions.len(),
        remove_count=preview.removals.len(),
        active=preview.active_buyers,
        lifetime=preview.lifetime_buyers,
        csrf=pages::escape_html(csrf),
        operation=operation,
        input_payload=input_payload,
    ).replace(
        "<!--ACCOUNT_NAVIGATION-->",
        &pages::account_navigation("/me/layers", csrf),
    );
    pages::private_account_layout(
        "Подтверждение состава пакета",
        "Проверка изменений и сохранения оплаченных прав.",
        &contents,
    )
}
