//! 图标：nsh 的 `svg()` 宿主元素 + 内联的 Radix Icons（MIT，见
//! `assets/icons/_LICENSE`）。
//!
//! GPUI 那版是 `gpuikit::DefaultIcons`，换个框架之后图标就全丢了。这里把那
//! 批图标从 GPUI 分支的 `vendor/gpuikit/assets/icons/radix/` 原样搬过来，用
//! `include_str!` 编进 exe——不落盘、不需要资源目录，离线也能画。
//!
//! 每个 SVG 用 `fill="currentColor"`，所以颜色由外层 `text_color()` 决定，
//! 深浅色切换时跟着主题走。

use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

/// 一个图标：`size` 见方的一格，颜色跟随 `color`。
///
/// 尺寸取 15/16/20 这类整数：Radix 的 `viewBox` 是 15×15，缩放到 16 时线条
/// 仍然落在像素上，不会糊。
pub fn icon(
    markup: &'static str,
    size: f32,
    color: impl IntoReactive<AdaptiveColor>,
) -> impl IntoElement {
    svg(ImageSrc::svg_markup(markup))
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .text_color(color)
}

/// 导航与页面标题用的一套图标。
pub const DASHBOARD: &str = include_str!("../../assets/icons/dashboard.svg");
pub const GEAR: &str = include_str!("../../assets/icons/gear.svg");
pub const MIXER: &str = include_str!("../../assets/icons/mixer-horizontal.svg");
pub const SEWING_PIN: &str = include_str!("../../assets/icons/sewing-pin.svg");
pub const CLOCK: &str = include_str!("../../assets/icons/counter-clockwise-clock.svg");

/// 隧道状态：启动 / 停止。
pub const PLAY: &str = include_str!("../../assets/icons/play.svg");
pub const STOP: &str = include_str!("../../assets/icons/stop.svg");

/// 明暗三态：跟随系统 / 浅色 / 深色。
pub const DESKTOP: &str = include_str!("../../assets/icons/desktop.svg");
pub const SUN: &str = include_str!("../../assets/icons/sun.svg");
pub const MOON: &str = include_str!("../../assets/icons/moon.svg");

/// 动作按钮。
pub const RELOAD: &str = include_str!("../../assets/icons/reload.svg");
pub const TRASH: &str = include_str!("../../assets/icons/trash.svg");
pub const COPY: &str = include_str!("../../assets/icons/copy.svg");
pub const PENCIL: &str = include_str!("../../assets/icons/pencil-1.svg");
pub const PLUS: &str = include_str!("../../assets/icons/plus.svg");
pub const SEARCH: &str = include_str!("../../assets/icons/magnifying-glass.svg");
pub const CHEVRON_RIGHT: &str = include_str!("../../assets/icons/chevron-right.svg");
/// 收起 / 展开侧边栏。
pub const PANEL_LEFT: &str = include_str!("../../assets/icons/panel-left.svg");
/// 侧边栏的语言切换格。
pub const GLOBE: &str = include_str!("../../assets/icons/globe.svg");
pub const CROSS: &str = include_str!("../../assets/icons/cross-1.svg");

/// 提示与信息。
pub const INFO: &str = include_str!("../../assets/icons/info-circled.svg");
pub const WARNING: &str = include_str!("../../assets/icons/exclamation-triangle.svg");
pub const FAILED: &str = include_str!("../../assets/icons/exclamation-circled.svg");
pub const CHECK: &str = include_str!("../../assets/icons/check-circled.svg");

/// 信息行。
pub const FILE: &str = include_str!("../../assets/icons/file.svg");
pub const ARCHIVE: &str = include_str!("../../assets/icons/archive.svg");
pub const LAYERS: &str = include_str!("../../assets/icons/layers.svg");
pub const DATABASE: &str = include_str!("../../assets/icons/database.svg");
