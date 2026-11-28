// A mail-link fragment never becomes an HTTP URL, storage item or redirect.
// Only fill the manual form; never submit it or make an automatic request.
(function () {
  'use strict';
  const code = window.location.hash.slice(1);
  window.history.replaceState(null, '', '/confirm-email');
  const input = document.getElementById('email-proof');
  if (input && /^[A-Za-z0-9_-]{43}$/.test(code)) {
    input.value = code;
  }
})();
