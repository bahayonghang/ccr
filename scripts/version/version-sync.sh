#!/usr/bin/env bash
set -euo pipefail

# 根 [workspace.package] 是唯一版本源。只有根工作区成员能继承它。
SYNC_TARGETS=(
  "ccr-types:crates/ccr-types/Cargo.toml:member"
  "ccr-db:crates/ccr-db/Cargo.toml:member"
  "GPUI Cargo:ccr-desktop/Cargo.toml:cargo"
  "VSCode:ccr-vscode/package.json:json"
)

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")"/../.. && pwd)"
ROOT_CARGO="$ROOT_DIR/Cargo.toml"

die() {
  echo "错误: $1" >&2
  exit 1
}

require_file() {
  local f="$1"
  [[ -f "$f" ]] || die "文件不存在: $f"
}

# 只读取包版本，不能把 rust-version 或依赖表中的 version 当成包版本。
extract_cargo_version() {
  local file="$1" kind="$2" version
  version="$(awk -v kind="$kind" '
    /^\[/ {
      package = /^\[package\]/ || (kind == "root" && /^\[workspace\.package\]/)
      next
    }
    package && kind == "member" && /^[[:space:]]*version\.workspace[[:space:]]*=[[:space:]]*true[[:space:]]*(#.*)?$/ {
      print "workspace"; exit
    }
    package && /^[[:space:]]*version[[:space:]]*=[[:space:]]*"[^"]+"/ {
      split($0, fields, "\""); print fields[2]; exit
    }
  ' "$file")"
  [[ -n "$version" ]] || die "无法从 $file 提取包版本号"
  if [[ "$version" == workspace && "$kind" == member ]]; then
    version="$ROOT_VER"
  fi
  printf '%s' "$version"
}

extract_json_version() {
  local file="$1" version
  if command -v jq &>/dev/null; then
    version="$(jq -er '.version // empty' "$file" | tr -d '\r')" || die "无法从 $file 提取版本号"
  else
    version="$(sed -nE 's/.*"version"[[:space:]]*:[[:space:]]*"([^"]+)".*/\1/p' "$file" | head -n1)"
  fi
  [[ -n "$version" ]] || die "$file 缺少 version 字段"
  printf '%s' "$version"
}

CHECK_ONLY=false
VERBOSE=false
for arg in "$@"; do
  case "$arg" in
    --check|-c)
      CHECK_ONLY=true
      ;;
    --verbose|-v)
      VERBOSE=true
      ;;
  esac
done

require_file "$ROOT_CARGO"
ROOT_VER="$(extract_cargo_version "$ROOT_CARGO" root)"
[[ "$VERBOSE" == true ]] && echo "根版本: $ROOT_VER"

# 所有目标都必须先通过读取，避免同步时因缺文件而只改一半。
changes=()
for target in "${SYNC_TARGETS[@]}"; do
  IFS=: read -r name relative kind <<< "$target"
  file="$ROOT_DIR/$relative"
  require_file "$file"
  if [[ "$kind" == json ]]; then
    version="$(extract_json_version "$file")"
  else
    version="$(extract_cargo_version "$file" "$kind")"
  fi
  [[ "$VERBOSE" == true ]] && echo "$name 版本: $version"
  if [[ "$version" != "$ROOT_VER" ]]; then
    echo "  $relative: $version -> $ROOT_VER"
    changes+=("$target")
  fi
done

if [[ "$CHECK_ONLY" == true ]]; then
  [[ "${#changes[@]}" == 0 ]] || die "版本不一致"
  echo "版本一致性检查通过"
  exit 0
fi
if [[ "${#changes[@]}" == 0 ]]; then
  echo "版本一致，无需同步"
  exit 0
fi

tmp=""
trap 'if [[ -n "$tmp" ]]; then rm -f "$tmp"; fi' EXIT
for target in "${changes[@]}"; do
  IFS=: read -r name relative kind <<< "$target"
  file="$ROOT_DIR/$relative"
  tmp="$(mktemp)"
  if [[ "$kind" != json ]]; then
    sed -E "/^\[package\]/,/^\[/s/^([[:space:]]*version[[:space:]]*=[[:space:]]*)\"[^\"]+\"/\1\"$ROOT_VER\"/" "$file" > "$tmp"
  elif command -v jq &>/dev/null; then
    jq --arg ver "$ROOT_VER" '.version = $ver' "$file" > "$tmp"
  else
    sed -E "s/(\"version\"[[:space:]]*:[[:space:]]*\")[^\"]+\"/\1$ROOT_VER\"/" "$file" > "$tmp"
  fi
  mv "$tmp" "$file"
  tmp=""
done
echo "同步完成"
