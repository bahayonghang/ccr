#!/usr/bin/env bats
# version-sync.sh 测试套件
# 需要安装 bats: https://github.com/bats-core/bats-core

setup() {
  # 创建临时测试目录
  TEST_DIR="$(mktemp -d)"
  ROOT_DIR="$TEST_DIR/ccr-test"
  mkdir -p "$ROOT_DIR/crates/ccr-types"
  mkdir -p "$ROOT_DIR/crates/ccr-db"
  mkdir -p "$ROOT_DIR/ccr-vscode"
  mkdir -p "$ROOT_DIR/ccr-desktop"
  mkdir -p "$ROOT_DIR/scripts/version"

  # 创建根 Cargo.toml
  cat > "$ROOT_DIR/Cargo.toml" <<EOF
[workspace.package]
version = "1.2.3"
edition = "2021"
EOF

  # 创建 ccr-types Cargo.toml
  cat > "$ROOT_DIR/crates/ccr-types/Cargo.toml" <<EOF
[package]
name = "ccr-types"
version = "1.2.3"
edition = "2021"
EOF

  # 创建 ccr-db Cargo.toml
  cat > "$ROOT_DIR/crates/ccr-db/Cargo.toml" <<EOF
[package]
name = "ccr-db"
version = "1.2.3"
edition = "2021"
EOF

  cat > "$ROOT_DIR/ccr-desktop/Cargo.toml" <<EOF
[package]
name = "ccr-gpui"
rust-version = "1.100"
version = "1.2.3"
[workspace]
[dependencies.gpui-kit]
version = "=1.1.0"
EOF

  # 创建 VSCode package.json
  cat > "$ROOT_DIR/ccr-vscode/package.json" <<EOF
{
  "name": "ccr-vscode",
  "version": "1.2.3",
  "publisher": "ccr"
}
EOF

  # 复制脚本到测试目录
  SCRIPT_DIR="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  cp "$SCRIPT_DIR/scripts/version/version-sync.sh" "$ROOT_DIR/scripts/version/"
  chmod +x "$ROOT_DIR/scripts/version/version-sync.sh"
}

teardown() {
  # 清理测试目录
  if [[ -n "$TEST_DIR" && -d "$TEST_DIR" ]]; then
    rm -rf "$TEST_DIR"
  fi
}

# Git Bash 下 Bats 用例名使用 ASCII，避免多字节名称的编码差异。
@test "check passes for aligned versions" {
  
  run "$ROOT_DIR/scripts/version/version-sync.sh" --check
  
  [ "$status" -eq 0 ]
  [[ "$output" == *"版本一致性检查通过"* ]]
}

@test "GPUI drift is detected and repaired without changing MSRV or dependencies" {
  local manifest="$ROOT_DIR/ccr-desktop/Cargo.toml"
  sed 's/1\.2\.3/0.9.0/' "$manifest" > "$manifest.tmp"
  mv "$manifest.tmp" "$manifest"
  run "$ROOT_DIR/scripts/version/version-sync.sh" --check
  [ "$status" -eq 1 ]
  [[ "$output" == *"ccr-desktop/Cargo.toml"* ]]
  grep -Fxq 'version = "0.9.0"' "$manifest"
  run "$ROOT_DIR/scripts/version/version-sync.sh"
  [ "$status" -eq 0 ]
  grep -Fxq 'version = "1.2.3"' "$manifest"
  grep -Fxq 'rust-version = "1.100"' "$manifest"
  grep -Fxq 'version = "=1.1.0"' "$manifest"
  run "$ROOT_DIR/scripts/version/version-sync.sh" --check
  [ "$status" -eq 0 ]
}

@test "check reports VSCode drift without rewriting it" {
  echo '{"name":"ccr-vscode","version":"0.9.0"}' > "$ROOT_DIR/ccr-vscode/package.json"
  run "$ROOT_DIR/scripts/version/version-sync.sh" --check
  [ "$status" -eq 1 ]
  [[ "$output" == *"ccr-vscode/package.json"* ]]
  grep -Fq '0.9.0' "$ROOT_DIR/ccr-vscode/package.json"
}

@test "sync updates explicit member and VSCode versions" {
  printf '[workspace.package]\nversion = "1.2.4"\n' > "$ROOT_DIR/Cargo.toml"
  run "$ROOT_DIR/scripts/version/version-sync.sh"
  [ "$status" -eq 0 ]
  grep -Fxq 'version = "1.2.4"' "$ROOT_DIR/crates/ccr-types/Cargo.toml"
  grep -Fxq 'version = "1.2.4"' "$ROOT_DIR/crates/ccr-db/Cargo.toml"
  grep -Eq '"version"[[:space:]]*:[[:space:]]*"1\.2\.4"' "$ROOT_DIR/ccr-vscode/package.json"
}

@test "GPUI cannot inherit the root version" {
  printf '[package]\nversion.workspace = true\n' > "$ROOT_DIR/ccr-desktop/Cargo.toml"
  run "$ROOT_DIR/scripts/version/version-sync.sh" --check
  [ "$status" -eq 1 ]
  [[ "$output" == *"ccr-desktop/Cargo.toml"* ]]
}

@test "missing required files fail sync" {
  
  # 删除必需文件
  rm "$ROOT_DIR/ccr-vscode/package.json"

  run "$ROOT_DIR/scripts/version/version-sync.sh"
  
  [ "$status" -eq 1 ]
  [[ "$output" == *"文件不存在"* ]]
}

@test "verbose mode reports root and GPUI versions" {
  
  run "$ROOT_DIR/scripts/version/version-sync.sh" --verbose
  
  [ "$status" -eq 0 ]
  [[ "$output" == *"根版本"* ]]
  [[ "$output" == *"GPUI Cargo 版本"* ]]
}

@test "sync preserves workspace inheritance" {
  
  # 设置 ccr-types 使用 workspace 版本
  cat > "$ROOT_DIR/crates/ccr-types/Cargo.toml" <<EOF
[package]
name = "ccr-types"
version.workspace = true
edition = "2021"
EOF

  # 设置根 Cargo.toml 的 [workspace.package]
  cat > "$ROOT_DIR/Cargo.toml" <<EOF
[workspace]
members = ["crates/*"]

[workspace.package]
version = "1.2.3"
EOF

  run "$ROOT_DIR/scripts/version/version-sync.sh" --verbose
  
  [ "$status" -eq 0 ]
  # 检查 ccr-types 是否保持 workspace 继承
  grep -Fxq 'version.workspace = true' "$ROOT_DIR/crates/ccr-types/Cargo.toml"
}

@test "sync skips aligned versions" {
  
  run "$ROOT_DIR/scripts/version/version-sync.sh"
  
  [ "$status" -eq 0 ]
  [[ "$output" == *"版本一致，无需同步"* ]]
}
