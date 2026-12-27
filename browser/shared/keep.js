"use strict";

/** What the app puts at the end of an address it gives back to the browser, so the download isn't taken over again. */
const KEEP_MARK = "#saganak-keep";

function keepsInBrowser(url) {
  return (url || "").endsWith(KEEP_MARK);
}

if (typeof module !== "undefined") module.exports = { keepsInBrowser };
