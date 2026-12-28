<p align="center">
  <img src="data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%20512%20512%22%20width%3D%22512%22%20height%3D%22512%22%3E%20%3Crect%20width%3D%22512%22%20height%3D%22512%22%20rx%3D%22112%22%20fill%3D%22%234F6EF7%22%2F%3E%20%3Cg%20fill%3D%22%23FFFFFF%22%3E%20%3Crect%20x%3D%2276%22%20y%3D%22196%22%20width%3D%22360%22%20height%3D%2288%22%20rx%3D%2216%22%2F%3E%20%3Ccircle%20cx%3D%22148%22%20cy%3D%22196%22%20r%3D%2272%22%2F%3E%20%3Ccircle%20cx%3D%22364%22%20cy%3D%22196%22%20r%3D%2272%22%2F%3E%20%3Ccircle%20cx%3D%22256%22%20cy%3D%22162%22%20r%3D%2298%22%2F%3E%20%3Cpath%20d%3D%22M226%20300%20H286%20V356%20H342%20Q350%20356%20344%20363%20L262%20445%20Q256%20451%20250%20445%20L168%20363%20Q162%20356%20170%20356%20H226%20Z%22%2F%3E%20%3Crect%20x%3D%2276%22%20y%3D%22300%22%20width%3D%2256%22%20height%3D%22148%22%20rx%3D%228%22%2F%3E%20%3Crect%20x%3D%22380%22%20y%3D%22300%22%20width%3D%2256%22%20height%3D%22148%22%20rx%3D%228%22%2F%3E%20%3Crect%20x%3D%22168%22%20y%3D%22166%22%20width%3D%22176%22%20height%3D%2256%22%20rx%3D%226%22%20fill%3D%22%234F6EF7%22%2F%3E%20%3C%2Fg%3E%20%3C%2Fsvg%3E" alt="Aether" width="112" height="112" onerror="this.onerror=null;this.src='assets/logo.svg'" />
</p>

<h1 align="center">Aether · 全能下载</h1>

<p align="center">
  基于 Rust 的跨平台、多协议、可断点续传的下载引擎，配以 Tauri 桌面端与浏览器下载自动接管扩展。
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-1.75%2B-orange?logo=rust" alt="Rust" />
  <img src="https://img.shields.io/badge/Tauri-2-blue?logo=tauri" alt="Tauri" />
  <img src="https://img.shields.io/badge/Vue-3-42b883?logo=vuedotjs" alt="Vue" />
  <img src="https://img.shields.io/badge/license-MIT-green" alt="MIT" />
</p>

---

## 特性

- **多协议**：HTTP/HTTPS、FTP/FTPS、SFTP、WS/WSS，Magnet 元数据解析（为后续 BT 引擎插件预留）
- **高速并发**：HTTP/FTP/SFTP 支持 Range 多分片并发下载，单任务连接数与全局并发任务数可调
- **断点续传**：任务状态持久化到 SQLite，暂停/恢复/失败重试均保留已下载分片
- **完整性校验**：支持 SHA-256 / SHA-512 / MD5 校验
- **限速与调度**：全局限速（bps）、批量暂停/恢复、清理已完成任务
- **实时仪表盘**：统计卡片、实时吞吐曲线（网格 + 动态坐标轴）、本机网络上下行速率叠加
- **自定义主窗体**：关闭原生装饰，按平台区分 macOS 交通灯与 Windows/Linux 窗口按钮，支持拖拽、最大化/还原、最小化
- **浏览器下载自动接管**：像迅雷一样监控浏览器下载并自动交给 Aether 引擎，支持 Cookie / Referer 透传与失败友好回退
- **主题切换**：浅色 / 深色毛玻璃 + 蓝紫渐变，切换静默保存

## 支持的协议

| 协议 | Range 分片 | 说明 |
| --- | :---: | --- |
| HTTP / HTTPS | ✅ | 多分片并发、断点续传、自定义请求头（Cookie / Referer / Authorization） |
| FTP / FTPS | ✅ | 异步 TLS，支持目录与文件下载 |
| SFTP | ✅ | 基于 russh / russh-sftp，密钥或密码认证 |
| WS / WSS | — | 流式接收二进制帧落盘 |
| Magnet | — | 解析 `xt` / `dn` / `tr` 元数据，暂不含 P2P 传输 |

## 架构

```
浏览器 (MV3 扩展)
   │ chrome.downloads.onCreated / 右键菜单 / popup
   ▼
Native Messaging Host (aether-native-host)  ← 长度前缀 JSON 帧
   │
   ▼
本地 IPC 服务 (127.0.0.1 随机端口 + UUID Token 鉴权)
   │ /health  /enqueue  /tasks  /settings
   ▼
aether-core 下载引擎  ──►  SQLite 任务持久化
   │
   ▼
Tauri 桌面端 (Vue3 UI)  ← EngineEvent 事件推送
```

## 目录结构

```
.
├── assets/                      Logo 设计源文件 (logo.svg / logo-mark.svg)
├── crates/
│   ├── aether-core/             下载引擎、协议适配器、SQLite 持久化、网络监控
│   ├── aether-desktop/          Tauri 2 桌面端、IPC 服务、浏览器集成、CLI
│   └── aether-native-host/      浏览器 Native Messaging 桥接程序
├── extensions/browser/          MV3 浏览器扩展（Chrome / Edge / Chromium / Brave / Vivaldi / Firefox）
├── ui/                          Vue 3 + Vite 前端界面
├── scripts/
│   └── browser_capture_test.py  零依赖本地接管测试台
└── .github/workflows/build.yml  三平台 CI：应用构建 + 扩展 zip 打包
```

## 技术栈

- **后端**：Rust 2021、Tokio、reqwest、rusqlite（bundled）、suppaftp、russh、tokio-tungstenite、axum
- **桌面端**：Tauri 2（自定义标题栏、系统托盘、单实例）
- **前端**：Vue 3、Vite、原生 CSS
- **扩展**：Manifest V3、Native Messaging、`chrome.downloads` / `cookies` / `contextMenus`

## 快速开始

### 环境要求

- Rust stable（edition 2021）
- Node.js 22+ 与 npm
- Linux 额外需要 WebKitGTK 等系统库：

```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf
```

### 构建与运行

```bash
# 1. 构建前端
cd ui && npm ci && npm run build && cd ..

# 2. 构建整个 workspace（release）
cargo build --release --workspace

# 3. 启动桌面端
./target/release/aether-desktop
```

开发调试可用 `cargo tauri dev`（需先 `cargo install tauri-cli`）。

> 若前端构建时遇到 `vite emptyOutDir` 被环境变量拦截，可在构建命令前加 `NODE_OPTIONS=` 清空该变量。

生成系统安装包（`.deb` / `.AppImage` / `.dmg` / `.msi` 等）：

```bash
cargo tauri build
```

## 浏览器下载自动接管

### 启用步骤

1. 启动 Aether 桌面端，在「偏好设置 → 浏览器插件集成」确认「自动捕获浏览器下载」已开启，点击「安装浏览器集成」。
   也会往 Chrome / Edge / Chromium / Brave / Vivaldi / Firefox 写入 Native Messaging Host 清单；命令行等价方式：
   ```bash
   ./target/release/aether-desktop --install-browser-integration
   ```
2. 在浏览器扩展程序页开启开发者模式，加载 `extensions/browser` 目录（或使用 CI 产出的 `aether-browser-extension.zip` 解压后加载）。
3. 之后网页上点击下载，扩展通过 `chrome.downloads.onCreated` 拦截，收集目标站 Cookie 与 Referer 交给 Aether 引擎；成功后取消浏览器原生下载，避免重复落盘。

固定扩展 ID：Chromium 系 `gejbmiiojgaomohidenfmichblbcgaak`，Firefox `aether-downloader@xhmes.com`；Native Host 名 `com.aether.downloader`。

### 失败友好回退

接管失败时（如 Aether 未启动、站点拒绝），**不会取消**浏览器原生下载，浏览器照常完成；扩展图标出现橙色 `!` 角标，点击 popup 可查看原因提示，接管成功后角标自动清除。

### 设置项

| 设置 | 默认值 | 说明 |
| --- | --- | --- |
| `download_dir` | `~/Downloads/AetherDownloads` | 下载目录（通过系统文件夹选择器设置） |
| `max_concurrent_tasks` | 4 | 全局并发任务数 |
| `max_connections_per_task` | 8 | 单任务最大分片连接数 |
| `speed_limit_bps` | 0 | 全局限速（字节/秒，0 为不限） |
| `auto_capture_browser` | true | 自动捕获浏览器下载 |
| `theme` | light | 浅色 / 深色主题 |

## 测试

### 本地友好测试台

```bash
python3 scripts/browser_capture_test.py 8765
```

浏览器打开 `http://127.0.0.1:8765/`，页面提供四个一键场景：普通文件、Cookie 鉴权、Referer 防盗链、8 MB 多分片并发，每个文件标注预期 SHA-256，可直接比对。用装了 Aether 扩展的浏览器访问即可观察自动接管。

### 自动化集成测试

```bash
cargo test -p aether-core
```

内置迷你 HTTP 服务（支持 Range、Cookie / Referer 校验），端到端验证带 Cookie 下载成功、带 Referer 下载成功、无 Cookie 正确失败以及最终哈希一致。

## CI 与产物

`.github/workflows/build.yml` 在推送 `main` 或 PR 时触发，产出两类 artifact：

- `aether-<os>`（`ubuntu-latest` / `macos-latest` / `windows-latest`）：Release 模式编译的可执行文件
- `aether-browser-extension`：`aether-browser-extension.zip`，`manifest.json` 位于 zip 根目录，可直接加载或上传扩展商店

## 已知限制

- 浏览器自动接管适用于**页面触发的标准下载**；通过 `fetch` / XHR / Blob 在页面内生成再保存的下载，或需要动态 `Authorization` 令牌的直链，扩展拿不到对应请求头，会走浏览器兜底。
- 仅支持 Chromium 系浏览器与 Firefox；Safari 不支持该扩展 / Native Messaging 体系。
- Magnet 目前仅做元数据解析，不包含 P2P 下载实现。

## 许可证

MIT
