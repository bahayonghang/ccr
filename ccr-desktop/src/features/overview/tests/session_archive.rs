//! 会话归档状态：指标与页头同一判断，过期不显示假的 0，概览自己从不启动索引。
use super::*;
use crate::runtime::insights::RefreshStatus;
use ccr_app::{sessions::archive_index::ArchiveIndex, usage::report_clock::ReportClock};
use ccr_usage::fixtures::create_projection_db;
use chrono::{DateTime, Local, Utc};
use rusqlite::Connection;
use std::path::Path;

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap_or_else(|| panic!("date"))
}

fn time(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .unwrap_or_else(|e| panic!("time: {e}"))
        .with_timezone(&Utc)
}

fn scoped(session_scope: SessionScope, session_count: Option<i64>) -> WorkbenchReport {
    WorkbenchReport {
        session_scope,
        session_count,
        previous_session_count: None,
        ..report_fixture(None)
    }
}

fn label(window: &Window, id: &'static str) -> Option<String> {
    window
        .try_find(id)
        .and_then(|node| node.label().map(str::to_string))
}

#[gpui_kit::test]
fn each_archive_state_is_named_and_only_an_outdated_one_has_a_link(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 800.);
    // 状态、[英文, 中文] 的读数与说明、是否带链接。
    let cases = [
        (
            scoped(SessionScope::Unindexed, None),
            ["Unindexed", "未索引"],
            ["Archive not indexed", "归档未索引"],
            false,
        ),
        (
            scoped(SessionScope::Unreadable, None),
            ["Unavailable", "不可用"],
            ["Session archive cannot be read", "无法读取会话归档"],
            false,
        ),
        (
            scoped(SessionScope::Stale(None), None),
            ["Out of date", "未更新"],
            ["Last complete index time unknown", "上次完整索引时间未知"],
            true,
        ),
        (
            scoped(SessionScope::Stale(Some(date(2026, 10, 30))), None),
            ["Out of date", "未更新"],
            ["Last complete index 2026-10-30", "上次完整索引 2026-10-30"],
            true,
        ),
        (
            scoped(SessionScope::Through(date(2026, 11, 4)), Some(3)),
            ["3", "3"],
            [
                "Fully indexed through 2026-11-04",
                "完整索引截至 2026-11-04",
            ],
            false,
        ),
        // 完整索引成功但范围内没有会话：这才是真实的 0。
        (
            WorkbenchReport {
                previous_session_count: Some(2),
                ..scoped(SessionScope::Window, Some(0))
            },
            ["0", "0"],
            [
                "vs previous 7 days · Down −100% · Previous value 2",
                "较前 7 天 · 下降 −100% · 上期读数 2",
            ],
            false,
        ),
    ];
    cx.update_window(handle, |_, window, cx| {
        for (report, readings, notes, linked) in cases {
            for (index, (language, title, link)) in [
                (Language::English, "Sessions", "Open Agent sessions"),
                (Language::Chinese, "会话", "打开 Agent 会话"),
            ]
            .into_iter()
            .enumerate()
            {
                cx.set_global(language);
                show(&view, report.clone(), window, cx);
                let scope = report.session_scope;
                let model = OverviewReadModel::build(&report, language, "");
                let cell = &model.kpis.sessions;
                assert_eq!(cell.reading.as_ref(), readings[index], "{scope:?}");
                assert_eq!(cell.is_state, report.session_count.is_none(), "{scope:?}");
                assert_eq!(
                    note_label(window, "overview-total-sessions"),
                    format!("{title} · {}", notes[index])
                );
                assert_eq!(
                    label(window, "overview-open-sessions"),
                    linked.then(|| link.to_string()),
                    "{scope:?}"
                );
            }
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("archive states: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn sessions_compare_like_the_other_metrics(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        for (previous, english, chinese) in [
            (
                Some(2),
                "vs previous 7 days · Up +100% · Previous value 2",
                "较前 7 天 · 增加 +100% · 上期读数 2",
            ),
            (
                Some(8),
                "vs previous 7 days · Down −50% · Previous value 8",
                "较前 7 天 · 下降 −50% · 上期读数 8",
            ),
            (Some(0), "No records in previous period", "上一周期无记录"),
            (
                None,
                "Previous period could not be read",
                "上一周期读取失败",
            ),
        ] {
            let report = WorkbenchReport {
                previous_session_count: previous,
                ..report_fixture(None)
            };
            for (language, title, note) in [
                (Language::English, "Sessions", english),
                (Language::Chinese, "会话", chinese),
            ] {
                cx.set_global(language);
                show(&view, report.clone(), window, cx);
                assert_eq!(
                    note_label(window, "overview-total-sessions"),
                    format!("{title} · {note}")
                );
            }
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("session comparison: {e}"));
    stage.owner.shutdown();
}

#[test]
fn the_header_line_dates_the_archive_and_warns_only_when_out_of_date() {
    let clock = ReportClock::fixed_utc(time("2026-11-06T09:30:00Z"));
    let at = |value| SessionArchiveStatus::Known(ArchiveIndex::CompletedAt(time(value)));
    // 7 天范围从 10-31 开始。
    for (status, english, chinese, warning) in [
        (
            SessionArchiveStatus::Known(ArchiveIndex::Unindexed),
            "Session archive not indexed",
            "会话归档未索引",
            false,
        ),
        (
            SessionArchiveStatus::Unreadable,
            "Session archive unavailable: cannot be read",
            "会话归档不可用：无法读取",
            false,
        ),
        (
            SessionArchiveStatus::Known(ArchiveIndex::TimeUnknown),
            "Session archive out of date · Last complete index time unknown",
            "会话归档未更新 · 上次完整索引时间未知",
            true,
        ),
        (
            at("2026-10-31T07:59:00+08:00"),
            "Session archive out of date · Last complete index 10-30 23:59 UTC",
            "会话归档未更新 · 上次完整索引 10-30 23:59 UTC",
            true,
        ),
        // 跨年时写出年份。
        (
            at("2025-11-05T14:34:00Z"),
            "Session archive out of date · Last complete index 2025-11-05 14:34 UTC",
            "会话归档未更新 · 上次完整索引 2025-11-05 14:34 UTC",
            true,
        ),
        (
            at("2026-10-31T00:00:00Z"),
            "Session archive last complete index 10-31 00:00 UTC",
            "会话归档上次完整索引 10-31 00:00 UTC",
            false,
        ),
        (
            at("2026-11-06T02:04:00Z"),
            "Session archive last complete index 11-06 02:04 UTC",
            "会话归档上次完整索引 11-06 02:04 UTC",
            false,
        ),
    ] {
        for (language, line) in [(Language::English, english), (Language::Chinese, chinese)] {
            assert_eq!(
                SessionArchiveCopy::new(status, clock, clock.window(7), language, " UTC"),
                SessionArchiveCopy {
                    line: line.into(),
                    warning
                }
            );
        }
    }
    // 同一归档在更长的范围内不算过期。
    let old = at("2026-10-30T23:59:00Z");
    assert!(SessionArchiveCopy::new(old, clock, clock.window(7), Language::English, "").warning);
    assert!(!SessionArchiveCopy::new(old, clock, clock.window(30), Language::English, "").warning);
}

#[gpui_kit::test]
fn header_follows_the_shown_range_and_disappears_for_ssh(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let services = stage.services();
    let (handle, view) = Stage::open_with(services.clone(), cx, 1280., 800.);
    cx.update_window(handle, |_, window, cx| {
        let old = Utc::now() - chrono::Duration::days(20);
        view.update(cx, |this, cx| {
            this.show_session_archive(
                SessionArchiveStatus::Known(ArchiveIndex::CompletedAt(old)),
                cx,
            );
        });
        for (days, stale) in [(7, true), (30, false), (7, true)] {
            let report = WorkbenchReport {
                as_of: Local::now().format("%Y-%m-%d").to_string(),
                window_days: days,
                ..report_fixture(None)
            };
            show(&view, report, window, cx);
            assert!(window.find("overview-session-archive").visible());
            assert_eq!(
                window.try_find("overview-session-archive-stale").is_some(),
                stale,
                "{days}"
            );
        }
        services.select_environment(EnvironmentId::Ssh("fixture".into()));
        view.update(cx, |this, cx| this.open_remote(None, cx));
        window.render_frame(cx);
        assert!(window.try_find("overview-session-archive").is_none());
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("header range: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn past_midnight_the_header_still_judges_by_the_shown_report(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let (handle, view) = stage.open(cx, 1280., 800.);
    let days_ago = |days| Local::now() - chrono::Duration::days(days);
    let day = |days| days_ago(days).format("%Y-%m-%d").to_string();
    // 当前内容是昨天读的 7 天报告（起始日在 7 天前），日期随后翻到今天。
    let yesterday = |session_scope, session_count| WorkbenchReport {
        as_of: day(1),
        ..scoped(session_scope, session_count)
    };
    cx.update_window(handle, |_, window, cx| {
        for (indexed, scope, count, stale) in [
            // 完整索引停在起始日：指标是“完整索引截至”，页头也不能说未更新。
            (
                7,
                SessionScope::Through(days_ago(7).date_naive()),
                Some(3),
                false,
            ),
            (
                8,
                SessionScope::Stale(Some(days_ago(8).date_naive())),
                None,
                true,
            ),
        ] {
            view.update(cx, |this, cx| {
                this.show_session_archive(
                    SessionArchiveStatus::Known(ArchiveIndex::CompletedAt(
                        days_ago(indexed).with_timezone(&Utc),
                    )),
                    cx,
                );
            });
            show(&view, yesterday(scope, count), window, cx);
            assert_eq!(
                window.try_find("overview-open-sessions").is_some(),
                stale,
                "{indexed}"
            );
            assert_eq!(
                window.try_find("overview-session-archive-stale").is_some(),
                stale,
                "{indexed}"
            );
        }
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("past midnight: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
fn the_link_takes_the_keyboard_and_wraps_inside_its_cell(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    for (width, height) in [(1280., 800.), (theme::MIN_WIDTH, theme::MIN_HEIGHT)] {
        for language in [Language::English, Language::Chinese] {
            let (handle, view) = stage.open_framed(cx, width, height);
            cx.update_window(handle, |_, window, cx| {
                cx.set_global(language);
                view.update(cx, |this, cx| {
                    this.show_session_archive(
                        SessionArchiveStatus::Known(ArchiveIndex::TimeUnknown),
                        cx,
                    );
                });
                show_status(&view, stale_status(), window, cx);
                show(&view, scoped(SessionScope::Stale(None), None), window, cx);
                let band = window.find("overview-kpis").bounds();
                let link = window.find("overview-open-sessions").bounds();
                assert!(link.right() <= band.right() - px(16.), "{link:?} {band:?}");
                assert!(link.bottom() <= band.bottom(), "{link:?} {band:?}");
                let note = window.find("overview-total-sessions-note").bounds();
                assert!(link.left() >= note.left() && link.right() <= note.right());
                let page = window.find("overview-root").bounds();
                let line = window.find("overview-session-archive").bounds();
                assert!(line.right() <= page.right() - px(16.), "{line:?} {page:?}");
                assert!(line.bottom() <= band.top());
                assert_eq!(view.read(cx).scroll.max_offset().x, px(0.));

                view.update(cx, |this, cx| this.focus_main(window, cx));
                for _ in 0..20 {
                    window.render_frame(cx);
                    if window.find("overview-open-sessions").focused() == Some(true) {
                        break;
                    }
                    window.press("tab", cx);
                }
                assert_eq!(window.find("overview-open-sessions").focused(), Some(true));
                window.press("enter", cx);
                assert!(
                    view.update(cx, |this, _| this.take_pending()) == Some(OverviewLink::Sessions)
                );
                window.remove_window();
            })
            .unwrap_or_else(|e| panic!("sessions link {width}: {e}"));
        }
    }
    stage.owner.shutdown();
}

fn write_session(root: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let dir = root.join("home/.codex/sessions/2026/11/06");
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("sessions: {e}"));
    let path = dir.join(format!("rollout-{name}.jsonl"));
    std::fs::write(&path, body).unwrap_or_else(|e| panic!("session: {e}"));
    path
}

fn session_now(root: &Path, name: &str) {
    let now = Utc::now().to_rfc3339();
    write_session(
        root,
        name,
        &format!(
            r#"{{"type":"response_item","timestamp":"{now}","payload":{{"type":"message","role":"user","content":"fixture"}}}}"#
        ),
    );
}

/// 旧版本留下、从未由 Tauri 迁移的归档：一条旧会话，来源在 60 天前成功。
fn legacy_archive(db: &Path) -> DateTime<Utc> {
    let at = Utc::now() - chrono::Duration::days(60);
    let conn = Connection::open(db).unwrap_or_else(|e| panic!("archive: {e}"));
    conn.execute_batch(include_str!(
        "../../../../../crates/ccr-app/src/sessions/fixtures/legacy_archive.sql"
    ))
    .unwrap_or_else(|e| panic!("legacy schema: {e}"));
    conn.execute(
        "INSERT INTO usage_session_archive
             (archive_id, session_id, platform, cwd, file_path, created_at, updated_at, archived_at)
         VALUES ('old', 'old', 'codex', '/synthetic', '/synthetic/old.jsonl', ?1, ?1, ?1)",
        [at.to_rfc3339()],
    )
    .unwrap_or_else(|e| panic!("legacy row: {e}"));
    conn.execute(
        "INSERT INTO usage_session_source_state
             (platform, source_path, source_kind, source_stat_hash, last_success_at)
         VALUES ('codex', '/synthetic/old.jsonl', 'file', 'old', ?1)",
        [at.to_rfc3339()],
    )
    .unwrap_or_else(|e| panic!("legacy source: {e}"));
    at
}

fn saved(db: &Path) -> DateTime<Utc> {
    let conn = Connection::open(db).unwrap_or_else(|e| panic!("archive: {e}"));
    let value: String = conn
        .query_row(
            "SELECT last_complete_at FROM usage_session_index_state",
            [],
            |row| row.get(0),
        )
        .unwrap_or_else(|e| panic!("saved time: {e}"));
    time(&value)
}

fn minute(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%m-%d %H:%M").to_string()
}

fn sessions_value(window: &Window) -> Option<String> {
    window
        .try_find("overview-total-sessions")
        .and_then(|node| node.value().map(str::to_string))
}

fn local_services(owner: &RuntimeOwner, root: &Path) -> Services {
    Services::new(
        owner.handle(),
        ConfigSource::Fixture {
            profiles: root.join("profiles.toml"),
            registry: root.join("config.toml"),
            delay: Duration::ZERO,
        },
    )
    .with_insights_paths(InsightsPaths {
        usage_root: root.join("llmusage"),
        archive_db: root.join("archive.db"),
        provider_home: root.join("home"),
    })
}

fn open_shell(cx: &mut TestAppContext, services: Services) -> AnyWindowHandle {
    cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                crate::shell::Shell::new_with_preferences(
                    services,
                    Ok(Default::default()),
                    window,
                    cx,
                )
            })
        })
        .unwrap_or_else(|e| panic!("shell: {e}"))
        .0
    })
}

#[gpui_kit::test]
async fn an_index_updates_the_status_and_readings_in_place(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let root = stage.root.path();
    create_projection_db(&root.join("llmusage"));
    let db = root.join("archive.db");
    let legacy = legacy_archive(&db);
    let bad = write_session(root, "bad", "{broken");
    session_now(root, "one");
    let before = std::fs::read(&db).unwrap_or_else(|e| panic!("archive: {e}"));
    let services = local_services(&stage.owner, root);
    let requests = InsightsRequests::new(&services);
    let (handle, view) = Stage::open_with(services, cx, 1280., 800.);
    let settled = |days: u16| {
        let view = view.clone();
        move |window: &mut Window, cx: &mut gpui_kit::App| {
            let this = view.read(cx);
            !this.loading
                && this.report.as_ref().is_some_and(|r| r.window_days == days)
                && window.try_find("overview-session-archive").is_some()
        }
    };
    // 打开、刷新和切换范围都只读：旧归档一个字节也不变，也不启动索引。
    for days in [7, 30, 90, 7] {
        cx.update_window(handle, |_, _, cx| {
            view.update(cx, |this, cx| this.set_days(days, cx));
        })
        .unwrap_or_else(|e| panic!("range: {e}"));
        view.update(cx, |this, cx| this.refresh(cx));
        cx.wait_for(handle, Duration::from_secs(10), settled(days))
            .await;
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let stale = days < 60;
            assert_eq!(
                window.try_find("overview-session-archive-stale").is_some(),
                stale
            );
            assert_eq!(
                window.try_find("overview-open-sessions").is_some(),
                stale,
                "{days}"
            );
        })
        .unwrap_or_else(|e| panic!("legacy {days}: {e}"));
        assert!(matches!(requests.refresh_status(), RefreshStatus::Idle));
        assert!(std::fs::read(&db).unwrap_or_default() == before, "{days}");
    }

    let index = |request_id| {
        requests
            .refresh_archive(RequestKey {
                environment: requests.environment(),
                platform: Platform::Codex,
                generation: request_id,
                request_id,
            })
            .unwrap_or_else(|e| panic!("index: {e:?}"))
            .unwrap_or_else(|| panic!("index joined another run"))
    };
    // 部分失败写入了今天的会话，但不推进完整时间：仍是未更新，不给出数字。
    let revision = view.read_with(cx, |this, _| this.report_revision);
    drop(index(1));
    cx.wait_for(handle, Duration::from_secs(10), |_, cx| {
        view.read(cx).report_revision > revision
    })
    .await;
    assert_eq!(saved(&db).timestamp(), legacy.timestamp());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let value = sessions_value(window).unwrap_or_default();
        assert!(value.contains("Out of date"), "{value}");
        let line = label(window, "overview-session-archive").unwrap_or_default();
        assert!(line.contains("out of date"), "{line}");
        assert!(line.contains(&minute(legacy)), "{line}");
    })
    .unwrap_or_else(|e| panic!("partial: {e}"));

    // 完整成功后不用再点任何按钮，页头和指标一起更新。
    std::fs::remove_file(bad).unwrap_or_else(|e| panic!("bad: {e}"));
    drop(index(2));
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        sessions_value(window).as_deref() == Some("Sessions · 7D: 1")
            && label(window, "overview-session-archive").is_some_and(|line| {
                line.starts_with("Session archive last complete index ")
                    && line.contains(&minute(saved(&db)))
            })
    })
    .await;
    cx.update_window(handle, |_, window, _| {
        assert!(window.try_find("overview-session-archive-stale").is_none());
        assert!(window.try_find("overview-open-sessions").is_none());
        window.remove_window();
    })
    .unwrap_or_else(|e| panic!("indexed: {e}"));
    stage.owner.shutdown();
}

#[gpui_kit::test]
async fn one_index_from_the_linked_page_is_remembered_after_a_restart(cx: &mut TestAppContext) {
    let stage = Stage::boot(cx);
    let root = stage.root.path();
    create_projection_db(&root.join("llmusage"));
    let db = root.join("archive.db");
    legacy_archive(&db);
    session_now(root, "one");
    let services = local_services(&stage.owner, root);
    let requests = InsightsRequests::new(&services);
    let handle = open_shell(cx, services);
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        window.try_find("overview-open-sessions").is_some()
    })
    .await;
    assert!(matches!(requests.refresh_status(), RefreshStatus::Idle));
    cx.update_window(handle, |_, window, cx| {
        window.click("overview-open-sessions", cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert!(window.try_find("overview-root").is_none());
        assert!(window.find("page-agent-sessions").visible());
    })
    .unwrap_or_else(|e| panic!("sessions link: {e}"));
    // 会话页按自己的规则在后台更新归档。
    cx.wait_for(handle, Duration::from_secs(10), |_, _| {
        matches!(requests.refresh_status(), RefreshStatus::Finished(..))
    })
    .await;
    let at = saved(&db);
    assert!(at > Utc::now() - chrono::Duration::minutes(5));
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("close: {e}"));

    // 重启：新的运行时没有任何进程内记录。
    let restarted = RuntimeOwner::new().unwrap_or_else(|e| panic!("runtime: {e}"));
    let services = local_services(&restarted, root);
    let requests = InsightsRequests::new(&services);
    let handle = open_shell(cx, services);
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        sessions_value(window).as_deref() == Some("Sessions · 7D: 1")
            && window.try_find("overview-session-archive").is_some()
    })
    .await;
    assert!(requests.index_snapshot().last_success.is_none());
    // 占住写锁，会话页自己的更新无法完成：显示的只能是已保存的时间。
    let lock = Connection::open(&db).unwrap_or_else(|e| panic!("lock: {e}"));
    lock.execute_batch("BEGIN IMMEDIATE")
        .unwrap_or_else(|e| panic!("lock: {e}"));
    cx.update_window(handle, |_, window, cx| {
        let line = label(window, "overview-session-archive").unwrap_or_default();
        assert!(line.contains(&minute(at)), "{line}");
        window.click("nav-agent-sessions", cx);
    })
    .unwrap_or_else(|e| panic!("restarted: {e}"));
    let expected = at
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    cx.wait_for(handle, Duration::from_secs(10), |window, _| {
        label(window, "session-index-info").is_some_and(|info| info.contains(&expected))
    })
    .await;
    assert!(requests.index_snapshot().last_success.is_none());
    drop(lock);
    cx.update_window(handle, |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("close: {e}"));
    restarted.shutdown();
    stage.owner.shutdown();
}
