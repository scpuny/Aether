'use strict';

const $ = (id) => document.getElementById(id);

function send(msg) {
  return new Promise((resolve) => chrome.runtime.sendMessage(msg, resolve));
}

function setSwitch(id, value) {
  $(id).classList.toggle('on', Boolean(value));
}

async function refresh() {
  const ping = await send({ type: 'ping' }).catch(() => null);
  const status = $('status');
  if (ping && ping.ok) {
    status.textContent = '已连接';
    status.classList.remove('off');
  } else {
    status.textContent = '未连接';
    status.classList.add('off');
  }

  const opts = await send({ type: 'getOptions' }).catch(() => ({}));
  setSwitch('autoCapture', opts.autoCapture);
  setSwitch('showOverlay', opts.showOverlay);
  const warn = $('captureWarn');
  if (opts.lastCaptureError) {
    warn.textContent = `最近有下载未由 Aether 接管（${opts.lastCaptureError}），已自动回退为浏览器下载。请确认 Aether 桌面端已启动，或重试该链接。`;
  } else {
    warn.textContent = '';
  }

  const res = await send({ type: 'status' }).catch(() => null);
  const box = $('tasks');
  if (!res || !res.tasks) {
    box.innerHTML = `<span class="error">${res && res.error ? res.error : '请先启动 Aether 桌面端'}</span>`;
    return;
  }
  if (!res.tasks.length) {
    box.textContent = '暂无任务';
    return;
  }
  box.innerHTML = res.tasks.slice(0, 5).map((t) => {
    const pct = t.total_bytes ? Math.min(100, Math.round((t.downloaded_bytes / t.total_bytes) * 100)) : 0;
    return `<div class="task"><div class="task-name">${escapeHtml(t.filename)}</div><div class="task-meta">${t.status} · ${pct}%</div></div>`;
  }).join('');
}

function escapeHtml(s) {
  return String(s || '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

$('autoCapture').addEventListener('click', async () => {
  const on = !$('autoCapture').classList.contains('on');
  setSwitch('autoCapture', on);
  await send({ type: 'setOptions', autoCapture: on, showOverlay: $('showOverlay').classList.contains('on') });
});

$('showOverlay').addEventListener('click', async () => {
  const on = !$('showOverlay').classList.contains('on');
  setSwitch('showOverlay', on);
  await send({ type: 'setOptions', autoCapture: $('autoCapture').classList.contains('on'), showOverlay: on });
  chrome.tabs.query({ active: true, currentWindow: true }, (tabs) => {
    if (tabs[0]) chrome.tabs.sendMessage(tabs[0].id, { type: 'aether:options', showOverlay: on }, () => {});
  });
});

$('submit').addEventListener('click', async () => {
  const url = $('url').value.trim();
  const msg = $('msg');
  msg.textContent = '';
  if (!url) {
    msg.textContent = '请输入链接';
    return;
  }
  const res = await send({ type: 'download', url });
  if (res && res.ok) {
    $('url').value = '';
    msg.style.color = '#0f9d6e';
    msg.textContent = '已提交至 Aether';
    setTimeout(() => { msg.textContent = ''; msg.style.color = ''; }, 2000);
    refresh();
  } else {
    msg.style.color = '#dc2626';
    msg.textContent = (res && res.error) || '提交失败';
  }
});

refresh();
