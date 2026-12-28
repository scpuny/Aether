#!/usr/bin/env python3
"""根据 git 提交历史生成结构化的 GitHub Release 发布说明。"""
import argparse
import re
import subprocess
from pathlib import Path

CATEGORIES = [
    ("新功能", ("feat", "feature")),
    ("问题修复", ("fix", "hotfix", "bugfix")),
    ("构建与发布", ("ci", "build", "release")),
    ("文档", ("docs",)),
    ("性能优化", ("perf",)),
    ("重构与其他", ("refactor", "chore", "style", "test", "deps")),
]

PREFIX_RE = re.compile(r"^([a-zA-Z]+)(?:\([^)]*\))?!?:\s*(.+)$")


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--tag", required=True)
    ap.add_argument("--prev-tag", default="")
    ap.add_argument("--repo", default="scpuny/Aether")
    ap.add_argument("--output", required=True)
    args = ap.parse_args()

    ver = args.tag.lstrip("v")
    rev_range = f"{args.prev_tag}..{args.tag}" if args.prev_tag else args.tag
    try:
        subjects = git("log", "--pretty=format:%s", rev_range).splitlines()
    except subprocess.CalledProcessError:
        subjects = []

    grouped = {name: [] for name, _ in CATEGORIES}
    other = []
    seen = set()
    for s in subjects:
        s = s.strip()
        if not s or s in seen:
            continue
        seen.add(s)
        m = PREFIX_RE.match(s)
        if m:
            kind, desc = m.group(1).lower(), m.group(2).strip()
            for name, tags in CATEGORIES:
                if kind in tags:
                    grouped[name].append(desc)
                    break
            else:
                other.append(s)
        else:
            other.append(s)
    if other:
        grouped["重构与其他"].extend(other)

    lines = [
        f"# Aether {args.tag} 发布说明",
        "",
        "Aether 是一款基于 Rust + Tauri 的跨平台、多协议、可断点续传下载器，"
        "支持浏览器下载自动接管（Cookie / Referer 透传）与多架构原生安装包。",
        "",
        "## 功能亮点",
        "",
        "- **多协议**：HTTP/HTTPS、FTP/FTPS、SFTP、WS/WSS，预留 Magnet 扩展点",
        "- **高速与可靠**：Range 多分片并发、断点续传、限速、失败重试、SHA-256/512/MD5 校验",
        "- **浏览器自动接管**：像迅雷一样监控页面下载并透传 Cookie / Referer，接管失败友好回退浏览器",
        "- **跨平台多架构**：Linux（deb / rpm / AppImage，amd64 + arm64）、macOS（Intel + M 系）、Windows（x64 + ARM64）",
        "- **界面体验**：浅色毛玻璃 + 蓝紫渐变、自定义标题栏、统计仪表盘与实时吞吐曲线",
        "",
    ]

    lines.append("## 本次更新")
    lines.append("")
    has_change = False
    for name, _ in CATEGORIES:
        items = grouped[name]
        if not items:
            continue
        has_change = True
        lines.append(f"### {name}")
        lines.append("")
        for item in items:
            lines.append(f"- {item}")
        lines.append("")
    if not has_change:
        lines.append("- 版本维护与构建产物更新")
        lines.append("")

    lines.extend([
        "## 下载安装（按系统与架构选择）",
        "",
        "| 系统 / 架构 | 安装包 |",
        "| --- | --- |",
        f"| Ubuntu / Debian · amd64 (x86_64) | `Aether_{ver}_amd64.deb` |",
        f"| Ubuntu / Debian · arm64 (aarch64) | `Aether_{ver}_arm64.deb` |",
        f"| CentOS / RHEL / Fedora · x86_64 | `Aether-{ver}-1.x86_64.rpm` |",
        f"| CentOS / RHEL / Fedora · aarch64 | `Aether-{ver}-1.aarch64.rpm` |",
        f"| 通用 Linux · amd64（含 Arch 等） | `Aether_{ver}_amd64.AppImage` |",
        f"| 通用 Linux · arm64 | `Aether_{ver}_aarch64.AppImage` |",
        f"| macOS Intel · x64 | `Aether_{ver}_x64.dmg` |",
        f"| macOS Apple Silicon / M 系 · arm64 | `Aether_{ver}_aarch64.dmg` |",
        f"| Windows x64 | `Aether_{ver}_x64_en-US.msi` / `Aether_{ver}_x64-setup.exe` |",
        f"| Windows ARM64 | `Aether_{ver}_arm64-setup.exe` |",
        "",
        "### 安装方式",
        "",
        "```bash",
        "# Ubuntu / Debian（amd64 示例，arm64 换文件名）",
        f"sudo dpkg -i Aether_{ver}_amd64.deb",
        "",
        "# CentOS / RHEL / Fedora（x86_64 示例）",
        f"sudo rpm -i Aether-{ver}-1.x86_64.rpm",
        "",
        "# 通用 Linux AppImage（无需安装，加执行权限即可）",
        f"chmod +x Aether_{ver}_amd64.AppImage && ./Aether_{ver}_amd64.AppImage",
        "```",
        "",
        "- **macOS**：打开 `.dmg` 后将 Aether 拖入「应用程序」。",
        "- **Windows**：双击 `.msi` 或 `*-setup.exe` 安装。",
        "- **浏览器接管**：解压 `aether-browser-extension.zip`，在浏览器扩展页开启开发者模式并「加载已解压的扩展程序」；"
        "按架构选择对应的 `aether-native-host-<family>` 作为 Native Messaging Host。",
        "",
        "> 每个安装包均附带 SHA-256 校验值，可在上方 Assets 列表复制核对。",
        "",
    ])

    if args.prev_tag:
        lines.append(
            f"**完整变更记录**：https://github.com/{args.repo}/compare/{args.prev_tag}...{args.tag}"
        )
        lines.append("")

    Path(args.output).write_text("\n".join(lines), encoding="utf-8")
    print(f"Wrote {args.output} ({len(subjects)} commits)")


if __name__ == "__main__":
    main()
