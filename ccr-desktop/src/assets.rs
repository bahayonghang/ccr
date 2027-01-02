//! Application asset source (DESIGN.md Platform workbench and navigation, ticket #329).
//!
//! Kit 默认图标包 `gpui_kit::assets::Assets` 只嵌入 `default-icons.txt` 列出的组件图标，
//! 而 `gpui_kit::assets::IconName` 覆盖完整 Lucide 目录；用到默认包以外的图标时在此额外选入，
//! 否则原生窗口里该图标是空白。
use std::borrow::Cow;

use gpui_kit::{AssetSource, SharedString};

// 默认包之外、源码里用到的图标：透明效果、设置分页、外观卡、退出弹窗与任务页锁定/帮助。
gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        CircleQuestionMark,
        GitBranch,
        Layers,
        LayoutGrid,
        Lock,
        LogOut,
        Palette,
        RotateCcw,
        Server,
        Table,
        Type
    ]
);

/// The asset source registered on the application: the Kit default component
/// icons plus the extra icons this app selects.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        // 默认包对未收录路径返回错误而非 None，所以先查额外图标。
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
