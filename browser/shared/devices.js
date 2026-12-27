"use strict";

/**
 * Where a selection can be sent: the devices paired in the app, else the phone whose address is in the settings, which
 * has no id or name here.
 */
function sendTargets(devices, phone) {
  const paired = (devices || []).filter((d) => d && d.id && d.name).map(({ id, name }) => ({ id, name }));
  if (paired.length) return paired;
  return phone ? [{ id: null, name: null }] : [];
}

const PHONE_MENU = "saganak-phone-";

/** The context menu's rows for sending a `kind` ("link" or "media"); several devices get a menu of their own. */
function sendMenu(targets, kind) {
  const id = PHONE_MENU + kind;
  if (!targets.length) return [];
  if (!targets[0].id) return [{ id, message: "menuPhone" }];
  if (targets.length === 1) return [{ id: `${id}:${targets[0].id}`, message: "menuSendTo", name: targets[0].name }];
  return [{ id, message: "menuDevice" }, ...targets.map((t) => ({ id: `${id}:${t.id}`, parentId: id, title: t.name }))];
}

/** What a clicked row sends and where, with a null device for the phone in the settings; null for other rows. */
function clickedSend(menuId) {
  const text = String(menuId);
  if (!text.startsWith(PHONE_MENU)) return null;
  const [kind, device] = text.slice(PHONE_MENU.length).split(":");
  return { kind, device: device || null };
}

const SEND_ERRORS = { device: "errDevice", full: "errDeviceFull" };

/** The message key for why the app didn't take something for a device, or null for other errors. */
function sendErrorKey(error) {
  return Object.hasOwn(SEND_ERRORS, error || "") ? SEND_ERRORS[error] : null;
}

if (typeof module !== "undefined") module.exports = { sendTargets, sendMenu, clickedSend, sendErrorKey };
