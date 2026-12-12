"use strict";

const $ = (id) => document.getElementById(id);
const FIELDS = Object.keys(DEFAULT_SETTINGS);

function show(settings) {
  for (const key of FIELDS) {
    const el = $(key);
    if (el.type === "checkbox") el.checked = settings[key];
    else el.value = String(settings[key]);
  }
}

function read() {
  const settings = {};
  for (const key of FIELDS) {
    const el = $(key);
    settings[key] = el.type === "checkbox" ? el.checked
      : typeof DEFAULT_SETTINGS[key] === "number" ? Math.max(0, Number(el.value) || 0)
      : el.value.trim();
  }
  return settings;
}

let timer = null;
async function save() {
  await saveSettings(read());
  $("saved").textContent = "Kaydedildi";
  clearTimeout(timer);
  timer = setTimeout(() => { $("saved").textContent = ""; }, 1500);
}

(async () => {
  if (await onAndroid) {
    $("phoneTitle").textContent = "Bu telefondaki Sağanak";
    $("phoneHelp").textContent = "Sağanak → Ayarlar → Ağ → \"Bilgisayardan bağlantı al\" açılınca gösterilen kodu girin. Adres boş kalabilir; eklenti bu telefondaki uygulamaya bağlanır.";
    $("phoneAddress").placeholder = "127.0.0.1:48733";
  }
  show(await loadSettings());
  for (const key of FIELDS) $(key).addEventListener("change", save);
  $("phoneTest").onclick = async () => {
    $("phoneResult").textContent = "Deneniyor…";
    const res = await browser.runtime.sendMessage({ type: "phone-ping", settings: read() });
    $("phoneResult").textContent = res.ok ? `Bağlandı: ${res.name} (Sağanak ${res.version})` : `Bağlanılamadı: ${res.error}`;
  };
  $("reset").onclick = async () => {
    show(DEFAULT_SETTINGS);
    await save();
  };
})();
