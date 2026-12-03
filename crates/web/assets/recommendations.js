'use strict';
// Compatibility asset for cached pages. Individual attribution is retired.
// Recommendation links and preference forms use their ordinary browser behavior.

// MATCH-03: optional local arithmetic for an administrative form only.
// No network, storage, tracking, submission interception or authority decisions.
for (const group of document.querySelectorAll('[data-testid="rec-shares-form"] [data-share-group]')) {
  const inputs = Array.from(group.querySelectorAll('input[type="number"]'));
  const output = group.querySelector('[data-share-sum]');
  const warning = group.querySelector('[data-share-warning]');
  if (!output || !warning || !inputs.length) continue;
  const update = () => {
    const values = inputs.map(input => input.valueAsNumber);
    const valid = values.every(value => Number.isInteger(value) && value >= 0 && value <= 100);
    const sum = valid ? values.reduce((total, value) => total + value, 0) : null;
    const invalid = sum !== 100;
    group.dataset.shareInvalid = String(invalid);
    output.textContent = sum === null ? '—' : sum + '%';
    warning.textContent = invalid ? 'Сумма должна равняться 100%; значения — от 0 до 100.' : '';
  };
  group.addEventListener('input', update);
  update();
}
