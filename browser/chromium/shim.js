// Chrome, Edge and Brave name the extension API "chrome" (newer ones also "browser") and the context menu API
// "contextMenus"; the shared code uses Firefox's "browser" and "menus".
if (typeof globalThis.browser === "undefined") globalThis.browser = chrome;
if (!browser.menus && browser.contextMenus) {
  try {
    browser.menus = browser.contextMenus;
  } catch {
    globalThis.browser = new Proxy(browser, { get: (target, key) => (key === "menus" ? target.contextMenus : target[key]) });
  }
}
