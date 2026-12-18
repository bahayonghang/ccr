//! Embed the CCR icon as Windows exe resource ID 1 so the taskbar, Alt-Tab and
//! the GPUI window class (which loads MAKEINTRESOURCE(1)) show the brand mark.
//! Other targets keep their existing behavior; no runtime icon API is claimed.
//!
//! Windows binaries also reserve an 8 MiB main-thread stack: the MSVC default
//! of 1 MiB is exhausted by unoptimized GPUI render chains (dev builds).

/// Main-thread stack reservation for Windows binaries (bytes).
const WINDOWS_MAIN_STACK: u32 = 8 * 1024 * 1024;

fn main() {
    println!("cargo:rerun-if-changed=assets/ccr.rc");
    println!("cargo:rerun-if-changed=assets/ccr.ico");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    if windows {
        // 只作用于可执行文件；测试线程栈仍由 RUST_MIN_STACK 门禁约束，避免掩盖回归。
        match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => {
                println!("cargo:rustc-link-arg-bins=/STACK:{WINDOWS_MAIN_STACK}");
            }
            Ok("gnu") => {
                println!("cargo:rustc-link-arg-bins=-Wl,--stack,{WINDOWS_MAIN_STACK}");
            }
            _ => {}
        }
    }
    if windows
        && let Err(error) =
            embed_resource::compile("assets/ccr.rc", embed_resource::NONE).manifest_required()
    {
        panic!("CCR Windows icon resource compilation failed: {error:?}");
    }
}
