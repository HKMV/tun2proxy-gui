//! 整窗骨架：左侧导航 + 内容区（窗口标题栏交给系统画）。
//!
//! 观感走 nsh 的默认：系统标题栏、`themes/default.json`（shadcn/ui 的中性色）
//! 和按主题 `--radius` 派生的圆角。界面里没有自绘的装饰——渐变品牌块、霓虹
//! 状态色带、导航的竖亮条都删掉了；控件的外观与点击行为集中在 [`widgets`]。
//!
//! 组件只跑一次：读信号的地方一律写成闭包（`.bg(move || …)`）或包进
//! `dynamic(move || …)`，否则切页、状态变化时界面不会跟着变。
//!
//! # 这一层和内核的关系
//!
//! 界面不自己算任何东西：状态、速率、流量历史、日志全部来自 [`Live`] 快照，
//! 由一个每秒触发一次的 [`set_interval`] 重读内核；动作（启动 / 停止 / 清空
//! 日志）全部经 [`state`]，界面从不直接碰 tun2proxy 子进程。

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use nsh_base::button;
use nsh_base::plot::{BandScale, Scale, bar, plot};
use nsh_base::theme;
use nsh_core::element::{RowAccessor, Rows};
use nsh_core::desktop::WindowAttributes;
use nsh_core::geometry::Size;
use nsh_core::element::desktop::{
    MenuItem, TrayClickEvent, current_window, on_quit_request, quit, set_tray, tray,
};
use nsh_core::prelude::*;

use crate::core::APP_VERSION;
use crate::core::config::{CloseAction, Palette, ThemeSetting};
use crate::core::engine::Update;
use crate::core::i18n::{LangSetting, t};
use crate::core::logs::LogKind;
use crate::core::paths;
use crate::core::single_instance;
use crate::core::split::service::TREND_BUCKETS;
use crate::core::traffic::HISTORY_LEN;
use crate::tr_format;

use super::live::{Live, bytes_text, rate_text};
use super::page::Page;
use super::state::LogFilter;
use super::widgets::{danger_color, direct_color, info_color, ok_color, proxy_color, warn_color};
use super::widgets::{action_row, card_head, card_shell, chip, chip_icon, chips, field};
use super::widgets::{
    ghost_button_maybe_icon, ghost_button_with_icon, primary_button_maybe_icon, toggle,
};
use super::{
    icons, network, palette, profile, split, state, widgets,
};

/// 侧边栏展开时的宽度：够放「图标 + 标签」和底部那两格。
const RAIL_WIDE: f32 = 200.0;
/// 收起后的图标栏宽度：一列 40dp 的方形格子 + 左右各 8dp。
const RAIL_NARROW: f32 = 56.0;
/// 收起态每个格子的边长（导航、启停、外观、语言同形）。
const RAIL_CELL: f32 = 40.0;
/// 导航行高：shadcn 侧边栏的 `h-8`，行间 4dp。
const NAV_ROW_HEIGHT: f32 = 32.0;
/// 流量图的高度（不含图例与刻度）。
///
/// 72dp 是「900×650 的默认窗口里，仪表盘一屏放得下」的结果：状态卡 + 这张图
/// + 下面两张信息卡加起来刚好不滚。窗口拉小的时候整页可以滚（见 [`dashboard`]）。
const CHART_HEIGHT: f32 = 72.0;

/// 日志面板的界面状态：过滤档、是否跟随、滚动句柄。
///
/// 三样都不属于内核快照：`Live` 每秒重建，放进去会被下一帧冲掉；而切页时
/// 这一页的元素会整棵重建，放在 `program()` 里又会一换页就回到默认档。所以
/// 在 [`shell`] 里建一次，跟参数一路传下去。
#[derive(Clone, Copy)]
struct LogView {
    /// 显示哪一档。
    filter: Signal<LogFilter>,
    /// 新日志到了要不要自动滚到底。
    follow: Signal<bool>,
    /// 刚复制了几行（按钮上回一句「已复制 N 行」，换档时复位）。
    copied: Signal<Option<usize>>,
    /// 列表的滚动句柄（「跟随」和「跳到最新」都用它）。
    listing: ElementRef,
}

impl LogView {
    fn new() -> Self {
        Self {
            filter: signal(LogFilter::All),
            follow: signal(true),
            copied: signal(Option::<usize>::None),
            listing: element_ref(),
        }
    }
}

/// 各页的界面状态。
///
/// 都建在 [`shell`] 里（根组件只跑一次），这样切页不会把「正在编辑的草稿」
/// 「日志过滤档」这类东西冲掉。
#[derive(Clone, Copy)]
struct Ui {
    logs: LogView,
    profiles: profile::ProfileUi,
    splits: split::SplitUi,
    networks: network::NetworkUi,
    /// 当前配色（`themes/*.json`）与明暗偏好：顶部两格是它们的快捷入口，
    /// 「程序与日志」页的界面卡是完整设置。
    palette: Signal<Palette>,
    theme: Signal<ThemeSetting>,
    /// 侧边栏是否收起成图标栏。只影响这一条侧栏的宽度与排布，不藏功能。
    collapsed: Signal<bool>,
    /// 本地校验的错误（「还没下载 tun2proxy」这种）。侧栏那颗启停按钮和仪表盘
    /// 的启动按钮共用同一条提示，所以信号挂在 Ui 上。
    error: Signal<Option<String>>,
    /// 整窗重建的计数器：切界面语言时 +1。
    ///
    /// 颜色走响应式的 `theme()`，改一个 token 全窗自己换；界面文字不是——
    /// `t()` 在构建那一刻就取定了。换语言想让顶栏、导航、卡片标题一起换掉，
    /// 只能把整棵树重新建一遍，所以留这一个计数器给 [`shell`] 顶层的
    /// `dynamic` 订阅。
    rebuild: Signal<u64>,
    /// 当前页那层滚动容器的句柄（每页各绑一次，同一时刻只有一个在树上）。
    ///
    /// 切页时要把位置拉回头顶：nsh 会把新旧两棵树里同位置的滚动容器当成同
    /// 一个节点，偏移量跟着留下来，于是从「程序与日志」滚到底再切到仪表盘，
    /// 一进去就停在半截，头一张卡（启动按钮）在视口外。
    page_scroll: ElementRef,
}

/// 整窗骨架：左侧导航 + 内容区（窗口标题栏交给系统画）。
pub fn shell() -> impl IntoElement {
    let page = signal(Page::Dashboard);
    let live = signal(Live::now());
    // 本地校验的错误（「还没下载 tun2proxy」这种）走这里，内核给出的
    // 「上游不通」「会话打满」从快照里读，两条都显示在仪表盘的提示条上。
    let error = signal(Option::<String>::None);
    // 配色是整窗共用的一个值：界面卡上改它，`palette::apply` 顺手把新的 token
    // 换上去，整窗按 token 重绘。
    let palette = signal(palette::initial(
        state::config().map(|config| config.palette).unwrap_or_default(),
    ));
    // 明暗（浅色 / 深色 / 跟随系统）与配色各管一层，互不影响。
    let theme_setting = signal(palette::initial_setting(
        state::config().map(|config| config.theme).unwrap_or_default(),
    ));
    // 日志面板的过滤档 / 跟随开关 / 滚动句柄：跨页存活，所以在根组件建。
    let rebuild = signal(0u64);
    let ui = Ui {
        logs: LogView::new(),
        profiles: profile::ProfileUi::new(),
        splits: split::SplitUi::new(),
        networks: network::NetworkUi::new(),
        palette,
        theme: theme_setting,
        collapsed: signal(false),
        error,
        rebuild,
        page_scroll: element_ref(),
    };
    // 根组件只跑一次，窗口属性也在这里设一次。
    configure_window();
    // 之后所有「活起来」的部分都在这里挂上：每秒刷新、托盘、关闭策略、
    // 单实例唤回。
    start_polling(live);
    install_tray(live);
    intercept_close();
    handle_quit_request();
    follow_logs(live, ui.logs);

    view()
        .size_full()
        .flex_col()
        .bg(move || theme().background)
        // 整窗套一层 `dynamic`：只为了换语言时把文字重新取一遍（见 `Ui::rebuild`）。
        // 颜色是响应式的，文字不是——`t()` 在构建那一刻就取定了，换语言只能整棵重建。
        .child(dynamic(move || {
            let _ = ui.rebuild.get();
            view()
                .size_full()
                .flex_row()
                .child(rail(page, live, ui))
                .child(content(page, live, error, ui))
                // 启停蒙版：整窗盖住，带 spinner 和「在等哪一步」的文案。
                .child(busy_mask(live))
        }))
}

/// 每秒重读一次内核。
///
/// `set_interval` 的回调在界面线程上跑（nsh 的 `owner.run`），所以可以直接写
/// 信号；写进去值没变时信号不会通知，界面也不会重绘——空闲时每秒一次读操作
/// 而已，不会让窗口一直重画。
fn start_polling(live: Signal<Live>) {
    set_interval(Duration::from_millis(1000), move || {
        live.set(Live::now());
    });
    // 单实例唤回：第二个进程只能给「显示窗口」的事件置位，真正把窗口叫到
    // 前台必须由本进程在界面线程上做（`WindowRef` 不是跨线程的东西）。
    // 400ms 轮询一次，双击图标到窗口浮出来的延迟用户感觉不到。
    set_interval(Duration::from_millis(400), || {
        if single_instance::take_show_request() {
            show_window();
        }
    });
}

/// 把主窗口显出来并聚焦（托盘点击、单实例唤回、托盘菜单共用）。
fn show_window() {
    let window = current_window();
    window.show();
    window.focus();
}

/// 托盘图标：程序自带的 `icon.png`，用绝对路径交给 nsh 的图片加载器。
///
/// 不用 `asset!("icon.png")`：那个宏编出来是 `asset:/@<包名>/icon.png`，
/// 运行时要在 `AssetBase` 里登记一个和包名对应的目录才解得开，我们没走那套
/// 打包流程，结果就是图标静默加载失败（只留一条 WARN，托盘空白）。
/// 平台认绝对路径，见 `nsh_core::image::loader::resolve`。
fn tray_icon() -> String {
    crate::core::paths::assets_dir()
        .join("icon.png")
        .display()
        .to_string()
}

/// 系统托盘：图标 + 状态提示 + 显示窗口 / 启停 / 退出。
///
/// 放在 `effect` 里：托盘要跟着服务状态重画（提示语和第二项菜单的文案都读
/// `live`），`effect` 会把读过的东西记成依赖，状态一变就重设一次。
fn install_tray(live: Signal<Live>) {
    effect(move || {
        let snapshot = live.get();
        let active = snapshot.is_active();
        let toggle = if active {
            t("停止隧道", "Stop tunnel")
        } else {
            t("启动隧道", "Start tunnel")
        };
        set_tray(
            tray()
                .icon(tray_icon())
                .tooltip(format!("Tun2Proxy · {}", snapshot.status_label()))
                .menu([
                    MenuItem::new(t("显示窗口", "Show window")).on_select(show_window),
                    MenuItem::new(t("隐藏到托盘", "Hide to tray"))
                        .on_select(|| current_window().hide()),
                    MenuItem::separator(),
                    MenuItem::new(toggle).on_select(toggle_tunnel),
                    MenuItem::separator(),
                    MenuItem::new(t("退出", "Quit")).on_select(quit_app),
                ])
                .on_click(|_: &TrayClickEvent| show_window()),
        );
    });
}

/// 托盘菜单里的「启动 / 停止」。
///
/// 走的是和界面上按钮同一条路（[`state::start`] / [`state::stop`]），所以托盘
/// 起停和界面起停的行为完全一致；失败没有提示条可显示，写一行日志。
fn toggle_tunnel() {
    if state::engine().is_some_and(|engine| engine.is_active()) {
        state::stop();
        return;
    }
    if let Err(error) = state::start() {
        state::log_line(error);
    }
}

/// 真正退出：先把隧道收掉，免得留下 TUN 网卡和路由。
fn quit_app() {
    state::stop();
    quit();
}

/// 点窗口的关闭按钮：按配置退出或收进托盘。
///
/// 光注册 [`on_quit_request`] 不够——那条只管「退出请求」（菜单 Quit、⌘Q /
/// Ctrl+Q，且 macOS 上才是全的）。右键点右上角那个 ×、Alt+F4、任务栏关闭
/// 走的都是「关窗」，nsh 在 `close_on_press: true`（默认）时直接销毁窗口，
/// 窗口没了 app 就结束，`on_quit_request` 根本收不到（Windows 上实测：
/// 进程随 WM_CLOSE 一起没了）。所以这里做两件事：
///
/// 1. [`hide_system_title_bar`] 里把 `close_on_press` 设成 false，关窗先问
///    我们；
/// 2. 用 `on_close_press` 接住这个请求，按配置决定隐藏还是真退。
fn intercept_close() {
    current_window().on_close_press(|_reason| match state::close_action() {
        CloseAction::Quit => quit_app(),
        _ => current_window().hide(),
    });
}

/// 用户点关闭按钮时按配置决定：[`CloseAction::Quit`] 退出，其余收进托盘。
///
/// 收进托盘而不是退出，是「隧道在跑，窗口只是看板」的用法：关掉看板不该
/// 顺手把网也断了。托盘菜单里还有「退出」，要真离开时走那一条。
fn handle_quit_request() {
    on_quit_request(|| match state::close_action() {
        CloseAction::Quit => quit_app(),
        _ => current_window().hide(),
    });
}

/// 窗口属性：系统标题栏（nsh 的默认外观）+ 关闭按钮先问我们。
///
/// 上一版把系统标题栏藏起来、自己画了一条顶栏（渐变品牌块、状态胶囊、明暗
/// 三段、配色色块）。那是纯自绘：拖动区、给右上角三个按钮让位、窗口变窄时的
/// 挤压全是硬算的，外观也和 nsh 的默认窗口对不上。现在回到默认：标题栏与
/// 最小化 / 最大化 / 关闭都由系统画，界面只负责内容。
///
/// 明暗与配色没有丢，入口移到「程序与日志」页的「窗口与界面」卡里。
fn configure_window() {
    let mut attributes = WindowAttributes::default();
    // 关窗由 [`intercept_close`] 决定，不让 nsh 直接销毁窗口。
    attributes.close_on_press = Some(false);
    // 最小尺寸定死在 880×560（逻辑点）：
    //
    // * 窄到 800 物理像素时，仪表盘的四个速率会从一行摊成四行，卡片被撑成一条；
    // * 再往下拖还会低于内容需要的高度，窗口直接变成用不了的形状。
    //
    // 880 是「四个速率 + 启动按钮」还排得下一行」的下限；560 高在 1366×768 的
    // 笔记本上也放得下（125% 缩放后 700 物理像素，留得出任务栏）。
    attributes.min_size = Some(Some(Size {
        width: px(880.0),
        height: px(560.0),
    }));
    current_window().set(attributes);
}

/// 左侧边栏：品牌 + 内核版本 + 导航 + 状态 / 启停 / 外观 / 语言。
///
/// 侧栏是整个界面唯一「常驻」的区域：切到任何一页都能看到当前状态、都能直接
/// 启动或停止，不必先回仪表盘。信息按重要性从上往下排：我是谁 → 内核哪一版
/// → 我在哪一页 → 现在什么状态 → 界面长什么样。
///
/// 两种形态，宽度只差一个信号：展开（[`RAIL_WIDE`]）是「图标 + 文字」，收起
/// （[`RAIL_NARROW`]）只剩一列 40dp 的图标。收起只省地方，不藏功能——导航、
/// 状态点、启停、外观、语言都还在原位，文字信息由无障碍标签交代。
fn rail(page: Signal<Page>, live: Signal<Live>, ui: Ui) -> impl IntoElement {
    dynamic(move || {
        if ui.collapsed.get() {
            rail_narrow(page, live, ui).into_element()
        } else {
            rail_wide(page, live, ui).into_element()
        }
    })
}

/// 展开态。
fn rail_wide(page: Signal<Page>, live: Signal<Live>, ui: Ui) -> impl IntoElement {
    view()
        .w(px(RAIL_WIDE))
        .h_full()
        .flex_col()
        .gap_1()
        .p_2()
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_color(move || theme().sidebar_border)
        .child(brand_row(ui))
        .child(core_line(live))
        .child(view().h(px(6.0)))
        .children(Page::ALL.iter().map(move |item| nav_item(*item, page, false)))
        .child(view().flex_1())
        .child(hairline())
        .child(status_row(live, ui))
        .child(appearance_row(ui))
}

/// 收起态：只剩一列图标。
fn rail_narrow(page: Signal<Page>, live: Signal<Live>, ui: Ui) -> impl IntoElement {
    view()
        .w(px(RAIL_NARROW))
        .h_full()
        .flex_col()
        .items_center()
        .gap_1()
        .py_2()
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_color(move || theme().sidebar_border)
        .child(rail_cell(widgets::icon_button(
            icons::PANEL_LEFT,
            move || theme().muted_foreground,
            t("展开侧边栏", "Expand sidebar"),
            move || ui.collapsed.set(false),
        )))
        .child(view().h(px(2.0)))
        .children(Page::ALL.iter().map(move |item| nav_item(*item, page, true)))
        .child(view().flex_1())
        // 收起态放不下状态文字，只剩一个色点：颜色就是全部信息，它必须和
        // 展开态、托盘用同一套色。文字由悬停提示补上。
        .child(dynamic(move || {
            let snapshot = live.get();
            let active = snapshot.is_active();
            view()
                .h(px(RAIL_CELL))
                .items_center()
                .justify_center()
                .tooltip(widgets::hint(snapshot.status_label()))
                .child(dot(if active { ok_color() } else { warn_color() }, 8.0, !active))
        }))
        .child(hairline())
        .child(dynamic(move || {
            let snapshot = live.get();
            rail_cell(action_icon(snapshot.is_active(), snapshot.is_busy(), ui))
        }))
        .child(rail_cell(widgets::icon_button(
            theme_icon(ui.theme.get()),
            move || theme().muted_foreground,
            t("切换界面外观", "Cycle the appearance"),
            move || cycle_theme(ui),
        )))
        .child(rail_cell(widgets::icon_button(
            icons::GLOBE,
            move || theme().muted_foreground,
            t("切换界面语言", "Cycle the language"),
            move || cycle_language(ui),
        )))
}

/// 品牌行：程序名 + 前端版本 + 收起按钮。
fn brand_row(ui: Ui) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .px_1()
        .pt_1()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text("Tun2Proxy GUI")
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(format!("v{APP_VERSION}"))
                        .text_xs()
                        .tabular_nums()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(view().flex_1())
        .child(widgets::icon_button(
            icons::PANEL_LEFT,
            move || theme().muted_foreground,
            t("收起侧边栏", "Collapse sidebar"),
            move || ui.collapsed.set(true),
        ))
}

/// 内核版本：界面用的是哪一版 tun2proxy。
///
/// 和品牌行上那个前端版本是两件事：内核可以随时「检查更新」换掉，前端版本
/// 只在装新程序时变。
fn core_line(live: Signal<Live>) -> impl IntoElement {
    dynamic(move || {
        let snapshot = live.get();
        view().px_1().child(
            text(tr_format!(
                "tun2proxy {}",
                "tun2proxy {}",
                snapshot.binary_label()
            ))
            .text_xs()
            .tabular_nums()
            .text_color(move || theme().muted_foreground),
        )
    })
}

/// 底部状态行：状态点 + 状态文字 + 常驻的启停按钮。
fn status_row(live: Signal<Live>, ui: Ui) -> impl IntoElement {
    dynamic(move || {
        let snapshot = live.get();
        let active = snapshot.is_active();
        view()
            .flex_row()
            .items_center()
            .gap_2()
            .px_1()
            // 提示只挂在状态点上：挂到整行上，悬停启停按钮时两个气泡会一起冒。
            .child(
                view()
                    .items_center()
                    .tooltip(widgets::hint(snapshot.status_label()))
                    .child(dot(if active { ok_color() } else { warn_color() }, 8.0, !active)),
            )
            .child(
                view().flex_1().overflow_hidden().child(
                    text(snapshot.status_label())
                        .text_sm()
                        .truncate()
                        .text_color(move || theme().sidebar_foreground),
                ),
            )
            .child(action_icon(active, snapshot.is_busy(), ui))
    })
}

/// 侧栏那颗启停按钮：一个 32dp 的图标按钮，忙时置灰、点不动。
///
/// 不给它铺主色底：整条侧栏最重的色块该是导航的选中项，启停是常驻的快捷
/// 入口，抢了那条视线就本末倒置了。
fn action_icon(active: bool, busy: bool, ui: Ui) -> View {
    widgets::icon_button_maybe(
        if active { icons::STOP } else { icons::PLAY },
        move || theme().sidebar_foreground,
        if active {
            t("停止", "Stop")
        } else {
            t("启动", "Start")
        },
        !busy,
        move || toggle_from_sidebar(ui.error),
    )
}

/// 侧栏启停的判断与仪表盘那颗按钮完全一致：忙时不动，运行中就停。
fn toggle_from_sidebar(error: Signal<Option<String>>) {
    let snapshot = Live::now();
    if snapshot.is_busy() {
        return;
    }
    if snapshot.is_active() {
        state::stop();
        return;
    }
    match state::start() {
        Ok(()) => error.set(None),
        Err(message) => error.set(Some(message)),
    }
}

/// 底部并排两格：外观（三档循环）与语言。
///
/// 「程序与日志」页的界面卡里也有完整的明暗 / 语言选择，这一行是**快捷入口**：
/// 换个主题、换种语言看看本来就是随手的事，不该先翻到那一页；
/// 两件事并排、各占一半，格子里只放图标 + 当前值。
fn appearance_row(ui: Ui) -> impl IntoElement {
    dynamic(move || {
        let setting = ui.theme.get();
        let language = state::config()
            .map(|config| config.language)
            .unwrap_or_default();
        view()
            .flex_row()
            .items_center()
            .gap_1()
            .w_full()
            .child(appearance_cell(
                theme_icon(setting),
                setting.label(),
                t(
                    "点击切换界面外观（浅色 / 深色 / 跟随系统）",
                    "Click to cycle the theme (light / dark / system)",
                ),
                move || cycle_theme(ui),
            ))
            .child(appearance_cell(
                icons::GLOBE,
                language.label(),
                t(
                    "点击切换界面语言（跟随系统 / 中文 / English）",
                    "Click to cycle the UI language (system / 中文 / English)",
                ),
                move || cycle_language(ui),
            ))
    })
}

/// 并排的其中一格：图标 + 当前值，点一下换下一档。
///
/// 格子里只放「图标 + 值」，`tip` 用来说明这一格点一下是干什么的——值本身
/// 是当前档位，循环说明放不进 78dp 的格子。
fn appearance_cell(
    markup: &'static str,
    value: &'static str,
    tip: &'static str,
    on_press: impl Fn() + 'static,
) -> View {
    view().flex_1().tooltip(widgets::hint(tip)).child(
        button()
            .on_press(on_press)
            .h(px(32.0))
            .flex_row()
            .items_center()
            .justify_center()
            .gap_1()
            .rounded(move || widgets::rounded_control())
            .cursor_pointer()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .hover(|this| this.bg(theme().accent))
            // 格子里只有「图标 + 值」，读屏软件念的就是这个值。
            .accessibility_label(value)
            .child(icons::icon(markup, 14.0, move || theme().muted_foreground))
            .child(
                text(value)
                    .text_xs()
                    .text_color(move || theme().sidebar_foreground),
            ),
    )
}

/// 点一下「外观」：按 跟随系统 → 浅色 → 深色 → 跟随系统 循环。
///
/// GPUI 那版在「跟随系统」时会跳到当前**实际**明暗的反面，免得点了画面上看不出
/// 变化。nsh 没有「现在生效的是哪一档明暗」的读取接口，这里按固定顺序循环——
/// 格子里那两个字会从「跟随系统」变成「浅色」，点完至少看得出换了档。
fn next_theme(current: ThemeSetting) -> ThemeSetting {
    match current {
        ThemeSetting::Auto => ThemeSetting::Light,
        ThemeSetting::Light => ThemeSetting::Dark,
        ThemeSetting::Dark => ThemeSetting::Auto,
    }
}

/// 点一下「语言」：按 跟随系统 → 中文 → English → 跟随系统 循环。
///
/// 中英两档的名字各自用本语言写，切过去一眼认得出，不必像主题那样先猜「当前
/// 实际是什么」。
fn next_lang(current: LangSetting) -> LangSetting {
    match current {
        LangSetting::Auto => LangSetting::Zh,
        LangSetting::Zh => LangSetting::En,
        LangSetting::En => LangSetting::Auto,
    }
}

/// 换外观：信号、nsh 的外观、配置里的偏好三样一起改。
fn cycle_theme(ui: Ui) {
    let next = next_theme(ui.theme.get());
    ui.theme.set(next);
    palette::apply_appearance(next);
}

/// 换语言：写回配置，再让整棵树重建一次（文案是构建期取定的）。
fn cycle_language(ui: Ui) {
    let current = state::config()
        .map(|config| config.language)
        .unwrap_or_default();
    state::remember_language(next_lang(current));
    ui.rebuild.set(ui.rebuild.get() + 1);
}

/// 一条 1dp 的分隔线：把「导航」和底部那几格分开。
fn hairline() -> impl IntoElement {
    view().w_full().h(px(1.0)).bg(move || theme().border)
}

/// 把 32dp 的图标按钮放进 40dp 的格子里居中（和收起态的导航项同宽）。
fn rail_cell(child: View) -> View {
    view()
        .w(px(RAIL_CELL))
        .h(px(RAIL_CELL))
        .items_center()
        .justify_center()
        .child(child)
}

/// 一个导航项：shadcn 侧边栏的样子（`h-8`、`rounded-md`，选中与悬停都用
/// `sidebar-accent` 作底），左边一个 16dp 的图标；`narrow` 时只要那一格图标。
///
/// 之前那版在选中项左边亮一条 4dp 的竖线、悬停时整行右移 2dp。竖线是自己加
/// 的装饰，nsh 的侧边栏默认没有；位移在滚轮/触控板上还会跟手抖，两样都去掉。
fn nav_item(page_item: Page, page: Signal<Page>, narrow: bool) -> impl IntoElement {
    dynamic(move || {
        let chosen = page.get() == page_item;
        let ink = move || {
            if page.get() == page_item {
                theme().sidebar_accent_foreground
            } else {
                theme().sidebar_foreground
            }
        };
        view()
            .h(px(if narrow { RAIL_CELL } else { NAV_ROW_HEIGHT }))
            .when(narrow, |this| this.w(px(RAIL_CELL)).justify_center())
            .when(!narrow, |this| this.px_2())
            .rounded(move || widgets::rounded_control())
            .flex_row()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .hover(|state| state.bg(theme().sidebar_accent))
            .when(chosen, |this| this.bg(theme().sidebar_accent))
            .on_press(move || page.set(page_item))
            // 收起态只剩图标，页名靠悬停提示交代。
            .tooltip(widgets::hint(page_item.label()))
            .child(icons::icon(page_item.icon(), 16.0, ink))
            .when(!narrow, |this| {
                this.child(
                    text(page_item.label())
                        .text_sm()
                        .font_weight(if chosen {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(ink),
                )
            })
    })
}

/// 内容区：页面标题 + 当前这一页。
fn content(
    page: Signal<Page>,
    live: Signal<Live>,
    error: Signal<Option<String>>,
    ui: Ui,
) -> impl IntoElement {
    // 换页拉回头顶。nsh 会把新旧两棵树里同位置的滚动容器当成同一个节点，
    // 偏移量跟着留下来：从「程序与日志」滚到底再切到仪表盘，一进去就停在
    // 半截，启动按钮和流量图全在视口外，只剩「当前配置」一类的下半场。
    effect(move || {
        let _ = page.get();
        ui.page_scroll.scroll_to(Point::new(px(0.0), px(0.0)), false);
    });
    view()
        .flex_1()
        .h_full()
        .flex_col()
        .p_6()
        .gap_5()
        .child(header(page, live))
        // 这一层是给 nsh 的收缩通道：它默认 `flex_shrink: 0`（React Native 的
        // 口径，不是 CSS 的 1），包一层不写 `flex_1` 的容器，页面内容的高度就
        // 原样往上顶——根布局的最小高度变成「整页全高」，窗口于是缩不下去，往
        // 下拖只会把窗口撑成一条空白长条。`overflow_hidden` 顺带把这一层的最
        // 小尺寸按 0 算，滚动交给里面那页自己的 `scroll()`。
        .child(
            view()
                .flex_1()
                .overflow_hidden()
                .child(dynamic(move || page_body(page.get(), page, live, error, ui))),
        )
}

/// 按当前页给出内容。
///
/// 每一页都写成函数、统一转成 `AnyElement`：`dynamic` 的闭包只能有一个返回
/// 类型，`match` 出来的几个不同元素类型得先擦掉。
fn page_body(
    page: Page,
    page_signal: Signal<Page>,
    live: Signal<Live>,
    error: Signal<Option<String>>,
    ui: Ui,
) -> AnyElement {
    match page {
        Page::Dashboard => dashboard(live, error, page_signal, ui).into_element(),
        Page::Profiles => profile::page(ui.profiles, live, ui.page_scroll).into_element(),
        Page::Split => split::page(ui.splits, live, ui.page_scroll).into_element(),
        Page::Network => network::page(ui.networks, ui.page_scroll).into_element(),
        Page::Program => program(live, ui.logs, ui).into_element(),
    }
}

/// 页面标题 + 右侧实时状态。
///
/// 顶栏没了之后，状态灯挪到这里：页面标题一行本来就留白，服务状态和内核
/// 版本正好贴着右边，看哪一页都看得见。
fn header(page: Signal<Page>, live: Signal<Live>) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_4()
        .child(
            view()
                .flex_1()
                .flex_col()
                .gap_1()
                .child(
                    text(move || page.get().label())
                        .text_2xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(move || page.get().subtitle())
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(dynamic(move || {
            let snapshot = live.get();
            let active = snapshot.is_active();
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(dot(if active { ok_color() } else { warn_color() }, 8.0, !active))
                .child(
                    text(format!(
                        "{} · {}",
                        snapshot.status_label(),
                        snapshot.binary_label()
                    ))
                    .text_sm()
                    .tabular_nums()
                    .text_color(move || theme().muted_foreground),
                )
        }))
}

/// 仪表盘：提示条 + 状态卡 + 两张趋势图 + 当前配置 + 两张信息卡 + 日志预览。
///
/// 外面套一层滚动：默认窗口（900×650）下装不下这么多卡了，用户也可能把窗口
/// 拉小——不滚的话 flex 会把卡片压扁、互相盖住。
fn dashboard(
    live: Signal<Live>,
    error: Signal<Option<String>>,
    page: Signal<Page>,
    ui: Ui,
) -> impl IntoElement {
    scroll()
        .flex_1()
        .element_ref(&ui.page_scroll)
        .child(
            view()
                .flex_col()
                .gap_3()
                .child(banners(live, error))
                .child(hero(live, error))
                .child(traffic_card(live))
                .child(routing_card(live))
                .child(profile_card(ui, page))
                .child(
                    view()
                        .flex_row()
                        .gap_3()
                        .child(split_card())
                        .child(env_card()),
                )
                .child(log_preview_card(live, page)),
        )
}

/// 提示条：内核给的「启动被拦下」「会话打满」，以及本地校验的错误。
///
/// 三条都可能同时存在，各自一行；没有就完全不占位置（`when` 里什么都不给）。
fn banners(live: Signal<Live>, error: Signal<Option<String>>) -> impl IntoElement {
    view()
        .flex_col()
        .gap_2()
        .child(
            when(
                move || error.get().is_some(),
                move || {
                    let text_value = error.get().unwrap_or_default();
                    banner(
                        icons::FAILED,
                        warn_color(),
                        t("启动没有成功", "Could not start"),
                        text_value,
                        Some(Rc::new(move || error.set(None))),
                    )
                },
            ),
        )
        .child(
            when(
                move || live.get().blocked.is_some(),
                move || {
                    let reason = live.with(|snapshot| snapshot.blocked.clone()).unwrap_or_default();
                    banner(
                        icons::WARNING,
                        warn_color(),
                        t("上游代理连不通", "The upstream proxy is unreachable"),
                        reason,
                        None,
                    )
                },
            ),
        )
        .child(
            when(
                move || live.get().sessions_full,
                || {
                    banner(
                        icons::INFO,
                        info_color(),
                        t("会话名额已打满", "Session limit reached"),
                        t(
                            "新连接被丢弃，去「代理配置」页把「最大会话数」调大。",
                            "New connections are dropped; raise “max sessions” on the Profiles page.",
                        )
                        .to_string(),
                        None,
                    )
                },
            ),
        )
}

/// 一条提示：shadcn 的 `alert`（描边卡片，左边一个状态图标）。
///
/// 上一版左边是一条 4dp 的霓虹色条。默认的样子没有色条：提示靠描边卡片和一个
/// 语义色图标区分，标题用前景色、说明用 `muted-foreground`。
fn banner(
    markup: &'static str,
    accent: AdaptiveColor,
    title: &'static str,
    detail: String,
    dismiss: Option<Rc<dyn Fn()>>,
) -> impl IntoElement {
    let row = view()
        .w_full()
        .flex_row()
        .items_start()
        .gap_3()
        .p_4()
        .rounded(move || widgets::rounded_control())
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .child(view().pt(px(2.0)).child(icons::icon(markup, 16.0, accent)))
        .child(
            view()
                .flex_1()
                .flex_col()
                .gap_1()
                .child(
                    text(title)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                )
                .child(
                    text(detail)
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                ),
        );
    match dismiss {
        Some(dismiss) => row.child(widgets::icon_button(
            icons::CROSS,
            move || theme().muted_foreground,
            t("关闭提示", "Dismiss"),
            move || dismiss(),
        )),
        None => row,
    }
}

/// 状态卡：服务状态 + 启动按钮 + 两路当前速率。
///
/// 上一版顶上压了一条「直连色 → 代理色」的渐变霓虹带，是整窗最显眼的装饰。
/// 默认的样子不需要它：就是一张普通卡片，状态靠状态点和字号区分。
fn hero(live: Signal<Live>, error: Signal<Option<String>>) -> impl IntoElement {
    dynamic(move || {
        let snapshot = live.get();
        let active = snapshot.is_active();
        widgets::card_shell()
            .flex_row()
            .items_center()
            .gap_6()
            .child(
                view()
                    .flex_col()
                    .gap_2()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(dot(
                                if active { ok_color() } else { warn_color() },
                                8.0,
                                !active,
                            ))
                            .child(
                                text(t("隧道状态", "Tunnel status"))
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(
                        text(snapshot.status_label())
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        text(match snapshot.status_detail() {
                            Some(detail) => detail,
                            None => t(
                                "启动后这里显示直连与代理的实时速率。",
                                "Rates for direct and proxied traffic appear here once the tunnel runs.",
                            )
                            .to_string(),
                        })
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                    ),
            )
            // 四个速率排成两行两列（直连 ↓/↑ 一行，代理 ↓/↑ 一行）：默认窗口
            // 900 宽时一行放不下四个数字 + 启动按钮，挤起来会折成 3 + 1，看着
            // 像漏了一格。
            .child(
                view()
                    .flex_col()
                    .gap_2()
                    .child(
                        view()
                            .flex_row()
                            .items_end()
                            .gap_6()
                            .child(metric(
                                t("直连 ↓", "Direct ↓"),
                                rate_text(snapshot.direct.1),
                                direct_color(),
                            ))
                            .child(metric(
                                t("直连 ↑", "Direct ↑"),
                                rate_text(snapshot.direct.0),
                                direct_color(),
                            )),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_end()
                            .gap_6()
                            .child(metric(
                                t("代理 ↓", "Proxy ↓"),
                                rate_text(snapshot.proxy.1),
                                proxy_color(),
                            ))
                            .child(metric(
                                t("代理 ↑", "Proxy ↑"),
                                rate_text(snapshot.proxy.0),
                                proxy_color(),
                            )),
                    ),
            )
            .child(view().flex_1())
            .child(tunnel_button(live, error))
    })
}
/// 主按钮：未运行时「启动」，运行中「停止」，忙时禁用。
///
/// 启动 / 停止中不接点击：内核那两次调用都不是幂等的（连点会起两条检测线程，
/// 后一条必然回一句「服务已经在运行」，把前一条的结论盖掉）；这期间整窗还有
/// 蒙版挡着。禁用状态由 `Button` 的 `disabled` 负责，不是把颜色调灰就算完。
fn tunnel_button(live: Signal<Live>, error: Signal<Option<String>>) -> impl IntoElement {
    dynamic(move || {
        let snapshot = live.get();
        let busy = snapshot.is_busy();
        let active = snapshot.is_active();
        let label = if active {
            t("停止", "Stop")
        } else {
            t("启动", "Start")
        };
        widgets::state_button_icon(
            if active { icons::STOP } else { icons::PLAY },
            label,
            active,
            busy,
            move || {
                let snapshot = live.get();
                if snapshot.is_busy() {
                    return;
                }
                if snapshot.is_active() {
                    state::stop();
                    return;
                }
                match state::start() {
                    Ok(()) => error.set(None),
                    Err(message) => error.set(Some(message)),
                }
            },
        )
    })
}
/// 一列指标：小标题 + 数字。
fn metric(label: &'static str, value: String, accent: AdaptiveColor) -> impl IntoElement {
    view()
        .flex_col()
        .gap_1()
        .items_end()
        .child(
            text(label)
                .text_sm()
                .text_color(move || theme().muted_foreground),
        )
        .child(
            text(value)
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .tabular_nums()
                .text_color(accent),
        )
}

/// 流量图卡：两路下行速率堆叠面积（直连在下、代理在上）+ 图例。
///
/// 为什么是堆叠面积而不是两条折线：这张图回答的是「总流量里直连占多少、
/// 代理占多少」，堆叠面积把两者的比例画在同一个高度里，一眼看得出分流有没有
/// 在干活；两条折线要来回对比纵轴。
///
/// 每根柱子就是一列（1 秒一个点，窗口 120 秒），两段高度按同一刻度算，
/// 所以总高永远是「这一秒的总下行」。
fn traffic_card(live: Signal<Live>) -> impl IntoElement {
    card(
        t("实时流量", "Live traffic"),
        t(
            "最近两分钟，每秒一个点；直连在下、代理在上，两路合起来就是总下行。",
            "The last two minutes, one point per second: direct at the bottom, proxied on top.",
        ),
        view()
            .flex_col()
            .gap_3()
            .child(
                view()
                    .w_full()
                    .h(px(CHART_HEIGHT))
                    .rounded(move || widgets::rounded_control())
                    .overflow_hidden()
                    .bg(move || theme().muted)
                    .child(dynamic(move || traffic_plot(live))),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_4()
                    .child(legend(
                        direct_color(),
                        t("直连 ↓", "Direct ↓"),
                        live,
                        true,
                    ))
                    .child(legend(
                        proxy_color(),
                        t("代理 ↓", "Proxy ↓"),
                        live,
                        false,
                    ))
                    .child(view().flex_1())
                    .child(
                        dynamic(move || {
                            let peak = live.get().peak();
                            text(move || {
                                format!(
                                    "{} {}",
                                    t("峰值", "peak"),
                                    rate_text(live.get().peak().max(peak))
                                )
                            })
                            .text_xs()
                            .tabular_nums()
                            .text_color(move || theme().muted_foreground)
                        }),
                    ),
            ),
    )
}

/// 图例：色块 + 名字 + 当前速率。
fn legend(
    accent: AdaptiveColor,
    label: &'static str,
    live: Signal<Live>,
    direct: bool,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(view().w(px(8.0)).h(px(8.0)).rounded_full().bg(accent))
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(
            text(move || {
                let snapshot = live.get();
                let value = if direct {
                    snapshot.direct.1
                } else {
                    snapshot.proxy.1
                };
                rate_text(value)
            })
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .tabular_nums()
            .text_color(accent),
        )
}

/// 图里还没有数据时那句占位说明。
fn empty_chart(hint: &'static str) -> impl IntoElement {
    view()
        .size_full()
        .items_center()
        .justify_center()
        .child(
            text(hint)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
}

/// 柱状图的 x 刻度：一格一根柱子，按 `bands` 格固定宽度。
///
/// 固定格数（不是「有几根画几根」）是必要的：刚开始运行时历史只有几秒，不固定
/// 的话每来一秒柱子宽度就变一次，图会往前抽动。
fn band_scale(bands: usize) -> Scale {
    let mut scale = BandScale::default();
    // 柱与柱之间留两成缝：紧挨着的一整片看不出是一秒一根。
    scale.padding_inner = percentage(0.2);
    scale.band_count = Some(bands as u32);
    Scale::Band(scale)
}

/// 图本身：nsh 的 plot，两根叠起来的柱（直连在下、代理在上）。
///
/// 以前是一列一列自己拼的 `view()`：每根柱子算高度、按峰值缩放、还要给「有一点
/// 流量就至少 1dp」兜底。现在交给 `plot` 的堆叠柱——刻度、堆叠顺序、取整都是
/// 组件的责任，窗口拉宽拉窄也不用重算。
fn traffic_plot(live: Signal<Live>) -> AnyElement {
    let snapshot = live.get();
    if snapshot.history.is_empty() {
        return empty_chart(t(
            "开始运行后这里会画出两分钟内的流量。",
            "Traffic for the last two minutes appears here once it runs.",
        ))
        .into_element();
    }
    let rows = Rows::from_columns(
        snapshot.history.len(),
        [
            (
                "direct".into(),
                snapshot.history.iter().map(|s| s.direct.down as f64).collect(),
            ),
            (
                "proxy".into(),
                snapshot.history.iter().map(|s| s.proxy.down as f64).collect(),
            ),
        ],
    );
    plot()
        .data(rows)
        .x_scale(band_scale(HISTORY_LEN))
        .interactive(false)
        .accessibility_label(t("实时流量", "Live traffic"))
        .size_full()
        .child(
            bar()
                .value(RowAccessor::key("direct"))
                .stack("down")
                .fill_color(direct_color()),
        )
        .child(
            bar()
                .value(RowAccessor::key("proxy"))
                .stack("down")
                .fill_color(proxy_color()),
        )
        .into_element()
}

/// 分流策略卡：两条路各自的颜色与含义。
fn split_card() -> impl IntoElement {
    card(
        t("分流策略", "Split routing"),
        t(
            "每个连接按规则判一次，命中就直连，其余走上游代理。",
            "Each connection is classified once: matches go direct, the rest use the upstream proxy.",
        ),
        view()
            .flex_col()
            .gap_2()
            .child(rule_row(
                t("国内 IP 与域名", "China IPs and domains"),
                t("直连", "Direct"),
                direct_color(),
            ))
            .child(rule_row(
                t("其余流量", "Everything else"),
                t("上游代理", "Upstream proxy"),
                proxy_color(),
            )),
    )
}

/// 运行环境卡：三份真实路径，启动排障时要看。
fn env_card() -> impl IntoElement {
    card(
        t("运行环境", "Environment"),
        t(
            "配置文件与日志都在这里，出问题时先看日志目录。",
            "The config and the logs live here; check the log directory first.",
        ),
        view()
            .flex_col()
            .gap_2()
            .child(path_row(icons::FILE, t("配置", "Config"), paths::config_path()))
            .child(path_row(
                icons::ARCHIVE,
                t("二进制", "Binaries"),
                paths::bin_dir(),
            ))
            .child(path_row(icons::LAYERS, t("日志", "Logs"), paths::logs_dir())),
    )
}

/// 连接去向：最近两分钟每个连接被判到哪一边。
///
/// 单独一张卡而不是塞进流量图：流量图回答「多快」（字节/秒），这张回答
/// 「去了哪」（条数）。两者单位不同，画在同一个刻度上只会互相误导。
fn routing_card(live: Signal<Live>) -> impl IntoElement {
    card_shell()
        .child(card_head(
            t("连接去向", "Where traffic goes"),
            Some(
                t(
                    "最近两分钟，每 2 秒一格；直连在下、代理在上、失败在最顶。",
                    "The last two minutes in 2-second steps: direct at the bottom, proxied above it, failures on top.",
                )
                .to_string(),
            ),
            view(),
        ))
        .child(
            view()
                .w_full()
                .h(px(CHART_HEIGHT))
                .rounded(move || widgets::rounded_control())
                .overflow_hidden()
                .bg(move || theme().muted)
                .child(dynamic(move || routing_plot(live))),
        )
        .child(dynamic(move || routing_legend(live.get())))
}

/// 去向图：最近 60 格，每格按「直连 / 代理 / 失败」的条数堆起来。
fn routing_plot(live: Signal<Live>) -> AnyElement {
    let snapshot = live.get();
    let trend = &snapshot.split.trend;
    if trend.iter().all(|bucket| bucket.is_empty()) {
        return empty_chart(t(
            "隧道启动后这里会画出每个连接的去向。",
            "Once the tunnel starts this shows where each connection went.",
        ))
        .into_element();
    }
    let rows = Rows::from_columns(
        trend.len(),
        [
            (
                "direct".into(),
                trend.iter().map(|bucket| bucket.direct as f64).collect(),
            ),
            (
                "proxy".into(),
                trend.iter().map(|bucket| bucket.proxy as f64).collect(),
            ),
            (
                "failed".into(),
                trend.iter().map(|bucket| bucket.failed as f64).collect(),
            ),
        ],
    );
    plot()
        .data(rows)
        .x_scale(band_scale(TREND_BUCKETS))
        .interactive(false)
        .accessibility_label(t("连接去向", "Where traffic goes"))
        .size_full()
        .child(
            bar()
                .value(RowAccessor::key("direct"))
                .stack("count")
                .fill_color(direct_color()),
        )
        .child(
            bar()
                .value(RowAccessor::key("proxy"))
                .stack("count")
                .fill_color(proxy_color()),
        )
        .child(
            bar()
                .value(RowAccessor::key("failed"))
                .stack("count")
                .fill_color(danger_color()),
        )
        .into_element()
}

/// 去向图下面那行：三条计数（带百分比）+ 一句「这些数字是什么口径」。
fn routing_legend(snapshot: Live) -> AnyElement {
    let runtime = &snapshot.split;
    let routed = runtime.direct + runtime.proxy;
    // 百分比只算「真的走了哪条路」的两条，失败不进分母：分母里混进一批既没
    // 直连也没代理成功的连接，两段加起来不到 100%，看着像算错了。
    let pct = |value: u64| -> String {
        if routed == 0 {
            String::new()
        } else {
            format!("{}%", (value as f64 / routed as f64 * 100.0).round() as u64)
        }
    };
    let enabled = state::config()
        .map(|config| config.split.enabled)
        .unwrap_or(false);
    let caption = if !enabled {
        t(
            "「国内流量直连」已关闭：所有连接照常走上游代理，这里不会有直连曲线。",
            "“Route China traffic directly” is off: everything goes through the proxy, so there is no direct line here.",
        )
        .to_string()
    } else if runtime.sessions == 0 {
        t(
            "还没有连接经过分流器。没有流量时它什么也不做，这属于正常。",
            "No connection has reached the splitter yet. That is normal while idle.",
        )
        .to_string()
    } else {
        tr_format!(
            "折线是最近 2 分钟、每 2 秒一格；数字是本次运行累计（共 {} 条连接）。",
            "The chart covers the last 2 minutes in 2-second steps; the numbers are this run's totals ({} connections).",
            runtime.sessions
        )
    };

    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_4()
                .child(count_legend(
                    direct_color(),
                    t("直连", "Direct"),
                    count_text(runtime.direct, pct(runtime.direct)),
                ))
                .child(count_legend(
                    proxy_color(),
                    t("走代理", "Proxied"),
                    count_text(runtime.proxy, pct(runtime.proxy)),
                ))
                .child(count_legend(
                    danger_color(),
                    t("失败", "Failed"),
                    count_text(runtime.failed, String::new()),
                )),
        )
        .child(
            text(caption)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .into_element()
}

/// 「12 条（34%）」这种人读的写法。
fn count_text(value: u64, percent: String) -> String {
    if percent.is_empty() {
        format!("{value}")
    } else {
        format!("{value}（{percent}）")
    }
}

/// 图例一项：色块 + 名字 + 数字。
fn count_legend(accent: AdaptiveColor, label: &'static str, value: String) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(view().w(px(8.0)).h(px(8.0)).rounded_full().bg(accent))
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(
            text(value)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .tabular_nums()
                .text_color(accent),
        )
}

/// 当前配置：这一套叫什么、连哪儿，以及换一套。
///
/// 换配置放在仪表盘而不是只放在「代理配置」页：启动隧道用的就是这一套，
/// 而「换一套再启动」是每天要做的动作，不该先去另一页翻列表。
fn profile_card(ui: Ui, page: Signal<Page>) -> impl IntoElement {
    card_shell()
        .child(card_head(
            t("当前配置", "Current profile"),
            Some(
                t(
                    "隧道用这一套启动，切换后下次启动生效。",
                    "The tunnel starts with this profile; switching applies on the next start.",
                )
                .to_string(),
            ),
            view(),
        ))
        .child(dynamic(move || {
            // 只跟着「配置被改过几次」重建这一张卡：切配置是低频动作，
            // 为它整窗重建会把仪表盘的滚动位置一起丢掉。
            let _ = ui.profiles.revision();
            profile_body(ui, page)
        }))
}

/// 当前配置卡的内容：名字 + 上游摘要 + 换配置 + 两个去处。
fn profile_body(ui: Ui, page: Signal<Page>) -> AnyElement {
    let Some(config) = state::config() else {
        return view().into_element();
    };
    let Some(profile) = config.profiles.get(config.active) else {
        return view().into_element();
    };
    let empty_proxy = profile.proxy_url.trim().is_empty();

    let switcher = if config.profiles.len() > 1 {
        Some(field(
            t("换一套", "Switch"),
            None,
            chips(
                config
                    .profiles
                    .iter()
                    .enumerate()
                    .map(|(index, item)| {
                        let chosen = index == config.active;
                        // chip 的 label 是 `&'static str`，配置名却是运行时读的，
                        // 所以这里按序号给一份固定文案；真名在上面那行标题里
                        // （那里能截断，也不受 `'static` 限制）。
                        let _ = &item.name;
                        chip(profile_slot_label(index), chosen, move || {
                            state::select_profile(index);
                            ui.profiles.bump();
                        })
                    })
                    .collect::<Vec<_>>(),
            ),
        ))
    } else {
        None
    };

    let mut body = view()
        .flex_col()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .child(
                    text(profile.name.clone())
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().card_foreground),
                )
                .child(
                    text(profile.summary())
                        .text_xs()
                        .truncate()
                        .text_color(move || theme().secondary_foreground),
                )
                .child(view().flex_1())
                .child(widgets::ghost_button_icon(
                    icons::PENCIL,
                    t("编辑", "Edit"),
                    move || {
                        page.set(Page::Profiles);
                    },
                )),
        );
    if let Some(switcher) = switcher {
        body = body.child(switcher);
    }
    if empty_proxy {
        body = body.child(
            text(t(
                "这套配置还没填代理地址，启动会立刻失败——点「编辑」补上。",
                "This profile has no proxy address yet, so starting will fail; use “Edit” to fill it in.",
            ))
            .text_xs()
            .text_color(warn_color()),
        );
    }
    body.into_element()
}

/// 配置切换 chip 的固定文案（chip 只收 `&'static str`）。
fn profile_slot_label(index: usize) -> &'static str {
    match index {
        0 => t("配置 1", "Profile 1"),
        1 => t("配置 2", "Profile 2"),
        2 => t("配置 3", "Profile 3"),
        3 => t("配置 4", "Profile 4"),
        4 => t("配置 5", "Profile 5"),
        5 => t("配置 6", "Profile 6"),
        6 => t("配置 7", "Profile 7"),
        7 => t("配置 8", "Profile 8"),
        _ => "…",
    }
}

/// 最近日志：仪表盘上扫一眼「刚才发生了什么」，完整列表在程序页。
fn log_preview_card(live: Signal<Live>, page: Signal<Page>) -> impl IntoElement {
    card_shell()
        .child(card_head(
            t("最近日志", "Recent log"),
            Some(
                t(
                    "最后 5 行；完整的日志和过滤在「程序与日志」页。",
                    "The last 5 lines; the full list and filters are on the Program page.",
                )
                .to_string(),
            ),
            view(),
        ))
        .child(dynamic(move || log_preview_body(live)))
        .child(action_row(vec![widgets::ghost_button_icon(
            icons::CHEVRON_RIGHT,
            t("查看全部", "See all"),
            move || page.set(Page::Program),
        )]))
}

/// 最后 5 行日志（新 → 旧倒过来，读起来还是时间正序）。
fn log_preview_body(live: Signal<Live>) -> AnyElement {
    let snapshot = live.get();
    if snapshot.logs.is_empty() {
        return view()
            .child(
                text(t(
                    "还没有日志。启动隧道后这里会显示最近的几行。",
                    "No log yet. The latest lines show up here once the tunnel starts.",
                ))
                .text_xs()
                .text_color(move || theme().muted_foreground),
            )
            .into_element();
    }
    let start = snapshot.logs.len().saturating_sub(5);
    let rows = snapshot.logs[start..]
        .iter()
        .map(|line| {
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .py_1()
                .child(
                    text(kind_tag(line.kind))
                        .w(px(46.0))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(kind_color(Some(line.kind))),
                )
                .child(
                    text(line.text.clone())
                        .flex_1()
                        .truncate()
                        .text_xs()
                        .tabular_nums()
                        .text_color(move || theme().secondary_foreground),
                )
                .into_element()
        })
        .collect::<Vec<_>>();
    view().flex_col().children(rows).into_element()
}

/// 程序与日志页：上面管内核，下面看日志。
/// 程序与日志：内核卡 + 窗口卡 + 关于卡 + 日志卡。
///
/// 和仪表盘一样套一层滚动：四张卡摞起来比默认窗口高，不滚的话「关于」和
/// 日志卡会被挤到可视区外面（日志卡还不能靠 `flex_1` 抢高度——那样它自己
/// 会被压到只剩一条边）。这里给日志卡固定高度，整页交给人来滚。
fn program(live: Signal<Live>, log_view: LogView, ui: Ui) -> impl IntoElement {
    scroll()
        .flex_1()
        .element_ref(&ui.page_scroll)
        .child(
            view()
                .flex_col()
                .gap_3()
                .child(core_card(live))
                .child(window_card(ui))
                .child(about_card())
                .child(log_card(live, log_view)),
        )
}

/// 窗口与界面：关窗口怎么办、界面用哪种语言、以及「藏进托盘」这个动作。
///
/// 三样都是「设一次就不动」的选项，所以做成一行一项的 chips，不做下拉框：
/// 三个选项全都摆在眼前，选中的那格是实心的，扫一眼就知道当前是什么。
fn window_card(ui: Ui) -> impl IntoElement {
    let language = state::config()
        .map(|config| config.language)
        .unwrap_or_default();
    // 改「关闭按钮」只需要重绘这一行；切语言才要整窗重建（文字是构建期取的）。
    // 两者混用一个信号的话，在页面下方改一次关闭行为会把滚动位置一起丢掉。
    let close_rev = signal(0u64);

    card_shell()
        .child(card_head(
            t("窗口与界面", "Window and appearance"),
            Some(
                t(
                    "点关闭按钮时怎么处理，以及界面用哪种语言",
                    "What the close button does, and which language the interface uses",
                )
                .to_string(),
            ),
            view(),
        ))
        .child(field(
            t("明暗", "Appearance"),
            Some(
                t(
                    "浅色、深色或跟随系统；改完立刻生效",
                    "Light, dark or follow the system; applies at once",
                )
                .to_string(),
            ),
            dynamic(move || {
                let current = ui.theme.get();
                chips(ThemeSetting::ALL.into_iter().map(|item| {
                    chip_icon(theme_icon(item), item.label(), current == item, move || {
                        if ui.theme.get() == item {
                            return;
                        }
                        ui.theme.set(item);
                        palette::apply_appearance(item);
                    })
                }))
                .into_element()
            }),
        ))
        .child(field(
            t("配色", "Palette"),
            Some(
                t(
                    "默认是 nsh 的主题（shadcn 的中性色）；其余几套是给喜欢深色控制台的人留的",
                    "The default is nsh's theme (shadcn's neutral); the others keep the darker console look",
                )
                .to_string(),
            ),
            dynamic(move || {
                let current = ui.palette.get();
                chips(Palette::ALL.into_iter().map(|item| {
                    chip(item.label(), current == item, move || {
                        if ui.palette.get() == item {
                            return;
                        }
                        ui.palette.set(item);
                        palette::apply(item);
                    })
                }))
                .into_element()
            }),
        ))
        .child(field(
            t("关闭按钮", "Close button"),
            Some(
                t(
                    "tun2proxy 是常驻服务，误关窗口会把正在跑的隧道一起带走",
                    "tun2proxy is a background service; closing the window would take the tunnel with it",
                )
                .to_string(),
            ),
            dynamic(move || {
                let _ = close_rev.get();
                let close = state::close_action();
                chips(CloseAction::ALL.into_iter().map(|item| {
                    chip(item.label(), item == close, move || {
                        state::remember_close_action(item);
                        close_rev.set(close_rev.get() + 1);
                    })
                }))
                .into_element()
            }),
        ))
        .child(field(
            t("界面语言", "Language"),
            Some(
                t(
                    "「跟随系统」按系统语言决定；改完立刻生效",
                    "“System” follows the OS language; changes apply immediately",
                )
                .to_string(),
            ),
            chips(LangSetting::ALL.into_iter().map(|item| {
                chip(item.label(), item == language, move || {
                    state::remember_language(item);
                    ui.rebuild.set(ui.rebuild.get() + 1);
                })
            })),
        ))
        .child(field(
            t("托盘", "Tray"),
            Some(
                t(
                    "隧道在后台跑着的时候，可以把窗口收进托盘，图标点一下就能叫回来",
                    "While the tunnel runs in the background you can hide the window to the tray and click the icon to bring it back",
                )
                .to_string(),
            ),
            // 走 `action_row`：按钮放进裸 `view()` 里点不动（实测毫无反应），
            // 这层右对齐的容器是各页按钮统一用的、验证过能收点击的那一种。
            action_row(vec![widgets::ghost_button(
                t("最小化到托盘", "Hide to tray"),
                || {
                    log::info!("窗口收进托盘");
                    current_window().hide();
                },
            )]),
        ))
}

/// 明暗三态各自的图标：跟随系统用桌面、浅色用太阳、深色用月亮。
fn theme_icon(setting: ThemeSetting) -> &'static str {
    match setting {
        ThemeSetting::Auto => icons::DESKTOP,
        ThemeSetting::Light => icons::SUN,
        ThemeSetting::Dark => icons::MOON,
    }
}

/// 关于：程序叫什么、哪一版、跑在哪。
fn about_card() -> impl IntoElement {
    card_shell()
        .child(card_head(
            t("关于", "About"),
            Some(t("这个前端本身的信息", "About this front end").to_string()),
            view(),
        ))
        .child(field(
            t("程序", "Program"),
            Some(
                t(
                    "官方 tun2proxy 二进制的图形前端，Rust + nsh 原生界面",
                    "A native front end for the official tun2proxy binary, built with Rust + nsh",
                )
                .to_string(),
            ),
            view().child(
                text(tr_format!("Tun2Proxy GUI {}", "Tun2Proxy GUI {}", APP_VERSION))
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().foreground),
            ),
        ))
        .child(field(
            t("权限", "Permissions"),
            Some(
                t(
                    "Windows 需管理员权限，macOS 需 root，Linux 可免 root",
                    "Administrator on Windows, root on macOS, root-free on Linux",
                )
                .to_string(),
            ),
            view(),
        ))
        .child(
            view()
                .flex_col()
                .gap_2()
                .pt_1()
                .child(path_row_full(
                    icons::FILE,
                    t("配置", "Config"),
                    paths::config_path(),
                ))
                .child(path_row_full(icons::DATABASE, t("数据", "Data"), paths::app_dir())),
        )
}

/// 内核卡：装没装、哪一版、要不要更新，以及那三个按钮。
///
/// 这一页的存在意义就是让「还没装 tun2proxy」的人能自己把事办完：启动失败时
/// 仪表盘的提示条会说「点下载并安装」，然后用户得能在这一页找到那个按钮。
fn core_card(live: Signal<Live>) -> impl IntoElement {
    widgets::card_shell()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_4()
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .child(
                            text(t("tun2proxy 内核", "tun2proxy core"))
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().card_foreground),
                        )
                        .child(dynamic(move || core_summary(live.get()))),
                )
                .child(view().flex_1())
                .child(dynamic(move || core_actions(live.get()))),
        )
        .child(dynamic(move || core_progress(live.get())))
        .child(
            view()
                .flex_col()
                .gap_2()
                .pt_1()
                .child(path_row_full(
                    icons::ARCHIVE,
                    t("二进制", "Binaries"),
                    paths::bin_dir(),
                ))
                .child(path_row_full(icons::LAYERS, t("日志", "Logs"), paths::logs_dir())),
        )
}

/// 内核那一行的说明：版本 + 更新结论。
fn core_summary(snapshot: Live) -> AnyElement {
    let installed = snapshot.installed();
    let (text_value, tone) = match &snapshot.update {
        Update::Available { latest } => (
            tr_format!(
                "有新版本 {} 可装（当前 {}）",
                "{} is available (now {})",
                latest,
                snapshot.binary_label()
            ),
            warn_color(),
        ),
        Update::Latest { version } => (
            tr_format!("已是最新（{}）", "up to date ({})", version),
            ok_color(),
        ),
        Update::Done { version } => (
            tr_format!("已更新到 {}", "updated to {}", version),
            ok_color(),
        ),
        Update::Failed(reason) => (reason.clone(), danger_color()),
        Update::Checking | Update::Downloading { .. } | Update::Installing => (
            snippet(snapshot.update.clone()),
            theme().muted_foreground,
        ),
        Update::Idle => {
            if installed {
                (
                    tr_format!(
                        "{}，点「检查更新」看看有没有新版",
                        "{}, press “Check for updates”",
                        snapshot.binary_label()
                    ),
                    theme().muted_foreground,
                )
            } else {
                (
                    t(
                        "还没装。首次使用先点「下载并安装」，装完就能启动隧道。",
                        "Not installed yet. Press “Download and install” first.",
                    )
                    .to_string(),
                    theme().muted_foreground,
                )
            }
        }
    };
    text(text_value)
        .text_xs()
        .text_color(tone)
        .into_element()
}

/// 正在忙时那一行文案。
fn snippet(update: Update) -> String {
    match update {
        Update::Checking => t("正在查询最新版本…", "Checking the latest release…").to_string(),
        Update::Downloading { got, total } => match total {
            Some(total) if total > 0 => tr_format!(
                "正在下载：{} / {}",
                "Downloading: {} / {}",
                bytes_text(got),
                bytes_text(total)
            ),
            _ => tr_format!(
                "正在下载：已下载 {}",
                "Downloading: {} so far",
                bytes_text(got)
            ),
        },
        Update::Installing => t("正在解压安装…", "Unpacking and installing…").to_string(),
        _ => String::new(),
    }
}

/// 内核卡右侧的按钮组。
fn core_actions(snapshot: Live) -> AnyElement {
    let busy = snapshot.update.is_busy();
    let running = snapshot.is_active();
    let can_install = !busy && !running;
    let install_label = match &snapshot.update {
        Update::Available { .. } => t("下载并安装", "Download and install"),
        _ if snapshot.installed() => t("重新安装", "Reinstall"),
        _ => t("下载并安装", "Download and install"),
    };
    view()
        .flex_row()
        .items_center()
        .gap_3()
        // 隧道在跑时按钮是灰的，原因写在这里：不写的话用户只会觉得按钮坏了。
        .child(dynamic(move || {
            if running {
                text(t(
                    "隧道运行中，先停止才能换内核",
                    "Stop the tunnel before replacing the core",
                ))
                .text_xs()
                .text_color(move || theme().muted_foreground)
                .into_element()
            } else {
                view().into_element()
            }
        }))
        .child(ghost_button_maybe_icon(
            icons::RELOAD,
            t("检查更新", "Check for updates"),
            !busy,
            || state::check_update(),
        ))
        .child(primary_button_maybe_icon(
            icons::ARCHIVE,
            install_label,
            can_install,
            || state::install_update(),
        ))
        .into_element()
}

/// 下载进度条 / 安装提示；不忙时完全不占位置。
fn core_progress(snapshot: Live) -> AnyElement {
    if !snapshot.update.is_busy() {
        return view().into_element();
    }
    let ratio = snapshot.update_progress();
    view()
        .flex_col()
        .gap_2()
        .child(
            view()
                .w_full()
                .h(px(8.0))
                .rounded_full()
                .overflow_hidden()
                .bg(move || theme().muted)
                .child(match ratio {
                    Some(ratio) => view()
                        .w(relative(ratio))
                        .h_full()
                        .rounded_full()
                        .bg(move || theme().primary)
                        .into_element(),
                    // 没有总长时就给一条在动的，别让用户以为卡住了。
                    None => view()
                        .w(relative(0.35))
                        .h_full()
                        .rounded_full()
                        .bg(move || theme().primary)
                        .animate_pulse()
                        .into_element(),
                }),
        )
        .into_element()
}

/// 日志卡：标题 + 行数 + 清空，下面是虚拟列表。
fn log_card(live: Signal<Live>, log_view: LogView) -> impl IntoElement {
    let filter = log_view.filter;
    widgets::card_shell()
        .h(px(360.0))
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .child(
                    text(t("运行日志", "Runtime log"))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().card_foreground),
                )
                .child(
                    // 过滤开着的时候说清楚「现在看到的是几行里挑出来的几行」，
                    // 否则用户会以为日志本身丢了。
                    dynamic(move || {
                        let chosen = filter.get();
                        let (kept, total) = live.with(|snapshot| {
                            (
                                snapshot
                                    .logs
                                    .iter()
                                    .filter(|line| chosen.keeps(line.kind))
                                    .count(),
                                snapshot.logs.len(),
                            )
                        });
                        let caption = if chosen == LogFilter::All {
                            tr_format!("{} 行", "{} lines", total)
                        } else {
                            tr_format!("{} / {} 行", "{} of {} lines", kept, total)
                        };
                        text(caption)
                            .text_xs()
                            .tabular_nums()
                            .text_color(move || theme().muted_foreground)
                    }),
                )
                .child(view().flex_1())
                .child(copy_button(live, log_view))
                .child(widgets::ghost_button_icon(
                    icons::TRASH,
                    t("清空", "Clear"),
                    || state::clear_logs(),
                )),
        )
        .child(log_pane(live, log_view))
        // 工具条放底部：过滤和「跟随」都是「看日志时才会动」的东西，压在标题
        // 边上会跟上面那张内核卡抢注意力，也会在窄窗口里把标题挤掉。
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .child(filter_segments(log_view))
                .child(view().flex_1())
                .child(follow_toggle(log_view))
                .child(ghost_button_with_icon(
                    icons::CHEVRON_RIGHT,
                    t("跳到最新", "Jump to latest"),
                    log_view.listing,
                    move |listing| listing.scroll_to_end(false),
                )),
        )
}

/// 「跟随最新」开关：开着时每来一行新日志就滚到底。
///
/// 默认开——日志面板的默认问题是「刚发生了什么」。要看历史就先关掉，否则
/// 每一次新行都会把视图拽回底部（滚动容器的位置读不回来，只能靠用户表明
/// 意图）。
fn follow_toggle(log_view: LogView) -> impl IntoElement {
    let follow = log_view.follow;
    // 值不是只有这里在改：滚到底 / 往上翻都会写它（见 `log_pane` 的
    // `on_scroll`），所以开关必须跟着信号重建，不能在构建时取一次。
    dynamic(move || {
        view()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                text(t("跟随最新", "Follow"))
                    .text_sm()
                    .text_color(move || theme().muted_foreground),
            )
            .child(toggle(follow.get(), move || {
                let next = !follow.get();
                follow.set(next);
                if next {
                    // 打开就立刻回到底部：用户点它的意思就是「带我去看最新的」。
                    log_view.listing.scroll_to_end(false);
                }
            }))
    })
}
/// 每来一行新日志就把列表滚到底（「跟随」关着时不动）。
///
/// 触发器是 `log_total` 而不是 `logs.len()`：后者涨到上限就不再变（见
/// [`Live::log_total`] 的注释），跟随会在跑到上限时悄悄停掉。
fn follow_logs(live: Signal<Live>, log_view: LogView) {
    // 从 0 起算而不是从当前行数起算：`initial_scroll_at_end` 是首帧之前那次
    // 布局里算的，行高还没定下来，经常停在半行上；让第一轮 effect 再滚一次，
    // 打开的瞬间就一定贴底。
    let seen = Cell::new(0u64);
    effect(move || {
        let total = live.get().log_total;
        let follow = log_view.follow.get();
        let previous = seen.replace(total);
        if !follow || total == previous {
            return;
        }
        log_view.listing.scroll_to_end(false);
    });
}

/// 日志过滤的分段控件：shadcn 的 `Tabs`（`bg-muted` 的底、选中那块
/// `bg-background`）。行为和键盘操作由 nsh 的 `ToggleGroup` / `Toggle` 负责。
fn filter_segments(log_view: LogView) -> impl IntoElement {
    let filter = log_view.filter;
    dynamic(move || {
        let chosen = filter.get();
        chips(
            LogFilter::ALL
                .iter()
                .map(|choice| {
                    let choice = *choice;
                    chip(choice.label(), chosen == choice, move || {
                        filter.set(choice);
                        // 换档后行数变了，上一次的「已复制 N 行」不再对得上。
                        log_view.copied.set(None);
                    })
                })
                .collect::<Vec<_>>(),
        )
    })
}
/// 把当前这一档的日志整段放进剪贴板（报问题时粘得出去）。
fn copy_logs(live: Signal<Live>, log_view: LogView) {
    let chosen = log_view.filter.get();
    let body = live.with(|snapshot| {
        snapshot
            .logs
            .iter()
            .filter(|line| chosen.keeps(line.kind))
            .map(|line| format!("{:<5} {}", kind_tag(line.kind), line.text))
            .collect::<Vec<_>>()
            .join("\n")
    });
    if body.is_empty() {
        return;
    }
    let count = body.lines().count();
    // nsh 0.7 起 `set_clipboard` 返回 `Answer`：写入在调用时就发生了，返回的
    // 只是「系统剪贴板收没收到」，这里不关心，按上游的说法直接丢掉。
    let _ = set_clipboard(body);
    // 这个动作没有别的可见结果：不回报一句，用户不知道到底成没成。
    //
    // 这里不用定时器让它自己消失：`set_timeout` 的任务挂在调用时的 owner 上，
    // 而按下按钮后这一格会立刻重绘、旧 owner 随之销毁，定时器跟着被取消——
    // 表现就是「已复制」一直挂着。改成「下一次复制或换档时才变」，行为是
    // 确定的，也不需要额外的定时任务。
    log_view.copied.set(Some(count));
}

/// 复制按钮：点完在按钮上回一句「已复制 N 行」，再点还是复制，换档时复位。
fn copy_button(live: Signal<Live>, log_view: LogView) -> impl IntoElement {
    let copied = log_view.copied;
    widgets::ghost_button_label_icon(
        icons::COPY,
        move || match copied.get() {
            Some(count) => tr_format!("已复制 {} 行", "Copied {}", count),
            None => t("复制", "Copy").to_string(),
        },
        move || copy_logs(live, log_view),
    )
}
/// 日志正文：虚拟列表，只在视野里那几十行存在。
fn log_pane(live: Signal<Live>, log_view: LogView) -> impl IntoElement {
    let filter = log_view.filter;
    view()
        .flex_1()
        .rounded(move || widgets::rounded_control())
        .overflow_hidden()
        .bg(move || theme().background)
        .child(
            virtual_list(
                move || visible_count(live, filter.get()),
                move |at| log_row(live, filter, at.index()),
            )
            .element_ref(&log_view.listing)
            // 打开就看最新的一行：日志面板默认关心「刚刚发生了什么」。
            // 列表自己不撑高度：不给它 `h_full` 时高度是 0，界面上就是
            // 「有行数、一片空白」。
            .initial_scroll_at_end()
            // 「跟随」跟着手指走：滚到底才算在跟随，往上翻就自动松开。
            //
            // 没有这一条时，用户正在往回翻几百行历史，下一条日志一来就把视口
            // 拽回底部——永远读不到上一分钟发生了什么。
            .on_scroll(move |event: &ScrollEvent| {
                let bottom = event.offset.y.0 + event.size.height.0;
                // 留 24dp 余量：最后一行只露出一半时也算「在底部」。
                let at_end = bottom + 24.0 >= event.content_size.height.0;
                if log_view.follow.get() != at_end {
                    log_view.follow.set(at_end);
                }
            })
            .h_full()
            .empty(dynamic(move || {
                // 两片空白长得一样但意思不同：真的是空的，还是这一档没匹配上。
                // 说错一句用户就会以为记录停了。
                let kept = visible_count(live, filter.get());
                let total = live.with(|snapshot| snapshot.logs.len());
                let caption = if total == 0 {
                    t(
                        "还没有日志。启动隧道后这里会实时显示，落盘的那份在日志目录里。",
                        "No log yet. Start the tunnel and it shows up here; the file copy lives in the log folder.",
                    )
                } else if kept == 0 {
                    t(
                        "这一档没有匹配的行。换个过滤档看看。",
                        "Nothing in this filter; try another one.",
                    )
                } else {
                    ""
                };
                view().p_4().child(
                    text(caption)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
            })),
        )
}

/// 当前过滤档下有几行（虚拟列表的长度就用它）。
fn visible_count(live: Signal<Live>, filter: LogFilter) -> usize {
    live.with(|snapshot| {
        snapshot
            .logs
            .iter()
            .filter(|line| filter.keeps(line.kind))
            .count()
    })
}

/// 过滤后第 `index` 行在原始列表里的下标。
///
/// 虚拟列表拿到的是「过滤后的序号」，而行是按原始下标存的，所以每个可见行
/// 都要换算一次。`LOG_TAIL` 只有 400 行、一屏也就几十行，这个 O(n) 查找比
/// 每帧重建一份索引数组更省。
fn visible_at(live: &Live, filter: LogFilter, index: usize) -> Option<usize> {
    live.logs
        .iter()
        .enumerate()
        .filter(|(_, line)| filter.keeps(line.kind))
        .map(|(at, _)| at)
        .nth(index)
}

/// 一行日志：来源标签 + 正文（过长截断，完整内容在文件里）。
///
/// 三处宽度都得写死：虚拟列表的 cell 宽度由内容决定，`truncate` 拿不到可用
/// 宽度就会把整行压成 0 宽——表现是「有行数、一个字也看不见」。所以行是
/// `w_full`、标签是固定宽、正文外面套一层 `flex_1` 的裁剪盒。
fn log_row(live: Signal<Live>, filter: Signal<LogFilter>, index: usize) -> impl IntoElement {
    // 行是按原始下标存的，`index` 是过滤后的序号，先换算成原始行。
    let at = move || {
        live.with(|snapshot| {
            visible_at(snapshot, filter.get(), index)
                .and_then(|at| snapshot.logs.get(at))
                .cloned()
        })
    };
    view()
        .w_full()
        .h(px(18.0))
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .child(
            text(move || at().map(|line| kind_tag(line.kind)).unwrap_or_default())
                .w(px(46.0))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || kind_color(at().map(|line| line.kind))),
        )
        .child(
            view().flex_1().overflow_hidden().child(
                text(move || at().map(|line| line.text).unwrap_or_default())
                    .w_full()
                    .text_xs()
                    .truncate()
                    .tabular_nums()
                    .text_color(move || theme().secondary_foreground),
            ),
        )
}

/// 日志来源的短标签。
fn kind_tag(kind: LogKind) -> String {
    match kind {
        LogKind::App => "APP",
        LogKind::Split => "SPLIT",
        LogKind::Output => "TUN",
        LogKind::Other => "···",
    }
    .to_string()
}

/// 日志来源的颜色：子进程输出最淡（量最大），分流判定用代理色。
fn kind_color(kind: Option<LogKind>) -> AdaptiveColor {
    match kind {
        Some(LogKind::Split) => proxy_color(),
        Some(LogKind::App) => direct_color(),
        Some(LogKind::Output) => theme().muted_foreground,
        _ => theme().muted_foreground,
    }
}

/// 启停蒙版：整窗盖住，中间 spinner + 「在等哪一步」。
///
/// 必须能等得住：启动要走「探上游 → 清残留网卡 → 起分流器 → 拉子进程」，
/// 停止要等子进程退出和网卡回收，都是几秒级的。只把按钮变灰的话，用户会以为
/// 程序没反应而反复点。
fn busy_mask(live: Signal<Live>) -> impl IntoElement {
    when(move || live.get().is_busy(), move || {
        overlay()
            .absolute()
            .size_full()
            .items_center()
            .justify_center()
            // 半透明深色：看得到后面的界面，但读不出细节，焦点落在中间那张卡上。
            .bg(rgba(0x04060E_C8))
            .child(
                widgets::card_shell()
                    .items_center()
                    .gap_4()
                    .child(spinner())
                    .child(
                        text(live.get().busy_label())
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().foreground),
                    )
                    .child(
                        text(t(
                            "这一步会清理残留网卡与进程，请稍等。",
                            "This cleans up leftover adapters and processes; it takes a few seconds.",
                        ))
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                    ),
            )
    })
}

/// 转圈：一个渐变圆环原地旋转（nsh 的 `animate-spin`）。
///
/// 没有画「缺口」——nsh 的圆靠 `border` 画，四边不同色要额外属性；渐变
/// 从主色转到 `muted`，转起来一眼就是「在动」，够用且不挑主题。
fn spinner() -> impl IntoElement {
    view()
        .w(px(30.0))
        .h(px(30.0))
        .rounded_full()
        .bg_linear_to_r()
        .gradient_from(theme().primary)
        .gradient_to(theme().muted)
        .animate_spin()
}

/// 一张信息卡：标题、说明，加一块调用方拼好的内容。
///
/// 用和别处同一套卡片外壳（[`card_shell`] + [`card_head`]）：之前这张卡自己
/// 又写了一遍底色 / 描边 / 圆角 / 内边距，和 `card_shell` 差了两档，摆在仪表盘
/// 那一排里边缘对不齐。
fn card(title: &'static str, hint: &'static str, rows: impl IntoElement) -> impl IntoElement {
    card_shell()
        .flex_1()
        .gap_3()
        .child(card_head(title, Some(hint.to_string()), view()))
        .child(rows)
}

/// 规则行：颜色点 + 谁 + 走向。
fn rule_row(who: &'static str, target: &'static str, accent: AdaptiveColor) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(dot(accent, 6.0, false))
        .child(
            text(who)
                .text_xs()
                .text_color(move || theme().secondary_foreground),
        )
        .child(view().flex_1())
        .child(
            text(target)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(accent),
        )
}

/// 路径行：一行放下「名字 + 路径」（过长截断）。
///
/// 原先名字在上、路径在下，三份路径就是六行，默认窗口里放不下；路径尾巴才是
/// 有用的部分（`config.json` / `bin` / `logs`），挤在一行里反而更好认。
fn path_row(markup: &'static str, label: &'static str, path: std::path::PathBuf) -> impl IntoElement {
    path_line(markup, label, short_path(&path))
}

/// 和 [`path_row`] 一样，但要完整路径。
///
/// 程序页的用途不同：用户会照着这几行去文件管理器里找 tun2proxy.exe 和今天的
/// 日志，`…\bin` 这种缩写在那里等于没说。
fn path_row_full(
    markup: &'static str,
    label: &'static str,
    path: std::path::PathBuf,
) -> impl IntoElement {
    path_line(markup, label, path.display().to_string())
}

/// 路径行的实际排版：图标 + 名字靠左、路径贴右、过长截断。
fn path_line(markup: &'static str, label: &'static str, value: String) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(icons::icon(markup, 14.0, move || theme().muted_foreground))
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().muted_foreground),
        )
        .child(view().flex_1())
        .child(
            text(value)
                .text_xs()
                .truncate()
                .text_color(move || theme().secondary_foreground),
        )
}

/// 把应用目录这段公共前缀换成 `…`。
///
/// 三条路径都在同一个目录下，原样截断会得到三行一模一样的
/// `C:\Users\…\tun2proxy-gu…`——最关键的尾巴（`config.json` / `bin` /
/// `logs`）反而被切掉了。
fn short_path(path: &std::path::Path) -> String {
    let sep = std::path::MAIN_SEPARATOR;
    match path.strip_prefix(paths::app_dir()) {
        Ok(relative) if !relative.as_os_str().is_empty() => {
            format!("…{sep}{}", relative.display())
        }
        _ => path.display().to_string(),
    }
}

/// 一个圆点（状态灯）。
///
/// `pulse` 打开 nsh 的 `animate-pulse`：未启动这类"等你动手"的状态才呼吸，
/// 运行中常亮——一直闪会让人以为出事了。
fn dot(color: AdaptiveColor, size: f32, pulse: bool) -> impl IntoElement {
    let dot = view().w(px(size)).h(px(size)).rounded_full().bg(color);
    if pulse { dot.animate_pulse() } else { dot }
}