#![allow(clippy::unwrap_used)]
use super::*;
use crate::runtime::{Services, preferences::DesktopPreferences, profiles::tests::fixture};
use ccr_app::runtime::RuntimeOwner;
use gpui_kit::{AppContext, TestAppContext, VisualTestContext, WindowOptions, test::TestWindowExt};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};

struct Login {
    status: Mutex<Status>,
    writes: Mutex<Vec<bool>>,
    apply: bool,
    takeover: bool,
}
impl Startup for Login {
    fn read(&self) -> Status {
        let mut status = self.status.lock().unwrap();
        let seen = *status;
        if self.takeover {
            *status = Status::Conflict;
        }
        seen
    }
    fn compare_exchange(&self, previous: Status, enable: bool) -> Result<(), Status> {
        let mut status = self.status.lock().unwrap();
        if *status != previous {
            return Err(*status);
        }
        self.writes.lock().unwrap().push(enable);
        if self.apply {
            *status = if enable { Status::On } else { Status::Off };
        }
        Ok(())
    }
}
impl Login {
    fn new(apply: bool) -> Self {
        Self {
            status: Mutex::new(Status::Off),
            writes: Mutex::new(vec![]),
            apply,
            takeover: false,
        }
    }
}

#[test]
fn login_and_local_launch_modes_share_one_slot_in_either_order() {
    use crate::runtime::LaunchMode;
    use crate::{
        LaunchDecision::{Hold, Independent, Skip},
        LaunchOrigin::{Login, Manual},
        SessionSlot::*,
        reserve_instance,
    };
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().as_os_str().to_owned();
    let plain = LaunchMode::parse([]).unwrap();
    let insights = LaunchMode::parse([
        "--insights-usage-root".into(),
        root.clone(),
        "--insights-archive-db".into(),
        root.clone(),
        "--insights-provider-home".into(),
        root,
    ])
    .unwrap();
    for manual in [&plain, &insights] {
        for (first, origin) in [(manual, Manual), (&plain, Login)] {
            let slot = Cell::new(None);
            let acquire = |source| match slot.get() {
                None => {
                    slot.set(Some(source));
                    First(())
                }
                Some(existing) => Occupied(existing, ()),
            };
            assert!(matches!(reserve_instance(first, origin, acquire), Hold(())));
            assert!(matches!(reserve_instance(&plain, Login, acquire), Skip));
            let next = reserve_instance(manual, Manual, acquire);
            match origin {
                Manual => assert!(matches!(next, Hold(())), "allow a second manual launch"),
                Login => assert!(matches!(next, Skip)),
            }
        }
    }
    assert!(matches!(
        reserve_instance::<()>(&LaunchMode::Probe, Manual, |_| panic!()),
        Independent
    ));
    assert!(matches!(
        reserve_instance::<()>(&plain, Login, |_| Unavailable),
        Skip
    ));
    assert!(matches!(
        reserve_instance::<()>(&plain, Manual, |_| Unavailable),
        Independent
    ));
}

#[test]
fn intervening_registration_survives_both_enable_and_disable() {
    for (current, desired) in [(Status::Off, true), (Status::On, false)] {
        let backend = Login {
            takeover: true,
            status: Mutex::new(current),
            ..Login::new(true)
        };
        assert_eq!(register(&backend, Some(desired)), Status::Conflict);
        assert!(backend.writes.lock().unwrap().is_empty());
    }
}

#[test]
fn login_is_verified_repeatable_and_does_not_replace_a_conflict() {
    let backend = Login::new(true);
    assert_eq!(register(&backend, None), Status::Off);
    for desired in [true, true, false, false] {
        assert_eq!(
            register(&backend, Some(desired)),
            if desired { Status::On } else { Status::Off }
        );
    }
    *backend.status.lock().unwrap() = Status::Conflict;
    assert_eq!(register(&backend, Some(false)), Status::Conflict);
    assert_eq!(register(&backend, Some(true)), Status::Conflict);
    assert_eq!(*backend.writes.lock().unwrap(), [true, false]);
    assert_eq!(register(&Login::new(false), Some(true)), Status::Failed);
}

#[derive(Default)]
struct FakeTray {
    ready: Cell<bool>,
    icon: Cell<bool>,
    hidden: Cell<bool>,
    blocked: Cell<bool>,
    restores: Cell<usize>,
}
impl Tray for Rc<FakeTray> {
    fn install(&mut self, _: bool) -> bool {
        self.icon.set(self.ready.get());
        self.ready.get()
    }
    fn repair_icon(&mut self) -> bool {
        self.icon.set(self.ready.get());
        self.icon.get()
    }
    fn hide(&mut self) -> bool {
        self.hidden.set(self.ready.get());
        self.hidden.get()
    }
    fn restore(&mut self) -> bool {
        if !self.blocked.get() {
            self.hidden.set(false);
        }
        self.restores.set(self.restores.get() + 1);
        !self.hidden.get()
    }
    fn remove(&mut self) {
        assert!(!self.hidden.get());
        self.icon.set(false);
    }
}

fn await_state(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    mut ready: impl FnMut(&mut Window) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        if cx
            .update_window(handle, |_, w, cx| {
                w.render_frame(cx);
                ready(w)
            })
            .unwrap()
        {
            return;
        }
        assert!(Instant::now() < deadline);
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::yield_now();
    }
}

fn open_lifecycle_window(
    cx: &mut TestAppContext,
) -> (
    gpui_kit::AnyWindowHandle,
    gpui_kit::Entity<Shell>,
    tempfile::TempDir,
    RuntimeOwner,
) {
    use gpui_kit::{Bounds, WindowBounds, point, px, size};
    cx.executor().allow_parking();
    let (root, source) = fixture();
    let owner = RuntimeOwner::new().unwrap();
    let (handle, shell) = cx.update(|cx| {
        crate::init_ui(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(960.), px(640.)),
                ))),
                ..Default::default()
            },
            cx,
            |w, cx| {
                cx.new(|cx| {
                    Shell::new_with_preferences(
                        Services::new(owner.handle(), source),
                        Ok(DesktopPreferences::default()),
                        w,
                        cx,
                    )
                })
            },
        )
        .unwrap()
    });
    (handle, shell, root, owner)
}

#[gpui_kit::test]
fn returning_to_workbench_verifies_external_login_changes_without_a_tray(cx: &mut TestAppContext) {
    let (handle, shell, _root, owner) = open_lifecycle_window(cx);
    let login = Arc::new(Login::new(true));
    cx.update_window(handle, |_, w, cx| {
        shell.update(cx, |shell, cx| {
            shell.lifecycle.startup = Some(login.clone());
            shell.update_startup(None, cx);
        });
        w.render_frame(cx);
        w.click("nav-settings", cx);
        w.render_frame(cx);
        w.click("settings-nav-workbench", cx);
    })
    .unwrap();
    await_state(cx, handle, |w| {
        w.find("start-at-login").disabled() != Some(true)
    });
    cx.update_window(handle, |_, w, cx| {
        assert_eq!(w.find("close-to-tray").disabled(), Some(true));
        assert_eq!(w.find("start-at-login").checked(), Some(false));
        w.click("settings-nav-appearance", cx);
        w.render_frame(cx);
        *login.status.lock().unwrap() = Status::On;
        w.click("settings-nav-workbench", cx);
        w.render_frame(cx);
        assert!(
            w.find("start-at-login")
                .label()
                .unwrap()
                .contains("Checking")
        );
    })
    .unwrap();
    await_state(cx, handle, |w| {
        w.find("start-at-login").checked() == Some(true)
    });
    assert!(login.writes.lock().unwrap().is_empty());
    cx.update_window(handle, |_, w, cx| w.click("start-at-login", cx))
        .unwrap();
    await_state(cx, handle, |w| {
        w.find("start-at-login").checked() == Some(false)
    });
    assert_eq!(*login.writes.lock().unwrap(), [false]);
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn login_recheck_keeps_keyboard_focus_across_failures_and_three_themes(cx: &mut TestAppContext) {
    use crate::{locales::Language, theme::Preference};
    for (theme, language, failed, conflict, enabled) in [
        (
            Preference::Light,
            Language::English,
            "not verified",
            "Another registration",
            "Registered",
        ),
        (
            Preference::Dark,
            Language::Chinese,
            "未能核实",
            "其他注册项",
            "已为当前用户注册",
        ),
        (
            Preference::Black,
            Language::English,
            "not verified",
            "Another registration",
            "Registered",
        ),
    ] {
        let (handle, shell, _root, owner) = open_lifecycle_window(cx);
        let login = Arc::new(Login::new(true));
        cx.update_window(handle, |_, w, cx| {
            shell.update(cx, |shell, cx| {
                shell.lifecycle.startup = Some(login.clone());
                let mut prefs = shell.preference_snapshot(cx);
                prefs.theme = theme;
                prefs.language = language;
                prefs.typography.ui_size = 20;
                shell.save_preferences(prefs, w, cx);
            });
            w.render_frame(cx);
            w.click("nav-settings", cx);
            w.render_frame(cx);
            w.click("settings-nav-workbench", cx);
        })
        .unwrap();
        await_state(cx, handle, |w| {
            w.find("start-at-login").disabled() != Some(true)
        });
        cx.update_window(handle, |_, w, cx| {
            for _ in 0..40 {
                if w.find("start-at-login").focused() == Some(true) {
                    break;
                }
                w.press("tab", cx);
                w.render_frame(cx);
            }
            assert_eq!(w.find("start-at-login").focused(), Some(true));
            *login.status.lock().unwrap() = Status::Failed;
            w.press("space", cx);
        })
        .unwrap();
        for (label, next) in [(failed, Status::Conflict), (conflict, Status::On)] {
            await_state(cx, handle, |w| {
                w.try_find("login-recheck")
                    .is_some_and(|b| b.disabled() != Some(true))
            });
            cx.update_window(handle, |_, w, cx| {
                let button = w.find("login-recheck");
                assert_eq!(button.focused(), Some(true));
                assert!(button.label().unwrap().contains(label));
                assert!(button.bounds().right() <= w.find("settings-body").bounds().right());
                *login.status.lock().unwrap() = next;
                w.press("enter", cx);
            })
            .unwrap();
        }
        await_state(cx, handle, |w| {
            w.try_find("start-at-login")
                .is_some_and(|b| b.checked() == Some(true))
        });
        cx.update_window(handle, |_, w, cx| {
            let switch = w.find("start-at-login");
            assert_eq!(switch.focused(), Some(true));
            assert!(switch.label().unwrap().contains(enabled));
            assert!(switch.bounds().right() <= w.find("settings-body").bounds().right());
            w.press("space", cx);
        })
        .unwrap();
        await_state(cx, handle, |w| {
            w.find("start-at-login").checked() == Some(false)
        });
        assert_eq!(*login.writes.lock().unwrap(), [false]);
        cx.update_window(handle, |_, w, _| w.remove_window())
            .unwrap();
        owner.shutdown();
    }
}

#[gpui_kit::test]
fn diagnostics_distinguish_installation_actual_recovery_and_opt_out(cx: &mut TestAppContext) {
    let (handle, shell, _root, owner) = open_lifecycle_window(cx);
    let tray = Rc::new(FakeTray::default());
    tray.ready.set(true);
    cx.update_window(handle, |_, w, cx| {
        shell.update(cx, |shell, cx| {
            shell.lifecycle.tray = Some(Box::new(tray.clone()));
            shell.apply_tray(true, cx);
        });
        w.render_frame(cx);
        w.click("nav-settings", cx);
        w.render_frame(cx);
        w.click("settings-nav-diagnostics", cx);
    })
    .unwrap();
    await_state(cx, handle, |w| w.try_find("env-hide-status").is_some());
    cx.update_window(handle, |_, w, cx| {
        assert_eq!(
            w.find("env-tray-status").label(),
            Some("Tray icon installed.")
        );
        assert_eq!(
            w.find("env-hide-status").label(),
            Some("Hide and restore not yet verified.")
        );
        shell.update(cx, |shell, cx| {
            shell.window_close(w, cx);
            shell.tray_event(Event::Quit, w, cx);
        });
        w.render_frame(cx);
        assert!(w.try_find("dialog").is_some());
        w.press("escape", cx);
        w.render_frame(cx);
        assert!(w.try_find("dialog").is_none());
        assert_eq!(
            w.find("env-hide-status").label(),
            Some("Window hidden and restored.")
        );
        shell.update(cx, |shell, cx| shell.apply_tray(false, cx));
        w.render_frame(cx);
        assert_eq!(
            w.find("env-tray-status").label(),
            Some("Close to tray is off.")
        );
        assert_eq!(
            w.find("env-hide-status").label(),
            Some("Window hidden and restored.")
        );
        shell.update(cx, |shell, cx| {
            shell.apply_tray(true, cx);
            shell.window_close(w, cx);
            tray.icon.set(false);
            tray.ready.set(false);
            tray.blocked.set(true);
            shell.tray_event(Event::Lost, w, cx);
        });
        w.render_frame(cx);
        assert_eq!(
            w.find("env-tray-status").label(),
            Some("Tray icon unavailable.")
        );
        assert_eq!(
            w.find("env-hide-status").label(),
            Some("Hide or restore failed.")
        );
    })
    .unwrap();
    tray.blocked.set(false);
    cx.simulate_prompt_answer("Retry restore");
    cx.run_until_parked();
    assert!(!tray.hidden.get());
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
fn controls_are_independent_and_losing_recovery_keeps_the_window_open(cx: &mut TestAppContext) {
    let (handle, shell, root, owner) = open_lifecycle_window(cx);
    let tray = Rc::new(FakeTray::default());
    let login = Arc::new(Login::new(true));
    cx.update_window(handle, |_, w, cx| {
        shell.update(cx, |shell, cx| {
            shell.lifecycle.tray = Some(Box::new(tray.clone()));
            shell.lifecycle.tray_status = Status::Off;
            shell.lifecycle.startup = Some(login.clone());
            shell.update_startup(None, cx);
        });
        w.render_frame(cx);
        w.click("nav-settings", cx);
        w.render_frame(cx);
        w.click("settings-nav-workbench", cx);
        w.render_frame(cx);
        w.click("close-to-tray", cx);
        w.render_frame(cx);
        assert!(
            w.find("close-to-tray")
                .label()
                .unwrap()
                .contains("Tray unavailable")
        );
        assert!(!tray.hidden.get());
    })
    .unwrap();
    await_state(cx, handle, |w| {
        w.find("start-at-login").disabled() != Some(true)
    });
    cx.update_window(handle, |_, w, cx| {
        tray.ready.set(true);
        for _ in 0..40 {
            if w.find("close-to-tray").focused() == Some(true) {
                break;
            }
            w.press("tab", cx);
            w.render_frame(cx);
        }
        assert_eq!(w.find("close-to-tray").focused(), Some(true));
        w.press("space", cx);
        w.render_frame(cx);
        assert_eq!(w.find("close-to-tray").checked(), Some(true));
        assert_eq!(w.find("start-at-login").checked(), Some(false));
        w.press("tab", cx);
        w.render_frame(cx);
        assert_eq!(w.find("start-at-login").focused(), Some(true));
        w.press("enter", cx);
    })
    .unwrap();
    await_state(cx, handle, |w| {
        w.find("start-at-login").checked() == Some(true)
            && w.try_find("preferences-status").is_none()
    });
    let saved: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.path().join("desktop-gpui/preferences.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(saved["close_to_tray"], true);
    assert_eq!(saved["confirm_quit"], true);
    assert_eq!(login.read(), Status::On);
    assert!(!VisualTestContext::from_window(handle, cx).simulate_close());
    cx.run_until_parked();
    assert!(tray.hidden.get());
    cx.update_window(handle, |_, w, cx| {
        tray.blocked.set(true);
        shell.update(cx, |shell, cx| shell.tray_event(Event::Lost, w, cx));
        assert!(tray.hidden.get());
        assert!(!shell.read(cx).preferences_closing);
        tray.blocked.set(false);
    })
    .unwrap();
    cx.simulate_prompt_answer("Retry restore");
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(!tray.hidden.get());
        assert_eq!(w.find("close-to-tray").checked(), Some(false));
        assert_eq!(w.find("start-at-login").checked(), Some(true));
        w.click("close-to-tray", cx);
        shell.update(cx, |shell, cx| shell.tray_event(Event::Lost, w, cx));
        assert_eq!(
            tray.restores.get(),
            2,
            "visible or minimized window must stay put"
        );
        w.render_frame(cx);
        w.click("close-to-tray", cx);
        tray.ready.set(false);
    })
    .unwrap();
    assert!(!VisualTestContext::from_window(handle, cx).simulate_close());
    cx.run_until_parked();
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        assert!(!tray.hidden.get());
        assert!(!shell.read(cx).preferences_closing);
        assert!(w.try_find("dialog").is_none());
        assert_eq!(w.find("close-to-tray").checked(), Some(false));
        w.click("start-at-login", cx);
    })
    .unwrap();
    await_state(cx, handle, |w| {
        w.find("start-at-login").checked() == Some(false)
    });
    assert_eq!(*login.writes.lock().unwrap(), [true, false]);
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}

fn enter_tray_settings(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    shell: &gpui_kit::Entity<Shell>,
) {
    let tray = Rc::new(FakeTray::default());
    tray.ready.set(true);
    cx.update_window(handle, |_, w, cx| {
        shell.update(cx, |shell, cx| {
            shell.lifecycle.tray = Some(Box::new(tray.clone()));
            shell.apply_tray(false, cx);
        });
        w.render_frame(cx);
        w.click("nav-settings", cx);
        w.render_frame(cx);
        w.click("settings-nav-workbench", cx);
    })
    .unwrap();
    await_state(cx, handle, |w| w.try_find("preferences-status").is_none());
}

#[gpui_kit::test]
fn failed_tray_save_needs_explicit_retry_after_another_instance_opts_out(cx: &mut TestAppContext) {
    let (handle, shell, root, owner) = open_lifecycle_window(cx);
    enter_tray_settings(cx, handle, &shell);
    let path = root.path().join("desktop-gpui/preferences.json");
    let read =
        || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap();
    let lock =
        ccr_core::core::FileLock::new(path.with_extension("json.lock"), Duration::ZERO).unwrap();
    cx.update_window(handle, |_, w, cx| w.click("close-to-tray", cx))
        .unwrap();
    await_state(cx, handle, |w| w.try_find("preferences-retry").is_some());
    drop(lock);
    let mut external = read();
    external["close_to_tray"] = false.into();
    external["confirm_quit"] = false.into();
    std::fs::write(&path, external.to_string()).unwrap();
    cx.update_window(handle, |_, w, cx| {
        assert_eq!(w.find("close-to-tray").checked(), Some(true));
        w.click("settings-nav-appearance", cx);
        w.render_frame(cx);
        w.click("settings-nav-workbench", cx);
    })
    .unwrap();
    await_state(cx, handle, |w| {
        w.try_find("preferences-status").is_none() || w.try_find("preferences-retry").is_some()
    });
    assert_eq!(read()["close_to_tray"], false);
    assert_eq!(read()["confirm_quit"], false);
    cx.update_window(handle, |_, w, cx| w.click("preferences-retry", cx))
        .unwrap();
    await_state(cx, handle, |w| w.try_find("preferences-status").is_none());
    assert_eq!(read()["close_to_tray"], true);
    assert_eq!(read()["confirm_quit"], false);
    cx.update_window(handle, |_, w, _| w.remove_window())
        .unwrap();
    owner.shutdown();
}

#[gpui_kit::test]
async fn rejected_tray_choice_is_not_replayed_by_quit(cx: &mut TestAppContext) {
    let (handle, shell, root, owner) = open_lifecycle_window(cx);
    enter_tray_settings(cx, handle, &shell);
    let runtime = owner.handle();
    let mut blockers = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    for index in 0..ccr_app::runtime::MAX_OPERATIONS {
        let key = RequestKey {
            environment: EnvironmentId::Local("tray-queue-fixture".into()),
            platform: Platform::Claude,
            generation: 0,
            request_id: index as u64,
        };
        // 等启动时的后台查询释放余下的名额，再确定性地占满队列。
        loop {
            let result = runtime.job(key.clone(), |cancel, _| {
                tokio::runtime::Handle::current().block_on(cancel.cancelled());
                Completion::<(), ()>::Cancelled
            });
            match result {
                Err(ccr_app::runtime::AdmissionError::Full) if Instant::now() < deadline => {
                    cx.run_until_parked();
                    std::thread::yield_now();
                }
                other => {
                    blockers.push(other.unwrap());
                    break;
                }
            }
        }
    }
    cx.update_window(handle, |_, w, cx| {
        w.click("close-to-tray", cx);
        w.render_frame(cx);
        assert!(w.try_find("preferences-retry").is_some());
        assert_eq!(w.find("close-to-tray").checked(), Some(true));
    })
    .unwrap();
    for blocker in &blockers {
        blocker.request_cancel();
    }
    for mut blocker in blockers {
        let _ = blocker.next().await;
    }
    let path = root.path().join("desktop-gpui/preferences.json");
    let read =
        || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap();
    let mut external = read();
    external["close_to_tray"] = false.into();
    std::fs::write(&path, external.to_string()).unwrap();
    quit_tray_window(cx, handle, &shell);
    assert_eq!(read()["close_to_tray"], false);
    assert_eq!(read()["confirm_quit"], true);
    owner.shutdown();
}

#[gpui_kit::test]
fn stale_window_saves_and_quit_preserve_another_instances_tray_choice(cx: &mut TestAppContext) {
    let (handle, shell, root, owner) = open_lifecycle_window(cx);
    enter_tray_settings(cx, handle, &shell);
    let path = root.path().join("desktop-gpui/preferences.json");
    let read =
        || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap();
    for enabled in [true, false, true] {
        cx.update_window(handle, |_, w, cx| {
            w.click("close-to-tray", cx);
            w.render_frame(cx);
        })
        .unwrap();
        await_state(cx, handle, |w| w.try_find("preferences-status").is_none());
        assert_eq!(read()["close_to_tray"], enabled);
        // 同一文件上的另一个手动实例刚刚提交了相反的选择。
        let mut external = read();
        external["close_to_tray"] = (!enabled).into();
        std::fs::write(&path, external.to_string()).unwrap();
        cx.update_window(handle, |_, w, cx| {
            w.click("settings-nav-appearance", cx);
            w.render_frame(cx);
            w.click("settings-nav-workbench", cx);
        })
        .unwrap();
        await_state(cx, handle, |w| w.try_find("preferences-status").is_none());
        assert_eq!(read()["close_to_tray"], !enabled);
    }
    quit_tray_window(cx, handle, &shell);
    assert_eq!(read()["close_to_tray"], false);
    assert_eq!(read()["confirm_quit"], true);
    owner.shutdown();
}

fn quit_tray_window(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    shell: &gpui_kit::Entity<Shell>,
) {
    cx.update_window(handle, |_, w, cx| {
        shell.update(cx, |shell, cx| {
            shell.close_guard.confirm.set(false);
            shell.tray_event(Event::Quit, w, cx);
        });
    })
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while cx.update_window(handle, |_, _, _| ()).is_ok() {
        assert!(Instant::now() < deadline);
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::yield_now();
    }
}

#[gpui_kit::test]
fn failed_recovery_keeps_the_draft_and_requires_a_visible_quit_decision(cx: &mut TestAppContext) {
    let (handle, shell, _root, owner) = open_lifecycle_window(cx);
    let tray = Rc::new(FakeTray::default());
    tray.ready.set(true);
    tray.blocked.set(true);
    cx.update_window(handle, |_, w, cx| {
        w.render_frame(cx);
        w.click("nav-settings", cx);
        w.render_frame(cx);
        shell.update(cx, |shell, cx| {
            shell
                .settings_nav
                .search
                .update(cx, |input, cx| input.set_value("unsaved draft", w, cx));
            shell.lifecycle.tray = Some(Box::new(tray.clone()));
            shell.apply_tray(true, cx);
            shell.window_close(w, cx);
            tray.icon.set(false);
            shell.tray_event(Event::Lost, w, cx);
            shell.tray_event(Event::Lost, w, cx);
            assert!(
                tray.icon.get(),
                "recover the tray as a second entry when possible"
            );
            assert!(
                !shell.preferences_closing,
                "losing the icon does not authorize quit"
            );
        });
    })
    .unwrap();
    assert!(cx.pending_prompt().unwrap().1.contains("Unsaved changes"));
    cx.simulate_prompt_answer("Retry restore");
    cx.run_until_parked();
    assert!(
        cx.has_pending_prompt(),
        "repeated recovery failure must keep a reachable action"
    );
    assert!(tray.hidden.get());
    tray.blocked.set(false);
    cx.simulate_prompt_answer("Retry restore");
    cx.run_until_parked();
    assert!(!tray.hidden.get());
    assert!(!cx.has_pending_prompt());
    cx.update_window(handle, |_, w, cx| {
        shell.update(cx, |shell, cx| {
            assert_eq!(
                shell.settings_nav.search_query(cx).as_ref(),
                "unsaved draft"
            );
            assert!(!shell.preferences_closing);
            shell.apply_tray(true, cx);
            shell.window_close(w, cx);
            tray.blocked.set(true);
            shell.tray_event(Event::Quit, w, cx);
            assert!(!shell.preferences_closing);
        });
    })
    .unwrap();
    assert!(
        cx.has_pending_prompt(),
        "quit confirmation must survive a blocked main window"
    );
    cx.simulate_prompt_answer("Quit CCR");
    cx.run_until_parked();
    assert!(cx.update(|cx| shell.read(cx).preferences_closing));
    owner.shutdown();
}

#[gpui_kit::test]
fn hiding_preserves_work_and_explicit_tray_quit_drains_in_flight_work(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_root, source) = fixture();
    let owner = RuntimeOwner::new().unwrap();
    let runtime = owner.handle();
    let (handle, shell) = cx.update(|cx| {
        crate::init_ui(cx);
        crate::install_shutdown(cx, runtime.clone());
        gpui_kit::open_window(WindowOptions::default(), cx, |w, cx| {
            cx.new(|cx| {
                Shell::new_with_preferences(
                    Services::new(runtime.clone(), source),
                    Ok(DesktopPreferences {
                        confirm_quit: false,
                        ..Default::default()
                    }),
                    w,
                    cx,
                )
            })
        })
        .unwrap()
    });
    let tray = Rc::new(FakeTray::default());
    tray.ready.set(true);
    cx.update_window(handle, |_, w, cx| {
        shell.update(cx, |shell, cx| {
            shell.lifecycle.tray = Some(Box::new(tray.clone()));
            shell.apply_tray(true, cx);
        });
        w.render_frame(cx);
    })
    .unwrap();
    // GPUI 测试平台未实现 minimize；这里只验证失活与隐藏，真实最小化须另验。
    VisualTestContext::from_window(handle, cx).deactivate_window();
    let key = RequestKey {
        environment: EnvironmentId::Local("controlled-job".into()),
        platform: Platform::Claude,
        generation: 0,
        request_id: 1,
    };
    let (started, receive) = mpsc::channel();
    let (finish, release) = mpsc::channel();
    let (complete, joined) = mpsc::channel();
    let subscription = runtime
        .job(key.clone(), move |cancel, _| {
            started.send(cancel.clone()).unwrap();
            release.recv_timeout(Duration::from_secs(15)).unwrap();
            complete.send("completed").unwrap();
            Completion::<_, ()>::Success(())
        })
        .unwrap();
    let cancellation = receive.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!VisualTestContext::from_window(handle, cx).simulate_close());
    cx.run_until_parked();
    assert!(tray.hidden.get());
    assert!(!cancellation.is_cancelled());
    let (sent, ran) = mpsc::channel();
    let _next = runtime
        .job(
            RequestKey {
                request_id: 2,
                ..key.clone()
            },
            move |_, _| {
                sent.send(()).unwrap();
                Completion::<_, ()>::Success(())
            },
        )
        .unwrap();
    ran.recv_timeout(Duration::from_secs(5)).unwrap();
    cx.update_window(handle, |_, w, cx| {
        shell.update(cx, |shell, cx| {
            shell.tray_event(Event::Restore, w, cx);
            assert!(!tray.hidden.get());
            assert!(!shell.preferences_closing);
            shell.window_close(w, cx);
            assert!(tray.hidden.get());
            tray.blocked.set(true);
            shell.tray_event(Event::Quit, w, cx);
            assert!(
                shell.close_guard.is_pending(),
                "direct quit must not require restoration"
            );
        });
    })
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while cx.update_window(handle, |_, _, _| ()).is_ok() {
        assert!(Instant::now() < deadline);
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(10));
        std::thread::yield_now();
    }
    assert_eq!(tray.restores.get(), 1);
    // 测试平台不运行原生事件循环，在最后一个窗口关闭后触发 GPUI 的退出观察者。
    cx.quit();
    assert!(cancellation.is_cancelled());
    assert!(
        runtime
            .job(key, |_, _| Completion::<(), ()>::Success(()))
            .is_err()
    );
    assert!(subscription.terminal().is_none());
    let shutdown = std::thread::spawn(move || crate::finish_shutdown(owner, None));
    assert!(!shutdown.is_finished());
    finish.send(()).unwrap();
    shutdown.join().unwrap();
    assert_eq!(joined.recv().unwrap(), "completed");
    assert!(matches!(
        subscription.terminal().as_deref(),
        Some(Completion::Success(()))
    ));
}
