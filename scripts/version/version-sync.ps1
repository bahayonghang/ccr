# 版本同步脚本（PowerShell 版本）
# 根 [workspace.package] 是唯一版本源。只有根工作区成员能继承它。

param(
    [switch]$Check,
    [switch]$Verbose
)

$SYNC_TARGETS = @(
    @{ Name = "ccr-types";  Path = "crates/ccr-types/Cargo.toml"; Type = "member" }
    @{ Name = "ccr-db";     Path = "crates/ccr-db/Cargo.toml";    Type = "member" }
    @{ Name = "GPUI Cargo"; Path = "ccr-desktop/Cargo.toml";      Type = "cargo" }
    @{ Name = "VSCode";     Path = "ccr-vscode/package.json";     Type = "json" }
)

# 设置 UTF-8 编码以正确显示中文
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
[Console]::InputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8
try { chcp 65001 | Out-Null } catch {
    # 忽略代码页切换错误，UTF-8 编码设置已在上文完成
}

$ErrorActionPreference = "Stop"

# 获取脚本根目录
$ROOT_DIR = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)

# 配置文件路径
$ROOT_CARGO = Join-Path $ROOT_DIR "Cargo.toml"

# 检查文件是否存在
function Test-RequiredFile {
    param([string]$Path)
    if (-not (Test-Path $Path)) {
        Write-Error "❌ 文件不存在: $Path"
        exit 1
    }
}

Test-RequiredFile $ROOT_CARGO

# 从 Cargo.toml 提取 [package] 区块中的 version
function Get-CargoVersion {
    param(
        [string]$Path,
        [string]$WorkspaceVersion = ""
    )

    $content = Get-Content $Path -Raw
    $section = if ($Path -eq $ROOT_CARGO) { '(?:workspace\.)?package' } else { 'package' }
    if ($content -match "(?ms)^\[$section\]\s*(.*?)(?=^\[|\z)") {
        $block = $matches[1]

        if ($block -match '(?m)^\s*version\.workspace\s*=\s*true\s*(?:#.*)?$') {
            if (-not [string]::IsNullOrWhiteSpace($WorkspaceVersion)) {
                return $WorkspaceVersion.Trim()
            }

            Write-Error "❌ $Path 使用 version.workspace = true，但未提供工作区版本"
            exit 1
        }

        if ($block -match '(?m)^\s*version\s*=\s*"([^"]+)"\s*(?:#.*)?$') {
            return $matches[1].Trim()
        }
    }

    Write-Error "❌ 无法从 $Path 提取版本号"
    exit 1
}

# 从 JSON 文件提取 version
function Get-JsonVersion {
    param([string]$Path)
    
    $json = Get-Content $Path -Raw | ConvertFrom-Json
    if ($json.version) {
        return $json.version.Trim()
    }
    Write-Error "❌ 无法从 $Path 提取版本号"
    exit 1
}

# 更新 Cargo.toml 的 [package] 区块中的 version
function Set-CargoVersion {
    param(
        [string]$Path,
        [string]$NewVersion
    )

    $content = Get-Content $Path -Raw
    
    $pattern = '(?m)(^\[package\](?:(?!^\[).)*?^\s*version\s*=\s*)"[^"]+"'
    $updated = [regex]::Replace($content, $pattern, { param($m) $m.Groups[1].Value + '"' + $NewVersion + '"' }, [System.Text.RegularExpressions.RegexOptions]::Singleline)
    Set-Content -Path $Path -Value $updated -NoNewline
}

# 更新 JSON 文件的 version（优先使用 jq 保留格式）
function Set-JsonVersion {
    param(
        [string]$Path,
        [string]$NewVersion
    )

    # 优先使用 jq 原地更新。不能把 jq 接进 PowerShell 管道再 Out-File -NoNewline：
    # 管道会按行拆开原生命令输出，-NoNewline 拼回去时会丢掉全部换行。
    if (Get-Command jq -ErrorAction SilentlyContinue) {
        $tmp = [System.IO.Path]::GetTempFileName()
        $proc = $null
        try {
            $resolved = (Resolve-Path -LiteralPath $Path).Path
            $psi = [System.Diagnostics.ProcessStartInfo]::new()
            $psi.FileName = (Get-Command jq).Source
            # Arguments 字符串兼容 Windows PowerShell 5.1（没有 ArgumentList）。
            $psi.Arguments = "--arg ver `"$NewVersion`" `".version = `$ver`" `"$resolved`""
            $psi.RedirectStandardOutput = $true
            $psi.RedirectStandardError = $true
            $psi.UseShellExecute = $false
            $psi.CreateNoWindow = $true
            $utf8 = [System.Text.UTF8Encoding]::new($false)
            $psi.StandardOutputEncoding = $utf8
            $psi.StandardErrorEncoding = $utf8
            $proc = [System.Diagnostics.Process]::new()
            $proc.StartInfo = $psi
            if (-not $proc.Start()) {
                throw "无法启动 jq"
            }
            $stdout = $proc.StandardOutput.ReadToEnd()
            $stderr = $proc.StandardError.ReadToEnd()
            $proc.WaitForExit()
            if ($proc.ExitCode -ne 0 -or [string]::IsNullOrWhiteSpace($stdout)) {
                throw "jq 退出码 $($proc.ExitCode): $stderr"
            }
            $original = [System.IO.File]::ReadAllText($Path)
            $newline = if ($original.Contains("`r`n")) { "`r`n" } else { "`n" }
            $text = $stdout -replace "`r`n", "`n" -replace "`n", $newline
            if (-not $text.EndsWith($newline)) {
                $text += $newline
            }
            [System.IO.File]::WriteAllText($tmp, $text, $utf8)
            Move-Item -LiteralPath $tmp -Destination $Path -Force
        }
        catch {
            Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue
            Write-Error "❌ jq 更新 $Path 失败: $_"
            exit 1
        }
        finally {
            if ($null -ne $proc) {
                $proc.Dispose()
            }
        }
    }
    else {
        # 降级到 ConvertTo-Json，发出警告
        if ($Verbose) {
            Write-Warning "jq 未安装，使用 PowerShell 原生 JSON 处理，格式可能会改变"
        }
        $json = Get-Content $Path -Raw | ConvertFrom-Json
        $json.version = $NewVersion
        $json | ConvertTo-Json -Depth 100 | Set-Content -Path $Path -Encoding UTF8
    }
}

$ROOT_VER = Get-CargoVersion $ROOT_CARGO
if ($Verbose) { Write-Host "根版本: $ROOT_VER" }

# 所有目标都必须先通过读取，避免同步时因缺文件而只改一半。
$changes = @(foreach ($target in $SYNC_TARGETS) {
    $path = Join-Path $ROOT_DIR $target.Path
    Test-RequiredFile $path
    $version = switch ($target.Type) {
        "member" { Get-CargoVersion $path $ROOT_VER }
        "cargo"  { Get-CargoVersion $path }
        "json"   { Get-JsonVersion $path }
    }
    if ($Verbose) { Write-Host "$($target.Name) 版本: $version" }
    if ($version -cne $ROOT_VER) {
        Write-Host "  $($target.Path): $version -> $ROOT_VER"
        $target
    }
})

if ($Check) {
    if ($changes.Count -ne 0) {
        Write-Host "版本不一致"
        exit 1
    }
    Write-Host "版本一致性检查通过"
    exit 0
}

if ($changes.Count -eq 0) {
    Write-Host "版本一致，无需同步"
    exit 0
}

foreach ($target in $changes) {
    $path = Join-Path $ROOT_DIR $target.Path
    if ($target.Type -eq "json") {
        Set-JsonVersion $path $ROOT_VER
    } else {
        Set-CargoVersion $path $ROOT_VER
    }
}
Write-Host "同步完成"
