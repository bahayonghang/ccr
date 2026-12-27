# version-sync.ps1 测试套件
# 需要安装 Pester: Install-Module Pester -Force

BeforeAll {
    $root = Join-Path $TestDrive "ccr-test"
    $scriptPath = Join-Path $root "scripts/version/version-sync.ps1"
    $shell = (Get-Process -Id $PID).Path
    New-Item -Path "$root/crates/ccr-types" -ItemType Directory -Force | Out-Null
    New-Item -Path "$root/crates/ccr-db" -ItemType Directory -Force | Out-Null
    New-Item -Path "$root/ccr-vscode" -ItemType Directory -Force | Out-Null
    New-Item -Path "$root/ccr-desktop" -ItemType Directory -Force | Out-Null
    New-Item -Path "$root/scripts/version" -ItemType Directory -Force | Out-Null

    Copy-Item "$PSScriptRoot/version-sync.ps1" $scriptPath
}

Describe "version-sync.ps1 基础功能测试" {
    BeforeEach {
    @'
[workspace.package]
version = "1.2.3"
edition = "2021"
'@ | Set-Content -Path "$root/Cargo.toml" -Encoding UTF8

    @'
[package]
name = "ccr-types"
version = "1.2.3"
edition = "2021"
'@ | Set-Content -Path "$root/crates/ccr-types/Cargo.toml" -Encoding UTF8

    @'
[package]
name = "ccr-db"
version = "1.2.3"
edition = "2021"
'@ | Set-Content -Path "$root/crates/ccr-db/Cargo.toml" -Encoding UTF8

    @'
{
  "name": "ccr-vscode",
  "version": "1.2.3",
  "publisher": "ccr"
}
'@ | Set-Content -Path "$root/ccr-vscode/package.json" -Encoding UTF8

    @'
[package]
name = "ccr-gpui"
rust-version = "1.100"
version = "1.2.3"
[workspace]
[dependencies.gpui-kit]
version = "=1.1.0"
'@ | Set-Content -Path "$root/ccr-desktop/Cargo.toml" -Encoding UTF8
    }

    It "版本一致时检查成功" {
        $result = & $shell -NoProfile -File $scriptPath -Check -Verbose 2>&1
        $LASTEXITCODE | Should -Be 0
        $result | Out-String | Should -Match 'GPUI Cargo'
    }

    It "VSCode 漂移时检查失败并保持文件不变" {
        $package = "$root/ccr-vscode/package.json"
        '{"name":"ccr-vscode","version":"0.9.0"}' | Set-Content $package
        $result = & $shell -NoProfile -File $scriptPath -Check 2>&1
        $LASTEXITCODE | Should -Be 1
        $result | Out-String | Should -Match 'ccr-vscode/package.json'
        (Get-Content $package -Raw | ConvertFrom-Json).version | Should -Be '0.9.0'
    }

    It "同步显式成员和 VSCode 版本，保留 JSON 换行" {
        "[workspace.package]`nversion = `"1.2.4`"" | Set-Content "$root/Cargo.toml"
        $package = "$root/ccr-vscode/package.json"
        $beforeLines = @(Get-Content $package).Count
        & $shell -NoProfile -File $scriptPath | Out-Null
        $LASTEXITCODE | Should -Be 0
        (Get-Content $package -Raw | ConvertFrom-Json).version | Should -Be '1.2.4'
        foreach ($member in 'ccr-types', 'ccr-db') {
            Get-Content "$root/crates/$member/Cargo.toml" | Should -Contain 'version = "1.2.4"'
        }
        if (Get-Command jq -ErrorAction SilentlyContinue) {
            $lines = @(Get-Content $package)
            $lines.Count | Should -Be $beforeLines
            $lines[2] | Should -Be '  "version": "1.2.4",'
            $lines[3] | Should -Be '  "publisher": "ccr"'
        }
    }

    It "文件不存在时应报错退出" {
        Remove-Item "$root/ccr-vscode/package.json" -Force
        $result = & $shell -NoProfile -File $scriptPath 2>&1
        $LASTEXITCODE | Should -Be 1
        $result | Out-String | Should -Match 'package.json'
    }

    It "独立 GPUI 版本漂移被检测并同步，不改 MSRV 或依赖版本" {
        $manifest = "$root/ccr-desktop/Cargo.toml"
        (Get-Content $manifest -Raw).Replace('1.2.3', '0.9.0') | Set-Content $manifest
        $result = & $shell -NoProfile -File $scriptPath -Check 2>&1
        $LASTEXITCODE | Should -Be 1
        $result | Out-String | Should -Match 'ccr-desktop/Cargo.toml'
        Get-Content $manifest | Should -Contain 'version = "0.9.0"'
        & $shell -NoProfile -File $scriptPath | Out-Null
        $LASTEXITCODE | Should -Be 0
        Get-Content $manifest | Should -Contain 'version = "1.2.3"'
        Get-Content $manifest | Should -Contain 'rust-version = "1.100"'
        Get-Content $manifest | Should -Contain 'version = "=1.1.0"'
    }

    It "独立 GPUI 不允许继承根版本" {
        "[package]`nversion.workspace = true" | Set-Content "$root/ccr-desktop/Cargo.toml"
        $result = & $shell -NoProfile -File $scriptPath -Check 2>&1
        $LASTEXITCODE | Should -Be 1
        $result | Out-String | Should -Match 'ccr-desktop'
    }

    It "workspace 版本继承不应被覆盖" {
        $manifest = "$root/crates/ccr-types/Cargo.toml"
        "[package]`nversion.workspace = true" | Set-Content $manifest
        & $shell -NoProfile -File $scriptPath | Out-Null
        $LASTEXITCODE | Should -Be 0
        Get-Content $manifest | Should -Contain 'version.workspace = true'
    }
}
