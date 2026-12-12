// Anonymous mail scanners cannot consume a proof in automatic mode.
(function () {
  'use strict';
  const code = window.location.hash.slice(1);
  window.history.replaceState(null, '', '/confirm-email');
  const input = document.getElementById('email-proof');
  const form = document.getElementById('email-confirm-form');
  const status = document.getElementById('email-confirm-status');
  if (!input || !form || !status || !/^[A-Za-z0-9_-]{43}$/.test(code)) return;
  input.value = code;
  const csrf = form.elements.namedItem('csrf_token');
  const button = form.querySelector('button[type="submit"]');
  if (!csrf || !button || typeof fetch !== 'function' || typeof AbortController !== 'function') return;
  input.readOnly = true;
  button.disabled = true;
  status.textContent = 'Проверяем ссылку…';
  const controller = new AbortController();
  const timer = window.setTimeout(() => controller.abort(), 10000);
  const payload = new URLSearchParams({ token: code, csrf_token: csrf.value, mode: 'automatic' });
  fetch('/confirm-email', {
    method: 'POST',
    credentials: 'same-origin',
    redirect: 'error',
    cache: 'no-store',
    body: payload,
    signal: controller.signal
  }).then(reply => {
    if (reply.status === 204) {
      input.value = '';
      form.hidden = true;
      document.getElementById('email-confirm-help').hidden = true;
      document.getElementById('email-confirm-next').hidden = false;
      status.textContent = 'Адрес электронной почты подтверждён.';
    } else if (reply.status === 401) {
      status.textContent = 'Нажмите «Подтвердить почту», чтобы продолжить без входа.';
    } else if (reply.status === 422) {
      status.textContent = 'Ссылка устарела, уже использована или относится к другому аккаунту. Проверьте адрес в личном кабинете.';
    } else if (reply.status === 429) {
      status.textContent = 'Слишком много попыток. Попробуйте подтвердить адрес позже.';
    } else {
      status.textContent = 'Не удалось проверить ссылку. Проверьте статус почты в личном кабинете и повторите попытку позже.';
    }
  }).catch(() => {
    status.textContent = 'Не удалось получить ответ сервера. Проверьте результат или повторите вручную.';
  }).finally(() => {
    window.clearTimeout(timer);
    payload.delete('token');
    input.readOnly = false;
    button.disabled = false;
  });
})();
