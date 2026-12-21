# MIG-SAFETY-03 — полнота подтверждений и сохранение прав

## Ревью

Снимок Squawk [artifact 16837561242](https://github.com/calex794/tor/actions/runs/49448231065/artifacts/16837561242).
Ревью main c20e71e75e5e64d7ab010090cb83abf35657ce0f.
Шесть дополнительных ban-drop-constraint предупреждений относятся
к расширению scopes в 202611089948, 202999100051, 202999100052,
202999100053, 202999100402, 202999100403; два ранее рассмотрены в
MIG-SAFETY-02 (202611109941 и 202999100600). Все восемь заменяют
sessions_step_up_proof_shape, не удаляют подтверждение без замены.
Не возвращать старый набор scopes: это отключило бы законные операции.

Дополнительно рассмотрены 5 предупреждений:
- 202611039537 (2): разделение ролей moderator/administrator в
  account_roles и account_role_events. Расширение enum не является
  предоставлением административных прав; сохранять проверки полномочий.
- 202611047321 (2): immutable moderation decisions расширены draft/published;
  это расширение аудита, не обход модерационного допуска.
- 202611059473 (1): ordinary_deleted отличается от hard/legal deletion;
  новая lifecycle state требует timestamp и nonpublic visibility.
  Не возвращать старый CHECK: обычное снятие книги с продажи не должно
  отзывать купленные исторические версии.

Прочитаны direct purchase policy 202610270008, immutable first-grant
evidence 202610310271, historical anchors 202999100002 и tariff binding
202999100904. Retention и materialization predicates не создают entitlement;
точный актор, purchase, chapter, version и hard denial проверяются отдельно.
Не менять purchase/retention guards без сквозных отрицательных испытаний.
Это выборочное ревью, не доказательство корректности всех reader paths.

## Дефект и исправление

PostgreSQL CHECK принимает TRUE или UNKNOWN. При присутствующем
step_up_proof_hash и NULL в scope, resource_id, revision, payload_digest
или expires_at старый CHECK может вернуть UNKNOWN. Это неполная
запись подтверждения, а не доказанный обход публичной авторизации.
В просмотренных refund approval, refund rejection, payout posting и
S3 step-up consumers сравниваются точные поля и NULL не даёт разрешения
(COALESCE(..., FALSE) либо условие WHERE).

Новое проверяемое ограничение требует все пять полей при наличии hash.
Существующий CHECK сохраняет:
- разрешённые 10 scopes, положительные resource/revision, 32-байтные hash/digest;
- обязательный issued_at, окно не более пяти минут;
- полностью пустой proof и необязательный used_at до использования.
Ограничение не зависит от списка scopes и сохраняется при его расширении.
Не изменять опубликованные SQLx файлы и не подменять отсутствие proof
значениями по умолчанию. Если в установленной БД найден неполный proof,
остановить миграцию и отдельно согласовать безопасное аннулирование;
не синтезировать токены/подтверждения и не редактировать SQLx ledger.

До применения на заполненной БД оператор может проверить число строк:

```sql
SELECT count(*) FROM public.sessions
WHERE step_up_proof_hash IS NOT NULL
AND (step_up_scope IS NULL OR step_up_resource_id IS NULL
  OR step_up_revision IS NULL OR step_up_payload_digest IS NULL
  OR step_up_expires_at IS NULL);
```

Проверить окно обслуживания и стоимость валидации sessions;
fresh installation не доказывает время блокировки на retained DB.

## Регрессия

Дополнить уже обязательный s039_password_step_up_is_session_bound_and_posted_only_once:
после настоящего выпуска proof через accounts отклонить пять отдельных
UPDATE с NULL, потребовать SQLSTATE 23514 и точное имя нового CHECK.
Откатить каждую попытку. Затем существующий тест должен выполнить
законную выплату, проверить единственную проводку, replay, несовпадающий
payload и отзыв роли. Тест использует disposable tor_ci; новый workflow
не нужен. CI требуется для приёмки. Не изменять реальные сессии/VPS.
