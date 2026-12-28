#!/usr/bin/env bash
# 云效流水线：代码推送后，将云效 main 自动同步到 GitHub
#
# 在云效「变量和缓存 > 字符变量」中配置私密变量 GITHUB_TOKEN（GitHub PAT）后，
# 于「执行命令」步骤调用：bash scripts/sync-to-github.sh
#
# 环境变量：
#   GITHUB_TOKEN      必填，GitHub PAT（公开仓库需 public_repo；私有仓库需 repo）
#   GITHUB_REPO       可选，默认 https://github.com/scpuny/Aether.git
#   SOURCE_BRANCH     可选，默认 main（仅当触发分支匹配时才推送）
#   TARGET_BRANCH     可选，默认 main
set -euo pipefail

GITHUB_REPO="${GITHUB_REPO:-https://github.com/scpuny/Aether.git}"
SOURCE_BRANCH="${SOURCE_BRANCH:-main}"
TARGET_BRANCH="${TARGET_BRANCH:-main}"
GH_TOKEN="${GITHUB_TOKEN:-}"

if [ -z "$GH_TOKEN" ]; then
  echo "ERROR: 缺少 GITHUB_TOKEN，请在云效流水线「变量和缓存」中配置私密变量" >&2
  exit 1
fi

# 云效内置变量 CI_COMMIT_REF_NAME 为触发分支；非 main 分支直接跳过，避免误覆盖
if [ -n "${CI_COMMIT_REF_NAME:-}" ] && [ "$CI_COMMIT_REF_NAME" != "$SOURCE_BRANCH" ]; then
  echo "Skip: 触发分支 $CI_COMMIT_REF_NAME != $SOURCE_BRANCH"
  exit 0
fi

# 定位代码源工作目录（云效代码源下载到 /root/workspace/<source_id> 或 $PROJECT_DIR）
if [ ! -d .git ] && [ -d codeup_repo/.git ]; then
  cd codeup_repo
fi
if [ ! -d .git ] && [ -n "${PROJECT_DIR:-}" ] && [ -d "$PROJECT_DIR/.git" ]; then
  cd "$PROJECT_DIR"
fi
if [ ! -d .git ]; then
  echo "ERROR: 当前目录没有 .git，无法定位代码源" >&2
  exit 1
fi

# 用 http.extraheader 传 Basic 认证：token 不出现在远程 URL 与推送日志中
AUTH_HEADER="Authorization: basic $(printf 'x-access-token:%s' "$GH_TOKEN" | base64 | tr -d '\n')"

git config user.name "${GIT_USER_NAME:-yangbo}"
git config user.email "${GIT_USER_EMAIL:-yangbo@users.noreply.github.com}"

# 云效可能为浅克隆，补全历史后再推送，避免祖先对象缺失被拒
if git rev-parse --is-shallow-repository 2>/dev/null | grep -q true; then
  git fetch --unshallow origin 2>/dev/null || git fetch origin || true
fi

# 云效公共构建集群访问 github.com 偶发中断：低速超时 + 重试，避免长时间挂起
export GIT_HTTP_LOW_SPEED_LIMIT="${GIT_HTTP_LOW_SPEED_LIMIT:-1024}"
export GIT_HTTP_LOW_SPEED_TIME="${GIT_HTTP_LOW_SPEED_TIME:-30}"
if [ -n "${GITHUB_PROXY:-}" ]; then
  export http_proxy="$GITHUB_PROXY" https_proxy="$GITHUB_PROXY"
fi

echo "Syncing $(git rev-parse --short HEAD) -> ${GITHUB_REPO} (${TARGET_BRANCH})"
PUSH_OK=0
for attempt in 1 2 3; do
  if git -c "http.https://github.com/.extraheader=${AUTH_HEADER}" \
       push "$GITHUB_REPO" "HEAD:refs/heads/${TARGET_BRANCH}"; then
    PUSH_OK=1
    break
  fi
  echo "WARN: 第 ${attempt} 次推送失败，稍后重试" >&2
  sleep 5
done
if [ "$PUSH_OK" -ne 1 ]; then
  echo "WARN: 云效构建集群直推 GitHub 失败（出口到 github.com:443 受限）。" >&2
  echo "      已由 GitHub Actions .github/workflows/sync-from-codeup.yml 反向拉取兜底，" >&2
  echo "      数分钟内自动同步并触发打包；如需即时直推，可在流水线变量配置 GITHUB_PROXY。" >&2
  exit 0
fi
echo "Done: GitHub ${TARGET_BRANCH} 已同步"
