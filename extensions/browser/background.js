/* Aether Downloader — MV3 background (Chrome / Edge / Brave / Firefox compatible) */
'use strict';

const HOST_NAME = 'com.aether.downloader';
const SUPPORTED_URL = /^(https?|ftps?|sftps?|wss?):/i;
const DIRECT_FILE = /\.(zip|rar|7z|tar|gz|tgz|xz|bz2|iso|dmg|exe|msi|apk|mp4|mkv|mov|webm|mp3|flac|wav|pdf|epub|docx?|xlsx?|pptx?|csv|bin|img|jar|deb|rpm|appimage)(\?.*)?$/i;

let nativePort = null;
let pending = new Map();
let seq = 0;
let lastError = null;
let browserName = 'browser';
let autoCaptureCache = null;

function detectBrowser() {
  const ua = navigator.userAgent;
  if (/Edg\//.test(ua)) return 'edge';
  if (/OPR\//.test(ua)) return 'opera';
  if (/Brave/.test(ua)) return 'brave';
  if (/Firefox/.test(ua)) return 'firefox';
  if (/Chrome/.test(ua)) return 'chrome';
  return 'browser';
}
browserName = detectBrowser();

function ensurePort() {
  if (nativePort) return nativePort;
  nativePort = chrome.runtime.connectNative(HOST_NAME);
  nativePort.onMessage.addListener((msg) => {
    if (!msg || msg._seq == null) return;
    const entry = pending.get(msg._seq);
    if (entry) {
      pending.delete(msg._seq);
      lastError = null;
      entry.resolve(msg);
    }
  });
  nativePort.onDisconnect.addListener(() => {
    nativePort = null;
    lastError = chrome.runtime.lastError ? chrome.runtime.lastError.message : 'Native host disconnected';
    for (const [, entry] of pending) {
      entry.reject(new Error(lastError || 'Native host disconnected'));
    }
    pending.clear();
  });
  return nativePort;
}

function sendNative(message) {
  return new Promise((resolve, reject) => {
    const id = ++seq;
    try {
      const port = ensurePort();
      pending.set(id, { resolve, reject });
      port.postMessage({ ...message, _seq: id });
      setTimeout(() => {
        if (pending.has(id)) {
          pending.delete(id);
          reject(new Error('连接 Aether 桌面端超时，请确认应用已启动'));
        }
      }, 8000);
    } catch (err) {
      lastError = String(err);
      reject(err);
    }
  });
}

function getSetting(key, fallback) {
  return new Promise((resolve) => {
    chrome.storage.local.get({ [key]: fallback }, (data) => resolve(data[key]));
  });
}

function setSetting(key, value) {
  return new Promise((resolve) => {
    chrome.storage.local.set({ [key]: value }, () => resolve(value));
  });
}

// Desktop settings are authoritative; local storage is the offline fallback.
// Cache the flag so download interception does not wait on a status round-trip.
async function getAutoCapture(force = false) {
  if (!force && autoCaptureCache !== null) return autoCaptureCache;
  const fallback = await getSetting('autoCapture', true);
  if (lastError) {
    autoCaptureCache = fallback;
    return fallback;
  }
  const res = await sendNative({ type: 'status' }).catch(() => null);
  const desktop = res && res.settings && res.settings.auto_capture_browser;
  if (typeof desktop === 'boolean') {
    await setSetting('autoCapture', desktop);
    autoCaptureCache = desktop;
    return desktop;
  }
  autoCaptureCache = fallback;
  return fallback;
}

// Collect the browser's cookies for the target URL so authenticated downloads
// (login-gated files, signed CDN links) carry the same session into Aether.
async function collectHeaders(url) {
  if (!/^https?:/i.test(url || '')) return null;
  try {
    const cookies = await new Promise((resolve, reject) => {
      chrome.cookies.getAll({ url }, (list) => {
        if (chrome.runtime.lastError) reject(new Error(chrome.runtime.lastError.message));
        else resolve(list || []);
      });
    });
    if (!cookies.length) return null;
    return { Cookie: cookies.map((c) => `${c.name}=${c.value}`).join('; ') };
  } catch (_) {
    return null;
  }
}

function noteCaptureFailure(reason) {
  setSetting('lastCaptureError', String(reason || 'Aether 未连接'));
  try {
    chrome.action.setBadgeText({ text: '!' });
    chrome.action.setBadgeBackgroundColor({ color: '#f59e0b' });
    chrome.action.setTitle({ title: `Aether 下载器 · 部分下载由浏览器接管（${reason}）` });
  } catch (_) { /* ignore */ }
}

function clearCaptureFailure() {
  setSetting('lastCaptureError', '');
  try {
    chrome.action.setBadgeText({ text: '' });
    chrome.action.setTitle({ title: 'Aether 下载器' });
  } catch (_) { /* ignore */ }
}

async function submitDownload(url, filename, tabId, referrerOverride = null) {
  if (!url || !SUPPORTED_URL.test(url)) return { ok: false, error: '不支持的协议' };
  const autoCapture = await getAutoCapture();
  if (!autoCapture && tabId == null) return { ok: false, error: '自动捕获已关闭' };
  let referrer = referrerOverride;
  if (!referrer && tabId != null) {
    try {
      const tab = await new Promise((resolve) => chrome.tabs.get(tabId, resolve));
      referrer = tab && tab.url ? tab.url : null;
    } catch (_) { /* ignore */ }
  }
  const headers = await collectHeaders(url);
  const response = await sendNative({
    type: 'download',
    url,
    filename: filename || null,
    browser: browserName,
    referrer,
    headers
  });
  return response;
}

/* Context menu: "Use Aether" for links and pages */
chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: 'aether-download-link',
      title: '使用 Aether 下载此链接',
      contexts: ['link']
    });
    chrome.contextMenus.create({
      id: 'aether-download-page',
      title: '使用 Aether 下载当前地址',
      contexts: ['page']
    });
  });
});

chrome.contextMenus.onClicked.addListener((info, tab) => {
  const url = info.linkUrl || (info.pageUrl && DIRECT_FILE.test(info.pageUrl) ? info.pageUrl : null);
  if (!url) return;
  submitDownload(url, null, tab ? tab.id : null).catch(() => {});
});

/* Warm up the cached capture flag on startup so the first download is not delayed */
getAutoCapture(true).catch(() => {});

/* Capture browser downloads */
if (chrome.downloads && chrome.downloads.onCreated) {
  chrome.downloads.onCreated.addListener((item) => {
    (async () => {
      const autoCapture = await getAutoCapture();
      if (!autoCapture || !item || !SUPPORTED_URL.test(item.url || '')) return;
      // Hand the URL + referrer + cookies to Aether; cancel the browser's own copy
      // on success so only one file is written. On failure, leave the browser's
      // download intact and show a friendly hint instead of silently dropping it.
      const res = await submitDownload(item.url, item.filename, null, item.referrer || null)
        .catch((e) => ({ ok: false, error: String(e && e.message ? e.message : e) }));
      if (res && res.ok) {
        clearCaptureFailure();
        try { chrome.downloads.cancel(item.id); } catch (_) { /* ignore */ }
      } else {
        noteCaptureFailure((res && res.error) || 'Aether 未连接');
      }
    })();
  });
}

/* Direct-file navigation: offer Aether instead of browser viewer */
chrome.tabs.onUpdated.addListener((tabId, changeInfo, tab) => {
  if (changeInfo.status !== 'loading' || !tab || !tab.url) return;
  (async () => {
    const autoCapture = await getAutoCapture();
    if (!autoCapture || !DIRECT_FILE.test(tab.url) || !SUPPORTED_URL.test(tab.url)) return;
    const res = await submitDownload(tab.url, null, tabId).catch(() => null);
    if (res && res.ok) {
      try { chrome.tabs.update(tabId, { url: 'about:blank' }); } catch (_) { /* ignore */ }
    }
  })();
});

/* Messages from popup and content script */
chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (!message || !message.type) return false;
  (async () => {
    try {
      switch (message.type) {
        case 'ping': {
          const res = await sendNative({ type: 'ping' });
          lastError = null;
          sendResponse({ ok: true, version: res.version, browser: browserName });
          break;
        }
        case 'status': {
          const res = await sendNative({ type: 'status' });
          sendResponse(res);
          break;
        }
        case 'download': {
          const res = await submitDownload(message.url, message.filename, sender.tab ? sender.tab.id : null);
          sendResponse(res);
          break;
        }
        case 'getOptions': {
          sendResponse({
            autoCapture: await getAutoCapture(),
            showOverlay: await getSetting('showOverlay', false),
            lastCaptureError: await getSetting('lastCaptureError', '')
          });
          break;
        }
        case 'setOptions': {
          const autoCapture = Boolean(message.autoCapture);
          autoCaptureCache = autoCapture;
          await setSetting('autoCapture', autoCapture);
          await setSetting('showOverlay', Boolean(message.showOverlay));
          await sendNative({ type: 'set_auto_capture', value: autoCapture }).catch(() => null);
          sendResponse({ ok: true });
          break;
        }
        default:
          sendResponse({ ok: false, error: 'unknown message' });
      }
    } catch (err) {
      lastError = String(err && err.message ? err.message : err);
      sendResponse({ ok: false, error: lastError });
    }
  })();
  return true;
});
