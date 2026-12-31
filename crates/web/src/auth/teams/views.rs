//! H-07 / S026–S028: present the existing Team read models in the account shell.
use super::{members, settings};
use crate::pages::{account_navigation, escape_html};
use std::fmt::Write;
use tor_books::{
    repositories::{
        translation_team_books::TeamMemberRow,
        translation_teams::{WorkspaceTeam, WORKSPACE_TEAM_PAGE_SIZE},
    },
    services::translation_teams::TranslationTeam,
};

pub(super) fn shell(active: &str, csrf: &str, content: &str) -> String {
    format!(
        r#"<section class="me-page author-workspace author-editor team-workspace">
<div class="container account-layout">{}
<div class="account-main">{content}</div></div></section>"#,
        account_navigation(active, csrf)
    )
}

fn heading(title: &str, description: &str, action: &str) -> String {
    format!(
        r#"<header class="ui-page-header"><div class="ui-page-header__content">
<h1 class="ui-page-header__title">{}</h1>
<p class="ui-page-header__text">{}</p></div>{action}</header>"#,
        escape_html(title),
        escape_html(description)
    )
}

fn empty(title: &str, description: &str) -> String {
    format!(
        r#"<div class="ui-empty-state"><h3 class="ui-empty-state__title">{title}</h3>
<p class="ui-empty-state__text">{description}</p></div>"#
    )
}

pub(super) fn index(
    teams: &[WorkspaceTeam],
    before: Option<i64>,
    csrf: &str,
    history: &str,
    invitations: &str,
) -> String {
    let mut list = String::new();
    if teams.is_empty() {
        let title = if before.is_none() {
            "У вас пока нет команд"
        } else {
            "Нет команд на этой странице"
        };
        list.push_str(&empty(
            title,
            "Создайте команду или примите приглашение.",
        ));
    } else {
        list.push_str(r#"<table class="team-account-table"><thead><tr><th scope="col">Команда</th><th scope="col">Адрес</th><th scope="col">Роль</th><th scope="col">Дата вступления</th><th scope="col">Действия</th></tr></thead><tbody>"#);
        for team in teams.iter().take(WORKSPACE_TEAM_PAGE_SIZE) {
            let role = if team.is_owner {
                "Владелец"
            } else {
                "Участник"
            };
            let actions = if team.is_owner {
                format!(
                    r#"<a class="ui-button ui-button--ghost" href="/me/teams/{}#team-settings">Настройки</a>"#,
                    team.id
                )
            } else {
                members::leave_control(team.id, csrf)
            };
            let name = escape_html(&team.name);
            let slug = escape_html(&team.slug);
            write!(
                list,
                r#"<tr data-account-team="{}"><td><a class="author-book-link" href="/me/teams/{}">{name}</a></td><td><a href="/teams/{slug}">{slug}</a></td><td><p>{role}</p></td><td>{}</td><td>{actions}</td></tr>"#,
                team.id, team.id, escape_html(&team.joined_on)
            )
            .expect("String");
        }
        list.push_str("</tbody></table>");
    }
    if before.is_some() {
        list.push_str(
            r##"<a class="ui-button ui-button--ghost" href="/me/teams#team-list">К началу</a>"##,
        );
    }
    if teams.len() > WORKSPACE_TEAM_PAGE_SIZE {
        write!(
            list,
            r##"<a class="ui-button ui-button--ghost" href="/me/teams?teams_before={}#team-list">Следующие команды</a>"##,
            teams[WORKSPACE_TEAM_PAGE_SIZE - 1].id
        )
        .expect("String");
    }
    let header = heading(
        "Мои команды",
        "Управляйте переводческими командами, участниками и совместными проектами.",
        r##"<a class="ui-button" href="#create-team">Создать команду</a>"##,
    );
    let content = format!(
        r##"{header}
<p><a href="/teams">Каталог команд</a> · <a href="#team-invites">Входящие приглашения</a> · <a href="#team-applications">Мои заявки</a></p>
{invitations}
<section class="me-section" id="team-list" aria-labelledby="team-list-heading"><h2 id="team-list-heading">Мои команды</h2>{list}</section>
{history}
<section class="me-section team-create-panel" id="create-team" aria-labelledby="create-team-heading">
<form class="author-editor__form" method="post" action="/me/teams">
<fieldset class="author-editor__panel"><legend id="create-team-heading">Создать переводческую команду</legend>
<p class="author-editor__hint">Название обязательно. Участников и книги можно добавить после создания.</p>
<div class="author-editor__fields">
<div class="author-editor__field is-wide"><label for="team-name">Название</label>
<input class="ui-input" id="team-name" name="name" type="text" maxlength="100" required placeholder="Название команды"></div>
<div class="author-editor__field is-wide"><label for="team-description">Описание (необязательно)</label>
<textarea class="ui-textarea" id="team-description" name="description" rows="4" maxlength="2000" placeholder="Чем занимается ваша команда?"></textarea></div>
<div class="author-editor__actions author-editor__field is-wide">
<input type="hidden" name="csrf_token" value="{}">
<button class="ui-button" type="submit">Создать команду</button></div></div></fieldset></form>
<p class="author-editor__notice">Членство в команде не открывает чужие книги автоматически. Права на книги назначаются отдельно.</p>
</section>"##,
        escape_html(csrf)
    );
    shell("/me/teams", csrf, &content)
}

fn team_links(team_id: i64) -> String {
    format!(
        r#"<section aria-labelledby="team-projects-heading">
<div class="author-workspace__list-heading"><h2 id="team-projects-heading">Работа команды</h2></div>
<div class="me-block-grid">
<article class="author-workspace__book"><h3>Книги команды</h3>
<p class="author-editor__hint">Совместные проекты и привязка собственных книг.</p>
<a class="ui-button ui-button--ghost" href="/me/teams/{team_id}/books">Книги команды</a></article>
<article class="author-workspace__book"><h3>Аналитика команды</h3>
<p class="author-editor__hint">Доступные показатели по книгам команды.</p>
<a class="ui-button ui-button--ghost" href="/me/teams/{team_id}/analytics">Аналитика команды</a></article>
</div></section>"#
    )
}

pub(super) fn owner_detail(
    team: &TranslationTeam,
    members: &[TeamMemberRow],
    csrf: &str,
    slug: &str,
) -> String {
    let team_id = team.id;
    let header = heading(
        &team.name,
        "Вы владелец команды. Членство не даёт прав на книги.",
        r#"<a class="ui-button ui-button--ghost" href="/me/teams">Все команды</a>"#,
    );
    let description = if team.description.is_empty() {
        "Описание пока не добавлено".to_owned()
    } else {
        escape_html(&team.description)
    };
    let mut roster = String::new();
    if members.is_empty() {
        roster = empty(
            "В команде пока нет других участников",
            "Создайте приглашение, чтобы добавить участника.",
        );
    }
    for member in members {
        write!(
            roster,
            r#"<article class="author-workspace__book"><h3>{}</h3>
<details class="author-workspace__more"><summary>Управление участником</summary>
<form class="author-editor__actions" method="post" action="/me/teams/{team_id}/members/{}/remove">
<input type="hidden" name="csrf_token" value="{}">
<button class="ui-button ui-button--ghost" type="submit">Удалить из команды</button></form></details></article>"#,
            escape_html(&member.display_name),
            member.user_id,
            escape_html(csrf)
        )
        .expect("String formatting");
    }
    let links = team_links(team_id);
    let storefront = storefront_link(slug);
    let settings = settings::panel(team, slug, csrf);
    let content = format!(
        r#"{header}{storefront}<p class="author-editor__hint team-description">{description}</p>
<div class="me-section">{links}</div>
<section class="me-section" aria-labelledby="team-members-heading">
<div class="author-workspace__list-heading"><h2 id="team-members-heading">Участники команды</h2>
<a class="ui-button ui-button--ghost" href="/teams/{}?tab=members">Управлять видимостью и участниками</a></div>
<div class="me-block-grid">{roster}</div>
<p class="author-editor__notice">Удаление участника из команды не изменяет книжные роли и покупки читателей.</p></section>
<section class="me-section">
<form class="author-editor__form" method="post" action="/me/teams/{team_id}/invites">
<fieldset class="author-editor__panel"><legend>Пригласить участника</legend>
<p class="author-editor__hint">Приглашение появится в личном кабинете адресата.</p>
<div class="author-editor__fields">
<div class="author-editor__field is-wide"><label for="team-invite-email">Электронная почта</label>
<input class="ui-input" id="team-invite-email" name="recipient_email" type="email" required maxlength="320"></div>
<div class="author-editor__actions author-editor__field is-wide">
<input type="hidden" name="csrf_token" value="{}">
<button class="ui-button" type="submit">Создать приглашение</button></div></div></fieldset></form></section>{settings}"#,
        escape_html(slug),
        escape_html(csrf)
    );
    shell(&format!("/me/teams/{team_id}"), csrf, &content)
}

fn storefront_link(slug: &str) -> String {
    format!(
        r#"<p><a class="ui-button ui-button--ghost" href="/teams/{}">Открыть витрину команды</a></p>"#,
        escape_html(slug)
    )
}

pub(super) fn member_detail(name: &str, team_id: i64, csrf: &str, slug: &str) -> String {
    let header = heading(
        name,
        "Вы участник команды. Права на книги назначаются отдельно.",
        r#"<a class="ui-button ui-button--ghost" href="/me/teams">Все команды</a>"#,
    );
    shell(
        &format!("/me/teams/{team_id}"),
        csrf,
        &format!(
            "{header}{}{}{}",
            storefront_link(slug),
            team_links(team_id),
            members::leave_control(team_id, csrf)
        ),
    )
}
