// The texts of a page in the user's language. `messages.js`, loaded before this,
// is made by src/i18n.rs from locales/*.json.

const plural = new Intl.PluralRules(KNACKPAD_I18N.language);

/** A text; `{name}` in it stands for a value. `n` also picks the plural form. */
function t(key, values = {}) {
  const entry = KNACKPAD_I18N.messages[key] ?? key;
  const text = typeof entry === "string" ? entry : (entry[plural.select(values.n)] ?? entry.other);
  return text.replace(/\{(\w+)\}/g, (all, name) => values[name] ?? all);
}

document.documentElement.lang = KNACKPAD_I18N.language;
for (const node of document.querySelectorAll("[data-i18n]")) node.textContent = t(node.dataset.i18n);
for (const name of ["title", "placeholder", "aria-label"]) {
  for (const node of document.querySelectorAll(`[data-i18n-${name}]`)) {
    node.setAttribute(name, t(node.getAttribute(`data-i18n-${name}`)));
  }
}
