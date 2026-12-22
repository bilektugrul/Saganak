"use strict";

/**
 * The magnet link a click opens, or null. Only a real click by the user counts, not one a page's script makes, and
 * clicks with a modifier stay with the browser.
 */
function clickedMagnet(e) {
  if (!e.isTrusted || e.defaultPrevented || e.button !== 0 || e.altKey || e.shiftKey || e.ctrlKey || e.metaKey) return null;
  const link = e.composedPath().find((n) => n && n.tagName === "A" && n.href);
  return link && /^magnet:\?/i.test(link.href) ? link.href : null;
}

/** Whether the app wants magnet links: it takes torrents and the user didn't leave magnets to the browser. */
function takesMagnets(settings, capabilities) {
  return !!(settings.takeover && capabilities && capabilities.torrent && !capabilities.leaveMagnets);
}

if (typeof module !== "undefined") module.exports = { clickedMagnet, takesMagnets };
