//! 图标：nsh 的 `image()` + 内联的 Radix Icons（MIT，见
//! `assets/icons/_LICENSE`）。
//!
//! GPUI 那版是 `gpuikit::DefaultIcons`，换个框架之后图标就全丢了。这里把那
//! 批图标从 GPUI 分支的 `vendor/gpuikit/assets/icons/radix/` 原样搬过来，构建
//! 期用 `resvg` 渲染成 32×32 的 PNG（`assets/icons/png/`），再由 `build.rs`
//! 编成 `data:` URI 进 exe——不落盘、不需要资源目录，离线也能画。
//!
//! # 为什么是 PNG 而不是 SVG
//!
//! nsh 的 SVG 渲染器（usvg + tiny-skia + harfrust + fontdb）在 exe 里要占
//! 2.11 MiB，而界面只用到 Radix 那套 15×15 的描边图标。预渲染成 PNG 之后，
//! 运行时只有一次 WIC 解码（平台层本来就要解 PNG），那 2.11 MiB 整个消失。
//!
//! 代价是**颜色不能再由 SVG 里的 `currentColor` 决定**，所以 PNG 只当 alpha
//! 掩膜用：`tint_color()` 让 Direct2D 按 alpha 涂上目标色（一个 ColorMatrix），
//! 换配色、切明暗照旧生效。
//!
//! 图是 32×32（16dp 的 2 倍）：100% 缩放下按 2:1 缩一半，线条仍然干净；
//! 150% / 200% 的高 DPI 屏上也不会放大过头。

use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;

/// `build.rs` 生成的图标常量：一张 PNG 一条 `data:image/png;base64,…`。
mod png {
    include!(concat!(env!("OUT_DIR"), "/icon_png.rs"));
}

/// 一个图标：`size` 见方的一格，颜色跟随 `color`。
///
/// 尺寸取 15/16/20 这类整数：Radix 的 `viewBox` 是 15×15，缩放到 16 时线条
/// 仍然落在像素上，不会糊；32×32 的 PNG 缩到 16 正好是一半。
pub fn icon(
    png: &'static str,
    size: f32,
    color: impl IntoReactive<AdaptiveColor>,
) -> impl IntoElement {
    image(ImageSrc::from(png))
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        // 描边形状的 alpha 掩膜 + 目标色：颜色在运行时给，不烘死在 PNG 里。
        .tint_color(color)
}

/// 导航与页面标题用的一套图标。
pub const DASHBOARD: &str = png::DASHBOARD;
pub const GEAR: &str = png::GEAR;
pub const MIXER: &str = png::MIXER_HORIZONTAL;
pub const SEWING_PIN: &str = png::SEWING_PIN;
pub const CLOCK: &str = png::COUNTER_CLOCKWISE_CLOCK;

/// 隧道状态：启动 / 停止。
pub const PLAY: &str = png::PLAY;
pub const STOP: &str = png::STOP;

/// 明暗三态：跟随系统 / 浅色 / 深色。
pub const DESKTOP: &str = png::DESKTOP;
pub const SUN: &str = png::SUN;
pub const MOON: &str = png::MOON;

/// 动作按钮。
pub const RELOAD: &str = png::RELOAD;
pub const TRASH: &str = png::TRASH;
pub const COPY: &str = png::COPY;
pub const PENCIL: &str = png::PENCIL_1;
pub const PLUS: &str = png::PLUS;
pub const SEARCH: &str = png::MAGNIFYING_GLASS;
pub const CHEVRON_RIGHT: &str = png::CHEVRON_RIGHT;
/// 收起 / 展开侧边栏。
pub const PANEL_LEFT: &str = png::PANEL_LEFT;
/// 侧边栏的语言切换格。
pub const GLOBE: &str = png::GLOBE;
pub const CROSS: &str = png::CROSS_1;

/// 提示与信息。
pub const INFO: &str = png::INFO_CIRCLED;
pub const WARNING: &str = png::EXCLAMATION_TRIANGLE;
pub const FAILED: &str = png::EXCLAMATION_CIRCLED;
pub const CHECK: &str = png::CHECK_CIRCLED;

/// 信息行。
pub const FILE: &str = png::FILE;
pub const ARCHIVE: &str = png::ARCHIVE;
pub const LAYERS: &str = png::LAYERS;
pub const DATABASE: &str = png::DATABASE;
