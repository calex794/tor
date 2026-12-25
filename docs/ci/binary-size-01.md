# BINARY-SIZE-01 — advisory lab

Цель: уменьшение размеров исполняемых файлов без слепого ухудшения
производительности и без изменения работающего сайта.

- BINARY-SIZE-01 (PR #2050, [run 51713397823](https://github.com/calex794/tor/actions/runs/51713397823))
  завершил первую серию. BINARY-SIZE-02 запускает пять парных lane на PR:
  fat и thin-cgu1 для подтверждения результата, opt2, size-s, size-z —
  уровни 2/s/z с тем же Thin LTO + CGU 1 + strip symbols.
  Thin LTO без CGU 1 остаётся доступен вручную.
- Обычный workflow_dispatch позволяет выбрать любую lane, включая opt2,
  size-s, size-z или all. Каждая lane сравнивает собственный baseline,
  post-link strip и один кандидат на **одном** Ubuntu 24.04 runner-е.
  Не сравнивать абсолютные скорости между разными runner-ами.
- Профиль production в Cargo.toml и путь настоящей поставки остаются
  неизменными. Используется тот же штатный build_tor_production_web.sh,
  locked Cargo.lock, полный S3 feature set, SHA и capability witness.
- Сравниваются tor-web, tor-migrate, tor-trace-store и tor-security.
  Размер основного выпуска считается без отдельно устанавливаемого tor-security.
  Strip — копия исходного baseline, не новая компиляция.
- Сначала cargo fetch; затем холодные компиляции без target/cache.
  Одинаковое ограничение в 2 параллельных задания Cargo.
  GNU time фиксирует wall time, CPU time и максимальный RSS дочернего
  процесса; это **не** сумма памяти всех компиляторов.
- Временная нативная PostgreSQL 18, 10 000 синтетических книг, отдельные
  CI-роли, никакого Docker, VPS, реальной базы или S3-доступа.
  Каждому HTTP-прогону возвращается одинаковый шаблон базы; migrator
  проверяется повторным применением миграций.
- Три раунда с циклически меняющимся порядком baseline/strip/candidate,
  отдельный старт сервера, одинаковая разминка 1600 GET, 8 закрытых клиентов,
  24 000 GET-запросов на прогон (72 000 на профиль), 216 000 измеренных
  запросов на lane. Измеряем RPS, P50/P95/P99, старт, RSS, CPU процесса
  tor-web на 1000 запросов и min/max каждого из трёх прогонов.
  Только гостевой каталог и страницы книг: это не полная функциональная
  приёмка платных глав, чтения, S3 и боевой нагрузки.
- Артефакты на 14 дней: JSON сырых измерений, агрегаты, размеры ELF-секций,
  динамические зависимости, крупнейшие символы, cargo tree -d и feature
  tree, логи компиляции. Исполняемые файлы не публикуются и не подписываются.
- Любая ошибка сборки, миграций или HTTP оставляет lane неуспешной; это
  диагностический результат, не доказательство пригодности кандидата.
  Не менять production profile по одной удачной сборке или по одному
  прогону. Отдельно проверять совместимость, полный CI, latency/throughput
  и расход памяти выбранного кандидата. Изменения зависимостей
  (включая AWS features) — отдельная следующая стадия после измерений.

## Результаты BINARY-SIZE-01 (25.12.2026)

| Profile | Release MiB | Web MiB | Relative RPS | Relative peak RSS |
|---|---:|---:|---:|---:|
| Baseline | 96.82 | 86.84 | 100% | 100% |
| Post-link strip | 70.69 | 62.58 | See paired lane | See paired lane |
| Thin LTO | 72.77 | 64.64 | +0.4% | -0.1% |
| Fat LTO | 59.15 | 52.20 | +2.0% | -9.9% |
| Thin LTO + CGU 1 | 57.57 | 50.59 | +1.1% | -17.7% |

Each candidate's percentages are relative to its own runner's baseline.
The first experiment had only 800 measured GETs per replicate, so the small
throughput differences are not evidence of a reliable speedup. The second
stage extends the request count thirtyfold. No production profile is selected
until sustained measurements and subsequent full functional acceptance.
