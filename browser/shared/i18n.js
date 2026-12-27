"use strict";

/** The chosen language as the background keeps it, or null while the browser's own is used. */
let texts = null;

const textsReady = browser.storage.local.get("texts").then((r) => { texts = r.texts || null; }, () => {});
browser.storage.onChanged.addListener((changes, area) => {
  if (area === "local" && changes.texts) texts = changes.texts.newValue || null;
});

function i18n(key, ...subs) {
  const text = texts && texts.messages[key];
  if (text) return text.replace(/\$([$1-9])/g, (all, n) => (n === "$" ? "$" : String(subs[n - 1] ?? "")));
  return browser.i18n.getMessage(key, subs.map(String)) || key;
}

function decimal(text) {
  return text.replace(".", i18n("decimalSeparator"));
}

function localize(root) {
  document.documentElement.lang = texts ? texts.code : browser.i18n.getUILanguage();
  document.documentElement.dir = texts && texts.rtl ? "rtl" : "";
  for (const el of root.querySelectorAll("[data-i18n]")) el.textContent = i18n(el.dataset.i18n);
  for (const el of root.querySelectorAll("[data-i18n-title]")) el.title = i18n(el.dataset.i18nTitle);
  for (const el of root.querySelectorAll("[data-i18n-placeholder]")) el.placeholder = i18n(el.dataset.i18nPlaceholder);
  for (const el of root.querySelectorAll("[data-i18n-aria]")) el.setAttribute("aria-label", i18n(el.dataset.i18nAria));
}
