// NEwBOO E-08: AJAX send, retry identity, older prepend and visible polling.
(() => {
  'use strict';
  // Group pages share the existing mail asset; private mail stays separate.
  const group = document.getElementById('group-messages');
  if (group) {
    const older = document.getElementById('group-load-older');
    const status = document.getElementById('group-live-status');
    const valid = value => /^[1-9]\d*$/.test(value);
    const newer = (a, b) => a.length > b.length || (a.length === b.length && a > b);
    let last = group.dataset.lastId || '0';
    if (!/^(0|[1-9]\d*)$/.test(last)) last = '0';
    let timer, busy = false, stopped = false;
    const known = () => new Set(Array.from(
      group.querySelectorAll('[data-message-id]'), el => el.dataset.messageId
    ));
    function add(messages, prepend) {
      const ids = known();
      const fragment = document.createDocumentFragment();
      for (const message of messages) {
        const id = String(message.id);
        if (!valid(id) || ids.has(id)) continue;
        ids.add(id);
        const card = document.createElement('article');
        card.className = 'mail-message mail-message--' + (String(message.sender_id) === group.dataset.actorId ? 'outgoing' : 'incoming');
        card.dataset.messageId = id;
        const sender = document.createElement('strong');
        sender.textContent = String(message.sender_id) === group.dataset.actorId
          ? 'Вы' : String(message.sender_name || '');
        const body = document.createElement('p');
        body.className = 'mail-message-body';
        body.textContent = String(message.text || '');
        card.append(sender, body);
        fragment.append(card);
        if (!prepend && newer(id, last)) last = id;
      }
      if (prepend) group.insertBefore(
        fragment, group.querySelector('[data-message-id]') || older
      );
      else group.insertBefore(fragment, older);
    }
    async function request(params) {
      const response = await fetch(
        '/mail/groups/' + encodeURIComponent(group.dataset.groupId) +
        '/messages?' + params, {
          credentials: 'same-origin', cache: 'no-store',
          headers: { Accept: 'application/json' }
        }
      );
      if (response.status === 401 || response.status === 404) {
        stopped = true;
        status.textContent = 'Доступ к группе закрыт. Обновите страницу.';
        throw new Error('group-access-revoked');
      }
      if (!response.ok) throw new Error('group-request');
      return response.json();
    }
    function schedule(delay = 3000) {
      clearTimeout(timer);
      if (!stopped) timer = setTimeout(poll, delay);
    }
    async function poll() {
      if (busy) { schedule(); return; }
      if (document.hidden) { schedule(10000); return; }
      busy = true;
      try {
        const data = await request(new URLSearchParams({
          after_id: last, limit: '50'
        }));
        add(data.messages || [], false);
        status.textContent = '';
      } catch (_) {
        if (!stopped) status.textContent = 'Не удалось получить новые сообщения.';
      } finally {
        busy = false;
        schedule();
      }
    }
    if (older) older.addEventListener('click', async event => {
      event.preventDefault();
      if (older.dataset.loading === 'true') return;
      older.dataset.loading = 'true';
      try {
        const data = await request(new URLSearchParams({
          before_id: older.dataset.beforeId, limit: '50'
        }));
        const messages = data.messages || [];
        add(messages, true);
        if (!data.has_more_older || messages.length === 0) older.remove();
        else older.dataset.beforeId = data.oldest_message_id;
      } catch (_) {
        if (!stopped) status.textContent = 'Не удалось загрузить историю группы.';
      } finally {
        older.dataset.loading = 'false';
      }
    });
    document.addEventListener('visibilitychange', () => {
      if (!document.hidden) schedule(250);
    });
    schedule(250);
    return;
  }

  const list = document.getElementById('mail-messages');
  if (!list) return;
  const form = document.querySelector('[data-mail-compose]');
  const status = document.getElementById('mail-status');
  const error = document.getElementById('mail-send-error');
  const older = document.getElementById('mail-load-older');
  const latest = document.getElementById('mail-latest');
  const scrollToLatest = () => { list.scrollTop = list.scrollHeight; };
  const followsLatest = () => list.scrollHeight - list.scrollTop - list.clientHeight <= 48;
  if (!location.hash) scrollToLatest();
  // PostgreSQL BIGINT IDs are decimal strings. Number silently rounds valid
  // values past 2^53 - 1, which can cause missed or duplicated poll results.
  const validId = id => /^[1-9]\d*$/.test(id);
  const newerId = (id, cursor) =>
    id.length > cursor.length || (id.length === cursor.length && id > cursor);
  let last = String(list.dataset.lastId || '0');
  if (!/^(0|[1-9]\d*)$/.test(last)) last = '0';
  let busy = false, timer;
  const ids = () => new Set(Array.from(list.querySelectorAll('[data-message-id]'), el => el.dataset.messageId));
  const card = (message) => {
    const article = document.createElement('article');
    article.className = 'mail-message mail-message--' + (String(message.sender_id) === list.dataset.actor ? 'outgoing' : 'incoming');
    article.dataset.messageId = String(message.id);
    const sender = document.createElement('strong');
    sender.textContent = String(message.sender_id) === list.dataset.actor ? 'Вы' : list.dataset.peerName;
    const body = document.createElement('p');
    body.className = 'mail-message-body';
    body.textContent = message.body_without_book_links ?? message.text;
    article.append(sender, body);
    for (const preview of (Array.isArray(message.book_previews) ? message.book_previews : [])) {
      // Only public links, or owner-only links with no public cover.
      const publicUrl = preview.url === '/books/' + preview.book_ref;
      const ownerUrl = preview.url === '/me/books/' + preview.book_ref &&
                       preview.cover_url === '';
      if (typeof preview.book_ref !== 'string' ||
          !/^[1-9]\d*$/.test(preview.book_ref) ||
          (!publicUrl && !ownerUrl)) continue;
      const link = document.createElement('a');
      link.className = 'mail-book-preview';
      link.dataset.mailBookPreview = preview.book_ref;
      link.href = preview.url;
      if (publicUrl && preview.cover_url === '/covers/' + preview.book_ref + '/card.webp') {
        const cover = document.createElement('img');
        cover.src = preview.cover_url;
        cover.alt = '';
        cover.loading = 'lazy';
        link.append(cover);
      }
      const title = document.createElement('span');
      title.textContent = preview.title;
      link.append(title);
      article.append(link);
    }
    const time = document.createElement('time');
    time.dateTime = message.created_at;
    time.textContent = message.created_at_display;
    article.append(time);
    return article;
  };
  function add(messages, prepend = false) {
    const following = followsLatest();
    const existing = ids();
    const fragment = document.createDocumentFragment();
    for (const message of messages) {
      const id = String(message.id);
      if (!validId(id) || existing.has(id)) continue;
      existing.add(id);
      fragment.append(card(message));
      if (!prepend && newerId(id, last)) last = id;
    }
    if (prepend) {
      const height = list.scrollHeight;
      list.prepend(fragment);
      list.scrollTop += list.scrollHeight - height;
    } else {
      list.insertBefore(fragment, latest);
      if (following) scrollToLatest();
    }
  }
  function schedule(delay = 3000) { clearTimeout(timer); timer = setTimeout(poll, delay); }
  async function get(query) {
    const response = await fetch('/mail/' + encodeURIComponent(list.dataset.conversation) + '/messages?' + query, {
      credentials: 'same-origin', cache: 'no-store', headers: { Accept: 'application/json' }
    });
    if (!response.ok) throw new Error('mail-request');
    return response.json();
  }
  async function poll() {
    if (busy) { schedule(); return; }
    if (document.hidden) { schedule(10000); return; }
    busy = true;
    try {
      const query = new URLSearchParams({limit: '50', after_id: String(last)});
      const data = await get(query);
      add(data.messages || []);
      status.textContent = data.blocked ? 'Новые сообщения заблокированы. Обновите страницу.' : '';
    } catch (_) { status.textContent = 'Связь прервана. Повторим получение сообщений.'; }
    finally { busy = false; schedule(); }
  }
  if (older) older.addEventListener('click', async event => {
    event.preventDefault();
    if (older.dataset.loading === 'true') return;
    older.dataset.loading = 'true';
    const query = new URLSearchParams({limit:'50', before_id: older.dataset.beforeId});
    try {
      const data = await get(query);
      const messages = data.messages || [];
      add(messages, true);
      if (!data.has_more_older || messages.length === 0) older.remove();
      else older.dataset.beforeId = data.oldest_message_id;
    } catch (_) { status.textContent = 'Не удалось загрузить предыдущие сообщения.'; }
    finally { older.dataset.loading = 'false'; }
  });
  if (form) form.addEventListener('submit', async event => {
    event.preventDefault();
    if (form.dataset.sending === 'true') return;
    const textarea = form.querySelector('[name="body"]');
    const clientId = form.querySelector('[name="client_message_id"]');
    const button = form.querySelector('[type="submit"]');
    if (!textarea.value.trim()) { error.hidden = false; error.textContent = 'Сообщение не может быть пустым.'; return; }
    if (!clientId.value) clientId.value = crypto.randomUUID();
    form.dataset.sending = 'true';
    button.disabled = true;
    error.hidden = true;
    try {
      const response = await fetch(form.action, {
        // Axum Form<T> accepts URL-encoded form bodies; raw FormData would send multipart.
        method: 'POST', body: new URLSearchParams(new FormData(form)), credentials: 'same-origin',
        headers: { Accept: 'application/json', 'X-Requested-With': 'fetch', 'Idempotency-Key': clientId.value }
      });
      if (!response.ok) throw new Error('http-' + response.status);
      const result = await response.json();
      if (!result.ok) throw new Error('invalid');
      add([result.message]);
      scrollToLatest();
      textarea.value = '';
      clientId.value = '';
      textarea.focus();
    } catch (_) {
      error.hidden = false;
      error.textContent = 'Не удалось отправить сообщение. Проверьте соединение и повторите.';
      // Preserve clientId so a retry returns the original message after timeout.
    } finally { button.disabled = false; form.dataset.sending = 'false'; }
  });
  document.addEventListener('visibilitychange', () => { if (!document.hidden) schedule(250); });
  schedule();
})();
