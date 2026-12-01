#![allow(clippy::unwrap_used)]

use std::process::Command;

fn run_help(args: &[&str]) -> String {
    let temp = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ccr"))
        .args(args)
        .env("CCR_ROOT", temp.path())
        .env("NO_COLOR", "1")
        .env("CLICOLOR", "0")
        .env("COLUMNS", "120")
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "command failed: {:?}\nstdout:\n{}\nstderr:\n{}",
        args,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn root_help_includes_guided_tasks() {
    let stdout = run_help(&["--help"]);

    assert!(stdout.contains("常用任务:"));
    assert!(stdout.contains("查看平台与 Profile"));
    assert!(stdout.contains("ccr current"));
    assert!(stdout.contains("ccr platform list"));
    assert!(stdout.contains("ccr claude profile --help"));
    assert!(stdout.contains("ccr codex profile --help"));
    assert!(stdout.contains("ccr grok profile --help"));
    for retired in [
        "ccr platform switch",
        "ccr platform current",
        "ccr platform info",
        "ccr platform init",
        "ccr platform profile",
    ] {
        assert!(
            !stdout.contains(retired),
            "root help contains {retired}: {stdout}"
        );
    }
    assert!(stdout.contains("切换 Codex Auth"));
    assert!(stdout.contains("登出官方运行时登录"));
    assert!(stdout.contains("初始化当前项目"));
    assert!(stdout.contains("project"));
}

#[test]
fn help_subcommand_matches_root_help() {
    let direct_help = run_help(&["--help"]);
    let help_command = run_help(&["help"]);

    assert_eq!(help_command, direct_help);
}

#[test]
fn help_subcommand_supports_nested_codex_auth_path() {
    let direct_help = run_help(&["codex", "auth", "--help"]);
    let help_command = run_help(&["help", "codex", "auth"]);

    assert_eq!(help_command, direct_help);
    assert!(help_command.contains("ccr.exe codex auth") || help_command.contains("ccr codex auth"));
    assert!(help_command.contains("cli_auth_credentials_store = file"));
}

#[test]
fn codex_fix_help_exposes_explicit_runtime_repair() {
    let stdout = run_help(&["codex", "fix", "--help"]);

    assert!(stdout.contains("--repair-runtime"));
    assert!(stdout.contains("--dry-run"));
    assert!(stdout.contains("--doctor"));
    assert!(stdout.contains("显式重放当前 CCR profile"));
    assert!(stdout.contains("默认只做本地进程清理与 CCR profile/runtime 诊断，不调用上游"));
}

#[test]
fn help_subcommand_supports_platform_path() {
    let direct_help = run_help(&["platform", "--help"]);
    let help_command = run_help(&["help", "platform"]);

    assert_eq!(help_command, direct_help);
    assert!(help_command.contains("ccr platform list"));
    assert!(help_command.contains("ccr current"));
    assert!(help_command.contains("ccr claude profile --help"));
    assert!(help_command.contains("ccr codex profile --help"));
    assert!(help_command.contains("ccr grok profile --help"));

    for retired in ["switch", "current", "info", "init", "profile"] {
        assert!(
            !help_command.lines().any(|line| {
                line.trim_start()
                    .strip_prefix(retired)
                    .is_some_and(|rest| rest.starts_with(char::is_whitespace))
            }),
            "platform help exposes retired `{retired}` command: {help_command}"
        );
        assert!(
            !help_command.contains(&format!("ccr platform {retired}")),
            "platform help recommends retired `{retired}` command: {help_command}"
        );
    }
}

#[test]
fn removed_platform_subcommands_return_clap_unknown_subcommand_error() {
    let temp_dir = tempfile::tempdir().unwrap();
    let lock_dir = temp_dir.path().join("locks");
    std::fs::create_dir_all(&lock_dir).unwrap();

    for args in [
        &["platform", "init", "grok"][..],
        &["platform", "switch", "codex"][..],
        &["platform", "current"][..],
        &["platform", "info", "claude"][..],
        &["platform", "profile", "list"][..],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ccr"))
            .args(args)
            .env("HOME", temp_dir.path())
            .env("USERPROFILE", temp_dir.path())
            .env("CCR_ROOT", temp_dir.path())
            .env("CCR_LOCK_DIR", &lock_dir)
            .env("NO_COLOR", "1")
            .env("CLICOLOR", "0")
            .output()
            .unwrap();

        assert!(!output.status.success(), "expected failure for {args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("unrecognized subcommand"),
            "expected Clap unknown-subcommand error for {args:?}, got:\n{stderr}"
        );
    }
}

#[test]
fn root_and_profile_help_hide_deprecated_commands_and_keep_validate_current_visible() {
    for flag in ["--help", "-h"] {
        let stdout = run_help(&[flag]);
        assert!(
            stdout.contains("ccr [选项] [命令]"),
            "missing updated usage in `ccr {flag}`:\n{stdout}"
        );
        assert!(
            !stdout.contains("[配置名称]"),
            "`ccr {flag}` must hide [配置名称]:\n{stdout}"
        );

        for visible in ["validate", "current"] {
            assert!(
                stdout.lines().any(|line| {
                    line.trim_start()
                        .strip_prefix(visible)
                        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
                }),
                "`ccr {flag}` must keep `{visible}` visible:\n{stdout}"
            );
        }

        for hidden in [
            "list", "switch", "add", "delete", "enable", "disable", "init", "export", "import",
            "clear", "optimize",
        ] {
            assert!(
                !stdout.lines().any(|line| {
                    line.trim_start()
                        .strip_prefix(hidden)
                        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
                }),
                "`ccr {flag}` must hide `{hidden}`:\n{stdout}"
            );
        }
    }

    for platform in ["claude", "codex", "grok"] {
        for flag in ["--help", "-h"] {
            let stdout = run_help(&[platform, "profile", flag]);
            assert!(
                !stdout.lines().any(|line| {
                    line.trim_start()
                        .strip_prefix("set-field")
                        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
                }),
                "`ccr {platform} profile {flag}` must hide `set-field`:\n{stdout}"
            );
        }
    }
}

#[test]
fn platform_profile_help_lists_init_for_supported_platforms() {
    for platform in ["claude", "codex", "grok"] {
        let stdout = run_help(&[platform, "profile", "--help"]);
        assert!(
            stdout
                .lines()
                .any(|line| line.trim_start().starts_with("init")),
            "{platform} profile help does not list init: {stdout}"
        );

        let direct_help_action = run_help(&[platform, "profile", "help"]);
        assert_eq!(direct_help_action, stdout);

        let help_command = run_help(&["help", platform, "profile"]);
        assert_eq!(help_command, stdout);
    }
}

#[test]
fn initialized_ccr_init_output_does_not_recommend_retired_platform_init() {
    let temp_dir = tempfile::tempdir().unwrap();
    let root = temp_dir.path().join(".ccr");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("config.toml"), "[claude]\nenabled = true\n").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_ccr"))
        .arg("init")
        .env("CCR_ROOT", &root)
        .env("HOME", temp_dir.path())
        .env("USERPROFILE", temp_dir.path())
        .env("NO_COLOR", "1")
        .env("CLICOLOR", "0")
        .output()
        .unwrap();
    assert!(output.status.success());

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("ccr platform init"), "{stdout}");
    assert!(
        stdout.contains("下一步\n  查看平台列表\n    ccr platform list\n"),
        "{stdout}"
    );
}

#[test]
fn platform_not_found_message_recommends_supported_profile_init_commands() {
    let message = ccr_core::CcrError::PlatformNotFound("unknown".to_string()).user_message();

    assert!(!message.contains("ccr platform init"), "{message}");
    assert!(message.contains("ccr claude profile init"), "{message}");
    assert!(message.contains("ccr codex profile init"), "{message}");
    assert!(message.contains("ccr grok profile init"), "{message}");
}

#[test]
fn help_subcommand_supports_clean_path() {
    let direct_help = run_help(&["clean", "--help"]);
    let help_command = run_help(&["help", "clean"]);

    assert_eq!(help_command, direct_help);
    assert!(help_command.contains("打开菜单: ccr clean"));
    assert!(help_command.contains("ccr clean planfiles --dry-run"));
    assert!(help_command.contains("ccr clean planfiles --all --dry-run"));
    assert!(help_command.contains("ccr clean --all"));
    assert!(help_command.contains("ccr clean backups --dry-run"));
    assert!(help_command.contains("ccr clean storage --dry-run"));
}

#[test]
fn clean_storage_help_explains_dry_run_and_force() {
    let stdout = run_help(&["clean", "storage", "--help"]);

    assert!(stdout.contains("--dry-run"), "{stdout}");
    assert!(stdout.contains("--force"), "{stdout}");
    assert!(stdout.contains("不实际删除"), "{stdout}");
    assert!(stdout.contains("跳过确认"), "{stdout}");
}

#[test]
fn help_subcommand_supports_project_init_path() {
    let project_help = run_help(&["project", "--help"]);
    let nested_project_help = run_help(&["help", "project"]);
    assert_eq!(nested_project_help, project_help);
    assert!(project_help.contains("Git"));
    assert!(project_help.contains("Trellis"));
    assert!(project_help.contains("mini-trellis"));
    assert!(project_help.contains("--workflow"));
    assert!(project_help.contains(".gitignore"));
    assert!(!project_help.contains("默认勾选五项"));

    let direct_help = run_help(&["project", "init", "--help"]);
    let help_command = run_help(&["help", "project", "init"]);
    assert_eq!(help_command, direct_help);

    // 1. --workflow 参数及其可选值 trellis / mini-trellis
    assert!(help_command.contains("--workflow"), "{help_command}");
    assert!(help_command.contains("trellis"), "{help_command}");
    assert!(help_command.contains("mini-trellis"), "{help_command}");
    assert!(
        help_command.contains("--workflow mini-trellis"),
        "{help_command}"
    );

    // 2. 交互模式默认推荐 mini-trellis，-y 非交互模式默认兼容 trellis
    assert!(
        help_command.contains("默认推荐 mini-trellis"),
        "{help_command}"
    );
    assert!(help_command.contains("--yes"), "{help_command}");
    assert!(
        help_command.contains("ccr -y project init"),
        "{help_command}"
    );
    assert!(help_command.contains("trellis init"), "{help_command}");
    assert!(help_command.contains("mini-trellis init"), "{help_command}");
    assert!(
        help_command.contains("git config user.name"),
        "{help_command}"
    );
    assert!(
        !project_help.contains("预填 git config user.name"),
        "{project_help}"
    );
    assert!(
        !help_command.contains("预填 git config user.name"),
        "{help_command}"
    );
    assert!(
        help_command.contains("手动输入开发者用户名"),
        "{help_command}"
    );
    assert!(help_command.contains("git init"), "{help_command}");
    assert!(
        !help_command.contains("交互模式默认勾选五项"),
        "{help_command}"
    );

    // 3. 两套引擎各自的宿主平台集合（trellis 5 项含 Grok vs mini-trellis 4 项不含 Grok）
    for platform in ["Claude Code", "Codex", "Cursor", "Oh My Pi", "Grok"] {
        assert!(
            help_command.contains(platform),
            "missing platform {platform} in:\n{help_command}"
        );
    }
    assert!(
        help_command.contains("5 项") && help_command.contains("4 项"),
        "expected explicit 5 vs 4 platform counts in:\n{help_command}"
    );
    assert!(
        help_command.contains("不含 Grok"),
        "expected mini-trellis Grok exclusion note in:\n{help_command}"
    );

    // 4. 固定 8 条 .gitignore 规则
    for rule in [
        ".agents/",
        ".claude/",
        ".codex/",
        ".cursor/",
        ".omp/",
        ".grok/",
        "ref/",
        "skills-lock.json",
    ] {
        assert!(
            help_command.contains(rule),
            "missing ignore rule {rule} in:\n{help_command}"
        );
        assert!(
            project_help.contains(rule),
            "missing ignore rule {rule} in:\n{project_help}"
        );
    }
}

#[test]
fn legacy_init_help_remains_user_configuration_command() {
    let stdout = run_help(&["init", "--help"]);

    assert!(stdout.contains("[已弃用，将在 8.0 移除]"));
    assert!(stdout.contains("初始化配置文件"));
    assert!(stdout.contains("ccr <claude|codex|grok> profile init"));
    assert!(stdout.contains("--force"));
    assert!(!stdout.contains(".ccs_config.toml"));
    assert!(!stdout.contains("trellis init"));
    assert!(!stdout.contains("mini-trellis"));
}

#[test]
fn hidden_legacy_and_retired_subcommand_help_shows_status_and_canonical_replacements() {
    let switch_help = run_help(&["switch", "--help"]);
    assert!(switch_help.contains("[已退休]"), "{switch_help}");
    assert!(
        switch_help.contains("ccr <claude|codex|grok> profile switch <name>"),
        "{switch_help}"
    );
    assert!(!switch_help.contains("示例: ccr switch"), "{switch_help}");

    for deprecated in [
        "list", "add", "delete", "enable", "disable", "init", "export", "import", "clear",
        "optimize",
    ] {
        let stdout = run_help(&[deprecated, "--help"]);
        assert!(
            stdout.contains("[已弃用，将在 8.0 移除]"),
            "`ccr {deprecated} --help` missing deprecation marker:\n{stdout}"
        );
        assert!(
            stdout.contains("ccr <claude|codex|grok> profile"),
            "`ccr {deprecated} --help` missing canonical replacement:\n{stdout}"
        );
    }
}

#[test]
fn bare_project_requires_an_explicit_action() {
    let output = Command::new(env!("CARGO_BIN_EXE_ccr"))
        .arg("project")
        .env("NO_COLOR", "1")
        .env("CLICOLOR", "0")
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Usage"));
}

#[test]
fn grok_auth_help_includes_logout_boundary() {
    let stdout = run_help(&["grok", "auth", "--help"]);

    assert!(stdout.contains("ccr grok auth off"));
    assert!(stdout.contains("auth.json"));
    assert!(
        !stdout.contains("mcp_credentials.json")
            || stdout.contains("不读取或写入 mcp_credentials.json")
    );
}

#[test]
fn version_subcommand_omits_opencode_entry() {
    let stdout = run_help(&["version"]);

    assert!(!stdout.contains("opencode"));
    assert!(stdout.contains("ccr grok auth"));
    assert!(stdout.contains("ccr <claude|codex|grok> profile list"));
    assert!(stdout.contains("ccr <claude|codex|grok> profile switch <name>"));
    assert!(!stdout.contains("ccr platform switch"));
}

#[test]
fn public_help_surfaces_never_recommend_hidden_or_retired_commands() {
    let surfaces: &[&[&str]] = &[
        &["--help"],
        &["-h"],
        &["version"],
        &["platform", "--help"],
        &["claude", "--help"],
        &["codex", "--help"],
        &["grok", "--help"],
        &["claude", "profile", "--help"],
        &["codex", "profile", "--help"],
        &["grok", "profile", "--help"],
        &["claude", "profile", "create", "--help"],
        &["codex", "profile", "create", "--help"],
        &["grok", "profile", "create", "--help"],
    ];

    for args in surfaces {
        let stdout = run_help(args);
        for banned in [
            "ccr list",
            "ccr add",
            "ccr delete",
            "ccr -y delete",
            "ccr --yes delete",
            "ccr switch",
            "ccr init",
            "ccr platform switch",
            "ccr platform current",
            "ccr platform info",
            "ccr platform init",
            "ccr platform profile",
            "set-field",
            "profiles.toml",
            "--auth-token <",
            "--api-key <",
        ] {
            assert!(
                !stdout.contains(banned),
                "`ccr {}` contains banned recommendation `{banned}`:\n{stdout}",
                args.join(" ")
            );
        }
    }

    for platform in ["claude", "codex", "grok"] {
        let platform_help = run_help(&[platform, "--help"]);
        assert!(
            platform_help.contains(&format!("ccr {platform} profile --help")),
            "`ccr {platform} --help` must guide users to `profile --help`:\n{platform_help}"
        );
    }
}

#[test]
fn version_flag_returns_short_version_output() {
    let stdout = run_help(&["--version"]);

    assert!(stdout.contains(env!("CARGO_PKG_VERSION")));
    assert!(!stdout.contains("常用入口"));
}

#[test]
fn version_subcommand_reports_short_flag_usage_hint() {
    let stdout = run_help(&["version", "--help"]);

    assert!(stdout.contains("ccr --version"));
    assert!(stdout.contains("ccr -V"));
}

#[test]
fn platform_profile_export_and_import_help_parity_and_boundaries() {
    for platform in ["claude", "codex", "grok"] {
        let profile_help = run_help(&[platform, "profile", "--help"]);
        for sub in ["export", "import"] {
            assert!(
                profile_help
                    .lines()
                    .any(|line| line.trim_start().starts_with(sub)),
                "{platform} profile --help missing `{sub}`:\n{profile_help}"
            );
        }

        let export_direct = run_help(&[platform, "profile", "export", "--help"]);
        let export_cmd = run_help(&["help", platform, "profile", "export"]);
        assert_eq!(export_cmd, export_direct);
        for expected in [
            "--tag",
            "--output",
            "--stdout",
            "--no-secrets",
            "--json",
            "--yes",
            "常用任务:",
            "边界:",
            "Schema v1",
            "退出码 64",
        ] {
            assert!(
                export_direct.contains(expected),
                "{platform} profile export --help missing `{expected}`:\n{export_direct}"
            );
        }

        let import_direct = run_help(&[platform, "profile", "import", "--help"]);
        let import_cmd = run_help(&["help", platform, "profile", "import"]);
        assert_eq!(import_cmd, import_direct);
        for expected in [
            "--stdin",
            "--on-conflict",
            "skip",
            "overwrite",
            "rename",
            "--dedup",
            "--replace",
            "--dry-run",
            "--no-apply",
            "--expected-revision",
            "--json",
            "--yes",
            "常用任务:",
            "边界:",
            "0600 备份",
        ] {
            assert!(
                import_direct.contains(expected),
                "{platform} profile import --help missing `{expected}`:\n{import_direct}"
            );
        }
    }
}
