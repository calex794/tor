//! Read-only worker evidence behind the existing independent operator password.
pub(crate) mod indexnow;
mod maintenance;
use crate::worker_runtime::{self, Observation, Status, Worker};
use std::{
    fmt::Write,
    time::{Duration, Instant},
};
use tor_accounts::repositories::PgAccounts;
use tor_books::repositories::{
    guest_prefix::PgGuestPrefix,
    postgres::{book_delayed_schedule::ScheduleDiagnostics, PgAuthoring},
    PgCatalog,
};
use tor_imports::repositories::postgres::PgImportJobs;

#[derive(Default)]
pub(super) struct Queues {
    moderation: Option<i64>,
    import: Option<i64>,
    import_wait_seconds: Option<Option<i64>>,
    schedule: Option<ScheduleDiagnostics>,
    guest: Option<i64>,
    indexnow: Option<tor_search::repositories::indexnow_diagnostics::IndexNowDiagnostics>,
}

pub(super) struct Snapshot {
    runtime: [Observation; Worker::ALL.len()],
    pub queues: Queues,
}

impl Snapshot {
    pub(super) fn capture() -> Self {
        Self {
            runtime: worker_runtime::snapshot(),
            queues: Queues::default(),
        }
    }
}

impl Default for Snapshot {
    fn default() -> Self {
        Self::capture()
    }
}

pub(super) async fn queues(catalog: &PgCatalog, timeout: Duration) -> Queues {
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let imports = PgImportJobs::new(pool.clone());
    let author = PgAuthoring::new(pool.clone());
    let prefixes = PgGuestPrefix::new(pool.clone());
    let search = tor_search::PgSearch::new(pool);
    let (moderation, import, import_wait, schedule, guest, indexnow) = tokio::join!(
        tokio::time::timeout(timeout, accounts.diagnostic_overdue_count()),
        tokio::time::timeout(timeout, imports.diagnostic_pending_count()),
        tokio::time::timeout(timeout, imports.diagnostic_oldest_queued_age_seconds()),
        tokio::time::timeout(timeout, author.diagnostic_schedule_counts()),
        tokio::time::timeout(timeout, prefixes.diagnostic_pending_count()),
        tokio::time::timeout(timeout, search.indexnow_diagnostics()),
    );
    Queues {
        moderation: moderation.ok().and_then(Result::ok),
        import: import.ok().and_then(Result::ok),
        import_wait_seconds: import_wait.ok().and_then(Result::ok),
        schedule: schedule.ok().and_then(Result::ok),
        guest: guest.ok().and_then(Result::ok),
        indexnow: indexnow.ok().and_then(Result::ok),
    }
}

fn capped(value: Option<i64>) -> String {
    match value {
        Some(1001..) => "1001+".to_owned(),
        Some(n) if n >= 0 => n.to_string(),
        _ => "Нет измерения".to_owned(),
    }
}

fn due_age(value: Option<Option<i64>>) -> String {
    match value {
        Some(Some(seconds)) => format!("{} с после срока", seconds.max(0)),
        Some(None) => "нет заданий, срок которых наступил".to_owned(),
        None => "Нет измерения".to_owned(),
    }
}

pub(crate) fn age(now: Instant, timestamp: Option<Instant>) -> String {
    timestamp
        .map(|value| format!("{} с назад", now.saturating_duration_since(value).as_secs()))
        .unwrap_or_else(|| "Нет измерения".to_owned())
}

pub(crate) fn stale(now: Instant, observation: &Observation, limit: u64) -> bool {
    observation
        .last_cycle
        .or(observation.started)
        .is_some_and(|time| now.saturating_duration_since(time).as_secs() >= limit)
        || observation
            .active
            .is_some_and(|time| now.saturating_duration_since(time).as_secs() >= limit)
}

pub(crate) fn status_text(status: Status) -> &'static str {
    match status {
        Status::Unknown => "Нет локального свидетельства запуска",
        Status::StoppedByConfig => "Отключён настройкой",
        Status::DependenciesMissing => "Не выполнены условия запуска",
        Status::ReadinessUnavailable => "Проверка схемы или хранилища не пройдена",
        Status::Ready => "Готов к запуску; запуск не подтверждён",
        Status::Started => "Запущен в текущем процессе; см. наблюдения циклов",
    }
}

pub(super) fn render(snapshot: &Snapshot) -> String {
    let now = Instant::now();
    let mut html = String::from(
        "<section class=\"card\" aria-labelledby=\"worker-readiness\">
         <h2 id=\"worker-readiness\">Готовность фоновых обработчиков</h2>
         <p>Локальные наблюдения запуска и циклов. Не проверяют другие процессы или доступность S3.</p>",
    );
    let count = |status| {
        snapshot
            .runtime
            .iter()
            .filter(|row| row.status == status)
            .count()
    };
    write!(
        html,
        "<p>Реестр AVAIL: {}. Запуск отмечен: {}. Отключены: {}. Нет условий запуска: {}. Проверка не пройдена: {}. Готовы, запуск не подтверждён: {}. Нет свидетельства: {}.</p>",
        Worker::ALL.len(),
        count(Status::Started),
        count(Status::StoppedByConfig),
        count(Status::DependenciesMissing),
        count(Status::ReadinessUnavailable),
        count(Status::Ready),
        count(Status::Unknown),
    )
    .expect("write String");
    for worker in Worker::ALL {
        let row = &snapshot.runtime[worker as usize];
        let (key, name, dependencies, limit, queue) = match worker {
            Worker::Moderation => (
                "moderation",
                "Наблюдатель модерации",
                "Авторизация, PostgreSQL и журнал наблюдений",
                180,
                format!(
                    "Открытые наблюдения: {}",
                    capped(snapshot.queues.moderation)
                ),
            ),
            Worker::Covers => (
                "covers",
                "Обработка обложек",
                "PostgreSQL, приватный S3, схема модерации",
                95,
                "См. отдельные показатели обложек".to_owned(),
            ),
            Worker::Import => (
                "import",
                "Импорт глав",
                "Авторизация, PostgreSQL, S3 исходников и публикации",
                150,
                format!(
                    "Активные задания: {}. Самое старое ожидающее задание: {}",
                    capped(snapshot.queues.import),
                    match snapshot.queues.import_wait_seconds {
                        Some(Some(seconds)) => format!("{} с в очереди", seconds.max(0)),
                        Some(None) => "очередь пуста".to_owned(),
                        None => "Нет измерения".to_owned(),
                    },
                ),
            ),
            Worker::Schedule => (
                "schedule",
                "Отложенная публикация",
                "Авторизация, PostgreSQL, схема расписаний и хранилище",
                180,
                format!(
                    "Ручные задания: {}; наступившие расписания: {} (включая блокировки). \
                     Самое старое ручное задание: {}. Самое старое расписание: {}",
                    capped(snapshot.queues.schedule.as_ref().map(|row| row.manual_count)),
                    capped(snapshot.queues.schedule.as_ref().map(|row| row.cadence_due_count)),
                    due_age(snapshot.queues.schedule.as_ref().map(|row| row.oldest_manual_due_seconds)),
                    due_age(snapshot.queues.schedule.as_ref().map(|row| row.oldest_cadence_due_seconds)),
                ),
            ),
            Worker::GuestPrefix => (
                "guest-prefix",
                "Подготовка гостевых фрагментов",
                "Авторизация, PostgreSQL, FREE S3 и схема производных",
                90,
                format!("Незавершённые события: {}", capped(snapshot.queues.guest)),
            ),
            Worker::SecurityCleanup => (
                "security-cleanup",
                "Очистка данных безопасности",
                "PostgreSQL",
                360,
                "Удаление просроченных данных и обезличивание записей входа.".to_owned(),
            ),
            Worker::PreferenceCleanup => (
                "preference-cleanup",
                "Очистка предпочтений",
                "PostgreSQL",
                90,
                "Учитываются только просроченные настройки и команды.".to_owned(),
            ),
            Worker::AnalyticsRetirement => (
                "analytics-retirement",
                "Очистка устаревшей аналитики",
                "PostgreSQL",
                360,
                "До 256 строк за проход. Ноль удалений возможен при занятой блокировке.".to_owned(),
            ),
            Worker::ContextualBuild => (
                "contextual-build",
                "Подготовка рекомендаций",
                "PostgreSQL",
                90,
                "Обрабатываются только запущенные администратором сборки.".to_owned(),
            ),
            Worker::ScheduledTariff => (
                "scheduled-tariff",
                "Автоматическое открытие платных глав",
                "Проверенное чтение, S3-only публикация, PostgreSQL, гостевые фрагменты и SEO",
                180,
                "Локальные циклы; число открытых глав и лимиты определяются PostgreSQL."
                    .to_owned(),
            ),
            Worker::Ranking => (
                "ranking",
                "Доставка событий рейтинга",
                "Авторизация, PostgreSQL, подтверждённые завершения глав",
                180,
                "Размер очереди не измеряется; успешный проход не равен новому рейтингу."
                    .to_owned(),
            ),
            Worker::Achievements => (
                "achievements",
                "Доставка достижений",
                "Авторизация, PostgreSQL, журнал завершений",
                180,
                "Размер очереди не измеряется в этом разделе.".to_owned(),
            ),
            Worker::Referral => (
                "referral",
                "Восстановление реферальных регистраций",
                "Авторизация, PostgreSQL, журнал регистраций",
                180,
                "Размер очереди не измеряется; выбранные события не равны новым зачислениям."
                    .to_owned(),
            ),
            Worker::SocialNotifications => (
                "social-notifications",
                "Доставка уведомлений сайта",
                "Авторизация, PostgreSQL, события и квитанции доставки",
                180,
                "Размер очереди не измеряется; подтверждение чтения не проверяется."
                    .to_owned(),
            ),
            Worker::SupportCleanup => (
                "support-cleanup",
                "Очистка просроченных обращений поддержки",
                "Авторизация, PostgreSQL",
                3900,
                "Период один час, до 200 записей за проход.".to_owned(),
            ),
            Worker::ModerationBell => (
                "moderation-bell",
                "Уведомления о просроченной модерации",
                "Явное включение, авторизация, PostgreSQL, журнал наблюдений",
                180,
                "Только внутренние уведомления. Размер очереди не измеряется."
                    .to_owned(),
            ),
            Worker::SeoAnalytics => (
                "seo-analytics",
                "Импорт поисковой аналитики",
                "PostgreSQL, явное включение, настроенные провайдеры",
                360,
                "Завершение раунда не означает индексацию страниц.".to_owned(),
            ),
            Worker::MailHandoff => (
                "mail-handoff",
                "Подготовка почтовых заданий",
                "Авторизация, PostgreSQL, действующая конфигурация очереди",
                90,
                "Передача ссылок на задания; не отправка писем и не подтверждение SMTP.".to_owned(),
            ),
            Worker::G09Schedule => (
                "g09-schedule",
                "Сверка приватного хранилища",
                "Явное включение, PostgreSQL, приватный S3",
                1650,
                "Пауза 15 минут; до четырёх ограниченных проверок за раунд. Только LIST и HEAD.".to_owned(),
            ),
            Worker::DropPack => (
                "drop-pack",
                "Подготовка пакетов DROP",
                "Явный или согласованный зависимый запуск, PostgreSQL, FREE S3",
                360,
                "Прогресс — готовый кандидат пакета, не переключение читалки.".to_owned(),
            ),
            Worker::DropPlanner => (
                "drop-planner",
                "Планировщик пакетов DROP",
                "Явное включение, работающий PACK worker, PostgreSQL, FREE S3",
                360,
                "Прогресс — принятое задание, не публикация.".to_owned(),
            ),
            Worker::DropActivation => (
                "drop-activation",
                "Активация пакетов DROP",
                "Явное включение, PACK reader, PostgreSQL, FREE S3",
                360,
                "Уже активный пакет не считается новой активацией.".to_owned(),
            ),
            Worker::FlowAggregate => (
                "flow-aggregate",
                "Агрегированные сигналы FLOW",
                "PostgreSQL, ограниченные отчёты владельцев данных",
                180,
                "Записанный раунд может содержать недоступные измерения.".to_owned(),
            ),
            Worker::FlowPublicPages => (
                "flow-public-pages",
                "Проверки публичных страниц FLOW",
                "PostgreSQL, при наличии настроенного origin — публичная проверка",
                180,
                "Запись наблюдения не подтверждает доступность всех проверенных страниц.".to_owned(),
            ),
            Worker::IndexNow => (
                "indexnow",
                "Подготовка уведомлений IndexNow",
                "Явное включение, PostgreSQL, публичный SEO; для глав — проверенный источник",
                90,
                "Сверка публичных изменений; внешняя доставка учитывается отдельно.".to_owned(),
            ),
            Worker::IndexNowSender => (
                "indexnow-sender",
                "Доставка уведомлений IndexNow",
                "Отдельное включение, точный HTTPS-ключ, публичный SEO и очередь",
                120,
                indexnow::summary(snapshot.queues.indexnow.as_ref()),
            ),
            Worker::ChapterSeo => (
                "chapter-seo",
                "Подготовка индексации глав",
                "Авторизация, PostgreSQL, FREE S3 и схема SEO-доказательств",
                90,
                "Продвижение обхода не равно числу индексируемых глав; карта и доступность проверяются отдельно."
                    .to_owned(),
            ),
        };
        write!(
            html,
            "<div data-worker=\"{key}\"><h3>{name}</h3><p>{}</p><p class=\"muted\">{dependencies}</p><p>{queue}</p>",
            status_text(row.status),
        )
        .expect("write String");
        if worker == Worker::Import
            && matches!(
                row.status,
                Status::DependenciesMissing | Status::ReadinessUnavailable
            )
        {
            html.push_str(
                "<p>После устранения причины перезапустите TOR, чтобы обработчик начал работу.</p>",
            );
        }
        if row.status != Status::Started || worker == Worker::Covers {
            html.push_str("</div>");
            continue;
        }
        maintenance::render(&mut html, row);
        let warning = stale(now, row, limit) || row.consecutive_errors >= 3;
        if let Some(active) = row.active {
            write!(
                html,
                "<p>Текущий цикл начат: {}</p>",
                age(now, Some(active)),
            )
            .expect("write String");
        }
        if warning {
            html.push_str("<p role=\"alert\">Длительное отсутствие завершения цикла или повторные ошибки; требуется проверка.</p>");
        }
        write!(
            html,
            "<dl><dt>Завершено циклов</dt><dd>{}</dd>
             <dt>Циклы с продвижением</dt><dd>{}</dd>
             <dt>Повторы</dt><dd>{}</dd><dt>Ошибки</dt><dd>{}</dd>
             <dt>Тайм-ауты</dt><dd>{}</dd>
             <dt>Последнее завершение</dt><dd>{}</dd>
             <dt>Последний цикл без технической ошибки</dt><dd>{}</dd>
             <dt>Последний цикл с продвижением</dt><dd>{}</dd></dl></div>",
            row.cycles,
            row.progress,
            row.retries,
            row.failures,
            row.timeouts,
            age(now, row.last_cycle),
            age(now, row.last_ok),
            age(now, row.last_progress),
        )
        .expect("write String");
    }
    html.push_str("<p class=\"muted\">Счётчики ограничены текущим процессом. Цикл с продвижением не равен опубликованной главе. Очереди ограничены 1001 строкой (1001+ — нижняя граница), недоступные измерения не заменяются нулём.</p></section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_queue_is_not_zero_and_cap_is_a_lower_bound() {
        assert_eq!(capped(None), "Нет измерения");
        assert_eq!(capped(Some(0)), "0");
        assert_eq!(capped(Some(1001)), "1001+");
        let text = render(&Snapshot {
            runtime: [Observation::EMPTY; Worker::ALL.len()],
            queues: Queues::default(),
        });
        assert!(text.contains("Готовность фоновых обработчиков"));
        assert_eq!(text.matches("data-worker=").count(), Worker::ALL.len());
        assert!(text.contains(&format!("Нет свидетельства: {}", Worker::ALL.len())));
        assert!(!text.contains("user_id"));
        assert!(text.contains("Нет локального свидетельства запуска"));
    }

    #[test]
    fn recent_import_cycle_does_not_hide_an_old_waiting_job() {
        let mut runtime = [Observation::EMPTY; Worker::ALL.len()];
        runtime[Worker::Import as usize] = Observation {
            status: Status::Started,
            last_cycle: Some(Instant::now()),
            cycles: 1,
            ..Observation::EMPTY
        };
        let html = render(&Snapshot {
            runtime,
            queues: Queues {
                import: Some(1),
                import_wait_seconds: Some(Some(3600)),
                ..Queues::default()
            },
        });
        assert!(html.contains("Самое старое ожидающее задание: 3600 с в очереди"));
        assert!(html.contains("Последнее завершение</dt><dd>"));
        assert!(!html.contains("перезапустите TOR"));
    }

    #[test]
    fn schedule_ages_distinguish_empty_from_unavailable() {
        let html = render(&Snapshot {
            runtime: [Observation::EMPTY; Worker::ALL.len()],
            queues: Queues {
                schedule: Some(ScheduleDiagnostics {
                    manual_count: 2,
                    cadence_due_count: 0,
                    oldest_manual_due_seconds: Some(3600),
                    oldest_cadence_due_seconds: None,
                }),
                ..Queues::default()
            },
        });
        assert!(html.contains("Самое старое ручное задание: 3600 с после срока"));
        assert!(html.contains("Самое старое расписание: нет заданий, срок которых наступил"));
        assert_eq!(due_age(None), "Нет измерения");
    }

    #[test]
    fn chapter_seo_status_is_local_and_never_claims_indexed_chapters() {
        let now = Instant::now();
        let mut runtime = [Observation::EMPTY; Worker::ALL.len()];
        runtime[Worker::ChapterSeo as usize] = Observation {
            status: Status::Started,
            started: Some(now),
            last_cycle: Some(now),
            last_progress: Some(now),
            cycles: 4,
            progress: 1,
            retries: 3,
            consecutive_errors: 3,
            ..Observation::EMPTY
        };
        let html = render(&Snapshot {
            runtime,
            queues: Queues::default(),
        });
        let row = html
            .split_once("<div data-worker=\"chapter-seo\">")
            .unwrap()
            .1
            .split_once("</div>")
            .unwrap()
            .0;
        assert!(row.contains("Циклы с продвижением</dt><dd>1"));
        assert!(row.contains("Повторы</dt><dd>3"));
        assert!(row.contains("role=\"alert\""));
        assert!(row.contains("не равно числу индексируемых глав"));
        assert!(!row.contains("chapter_id"));
        assert!(!row.contains("render_generation"));
    }

    #[test]
    fn stopped_and_stale_worker_are_not_reported_as_healthy() {
        let now = Instant::now();
        let mut runtime = [Observation::EMPTY; Worker::ALL.len()];
        runtime[Worker::Covers as usize].status = Status::StoppedByConfig;
        runtime[Worker::Import as usize] = Observation {
            status: Status::Started,
            started: now.checked_sub(Duration::from_secs(160)),
            ..Observation::EMPTY
        };
        let row = &runtime[Worker::Import as usize];
        assert!(stale(now, row, 150));
        let html = render(&Snapshot {
            runtime,
            queues: Queues::default(),
        });
        assert!(html.contains("Отключён настройкой"));
        assert!(html.contains("role=\"alert\""));
        assert!(html.contains("Последний цикл с продвижением</dt><dd>Нет измерения"));
    }
}
