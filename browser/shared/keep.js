"use strict";

/** What the app puts at the end of an address it gives back to the browser, so the download isn't taken over again. */
const KEEP_MARK = "#saganak-keep";

function keepsInBrowser(url) {
  return (url || "").endsWith(KEEP_MARK);
}

/** Errors that mean nothing reached the app. */
const UNREACHED = ["app", "start", "timeout"];
const REFUSALS = { full: "errFull", items: "errItems", store: "errStore", reply: "errReply" };

/** The message key for why the app itself didn't take a download, or null for other errors. */
function refusalKey(error) {
  return Object.hasOwn(REFUSALS, error || "") ? REFUSALS[error] : null;
}

/** Whether the app has the download or refused it, so the browser shouldn't start it either. */
function reachedApp(error) {
  return !!error && !UNREACHED.includes(error);
}

/** What to say when a download or send from the context menu came to nothing, as a message key and its parts; else null. */
function menuFailure(res, device) {
  if (res.ok || res.via === "saganak" || (res.via === "firefox" && res.started)) return null;
  if (!res.via) return device ? ["deviceFailed", device, res.error] : ["phoneFailed", res.error];
  if (res.error) return ["downloadFailedReason", res.error];
  return [res.skipped ? "streamUnsupported" : "downloadFailed"];
}

if (typeof module !== "undefined") module.exports = { keepsInBrowser, refusalKey, reachedApp, menuFailure };
