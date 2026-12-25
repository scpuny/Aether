/* Optional in-page floating action button for Aether */
'use strict';

(function () {
  if (window.__aetherOverlayMounted) return;
  window.__aetherOverlayMounted = true;

  let button = null;

  function removeButton() {
    if (button) {
      button.remove();
      button = null;
    }
  }

  function ensureButton() {
    if (button) return;
    button = document.createElement('button');
    button.id = 'aether-float-btn';
    button.textContent = '↓ Aether 下载';
    Object.assign(button.style, {
      position: 'fixed',
      right: '18px',
      bottom: '18px',
      zIndex: '2147483000',
      padding: '9px 14px',
      borderRadius: '12px',
      border: 'none',
      background: 'linear-gradient(135deg, #4f6ef7, #8b5cf6)',
      color: '#fff',
      font: '600 12px/1.2 -apple-system, BlinkMacSystemFont, sans-serif',
      boxShadow: '0 8px 24px rgba(79,110,247,0.36)',
      cursor: 'pointer'
    });
    button.title = '将当前链接交给 Aether 下载';
    button.addEventListener('click', () => {
      const selection = window.getSelection();
      let target = null;
      if (selection && selection.rangeCount) {
        const anchor = selection.anchorNode;
        const el = anchor && (anchor.nodeType === 1 ? anchor : anchor.parentElement);
        const link = el && el.closest && el.closest('a[href]');
        if (link) target = link.href;
      }
      target = target || location.href;
      chrome.runtime.sendMessage({ type: 'download', url: target }, () => {});
      button.textContent = '✓ 已提交';
      setTimeout(() => { if (button) button.textContent = '↓ Aether 下载'; }, 1400);
    });
    document.body.appendChild(button);
  }

  try {
    chrome.runtime.sendMessage({ type: 'getOptions' }, (opts) => {
      if (opts && opts.showOverlay) ensureButton();
    });
    chrome.runtime.onMessage.addListener((msg) => {
      if (msg && msg.type === 'aether:options') {
        if (msg.showOverlay) ensureButton();
        else removeButton();
      }
    });
  } catch (_) { /* ignore */ }
})();
