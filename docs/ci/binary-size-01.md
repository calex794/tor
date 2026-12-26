# BINARY-SIZE-01 — advisory lab

Цель: уменьшение размеров исполняемых файлов без слепого ухудшения
производительности и без изменения работающего сайта.

- BINARY-SIZE-01 (PR #2050, [run 51713397823](https://github.com/calex794/tor/actions/runs/51713397823))
  завершил первую серию. BINARY-SIZE-02 завершил пять парных lane
  fat, thin-cgu1, opt2, size-s и size-z в run 51717274896.
  После полного sweep обычное изменение harness запускает один контрольный
  thin-cgu1 lane; повтор полного sweep остаётся доступен вручную через all.
  Это экономит повторные холодные компиляции; обязательный Integration CI
  не меняется.
- Обычный workflow_dispatch позволяет выбрать любую lane, включая opt2,
  size-s, size-z или all. Каждая lane сравнивает собственный baseline,
  post-link strip и один кандидат на **одном** Ubuntu 24.04 runner-е.
  Не сравнивать абсолютные скорости между разными runner-ами.
- Лаборатория не меняет профиль production в Cargo.toml и путь поставки.
  Эталон явно фиксирует исходные release defaults (opt-level=3, lto=false,
  codegen-units=16, strip=debuginfo, panic=unwind и прочие параметры REFERENCE).
  Кандидаты переопределяют только свои параметры. Проверка отклоняет новые
  release.package/build-override без явного пересмотра методики.
  Даже если production перейдёт на Thin LTO, baseline не изменится.
  Используется тот же штатный build_tor_production_web.sh,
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

## Поправка к эталону (26.12.2026)

При `debug=0` и незаданном `strip` [Cargo с версии 1.77](https://doc.rust-lang.org/cargo/CHANGELOG.html#cargo-177-2024-03-21)
удаляет отладочные данные стандартной библиотеки. В явной конфигурации
эталона `strip=none` сохранял их. Теперь `strip=debuginfo` воспроизводит
прежнее поведение независимо от текущего профиля выпуска. Перед измерениями
проверяем отчёт `readelf -SW` каждого из четырёх исходных бинарников.
Секции `.text` и `.symtab` обязательны. Секции `.debug_*` и `.zdebug_*`
останавливают сравнение. Для контрольной копии и кандидатов сохраняется
полное удаление символов.

В [прогоне 51844040908](https://github.com/calex794/tor/actions/runs/51844040908/job/160281218002)
три файла основного пакета содержали суммарно 16 104 083 байта (15,36 МиБ)
секций `.debug_*`. Поэтому 112,48 МиБ завышают размер исходного выпуска.
В [сборке main 1591f867](https://github.com/calex794/tor/actions/runs/51843898183/job/160281459889)
эти три файла занимали 101 710 352 байта (97,00 МиБ). Внутри прогона
сравнимы контрольная копия без символов (70,80 МиБ) и Thin LTO с одной
единицей кодогенерации (57,65 МиБ). Разница составляет 18,6%.
Повторное измерение с исправленным эталоном нужно для парной оценки
полного выигрыша. Профиль рабочего выпуска эта поправка не меняет.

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

## Результаты BINARY-SIZE-02 (25.12.2026)

[Run 51717274896](https://github.com/calex794/tor/actions/runs/51717274896):
5/5 advisory lanes SUCCESS; 1,080,000 measured synthetic guest GETs.

| Profile | Release MiB | Web MiB | CPU/1k GET | Peak process RSS | RPS |
|---|---:|---:|---:|---:|---:|
| Baseline | 96.82 | 86.84 | reference | reference | reference |
| Fat LTO | 59.15 | 52.20 | -7.4% | -9.1% | +1.9% |
| Thin LTO + CGU 1 | 57.57 | 50.59 | -6.2% | -17.7% | +5.2% |
| OPT-2 + Thin + CGU 1 | 55.36 | 49.03 | -7.0% | -17.8% | +4.7% |
| Size-s | 40.58 | 35.43 | +26.9% | -28.2% | -9.6% |
| Size-z | 38.20 | 33.04 | +56.6% | -29.5% | -20.1% |

Reject s/z for tor-web: the CPU/throughput cost outweighs additional
size savings. Candidate Thin LTO + CGU 1 (opt-level 3) is under separate
acceptance in #2053; do not infer production performance from this dataset.
The two earlier Integration CI failures on #2051 were not caused by an
application/profile change; REC13 diagnostics #2052 are now in main.
Do not bypass the required CI gate.
