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
- **跨平台主窗体**：macOS 使用原生 Overlay 标题栏与系统圆角/细描边，禁用原生全屏使绿键与双击标题栏统一走平滑 `zoom`；Windows/Linux 为无边框自定义标题栏，支持拖拽、最大化/还原、最小化
- **浏览器下载自动接管**：像迅雷一样监控浏览器下载并自动交给 Aether 引擎，支持 Cookie / Referer 透传与失败友好回退；扩展已内置于安装包
- **主题切换**：浅色 / 深色毛玻璃，主色 `#4F6EF7` 单色云下载 Logo，切换静默保存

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
└── .github/workflows/build.yml  多系统/多架构 CI：原生安装包 + 扩展 zip 打包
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

生成系统安装包（Linux `.deb` / `.rpm` / `.AppImage`，macOS `.dmg`，Windows `.msi` / `.nsis`）：

```bash
cargo tauri build
```

## 浏览器下载自动接管

### 启用步骤

1. 启动 Aether 桌面端，在「偏好设置 → 浏览器插件集成」确认「自动捕获浏览器下载」已开启，点击「安装浏览器集成」。
   该操作会把安装包内置的扩展复制到稳定目录（macOS 为 `~/Library/Application Support/aether/browser-extension`），并往 Chrome / Edge / Chromium / Brave / Vivaldi / Firefox 写入 Native Messaging Host 清单；命令行等价方式：
   ```bash
   ./target/release/aether-desktop --install-browser-integration
   ```
2. 在打开的浏览器扩展程序页开启开发者模式，点击「加载已解压扩展」并选择上述扩展目录（或使用 CI 产出的 `aether-browser-extension.zip` 解压后加载）。Chromium 不允许桌面程序静默安装扩展，因此这一步必须手动确认。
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

仓库以云效 CodeUp 为主，推送 `main` 后自动同步到 GitHub（`https://github.com/scpuny/Aether.git`），并自动打 tag、创建 Release 与打包。采用**双保险**链路：

1. **云效直推（即时，可选代理）**：云效流水线「Aether代码推送流程」在 CodeUp `main` 推送时执行 `scripts/sync-to-github.sh`（`aether-sync.flow.yml`），读取私密变量 `GITHUB_TOKEN`，用 `http.extraheader` 传认证（token 不进 URL/日志），仅当触发分支为 `main` 时推送 `HEAD` 到 GitHub `main`。若云效公共构建集群出口到 `github.com` 受限，可在流水线「变量和缓存」新增私密变量 `GITHUB_PROXY`（HTTP 代理地址）启用即时直推；直推失败时告警退出 0，不影响下方兜底。
2. **GitHub 反向拉取（默认兜底，稳定）**：`.github/workflows/sync-from-codeup.yml` 每 5 分钟（并支持手动触发）由 GitHub Actions 境外 runner 主动从 CodeUp 拉取 `main`，仅当存在新提交时用 `GH_SYNC_TOKEN` 推送到 GitHub `main`，进而触发下方自动打 tag / Release / 打包链路。所需 GitHub Secrets：`CODEUP_USER`、`CODEUP_PASS`（CodeUp HTTPS 克隆账号密码）、`GH_SYNC_TOKEN`（GitHub PAT，需 `repo` + `workflow` 权限）。

> 说明：云效北京公共构建集群出口到 `github.com:443` 存在稳定阻断（连接超时 / `Empty reply from server`），因此默认以反向拉取保证最终一致；如需秒级同步，请在云效配置 `GITHUB_PROXY` 或改用可直连 GitHub 的构建集群。

其他分支（如 `dev`）推送既不触发云效同步，也不会推送到 GitHub。

## 自动 Tag / Release 与 CI 产物

推送到 GitHub `main` 后的完整链路：

1. `.github/workflows/auto-tag-release.yml` 自动计算下一个语义化版本 tag（读取已有 `vX.Y.Z`，取最大者 patch + 1；首次为 `v1.0.0`），用 `GH_SYNC_TOKEN` 推送 tag 并创建带自动变更说明的 GitHub Release。
2. tag（`v*`）触发 `.github/workflows/build.yml`：按「系统发行版 + CPU 架构」矩阵构建原生安装包 + 浏览器扩展 zip 打包，完成后把产物上传到对应 Release。

产物矩阵（均以版本 `vX.Y.Z` 为例）：

| 目标系统 / 架构 | Runner | 安装包 |
|---|---|---|
| Ubuntu / Debian（amd64 / x86_64） | `ubuntu-24.04` | `Aether_X.Y.Z_amd64.deb` |
| CentOS / RHEL / Fedora（x86_64） | `ubuntu-24.04` | `Aether-X.Y.Z-1.x86_64.rpm` |
| 通用 Linux（amd64，含 Arch 等） | `ubuntu-24.04` | `Aether_X.Y.Z_amd64.AppImage` |
| Ubuntu / Debian（arm64 / aarch64） | `ubuntu-24.04-arm` | `Aether_X.Y.Z_arm64.deb` |
| CentOS / RHEL / Fedora（aarch64） | `ubuntu-24.04-arm` | `Aether-X.Y.Z-1.aarch64.rpm` |
| 通用 Linux（arm64） | `ubuntu-24.04-arm` | `Aether_X.Y.Z_aarch64.AppImage` |
| macOS Intel（x64） | `macos-15-intel` | `Aether_X.Y.Z_x64.dmg` |
| macOS Apple Silicon / M 系（arm64） | `macos-latest` | `Aether_X.Y.Z_aarch64.dmg` |
| Windows x64（MSI + NSIS） | `windows-latest` | `Aether_X.Y.Z_x64_en-US.msi`、`Aether_X.Y.Z_x64-setup.exe` |
| Windows ARM64（NSIS） | `windows-11-arm` | `Aether_X.Y.Z_arm64-setup.exe` |

此外每个目标附带对应架构的 `aether-native-host-<family>`（供浏览器扩展 Native Messaging 使用），以及 `aether-browser-extension.zip`（`manifest.json` 位于 zip 根目录，可直接加载或上传扩展商店）。

版本号如需发布次版本/主版本，可手动创建对应 tag（如 `v1.1.0`），后续自动 patch 递增会基于最大值继续。

## 自动更新（OTA）

桌面端启动 3 秒后自动检查 `https://github.com/scpuny/Aether` 的最新 Release，也可在「偏好设置 → 软件自动更新」手动检查。发现新版本时首页显示更新横幅，支持一键下载、校验、安装与重启；下载进度实时显示。

采用双通道策略，按可靠性优先：

| 通道 | 触发条件 | 更新清单 | 完整性校验 | 安装方式 |
| --- | --- | --- | --- | --- |
| 官方签名通道 | Release 中存在 `latest.json` 与 `.sig` | `releases/latest/download/latest.json` | minisign 公钥验签（签名绑定版本号，`requireSignedVersion: true`） | `tauri-plugin-updater` 自动安装并重启 |
| GitHub 回退通道 | 尚无签名清单（如历史 Release） | GitHub Releases API `releases/latest` | 资产 `digest` 中的 SHA-256 摘要 | macOS DMG 挂载替换 / Windows NSIS/MSI 静默安装 / Linux AppImage 原地替换或 deb/rpm 提权安装 |

启用官方签名通道需在 GitHub 仓库 **Settings → Secrets and variables → Actions** 配置：

- `TAURI_SIGNING_PRIVATE_KEY`：Tauri updater 签名私钥内容（由 `npx @tauri-apps/cli signer generate` 生成，公钥已内置在 `crates/aether-desktop/tauri.conf.json` 的 `plugins.updater.pubkey`）。
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`：私钥密码（若生成时留空可不配置）。

配置后，`build.yml` 会在打 tag 时自动生成 `.sig` 签名文件与 macOS `Aether.app.tar.gz`，并由 `publish-updater-manifest` 任务汇总生成 `latest.json` 上传到该 Release。未配置私钥时 CI 仍正常构建原生安装包，桌面端自动使用 SHA-256 回退通道。

验证官方通道是否生效：检查该 tag 的 Release 资产是否包含 `latest.json` 与对应 `.sig`，在桌面端「偏好设置 → 软件自动更新」触发检查，更新详情中的通道应显示 `official`。`build.yml` 的 `test` 任务会先执行 `cargo test --workspace` 与前端构建，通过后才允许打包与发布。

> 私钥一旦丢失将无法为后续更新签名，请妥善保管；更换密钥对时必须同步更新 `tauri.conf.json` 中的公钥并重新发布。

## 已知限制

- 浏览器自动接管适用于**页面触发的标准下载**；通过 `fetch` / XHR / Blob 在页面内生成再保存的下载，或需要动态 `Authorization` 令牌的直链，扩展拿不到对应请求头，会走浏览器兜底。
- 仅支持 Chromium 系浏览器与 Firefox；Safari 不支持该扩展 / Native Messaging 体系。
- Magnet 目前仅做元数据解析，不包含 P2P 下载实现。

## 许可证

MIT