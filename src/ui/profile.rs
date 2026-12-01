//! 「代理配置」页：多套配置的切换与编辑。
//!
//! 两种状态共用一个页面：**列表**（点一行就切过去，右侧能改能删）和**编辑**
//! （一套配置的全部参数）。没有做成「列表 → 另一个页面」的跳转，是因为这一页
//! 的常驻问题是「我现在用的是哪套、它配的是什么」，切换和编辑挤在同一屏里
//! 更好比；但窗口最小 780dp 放不下左右两栏，所以用同一位置的两种状态。
//!
//! 表单是**草稿态**：改字段只改内存里的 [`ProfileDraft`]，点「保存」才落盘。
//! 这样改一半反悔可以直接返回，不会把配置写成半成品。

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::core::config::{DnsMode, Profile, Verbosity};
use crate::core::engine::ProbeState;
use crate::core::i18n::t;
use crate::core::paths;
use crate::core::probe;
use crate::core::Config;
use crate::tr_format;

use super::icons;
use super::live::Live;
use super::state;
use super::widgets::{
    action_row, card_head, card_shell, chip, chips, danger_color, field, ghost_button,
    ghost_button_icon, ghost_button_maybe_icon, icon_button, icon_button_maybe, ok_color,
    primary_button_icon, text_area, text_field,
};

/// 这一页的界面状态。
///
/// `rev` 是「配置被改过几次」的计数：配置本身存在 `state` 的锁里，没有信号可
/// 订阅，所以每次写盘之后把这个数加一，界面据此重新读一份配置并重绘。
#[derive(Clone, Copy)]
pub struct ProfileUi {
    rev: Signal<u64>,
    /// 正在编辑哪一套（`None` = 列表态）。
    editing: Signal<Option<usize>>,
    /// 编辑中的草稿。
    draft: Signal<Option<ProfileDraft>>,
    /// 上一次保存失败的结论。
    error: Signal<Option<String>>,
    /// 正在等二次确认的那一行（删配置是**不可撤销**的，一次点击就删掉
    /// 一整套地址和绕过规则，误点的代价太大）。
    confirm_delete: Signal<Option<usize>>,
}

impl ProfileUi {
    pub fn new() -> Self {
        Self {
            rev: signal(0),
            editing: signal(None),
            draft: signal(None),
            error: signal(None),
            confirm_delete: signal(None),
        }
    }

    /// 当前配置的一份副本。
    fn config(&self) -> Config {
        // 读一下 rev 让调用方成为它的依赖：rev 变了这一页才重绘。
        let _ = self.rev.get();
        state::config().unwrap_or_default()
    }

    /// 配置刚被改过：让这一页重新读一遍。
    ///
    /// 也供别的页面用：仪表盘上「当前配置」那个卡片切配置时，改的是同一份配置。
    pub fn bump(&self) {
        self.rev.set(self.rev.get() + 1);
    }

    /// 当前的修改计数（别的页面拿它当重绘依赖）。
    pub fn revision(&self) -> u64 {
        self.rev.get()
    }
}

/// 表单里的值。
///
/// 数字字段先存字符串：用户敲到一半的「15」不该被当成 15 写进配置，等他按
/// 保存时再解析，解析失败就当场说哪个字段不对。
#[derive(Clone, PartialEq)]
struct ProfileDraft {
    name: String,
    proxy_url: String,
    dns: DnsMode,
    dns_addr: String,
    virtual_dns_pool: String,
    tun_name: String,
    mtu: String,
    tcp_timeout: String,
    udp_timeout: String,
    max_sessions: String,
    bypass: String,
    verbosity: Verbosity,
}

impl ProfileDraft {
    fn from(profile: &Profile) -> Self {
        Self {
            name: profile.name.clone(),
            proxy_url: profile.proxy_url.clone(),
            dns: profile.dns,
            dns_addr: profile.dns_addr.clone(),
            virtual_dns_pool: profile.virtual_dns_pool.clone(),
            tun_name: profile.tun_name.clone(),
            mtu: profile.mtu.to_string(),
            tcp_timeout: profile.tcp_timeout.to_string(),
            udp_timeout: profile.udp_timeout.to_string(),
            max_sessions: profile.max_sessions.to_string(),
            bypass: profile.bypass.clone(),
            verbosity: profile.verbosity,
        }
    }

    /// 合回一套完整配置：数字字段在这里解析，失败给出「哪个字段、要什么」。
    fn to_profile(&self, base: &Profile) -> Result<Profile, String> {
        let mut profile = base.clone();
        profile.name = self.name.trim().to_string();
        profile.proxy_url = self.proxy_url.trim().to_string();
        profile.dns = self.dns;
        profile.dns_addr = self.dns_addr.trim().to_string();
        profile.virtual_dns_pool = self.virtual_dns_pool.trim().to_string();
        profile.tun_name = self.tun_name.trim().to_string();
        profile.bypass = self.bypass.clone();
        profile.verbosity = self.verbosity;
        profile.mtu = number(&self.mtu, t("MTU", "MTU"), 576, 9000)? as u16;
        profile.tcp_timeout = number(&self.tcp_timeout, t("TCP 超时", "TCP timeout"), 1, 86_400)?;
        profile.udp_timeout = number(&self.udp_timeout, t("UDP 超时", "UDP timeout"), 1, 86_400)?;
        profile.max_sessions = number(
            &self.max_sessions,
            t("最大会话数", "Max sessions"),
            1,
            1_000_000,
        )? as usize;
        profile.validate()?;
        Ok(profile)
    }
}

/// 解析一个整数并检查范围，错误里带上字段名。
fn number(raw: &str, label: &'static str, low: u64, high: u64) -> Result<u64, String> {
    state::parse_number(raw, label, low, high)
}

/// 页面入口：列表态或编辑态。
pub fn page(ui: ProfileUi, live: Signal<Live>, page_scroll: ElementRef) -> impl IntoElement {
    // 调试构建可以一进来就停在编辑态（`TUN2PROXY_GUI_DEBUG_EDIT=1`）。
    //
    // 只给截图核对用：自动化的模拟点击落不到自绘按钮上，而编辑页的排版又只能
    // 靠看图和量像素核。正式构建里这段不编译进去，用户那边的入口仍然只有
    // 列表行上的铅笔。
    #[cfg(debug_assertions)]
    {
        static ENTERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if std::env::var_os("TUN2PROXY_GUI_DEBUG_EDIT").is_some()
            && !ENTERED.swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            begin_edit(ui, 0);
        }
    }
    // 列表 ↔ 编辑态换的是整块内容，也要回顶：从滚到一半的列表点进编辑态，
    // 表单一进来就停在中段，名字那一行已经在视口上方了。
    //
    // 调试构建可以用 `TUN2PROXY_GUI_DEBUG_SCROLL=<px>` 指定停在哪一屏：自动化
    // 的滚轮在无信号的副屏上落不下去，下半页只能靠这个位置截。
    effect(move || {
        let _ = ui.editing.get();
        page_scroll.scroll_to(Point::new(px(0.0), px(0.0)), false);
        // 首帧布局还没算完，`scroll_to` 到这里会被丢掉；等一帧过去再定位。
        #[cfg(debug_assertions)]
        if debug_scroll_y() > 0.0 {
            set_timeout(std::time::Duration::from_millis(450), move || {
                let y = debug_scroll_y();
                page_scroll.scroll_to(Point::new(px(0.0), px(y)), false);
            });
        }
    });
    // 编辑态的「取消 / 保存」固定在滚动区**外面**：四张卡加起来超过一屏，滚到
    // 「绕过地址」还想保存就得先爬回顶部。列表态这一条不画，所以它在列表里不
    // 占高度（空 `view()` 撑不出间距，`gap` 只作用在真的有内容的那一侧）。
    view()
        .flex_1()
        .flex_col()
        .child(dynamic(move || match ui.editing.get() {
            Some(index) => editor_bar(ui, index).into_element(),
            None => view().into_element(),
        }))
        .child(
            scroll()
                .flex_1()
                .element_ref(&page_scroll)
                .child(dynamic(move || match ui.editing.get() {
                    Some(index) => editor(ui, index, live).into_element(),
                    None => list(ui, live).into_element(),
                })),
        )
}

/// 编辑态顶部那条常驻动作条：改的哪一套 + 取消 / 保存 + 上一次失败的原因。
///
/// 标题写在这里而不是卡片里：它得跟着滚动条一起停在原地，用户才知道自己还在
/// 编辑态；卡片区从「这套配置」开始，一进去就是字段。
fn editor_bar(ui: ProfileUi, index: usize) -> View {
    let name = ui
        .config()
        .profiles
        .get(index)
        .map(|profile| profile.display_name())
        .unwrap_or_default();
    view()
        .flex_col()
        .gap_2()
        .pb_4()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .child(
                    view()
                        .flex_1()
                        .flex_col()
                        .gap_1()
                        .child(
                            text(t("编辑这套配置", "Edit this profile"))
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().card_foreground),
                        )
                        .child(
                            text(tr_format!("正在改「{}」", "Editing “{}”", name))
                                .text_sm()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(action_row(vec![
                    ghost_button(t("取消", "Cancel"), move || end_edit(ui)),
                    primary_button_icon(icons::CHECK, t("保存", "Save"), move || save(ui, index)),
                ])),
        )
        // 校验失败的结论跟着动作条一起常驻：它在底部的话要滚到最后才看得见，
        // 用户点完保存只会觉得「没反应」。
        .child(dynamic(move || match ui.error.get() {
            Some(error) => text(error)
                .text_sm()
                .text_color(move || danger_color())
                .into_element(),
            None => view().into_element(),
        }))
}

// —— 列表态 ——

/// 调试构建专用的截图辅助：`TUN2PROXY_GUI_DEBUG_SCROLL=<px>` 指定页面初始
/// 滚动位置。正式构建里这个函数不存在，页面永远从顶部开始。
#[cfg(debug_assertions)]
fn debug_scroll_y() -> f32 {
    std::env::var("TUN2PROXY_GUI_DEBUG_SCROLL")
        .ok()
        .and_then(|raw| raw.trim().parse::<f32>().ok())
        .unwrap_or(0.0)
}

fn list(ui: ProfileUi, live: Signal<Live>) -> View {
    let config = ui.config();
    let count = config.profiles.len();
    card_shell()
        .child(card_head(
            tr_format!("配置 · {} 套", "Profiles · {}", count),
            Some(
                t(
                    "点一行就切过去；启动隧道用的是圆点选中那套。",
                    "Click a row to switch. The tunnel starts with the one marked by the dot.",
                )
                .to_string(),
            ),
            view(),
        ))
        .children((0..count).map(|index| row(ui, live, &config, index)))
        .child(action_row(vec![
            // 一次把每套都测了：配置多的时候（家里 / 公司 / 备用）逐个点
            // 「检测」要点好几下，而这一栏要回答的往往就是「哪一套现在还能用」。
            ghost_button_icon(icons::SEARCH, t("检测全部", "Check all"), || {
                for profile in state::config()
                    .map(|config| config.profiles)
                    .unwrap_or_default()
                {
                    let url = profile.proxy_url.trim().to_string();
                    if url.is_empty() {
                        continue;
                    }
                    state::check_proxy(&url);
                }
            }),
            ghost_button_icon(icons::COPY, t("复制当前", "Duplicate"), move || {
                match state::duplicate_profile() {
                    Some(index) => {
                        ui.bump();
                        begin_edit(ui, index);
                    }
                    // 写盘失败之类：界面上原本什么都没发生，用户只会以为没点上。
                    None => ui.error.set(Some(
                        t(
                            "复制失败，看看日志里的原因",
                            "Duplicate failed; see the log",
                        )
                        .to_string(),
                    )),
                }
            }),
            primary_button_icon(icons::PLUS, t("新建", "New"), move || {
                match state::add_profile() {
                    Some(index) => {
                        ui.bump();
                        begin_edit(ui, index);
                    }
                    None => ui.error.set(Some(
                        t("新建失败，看看日志里的原因", "Could not add a profile; see the log")
                            .to_string(),
                    )),
                }
            }),
        ]))
        // 列表态的动作（新建 / 复制 / 删除 / 切换）都是即时写盘的，没有「保存」
        // 这一步，所以失败只能在这里说一声。
        .child(dynamic(move || match ui.error.get() {
            Some(error) => text(error)
                .text_sm()
                .text_color(move || danger_color())
                .into_element(),
            None => view().into_element(),
        }))
        .child(
            view().child(
                text(tr_format!(
                    "配置存在 {}",
                    "Saved to {}",
                    paths::config_path().display()
                ))
                .text_xs()
                .text_color(move || theme().muted_foreground),
            ),
        )
}

/// 列表里的一套配置。
///
/// 行内三颗动作全用图标按钮（检测 / 编辑 / 删除）：一行里最窄的是说明文字，
/// 三个带字按钮会把摘要挤成两行，几套配置读下来都在折行。图标的意思由悬停
/// 提示补上，检测那颗还会跟着结论换形状（放大镜 → 转圈 → 勾 / 感叹）。
///
/// 点击只挂在**左边那块内容**上，不挂整行：右侧是行内独立按钮，整行再接一个
/// 点击的话，两个都响（点删除会顺带切过去）。
fn row(ui: ProfileUi, live: Signal<Live>, config: &Config, index: usize) -> View {
    let profile = &config.profiles[index];
    let active = config.active == index;
    let only_one = config.profiles.len() <= 1;
    let url = profile.proxy_url.clone();
    let summary = profile.summary();
    let mut body = view()
        .flex_1()
        .flex_col()
        .gap_1()
        .child(
            text(profile.display_name())
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if active {
                        theme().primary
                    } else {
                        theme().card_foreground
                    }
                }),
        )
        .child(summary_line(live, url.clone(), summary));
    if !active {
        // 整块文字区都能点，悬停时淡淡地铺一层底：不铺的话鼠标移上去
        // 只有指针变手型，看不出这一行是不是真的能点。
        body = body
            .rounded_lg()
            .cursor_pointer()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .hover(|this| this.bg(theme().accent))
            .on_press(move || {
                if state::select_profile(index) {
                    ui.bump();
                } else {
                    ui.error.set(Some(
                        t(
                            "切换失败，看看日志里的原因",
                            "Could not switch profile; see the log",
                        )
                        .to_string(),
                    ));
                }
            });
    }
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .p_3()
        .rounded_lg()
        .child(radio_dot(active))
        .child(body)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(probe_button(live, url))
                .child(icon_button(
                    icons::PENCIL,
                    theme().muted_foreground,
                    t("编辑这套配置", "Edit this profile"),
                    move || {
                        ui.confirm_delete.set(None);
                        begin_edit(ui, index)
                    },
                ))
                .child(delete_action(ui, index, only_one)),
        )
}

/// 行首那颗单选圆点：形状上的「当前是哪套」，颜色之外的第二重信号。
///
/// 以前是一根 4dp 的竖条，只在当前那套上出现；圆点两侧都画出来（未选是空心），
/// 一眼就能看出「这里可以选、现在选的是哪个」，也不依赖谁被点亮。
fn radio_dot(active: bool) -> View {
    view()
        .w(px(16.0))
        .h(px(16.0))
        .rounded_full()
        .border_1()
        .border_color(move || {
            if active {
                theme().primary
            } else {
                theme().input
            }
        })
        .items_center()
        .justify_center()
        .child(
            view().w(px(8.0)).h(px(8.0)).rounded_full().bg(move || {
                if active {
                    theme().primary
                } else {
                    AdaptiveColor::TRANSPARENT
                }
            }),
        )
}

/// 删除那颗按钮：点第一下换成「确认 + 取消」，第二下才真删。
///
/// 一套配置里有地址、DNS、绕过规则，删错了没有撤销。确认态换成两颗图标按钮
/// （垃圾桶变红 + 叉子取消）而不是一颗「确认删除」文字按钮：文字按钮高 36dp、
/// 图标按钮 28dp，换过去整行会跳一下；两颗等高的图标按钮不会。
fn delete_action(ui: ProfileUi, index: usize, only_one: bool) -> AnyElement {
    dynamic(move || {
        if only_one {
            // 只剩一套时禁用而不是「点了才说不行」：这条规则是固定的，
            // 没必要让用户先撞一次。
            return icon_button_maybe(
                icons::TRASH,
                theme().muted_foreground,
                t("至少要保留一套配置", "Keep at least one profile"),
                false,
                || {},
            )
            .into_element();
        }
        if ui.confirm_delete.get() == Some(index) {
            return view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(icon_button(
                    icons::TRASH,
                    danger_color(),
                    t("确认删除这套配置", "Delete this profile"),
                    move || {
                        ui.confirm_delete.set(None);
                        if state::remove_profile(index) {
                            ui.bump();
                        } else {
                            ui.error.set(Some(
                                t("删除失败，看看日志里的原因", "Delete failed; see the log")
                                    .to_string(),
                            ));
                        }
                    },
                ))
                .child(icon_button(
                    icons::CROSS,
                    theme().muted_foreground,
                    t("取消删除", "Cancel"),
                    move || ui.confirm_delete.set(None),
                ))
                .into_element();
        }
        icon_button(
            icons::TRASH,
            theme().muted_foreground,
            t("删除这套配置", "Delete this profile"),
            move || ui.confirm_delete.set(Some(index)),
        )
        .into_element()
    })
}


/// 行里那行说明：摘要后面接本次检测的结论，结论按结果染色。
///
/// 结论按**地址**存（内核的 `Shared::probes`，键是归一化后的地址），所以改过
/// 地址之后旧结论自己就查不到了——不会出现「测过」的标签挂在没测过的新地址上。
///
/// 结论和摘要写在**同一行**而不是各占一行：几套配置摆在一起时，多出来的那行
/// 会让每套都占三行、列表读起来散；拼成一句带色的话，结论照样能一眼扫到。
fn summary_line(live: Signal<Live>, url: String, summary: String) -> AnyElement {
    dynamic(move || {
        let (line, color) = match probe_of(live, &url) {
            Some(ProbeState::Running) => (
                format!("{} · {}", summary, t("正在连接…", "Connecting…")),
                theme().muted_foreground,
            ),
            Some(ProbeState::Done(report)) => (
                format!("{} · {}", summary, report.detail),
                if report.ok {
                    ok_color()
                } else {
                    danger_color()
                },
            ),
            None => (summary.clone(), theme().muted_foreground),
        };
        text(line).text_xs().text_color(color).truncate().into_element()
    })
}

/// 行尾那颗「检测」按钮：图标跟着结论换形状（没测过 / 正在测 / 通 / 不通）。
///
/// 不用转圈动画：一行里转圈会抢走整张列表的注意力，而结论本来就会写在同一行
/// 的说明里，静态图标换形状已经够看清「这一行现在有什么结果」。
fn probe_button(live: Signal<Live>, url: String) -> AnyElement {
    dynamic(move || {
        let state = probe_of(live, &url);
        let running = matches!(state, Some(ProbeState::Running));
        let (markup, accent, label) = match state {
            Some(ProbeState::Running) => (
                icons::RELOAD,
                theme().muted_foreground,
                t("正在检测…", "Checking…"),
            ),
            Some(ProbeState::Done(ref report)) if report.ok => (
                icons::CHECK,
                ok_color(),
                t("已连通，点一下重新检测", "Reachable; click to check again"),
            ),
            Some(ProbeState::Done(_)) => (
                icons::FAILED,
                danger_color(),
                t("连不上，点一下重新检测", "Unreachable; click to check again"),
            ),
            None => (
                icons::SEARCH,
                theme().muted_foreground,
                t("检测这套配置的上游代理", "Check this profile's upstream proxy"),
            ),
        };
        let url = url.clone();
        icon_button_maybe(markup, accent, label, !running, move || {
            state::check_proxy(&url)
        })
        .into_element()
    })
}

/// 某个地址当前的检测状态。
fn probe_of(live: Signal<Live>, url: &str) -> Option<ProbeState> {
    live.with(|snapshot| snapshot.probes.get(&probe::key(url)).cloned())
}

// —— 编辑态 ——

/// 进入编辑：把这一套读成草稿。
fn begin_edit(ui: ProfileUi, index: usize) {
    let config = ui.config();
    let Some(profile) = config.profiles.get(index) else {
        return;
    };
    ui.draft.set(Some(ProfileDraft::from(profile)));
    ui.editing.set(Some(index));
    ui.error.set(None);
}

fn end_edit(ui: ProfileUi) {
    ui.editing.set(None);
    ui.draft.set(None);
    ui.error.set(None);
}

/// 改草稿里的一个字段。
fn edit(ui: ProfileUi, change: impl FnOnce(&mut ProfileDraft)) {
    let Some(mut draft) = ui.draft.get() else {
        return;
    };
    change(&mut draft);
    ui.draft.set(Some(draft));
    // 改了东西就把上一次的错误收起来：那个结论说的是改之前的值。
    ui.error.set(None);
}

fn editor(ui: ProfileUi, _index: usize, live: Signal<Live>) -> View {
    let Some(draft) = ui.draft.get() else {
        return card_shell();
    };
    // DNS 模式决定哪两个字段参与（见下面两行的说明）。
    let virtual_dns = draft.dns == DnsMode::Virtual;

    // 一整屏塞进一张卡的时候，字段只能靠「—— 代理 ——」这类分隔慢慢找；拆成
    // 几张卡之后，「改 DNS」和「改 MTU」在两块地方，标题就是路标。分组也照
    // 参数的实际作用分：名字是可读的标签，代理决定流量去哪，隧道参数决定
    // 网卡怎么起，绕过决定哪些地址不进隧道。
    //
    // 「取消 / 保存」与这说明标题不在这里：它们在滚动区外的 [`editor_bar`]。
    view()
        .flex_col()
        .gap_4()
        .child(
            card_shell()
                .child(card_head(
                    t("这套配置", "This profile"),
                    Some(
                        t(
                            "名字出现在两个地方：配置列表的每一行，以及仪表盘上的配置下拉框。",
                            "Shown in the profile list and in the dashboard picker.",
                        )
                        .to_string(),
                    ),
                    view(),
                ))
                .child(field(
                    t("配置名称", "Profile name"),
                    Some(t("配置列表里显示的名字", "Shown in the profile list").to_string()),
                    text_field(
                        move || ui.draft.get().map(|d| d.name).unwrap_or_default(),
                        t("例如：公司代理", "e.g. office proxy"),
                        true,
                        move |text| edit(ui, |draft| draft.name = text),
                    ),
                )),
        )
        .child(
            card_shell()
                .child(card_head(
                    t("代理连接", "Proxy"),
                    Some(
                        t(
                            "隧道把流量交给这套上游；DNS 决定域名在哪一步被解析。",
                            "The tunnel hands traffic to this upstream; DNS decides where names are resolved.",
                        )
                        .to_string(),
                    ),
                    view(),
                ))
                .child(field(
                    t("上游代理地址", "Upstream proxy"),
                    Some(
                        t(
                            "socks5:// 或 http:// 开头",
                            "Starts with socks5:// or http://",
                        )
                        .to_string(),
                    ),
                    text_field(
                        move || ui.draft.get().map(|d| d.proxy_url).unwrap_or_default(),
                        "socks5://127.0.0.1:7890",
                        true,
                        move |text| edit(ui, |draft| draft.proxy_url = text),
                    ),
                ))
                // 填完地址就地测一次：这里才是「刚输完」的位置，回列表再测要多跳一步。
                // 测的是**草稿里**的地址，改了地址结论自己就消失（结论按地址存）。
                .child(probe_field(ui, live))
                .child(field(
                    t("DNS 模式", "DNS mode"),
                    Some(draft.dns.hint().to_string()),
                    chips(DnsMode::ALL.iter().map(|mode| {
                        let mode = *mode;
                        let chosen = draft.dns == mode;
                        chip(mode.label(), chosen, move || {
                            edit(ui, |draft| draft.dns = mode)
                        })
                    })),
                ))
                // 「远程 DNS」和「虚拟池」各自只服务一半的模式：前者在「虚拟 IP」下
                // 完全不参与（本地应答，查询不出网），后者只有「虚拟 IP」用得到。
                // 两个框以前一直可编辑，填了不生效也没人说——现在跟着模式灰掉，并在
                // 说明里写清为什么不生效。
                .child(field(
                    t("远程 DNS", "Remote DNS"),
                    Some(if virtual_dns {
                        t(
                            "「虚拟 IP」在本地应答，这一项不参与",
                            "Virtual IP answers locally, so this is not used",
                        )
                        .to_string()
                    } else {
                        t(
                            "查询经隧道发往这台服务器",
                            "Queries go to this server through the tunnel",
                        )
                        .to_string()
                    }),
                    text_field(
                        move || ui.draft.get().map(|d| d.dns_addr).unwrap_or_default(),
                        "8.8.8.8",
                        !virtual_dns,
                        move |text| edit(ui, |draft| draft.dns_addr = text),
                    ),
                ))
                .child(field(
                    t("虚拟地址池", "Virtual pool"),
                    Some(if virtual_dns {
                        t(
                            "接管 DNS 时分配给域名的假地址段",
                            "Fake range handed to domains when DNS is intercepted",
                        )
                        .to_string()
                    } else {
                        t(
                            "只有「虚拟 IP」模式会用到",
                            "Only the Virtual IP mode uses this",
                        )
                        .to_string()
                    }),
                    text_field(
                        move || {
                            ui.draft
                                .get()
                                .map(|d| d.virtual_dns_pool)
                                .unwrap_or_default()
                        },
                        "198.18.0.0/15",
                        virtual_dns,
                        move |text| edit(ui, |draft| draft.virtual_dns_pool = text),
                    ),
                )),
        )
        .child(
            card_shell()
                .child(card_head(
                    t("隧道参数", "Tunnel"),
                    Some(
                        t(
                            "改完要重启隧道才生效；留空的项按默认值走。",
                            "A restart applies changes; empty fields fall back to the defaults.",
                        )
                        .to_string(),
                    ),
                    view(),
                ))
                .child(field(
                    t("网卡名称", "Adapter name"),
                    Some(t("留空则每次启动随机生成", "Empty: a random name each start").to_string()),
                    text_field(
                        move || ui.draft.get().map(|d| d.tun_name).unwrap_or_default(),
                        "tun0",
                        true,
                        move |text| edit(ui, |draft| draft.tun_name = text),
                    ),
                ))
                .child(field(
                    t("MTU", "MTU"),
                    Some(t("默认 1500", "Default 1500").to_string()),
                    text_field(
                        move || ui.draft.get().map(|d| d.mtu).unwrap_or_default(),
                        "1500",
                        true,
                        move |text| edit(ui, |draft| draft.mtu = text),
                    ),
                ))
                .child(field(
                    t("TCP 超时", "TCP timeout"),
                    Some(t("秒；默认 600", "Seconds; default 600").to_string()),
                    text_field(
                        move || ui.draft.get().map(|d| d.tcp_timeout).unwrap_or_default(),
                        "600",
                        true,
                        move |text| edit(ui, |draft| draft.tcp_timeout = text),
                    ),
                ))
                .child(field(
                    t("UDP 超时", "UDP timeout"),
                    Some(t("秒；默认 10", "Seconds; default 10").to_string()),
                    text_field(
                        move || ui.draft.get().map(|d| d.udp_timeout).unwrap_or_default(),
                        "10",
                        true,
                        move |text| edit(ui, |draft| draft.udp_timeout = text),
                    ),
                ))
                .child(field(
                    t("最大会话数", "Max sessions"),
                    Some(
                        t(
                            "并发上限；顶到上限只丢新连接，隧道不会退出",
                            "Concurrent limit; new connections are dropped at the limit",
                        )
                        .to_string(),
                    ),
                    text_field(
                        move || {
                            ui.draft
                                .get()
                                .map(|d| d.max_sessions)
                                .unwrap_or_default()
                        },
                        "5000",
                        true,
                        move |text| edit(ui, |draft| draft.max_sessions = text),
                    ),
                ))
                .child(field(
                    t("日志级别", "Log level"),
                    Some(
                        t("子进程输出的详细程度", "How much the child process logs").to_string(),
                    ),
                    chips(Verbosity::ALL.iter().map(|level| {
                        let level = *level;
                        let chosen = draft.verbosity == level;
                        chip(level.label(), chosen, move || {
                            edit(ui, |draft| draft.verbosity = level)
                        })
                    })),
                )),
        )
        .child(
            card_shell()
                .child(card_head(
                    t("绕过地址", "Bypass"),
                    Some(
                        t(
                            "每行一个 IP 或 CIDR；这些地址不进隧道，直接走物理网卡。",
                            "One IP or CIDR per line; these skip the tunnel and use the physical adapter.",
                        )
                        .to_string(),
                    ),
                    view(),
                ))
                // 按钮放内容流里而不是卡片头的动作区：这一页滚到底之后，卡片头
                // 那一行的命中区还停在没滚动时的位置，点了没反应。
                .child(action_row(vec![ghost_button(
                    t("填入局域网默认值", "Fill LAN defaults"),
                    move || {
                        edit(ui, |draft| {
                            draft.bypass = crate::core::config::DEFAULT_BYPASS.to_string()
                        })
                    },
                )]))
                .child(text_area(
                    move || ui.draft.get().map(|d| d.bypass).unwrap_or_default(),
                    t("10.0.0.0/8", "10.0.0.0/8"),
                    132.0,
                    move |text| edit(ui, |draft| draft.bypass = text),
                ))
                // 例句和「网络与绕过」页共用一份：改的是同一个字段，两处不一样
                // 就是两套说法。
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .pt_1()
                        .child(
                            text(t("写法示例", "Examples"))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().secondary_foreground),
                        )
                        .child(
                            text(t(
                                "照抄左边一列即可，右边是它代表什么。",
                                "Copy the left column as-is; the right side explains it.",
                            ))
                            .text_xs()
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(super::network::examples()),
        )
}

/// 「连通性检测」这一行：按钮 + 上一次的结论，结论就在按钮右边。
///
/// 结论写在原地而不是弹窗：用户点完检测，眼睛就在这一行上，结果出现在同一行
/// 才不用再找一遍；颜色区分成功 / 失败。
fn probe_field(ui: ProfileUi, live: Signal<Live>) -> View {
    field(
        t("连通性检测", "Connectivity"),
        Some(
            t(
                "启动前先确认地址真的连得通（TCP + 协议握手）",
                "Checks that the address really answers (TCP + protocol handshake)",
            )
            .to_string(),
        ),
        view()
            .flex_row()
            .items_center()
            .gap_3()
            .child(dynamic(move || {
                let url = ui
                    .draft
                    .get()
                    .map(|draft| draft.proxy_url.trim().to_string())
                    .unwrap_or_default();
                let state = probe_of(live, &url);
                let running = matches!(state, Some(ProbeState::Running));
                // 图标跟着结论走，和列表行尾那颗按钮一个读法：正在测是转圈，
                // 测过就换成放大镜「重新检测」的样子（结论本身在右边那句里）。
                let (markup, label) = if running {
                    (icons::RELOAD, t("检测中…", "Checking…"))
                } else {
                    (icons::SEARCH, t("检测", "Check"))
                };
                ghost_button_maybe_icon(markup, label, !running, move || {
                    if let Some(draft) = ui.draft.get() {
                        state::check_proxy(draft.proxy_url.trim());
                    }
                })
                .into_element()
            }))
            .child(dynamic(move || {
                let url = ui
                    .draft
                    .get()
                    .map(|draft| draft.proxy_url.trim().to_string())
                    .unwrap_or_default();
                match probe_of(live, &url) {
                    Some(ProbeState::Done(report)) => text(report.detail.clone())
                        .text_sm()
                        .text_color(if report.ok {
                            ok_color()
                        } else {
                            danger_color()
                        })
                        .truncate()
                        .into_element(),
                    Some(ProbeState::Running) => text(t("正在连接…", "Connecting…"))
                        .text_sm()
                        .text_color(move || theme().muted_foreground)
                        .into_element(),
                    None => view().into_element(),
                }
            })),
    )
}

/// 保存：解析 → 校验 → 落盘 → 回列表。
///
/// 校验失败就留在编辑态，结论显示在卡片顶部（用户改完再点一次）。
fn save(ui: ProfileUi, index: usize) {
    let config = ui.config();
    let Some(base) = config.profiles.get(index) else {
        end_edit(ui);
        return;
    };
    let Some(draft) = ui.draft.get() else {
        end_edit(ui);
        return;
    };
    let profile = match draft.to_profile(base) {
        Ok(profile) => profile,
        Err(error) => {
            ui.error.set(Some(error));
            return;
        }
    };
    if state::save_profile(index, profile) {
        ui.bump();
        end_edit(ui);
    } else {
        ui.error
            .set(Some(t("保存失败，看看日志里的原因", "Save failed; see the log").to_string()));
    }
}
