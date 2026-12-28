#!/usr/bin/env python3
"""Aether 浏览器下载自动接管 · 本地友好测试服务（零第三方依赖）

用法:
    python3 scripts/browser_capture_test.py [port]
然后在浏览器打开 http://127.0.0.1:<port>/
点页面按钮触发真实下载，观察 Aether 是否接管（桌面端任务列表出现对应任务）。

测试场景:
    1. 普通文件       -> 验证 downloads.onCreated 自动接管 + Range 分片
    2. Cookie 鉴权    -> 点「登录」后下载，验证浏览器 Cookie 透传给引擎
    3. Referer 防盗链 -> 验证来源页 referrer 透传
    4. 8MB 大文件     -> 验证多分片并发 + SHA-256 校验一致
"""

import hashlib
import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8765
COOKIE_NAME = "aether_session"
COOKIE_VALUE = "demo_token_12345"

FILES = {
    "/file/normal.bin": 1024 * 1024,        # 1 MB
    "/file/auth.bin": 512 * 1024,           # 512 KB, requires cookie
    "/file/referer.bin": 512 * 1024,        # 512 KB, requires referer
    "/file/large.bin": 8 * 1024 * 1024,     # 8 MB
}


def content_for(path: str, size: int) -> bytes:
    """Deterministic byte pattern so SHA-256 is stable across runs."""
    seed = sum(ord(c) for c in path)
    return bytes(((i * 31 + seed) % 251) for i in range(size))


CACHE = {path: content_for(path, size) for path, size in FILES.items()}
HASHES = {path: hashlib.sha256(data).hexdigest() for path, data in CACHE.items()}

PAGE = """<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8"/>
<title>Aether 接管测试</title>
<style>
  * { box-sizing: border-box; }
  body { max-width: 720px; margin: 40px auto; padding: 0 20px; font: 14px/1.6 -apple-system, BlinkMacSystemFont, 'Segoe UI', 'PingFang SC', sans-serif; color: #18213a; background: #f5f7fc; }
  h1 { font-size: 20px; margin: 0 0 6px; }
  .sub { color: #667699; margin: 0 0 22px; }
  .card { background: #fff; border: 1px solid rgba(120,140,190,0.18); border-radius: 12px; padding: 16px 18px; margin-bottom: 12px; box-shadow: 0 4px 14px rgba(35,52,105,0.05); }
  .title { font-weight: 650; margin-bottom: 4px; }
  .desc { color: #667699; font-size: 12px; margin-bottom: 10px; }
  .row { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  button, a.btn { display: inline-block; padding: 8px 14px; border: none; border-radius: 8px; background: linear-gradient(135deg,#4f6ef7,#8b5cf6); color: #fff; font: inherit; font-weight: 600; text-decoration: none; cursor: pointer; }
  button.ghost { background: #eef2fb; color: #4f6ef7; }
  code { background: #eef2fb; padding: 2px 6px; border-radius: 6px; font-size: 12px; }
  .sha { color: #8895b2; font-size: 11px; word-break: break-all; margin-top: 8px; }
  .note { background: #fffbeb; border: 1px solid #fde68a; color: #92400e; border-radius: 10px; padding: 12px 14px; font-size: 12px; margin-bottom: 18px; }
</style>
</head>
<body>
  <h1>Aether 浏览器下载自动接管 · 测试台</h1>
  <p class="sub">点下面的按钮触发真实下载，观察 Aether 桌面端是否接管；成功后浏览器自身的下载会被取消，不会重复落盘。</p>
  <div class="note">
    前提：Aether 桌面端已启动，且「自动捕获浏览器下载」已开启、浏览器扩展已加载。
    若未接管，扩展图标会出现 <b>!</b> 提示，点开可看原因。
  </div>

  <div class="card">
    <div class="title">1 · 普通文件（1 MB，支持 Range）</div>
    <div class="desc">最基础的自动接管：验证 downloads.onCreated 拦截与分片探测。</div>
    <div class="row"><a class="btn" href="/file/normal.bin" download>触发下载</a></div>
    <div class="sha">SHA-256: <code>__SHA_normal__</code></div>
  </div>

  <div class="card">
    <div class="title">2 · Cookie 鉴权文件（512 KB）</div>
    <div class="desc">服务端要求 Cookie <code>aether_session=demo_token_12345</code>。先登录，再下载，验证浏览器登录态是否透传给 Aether 引擎。</div>
    <div class="row">
      <button id="login" class="ghost">① 设置登录 Cookie</button>
      <a class="btn" href="/file/auth.bin" download>② 触发下载</a>
      <span id="loginState" class="desc" style="margin:0"></span>
    </div>
    <div class="sha">SHA-256: <code>__SHA_auth__</code></div>
  </div>

  <div class="card">
    <div class="title">3 · Referer 防盗链文件（512 KB）</div>
    <div class="desc">服务端要求 Referer 指向本测试页，验证来源页信息是否透传。</div>
    <div class="row"><a class="btn" href="/file/referer.bin" download>触发下载</a></div>
    <div class="sha">SHA-256: <code>__SHA_referer__</code></div>
  </div>

  <div class="card">
    <div class="title">4 · 大文件（8 MB，多分片并发）</div>
    <div class="desc">验证并发分片、断点续传与最终哈希一致性。</div>
    <div class="row"><a class="btn" href="/file/large.bin" download>触发下载</a></div>
    <div class="sha">SHA-256: <code>__SHA_large__</code></div>
  </div>

  <script>
    document.getElementById('login').addEventListener('click', async () => {
      await fetch('/login', { credentials: 'same-origin' });
      document.getElementById('loginState').textContent = '已设置 Cookie';
    });
  </script>
</body>
</html>
"""
for _k, _v in HASHES.items():
    PAGE = PAGE.replace("__SHA_" + _k.rsplit("/", 1)[-1].replace(".bin", "") + "__", _v)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        sys.stderr.write("[test] " + (fmt % args) + "\n")

    def _cookies(self):
        raw = self.headers.get("Cookie", "")
        return {p.split("=", 1)[0].strip(): p.split("=", 1)[1].strip()
                for p in raw.split(";") if "=" in p}

    def _send_bytes(self, data: bytes, path: str, head_only=False):
        size = len(data)
        start, end = 0, size - 1
        status = 200
        rng = self.headers.get("Range")
        if rng and rng.startswith("bytes="):
            spec = rng[6:].split(",")[0]
            parts = spec.split("-")
            try:
                if parts[0]:
                    start = int(parts[0])
                if len(parts) > 1 and parts[1]:
                    end = min(int(parts[1]), size - 1)
                if start > end or start >= size:
                    self.send_response(416)
                    self.send_header("Content-Range", f"bytes */{size}")
                    self.end_headers()
                    return
                status = 206
            except ValueError:
                start, end, status = 0, size - 1, 200
        chunk = data[start:end + 1]
        self.send_response(status)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Disposition", f'attachment; filename="{path.rsplit("/", 1)[-1]}"')
        self.send_header("Content-Length", str(len(chunk)))
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("ETag", '"' + HASHES[path][:16] + '"')
        if status == 206:
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
        self.end_headers()
        if not head_only:
            self.wfile.write(chunk)

    def do_HEAD(self):
        path = urlparse(self.path).path
        if path in FILES:
            self._send_bytes(CACHE[path], path, head_only=True)
        else:
            self.send_response(404)
            self.end_headers()

    def do_GET(self):
        path = urlparse(self.path).path
        if path == "/" or path == "/index.html":
            body = PAGE.encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if path == "/login":
            self.send_response(200)
            self.send_header("Set-Cookie", f"{COOKIE_NAME}={COOKIE_VALUE}; Path=/; HttpOnly")
            self.send_header("Content-Type", "application/json")
            body = b'{"ok":true}'
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if path == "/info.json":
            body = json.dumps({"sizes": FILES, "sha256": HASHES}, indent=2).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if path not in FILES:
            self.send_response(404)
            self.end_headers()
            return
        if path == "/file/auth.bin" and self._cookies().get(COOKIE_NAME) != COOKIE_VALUE:
            body = b"401: login required (click Set login cookie first)"
            self.send_response(401)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if path == "/file/referer.bin" and not self.headers.get("Referer"):
            body = b"403: referer required"
            self.send_response(403)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        self._send_bytes(CACHE[path], path)


if __name__ == "__main__":
    print(f"Aether capture test server -> http://127.0.0.1:{PORT}/", flush=True)
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
