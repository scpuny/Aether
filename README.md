<p align="center">
  <img src="assets/logo.png" alt="Aether" width="112" height="112" />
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
├── assets/                      Logo 源图与展示图 (logo.svg / logo-mark.svg / logo.png)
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

## 云效 → GitHub 自动同步

仓库以云效 CodeUp 为主，推送到云效后由云效流水线自动同步到 GitHub（`https://github.com/scpuny/Aether.git`）：

- 同步脚本：`scripts/sync-to-github.sh`，读取私密变量 `GITHUB_TOKEN`，用 `http.extraheader` 传认证（token 不进 URL/日志），仅当触发分支为 `main` 时把 `HEAD` 推送到 GitHub `main`，并自动补全浅克隆历史。
- 流水线定义：`.flow/aether-sync.flow.yml`（云效 Flow Pipeline as Code，可直接导入创建流水线；仅 CodeUp `main` 推送触发，`dev` 等分支不触发、不推送）。

**一键配置（推荐）**：`scripts/setup-yunxiao-pipeline.py` 通过云效 OpenAPI 自动查询 CodeUp 服务连接 ID、填入 YAML 并创建/更新流水线（幂等），无需手填占位符：

```bash
# 云效个人访问令牌（pt- 开头）：云效右上角头像 → 个人设置 → 个人访问令牌
export YUNXIAO_TOKEN='pt-你的云效令牌'
python3 scripts/setup-yunxiao-pipeline.py        # 只建流水线；GITHUB_TOKEN 在云效 UI 填
# 或连 GitHub PAT 一起自动建为加密变量组：
GITHUB_TOKEN='ghp_你的GitHub令牌' python3 scripts/setup-yunxiao-pipeline.py
```

手动配置步骤（不用脚本时）：
1. 在 GitHub 生成 PAT（公开仓库勾选 `public_repo`，私有仓库勾选 `repo`）。
2. 云效控制台 → 流水线 → 新建流水线 → 导入 YAML，粘贴 `.flow/aether-sync.flow.yml`，把 `serviceConnection` 替换为你的 CodeUp 服务连接 ID（云效「企业设置 → 服务连接管理」获取，或可视化绑定代码源后「导出 YAML」查看）。
3. 流水线「变量和缓存 > 字符变量」新增私密变量 `GITHUB_TOKEN`，粘贴 PAT 并开启「私密模式」。
4. 确认「触发设置 → 代码推送」已开启；之后推送到云效 `main` 即自动同步到 GitHub 并触发 GitHub Actions 打包。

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