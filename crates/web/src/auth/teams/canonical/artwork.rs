//! TEAM-04C3A: render approved art and owner-only upload/status controls.
use crate::pages::escape_html;
use std::fmt::Write;
use tor_books::repositories::translation_team_media::{TeamMediaCandidate, TeamMediaSummary};

#[derive(Default)]
pub(super) struct Artwork {
    public_cover: bool,
    public_banner: bool,
    owner_rows: Vec<TeamMediaSummary>,
    csrf: Option<String>,
}

impl Artwork {
    pub(super) fn owner(rows: Vec<TeamMediaSummary>, csrf: String) -> Self {
        Self {
            owner_rows: rows,
            csrf: Some(csrf),
            ..Self::default()
        }
    }

    pub(super) fn public(rows: &[TeamMediaCandidate]) -> Self {
        Self {
            public_cover: rows.iter().any(|row| row.kind == "cover"),
            public_banner: rows.iter().any(|row| row.kind == "banner"),
            ..Self::default()
        }
    }

    pub(super) fn cover(&self, team: i64) -> String {
        self.slot(team, "cover", "Обложка", self.public_cover)
    }

    pub(super) fn banner(&self, team: i64) -> String {
        self.slot(team, "banner", "Баннер", self.public_banner)
    }

    fn slot(&self, team: i64, kind: &str, title: &str, public: bool) -> String {
        let approval = self
            .owner_rows
            .iter()
            .find(|row| row.kind == kind && row.status == "approved");
        let latest = self
            .owner_rows
            .iter()
            .filter(|row| row.kind == kind)
            .max_by_key(|row| row.id);
        let source = if let Some(row) = approval {
            Some(format!("/me/teams/{team}/media/preview/{}", row.id))
        } else if public {
            Some(format!("/covers/teams/{team}/{kind}.webp"))
        } else {
            None
        };
        let content = match source {
            Some(source) => {
                format!(r#"<img src="{source}" alt="{title} команды" decoding="async">"#)
            }
            None => format!("<span>Нет изображения: {title}</span>"),
        };
        let class = format!("team-storefront__{kind}");
        let mut html = String::new();
        let Some(csrf) = &self.csrf else {
            return format!(r#"<div class="{class}">{content}</div>"#);
        };

        // Keep the approved image visible while an independently reviewed
        // replacement is pending. Only the owner sees review metadata.
        let busy = latest.is_some_and(|row| matches!(row.status.as_str(), "uploading" | "pending"));
        html.push_str(r#"<div class="team-storefront__art-editor">"#);
        if busy {
            write!(html, r#"<div class="{class}">{content}</div>"#).expect("String");
        } else {
            let input = format!("team-art-{kind}");
            write!(
                html,
                r#"<form method="post" enctype="multipart/form-data" action="/me/teams/{team}/media/{kind}" class="team-storefront__art-form ui-file-picker">
<input type="hidden" name="csrf_token" value="{}">
<label class="{class} team-storefront__art-trigger ui-file-art-trigger" for="{input}" title="Выбрать новое изображение">{content}<span class="team-storefront__art-change">Изменить</span></label>
<input id="{input}" class="ui-file-input" type="file" name="image" accept="image/jpeg,image/png,image/webp" aria-label="Выбрать: {title}" required>
<button class="ui-button ui-button--ghost" type="submit">Отправить на проверку</button>
</form>"#,
                escape_html(csrf)
            )
            .expect("String");
        }
        if let Some(row) = latest {
            match row.status.as_str() {
                "pending" => {
                    write!(
                        html,
                        r#"<p class="team-storefront__art-status">На проверке · <a href="/me/teams/{team}/media/preview/{}">Предпросмотр</a></p>"#,
                        row.id
                    )
                    .expect("String");
                }
                "uploading" => html.push_str(
                    r#"<p class="team-storefront__art-status">Изображение загружается</p>"#,
                ),
                "approved" => html.push_str(
                    r#"<p class="team-storefront__art-status">Одобрено</p>"#,
                ),
                "rejected" => {
                    write!(
                        html,
                        r#"<p class="team-storefront__art-status">Отклонено: {}</p>"#,
                        escape_html(&row.review_reason)
                    )
                    .expect("String");
                }
                "failed" => html.push_str(
                    r#"<p class="team-storefront__art-status">Загрузка не удалась. Можно повторить.</p>"#,
                ),
                _ => {}
            }
        }
        html.push_str("</div>");
        html
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(id: i64, status: &str, reason: &str) -> TeamMediaSummary {
        TeamMediaSummary {
            id,
            kind: "cover".into(),
            status: status.into(),
            review_reason: reason.into(),
        }
    }

    #[test]
    fn owner_can_replace_but_pending_keeps_previous_approval() {
        let view = Artwork::owner(
            vec![summary(7, "approved", ""), summary(8, "pending", "")],
            "csrf".into(),
        );
        let html = view.cover(3);
        assert!(html.contains(r#"src="/me/teams/3/media/preview/7""#));
        assert!(html.contains(r#"href="/me/teams/3/media/preview/8""#));
        assert!(html.contains("На проверке"));
        assert!(!html.contains("<form"));
        let view = Artwork::owner(
            vec![summary(7, "approved", ""), summary(8, "rejected", "<bad>")],
            "csrf".into(),
        );
        let html = view.cover(3);
        assert!(html.contains(r#"for="team-art-cover""#));
        assert!(html.contains(r#"action="/me/teams/3/media/cover""#));
        assert!(html.contains("Отклонено: &lt;bad&gt;"));
        assert!(html.contains(r#"src="/me/teams/3/media/preview/7""#));
        assert!(!html.contains("<bad>"));
    }

    #[test]
    fn guest_never_receives_upload_controls_or_private_preview() {
        let view = Artwork {
            public_cover: true,
            ..Artwork::default()
        };
        let html = view.cover(3);
        assert!(html.contains(r#"src="/covers/teams/3/cover.webp""#));
        assert!(!html.contains("/me/teams/"));
        assert!(!html.contains("csrf_token"));
        assert!(!view.banner(3).contains("<img"));
    }
}
