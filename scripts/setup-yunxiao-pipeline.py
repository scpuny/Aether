#!/usr/bin/env python3
"""一键在云效 Flow 创建/更新「Aether 同步到 GitHub」流水线。

通过云效 OpenAPI（个人访问令牌 x-yunxiao-token）自动完成：
  1. 查询企业下 CodeUp 服务连接 ID，填入 .flow/aether-sync.flow.yml 的占位符
  2. 如提供 GITHUB_TOKEN，自动创建加密变量组并让流水线引用（也可留空，改在云效 UI 填）
  3. 创建或更新流水线（按名称幂等）

用法：
  export YUNXIAO_TOKEN='pt-你的云效个人访问令牌'
  python3 scripts/setup-yunxiao-pipeline.py

可选环境变量：
  YUNXIAO_ORG_ID            企业 ID，默认从 CodeUp 地址提取 648a63d7b44b3d9a1d167e18
  YUNXIAO_API_DOMAIN        接入域名，默认 openapi-rdc.aliyuncs.com（中心版）
  YUNXIAO_REGION            设为 1 使用 Region 版（路径不带 organizations/{orgId}）
  YUNXIAO_SERVICE_CONNECTION_ID  手动指定服务连接 UUID，跳过自动查询
  PIPELINE_NAME             流水线名称，默认「Aether 同步到 GitHub」
  PIPELINE_ID               直接更新指定流水线 ID（例如已有的「Aether代码推送流程」=5493652）
  YUNXIAO_CREATE_VARIABLE_GROUP  设为 1 时额外创建加密变量组并注入 variableGroups（默认关闭，
                                 因为私密 GITHUB_TOKEN 直接配置为流水线「变量和缓存」字符变量更稳妥）
  GITHUB_TOKEN              GitHub PAT；仅在 YUNXIAO_CREATE_VARIABLE_GROUP=1 时使用
  --dry-run                 只打印将要提交的 YAML，不调用写接口
"""

import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FLOW_FILE = ROOT / ".flow" / "aether-sync.flow.yml"

DEFAULT_ORG_ID = "648a63d7b44b3d9a1d167e18"
DEFAULT_DOMAIN = "openapi-rdc.aliyuncs.com"
DEFAULT_PIPELINE_NAME = "Aether 同步到 GitHub"
PLACEHOLDER = "<your-codeup-service-connection-id>"

DRY_RUN = "--dry-run" in sys.argv
REGION = os.environ.get("YUNXIAO_REGION") == "1"
ORG_ID = os.environ.get("YUNXIAO_ORG_ID", DEFAULT_ORG_ID)
DOMAIN = os.environ.get("YUNXIAO_API_DOMAIN", DEFAULT_DOMAIN).strip().rstrip("/")
TOKEN = os.environ.get("YUNXIAO_TOKEN", "").strip()
PIPELINE_NAME = os.environ.get("PIPELINE_NAME", DEFAULT_PIPELINE_NAME)
PIPELINE_ID = os.environ.get("PIPELINE_ID", "").strip()
GITHUB_TOKEN = os.environ.get("GITHUB_TOKEN", "").strip()
VG_NAME = "Aether GitHub Sync"


def api(method, path, query=None, body=None):
    """调用云效 OpenAPI，返回解析后的 JSON；令牌只放 header，不打日志。"""
    url = f"https://{DOMAIN}{path}"
    if query:
        url += "?" + urllib.parse.urlencode(query)
    data = json.dumps(body, ensure_ascii=False).encode("utf-8") if body is not None else None
    headers = {
        "x-yunxiao-token": TOKEN,
        "Content-Type": "application/json",
        "Accept": "application/json",
    }
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            raw = resp.read().decode("utf-8")
            return json.loads(raw) if raw.strip() else None
    except urllib.error.HTTPError as e:
        detail = e.read().decode("utf-8", errors="replace")
        raise SystemExit(f"API 失败 {method} {path} -> HTTP {e.code}\n{detail}")
    except urllib.error.URLError as e:
        raise SystemExit(f"无法连接云效 {DOMAIN}：{e.reason}")


def base_path():
    return "/oapi/v1/flow" if REGION else f"/oapi/v1/flow/organizations/{ORG_ID}"


def find_service_connection():
    """查询 CodeUp 服务连接 UUID（YAML 中 certificate.serviceConnection 用的是 uuid 而非数字 id）。"""
    override = os.environ.get("YUNXIAO_SERVICE_CONNECTION_ID", "").strip()
    if override:
        print(f"使用指定的服务连接 UUID: {override}")
        return override
    res = api("GET", f"{base_path()}/serviceConnections", {"serviceConnectionType": "codeup"})
    # 中心版可能返回 {"serviceConnections": [...]}，Region 版直接返回 [...]
    items = res.get("serviceConnections", []) if isinstance(res, dict) else (res or [])
    if not items:
        raise SystemExit(
            "未找到 CodeUp 服务连接。请在云效「企业设置 → 服务连接管理」新建 CodeUp 服务连接，"
            "或通过 YUNXIAO_SERVICE_CONNECTION_ID 指定。"
        )
    if len(items) > 1:
        print(f"检测到 {len(items)} 个 CodeUp 服务连接，使用第一个："
              f"{items[0].get('name', '')} (uuid={items[0].get('uuid')})")
    sc_id = items[0].get("uuid") or items[0].get("id")
    if sc_id is None:
        raise SystemExit(f"服务连接返回缺少 uuid/id 字段：{items[0]}")
    return str(sc_id)


def find_variable_group():
    res = api("GET", f"{base_path()}/variableGroups")
    items = res.get("variableGroups", []) if isinstance(res, dict) else (res or [])
    for it in items:
        if it.get("name") == VG_NAME:
            return str(it.get("id") or it.get("variableGroupId"))
    return None


def create_or_update_variable_group():
    """用加密变量组承载 GITHUB_TOKEN，返回变量组 ID；同名已存在则先删后建以更新令牌。"""
    path = f"{base_path()}/variableGroups"
    old_id = find_variable_group()
    if old_id:
        api("DELETE", f"{path}/{old_id}")
        print(f"已删除旧的同名变量组：{VG_NAME} (id={old_id})")
    variables = [{"isEncrypted": True, "name": "GITHUB_TOKEN", "value": GITHUB_TOKEN}]
    query = {"name": VG_NAME, "variables": json.dumps(variables, ensure_ascii=False)}
    res = api("POST", path, query)
    if isinstance(res, dict):
        vg_id = res.get("id") or res.get("variableGroupId")
    else:
        vg_id = res
    if not vg_id:
        raise SystemExit(f"创建变量组未返回 ID：{res}")
    return str(vg_id)


def find_pipeline():
    res = api("GET", f"{base_path()}/pipelines", {"pipelineName": PIPELINE_NAME, "perPage": 30})
    items = res.get("pipelines", []) if isinstance(res, dict) else (res or [])
    for it in items:
        if it.get("pipelineName") == PIPELINE_NAME or it.get("name") == PIPELINE_NAME:
            return str(it.get("pipelineId") or it.get("id"))
    return None


def main():
    if not FLOW_FILE.exists():
        raise SystemExit(f"找不到工作流文件：{FLOW_FILE}")
    if not DRY_RUN and not TOKEN:
        raise SystemExit("请先设置 YUNXIAO_TOKEN（云效个人访问令牌，pt- 开头）")

    content = FLOW_FILE.read_text(encoding="utf-8")
    if PLACEHOLDER in content:
        if DRY_RUN:
            sc_id = PLACEHOLDER
        else:
            sc_id = find_service_connection()
        content = content.replace(PLACEHOLDER, sc_id)
        print(f"服务连接 ID 已填入：{sc_id}")

    if GITHUB_TOKEN and os.environ.get("YUNXIAO_CREATE_VARIABLE_GROUP") == "1":
        if DRY_RUN:
            vg_id = "<variable-group-id>"
        else:
            vg_id = create_or_update_variable_group()
        content = content.replace("name: Aether 同步到 GitHub",
                                  f"variableGroups: [{vg_id}]\nname: Aether 同步到 GitHub", 1)
        print(f"加密变量组已创建并引用：{vg_id}")
    else:
        print("私密变量 GITHUB_TOKEN 请在云效流水线「变量和缓存 > 字符变量」新建并开启私密模式"
              "（GitHub PAT，需 repo + workflow 权限）；OpenAPI 更新流水线 YAML 会保留该变量。")

    if PIPELINE_NAME != DEFAULT_PIPELINE_NAME:
        content = content.replace(f"name: {DEFAULT_PIPELINE_NAME}", f"name: {PIPELINE_NAME}", 1)

    if DRY_RUN:
        print("\n=== 将要提交的流水线 YAML（dry-run）===")
        print(content)
        return

    payload = {"name": PIPELINE_NAME, "content": content}
    existing = PIPELINE_ID or find_pipeline()
    if existing:
        api("PUT", f"{base_path()}/pipelines/{existing}", body=payload)
        print(f"流水线已更新：{PIPELINE_NAME} (id={existing})")
        pid = existing
    else:
        pid = api("POST", f"{base_path()}/pipelines", body=payload)
        print(f"流水线已创建：{PIPELINE_NAME} (id={pid})")

    console = ("https://devops.aliyun.com/organization/" + ORG_ID +
               "/pipeline/" + str(pid))
    print(f"\n云效流水线地址：{console}")
    print("确认「触发设置 → 代码推送」已开启；之后推送 main 即自动同步 GitHub 并触发打包。")


if __name__ == "__main__":
    main()
