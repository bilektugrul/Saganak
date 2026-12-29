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
// Not every Chrome sends the answer of a listener that returns a promise; every one takes it through sendResponse.
{
  const event = browser.runtime.onMessage;
  const add = event.addListener.bind(event);
  event.addListener = (listener) => add((msg, sender, sendResponse) => {
    const answer = listener(msg, sender);
    if (!answer || typeof answer.then !== "function") return undefined;
    answer.then(sendResponse, (e) => { console.warn("Sağanak:", e); sendResponse(); });
    return true;
  });
}
