//! 各页共用的小件：卡片外壳、标题行、字段行、输入框、按钮、分段控件、开关。
//!
//! 这一层只按 nsh 的**默认**样子画，不做自己的设计：
//!
//! * 颜色一律取 `theme()` 的语义 token（shadcn/ui 那套），不写死色值；
//! * 圆角取主题的 `--radius`（默认 `0.625rem`），派生 shadcn 的 `rounded-md`
//!   （半径 − 2）、`rounded-lg`（半径本身）、`rounded-xl`（半径 + 4）；
//! * 控件高度用 shadcn 的 `h-9`（36dp）/ `h-8`（32dp），正文 14dp、说明 12dp。
//!
//! 点击行为交给 nsh 的 `Button` / `Toggle` / `ToggleGroup`：按下、禁用、键盘
//! 激活、无障碍状态都是组件的责任，这里只给外观。自己拿 `view()` 拼一个
//! 「长得像按钮的方块」是之前那版的做法，键盘和禁用状态都得重写一遍，而且
//! 尺寸与圆角各页各不相同。

use nsh_base::{button, input, theme, toggle as nsh_toggle, toggle_group};
use nsh_core::prelude::*;

use super::icons::icon;

/// 标准控件高度：shadcn 的 `h-9`。
const CONTROL_H: f32 = 36.0;
/// 小一号控件（卡片头、日志工具条里的按钮）：shadcn 的 `h-8`。
const CONTROL_SM: f32 = 32.0;

/// shadcn 的 `rounded-md`：`calc(var(--radius) - 2px)`。
fn rounded_md() -> Length {
    Length::from(px((theme().radius.0 - 2.0).max(2.0)))
}

/// shadcn 的 `rounded-lg`：`var(--radius)`。
fn rounded_lg() -> Length {
    Length::from(px(theme().radius.0.max(2.0)))
}

/// shadcn 的 `rounded-xl`：`calc(var(--radius) + 4px)`，卡片用这一档。
fn rounded_xl() -> Length {
    Length::from(px(theme().radius.0.max(2.0) + 4.0))
}

/// 控件与导航项的圆角（shadcn 的 `rounded-md`），给界面里自绘的那几处用。
pub fn rounded_control() -> Length {
    rounded_md()
}

/// 卡片的圆角（shadcn 的 `rounded-xl`）。
pub fn rounded_card() -> Length {
    rounded_xl()
}

/// 「正常」的颜色：`success` token，没有就退到 `chart-3`。
pub fn ok_color() -> AdaptiveColor {
    theme().color("success").unwrap_or(theme().chart_3)
}

/// 「需注意」的颜色：`warning` token，没有就退到 `chart-4`。
pub fn warn_color() -> AdaptiveColor {
    theme().color("warning").unwrap_or(theme().chart_4)
}

/// 「点一下就好」的提示色：`info` token，没有就退到 `chart-2`。
pub fn info_color() -> AdaptiveColor {
    theme().color("info").unwrap_or(theme().chart_2)
}

/// 「危险 / 停止」的颜色：`destructive` token，没有就退到 `chart-4`。
pub fn danger_color() -> AdaptiveColor {
    theme().color("destructive").unwrap_or(theme().chart_4)
}

/// 「直连」的颜色：主题里的 `direct` token，没有就退到 `chart-1`。
pub fn direct_color() -> AdaptiveColor {
    theme().color("direct").unwrap_or(theme().chart_1)
}

/// 「代理」的颜色：主题里的 `proxy` token，没有就退到 `chart-2`。
pub fn proxy_color() -> AdaptiveColor {
    theme().color("proxy").unwrap_or(theme().chart_2)
}

/// 一张卡片的外壳：`rounded-xl border bg-card`，内边距 24dp。
pub fn card_shell() -> View {
    view()
        .flex_col()
        .gap_4()
        .p_6()
        .rounded(move || rounded_xl())
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
}

/// 卡片标题行：标题 + 一句说明 + 右侧动作区。
///
/// 标题收 `String`：有几处标题带计数（「配置 · 3 套」），数字变了标题就得跟着变，
/// 而 `&'static str` 只能是字面量。
pub fn card_head(title: impl Into<SharedString>, hint: Option<String>, actions: impl IntoElement) -> View {
    // 标题有几种来源（字面量、`tr_format!` 拼出来的 `String`），统一成一份
    // 可重复读的字符串再交给 `text`。
    let title: String = title.into().to_string();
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
                    text(move || title.clone())
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().card_foreground),
                )
                .child(
                    text(hint.unwrap_or_default())
                        .text_sm()
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(actions)
}

/// 字段行：左边标签，右边控件 + 一句说明。
///
/// 说明放在**控件下面**而不是标签下面：标签列只有 140dp，一句中文说明会被折
/// 成三行，把整行的行高撑开、右边的输入框跟着上下不齐。放在控件下面能占满
/// 剩余宽度，一行说完。
pub fn field(label: &'static str, hint: Option<String>, control: impl IntoElement) -> View {
    field_with(label, hint, control, true)
}

/// 和 [`field`] 一样，但说明**不截断**：允许多行。
///
/// 给那些「一句说完会丢信息」的说明用（比如内置清单每一组到底包含什么）。
/// 截断的单行说明适合短提示，长文案被切一半比换行更难看懂。
pub fn field_wrapped(label: &'static str, hint: Option<String>, control: impl IntoElement) -> View {
    field_with(label, hint, control, false)
}

/// 把矮控件（开关这类 20dp 的东西）在控件盒里垂直居中。
///
/// [`field`] 的标签列是按控件高度居中的，控件列却是贴顶排的：一个 20dp 的
/// 开关放进 36dp 的行里，中心比标签高 8dp。同一屏里输入框行已经对齐，开关
/// 行差这一截看着就是「歪的」。外壳高度取 `CONTROL_H`，下面那句说明也跟着
/// 落到与其他行相同的位置。
pub fn centered(control: impl IntoElement) -> View {
    view().h(px(CONTROL_H)).justify_center().child(control)
}

fn field_with(
    label: &'static str,
    hint: Option<String>,
    control: impl IntoElement,
    truncate_hint: bool,
) -> View {
    let hint_value = hint.unwrap_or_default();
    let mut hint_text = text(hint_value)
        .text_xs()
        .text_color(move || theme().muted_foreground);
    if truncate_hint {
        hint_text = hint_text.truncate();
    }
    view()
        .flex_row()
        .items_start()
        .gap_4()
        .child(
            // 标签列与控件同高再垂直居中：写死 `pt_2` 是拿 8dp 去凑 36dp 控件
            // 里的文本基线，字体一换就偏；盒子和控件等高之后两边都按同一个
            // 中心对齐。控件比 36dp 高时（多行输入）标签仍贴顶，正好对上首行。
            view()
                .w(px(140.0))
                .h(px(CONTROL_H))
                .justify_center()
                .child(
                    text(label)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                ),
        )
        .child(
            view()
                .flex_1()
                .flex_col()
                .gap_1()
                .child(control)
                .child(hint_text),
        )
}

/// 单行文本输入：shadcn 的 `Input`（`h-9`、`rounded-md`、`border-input`）。
///
/// nsh 的 `input` 是无样式的宿主元素，描边和底色由外面这层 `view` 给；输入框
/// 自己只负责文本、光标和选区。
///
/// `enabled = false` 时用 `readonly` 而不是只画成灰的：灰着还能改的框，用户
/// 改完发现不生效会更糊涂。
pub fn text_field(
    value: impl Fn() -> String + 'static,
    placeholder: &'static str,
    enabled: bool,
    on_change: impl Fn(String) + 'static,
) -> View {
    // 高度给到控件高减掉外壳的顶部留白（见 `field_box`）：
    // nsh 把单行文本在**它的内容框**里居中（`inset = (高 − 行高) / 2`），
    // 固定 20dp 时行高几乎占满 20dp，居中量被吃成 0，文字直接贴在输入框
    // 上沿——这是占位提示看起来「没居中」的来源。
    let mut area = input()
        .w_full()
        .h(px(CONTROL_H - 4.0))
        .text_sm()
        .text_color(move || {
            if enabled {
                theme().foreground
            } else {
                theme().muted_foreground
            }
        })
        .placeholder(placeholder)
        .readonly(!enabled)
        .value(value);
    if enabled {
        area = area.on_change(move |text: &str| on_change(text.to_string()));
    }
    field_box(enabled).child(area)
}

/// 多行文本输入（绕过地址那种一行一条的列表）。
pub fn text_area(
    value: impl Fn() -> String + 'static,
    placeholder: &'static str,
    height: f32,
    on_change: impl Fn(String) + 'static,
) -> View {
    view()
        .h(px(height))
        .w_full()
        .p_3()
        .rounded(move || rounded_md())
        .bg(AdaptiveColor::TRANSPARENT)
        .border_1()
        .border_color(move || theme().input)
        .focus_within(|this| this.border_color(theme().ring))
        .child(
            input()
                .w_full()
                .h(px(height - 24.0))
                .text_sm()
                .text_color(move || theme().foreground)
                .placeholder(placeholder)
                .multiline(true)
                .value(value)
                .on_change(move |text: &str| on_change(text.to_string())),
        )
}

/// 输入框外面那层：底色透明（shadcn 的 `bg-transparent`），描边用 `input`。
///
/// 输入框自己拿不到焦点就变色的能力（它是宿主元素），所以焦点反馈挂在这层
/// 外壳上：里面的 `input` 一拿到键盘焦点，外框就换成 `ring`。
fn field_box(enabled: bool) -> View {
    view()
        .h(px(CONTROL_H))
        .w_full()
        .px_3()
        .rounded(move || rounded_md())
        .bg(move || {
            if enabled {
                AdaptiveColor::TRANSPARENT
            } else {
                theme().muted
            }
        })
        .border_1()
        .border_color(move || theme().input)
        .focus_within(|this| this.border_color(theme().ring))
        // nsh 的默认方向是 column（React Native 口径，不是 CSS 的 row）：
        // `items_center` 在 column 里管的是**水平**居中，主轴（垂直）得另给。
        // 垂直这一档不用 `justify_center`：拿它居中之后文字仍然比框中心高
        // 7dp（实测 620..655 的框里，文字落在 625..635），所以改成「顶部留
        // 2dp + 输入框占满剩下的高度」，实测文字中心落在框中心 ±1dp。
        .pt(px(2.0))
        .items_center()
}

/// 分段控件里的一格：用 nsh 的 `Toggle` 承载状态与键盘操作。
///
/// 外观是 shadcn 的 `Tabs` 触发项：未选透明、悬停 `accent`，选中是
/// `bg-background`（在 `muted` 的底上相当于浮起来一块）。
pub fn chip(label: &'static str, chosen: bool, on_press: impl Fn() + 'static) -> View {
    chip_body(None, label, chosen, on_press)
}

/// [`chip`] 的带图标版（明暗三态、日志过滤档这类「图标 + 文字」的分段项）。
pub fn chip_icon(
    markup: &'static str,
    label: &'static str,
    chosen: bool,
    on_press: impl Fn() + 'static,
) -> View {
    chip_body(Some(markup), label, chosen, on_press)
}

/// [`chip`] 与 [`chip_icon`] 的同一个身体。
fn chip_body(
    markup: Option<&'static str>,
    label: &'static str,
    chosen: bool,
    on_press: impl Fn() + 'static,
) -> View {
    view().child(
        nsh_toggle()
            .pressed(chosen)
            .on_change(move |_: &bool| on_press())
            .h(px(CONTROL_H - 8.0))
            .px_3()
            .rounded(move || rounded_md())
            .flex_row()
            .items_center()
            .justify_center()
            .gap_2()
            .cursor_pointer()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .bg(move || {
                if chosen {
                    theme().background
                } else {
                    AdaptiveColor::TRANSPARENT
                }
            })
            .when(!chosen, |this| this.hover(|this| this.bg(theme().accent)))
            .children(markup.map(|markup| {
                icon(markup, 15.0, move || {
                    if chosen {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                })
            }))
            .child(
                text(label)
                    .text_sm()
                    .font_weight(if chosen {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(move || {
                        if chosen {
                            theme().foreground
                        } else {
                            theme().muted_foreground
                        }
                    }),
            ),
    )
}

/// 分段控件的容器：一排 `Toggle` 装在 shadcn 的 `TabsList` 里（`bg-muted`）。
pub fn chips(children: impl IntoIterator<Item = View>) -> View {
    view().child(
        toggle_group()
            .h(px(CONTROL_H))
            .flex_row()
            .items_center()
            .gap_1()
            .p_1()
            .rounded(move || rounded_lg())
            // 只包住里面的 chip：撑满整行会在右边留一条空灰条。
            .self_start()
            .bg(move || theme().muted)
            .children(children),
    )
}

/// 次要按钮：shadcn 的 `outline` 变体（描边 + 透明底）。
pub fn ghost_button(label: &'static str, on_press: impl Fn() + 'static) -> View {
    ghost_body(None, label, on_press)
}

/// 次要按钮，左边带一个图标。
pub fn ghost_button_icon(
    markup: &'static str,
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> View {
    ghost_body(Some(markup), label, on_press)
}

/// [`ghost_button`] 与 [`ghost_button_icon`] 的同一个身体。
fn ghost_body(
    markup: Option<&'static str>,
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> View {
    view().child(
        button()
            .on_press(on_press)
            .h(px(CONTROL_SM))
            .px_3()
            .rounded(move || rounded_md())
            .flex_row()
            .items_center()
            .justify_center()
            .gap_2()
            .cursor_pointer()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .border_1()
            .border_color(move || theme().input)
            .bg(AdaptiveColor::TRANSPARENT)
            .hover(|this| this.bg(theme().accent))
            .children(markup.map(|markup| icon(markup, 16.0, move || theme().foreground)))
            .child(
                text(label)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().foreground),
            ),
    )
}

/// 次要按钮，点击交给调用方处理（这里要的是「点一下让某个元素滚到底」）。
pub fn ghost_button_with(
    label: &'static str,
    target: ElementRef,
    on_press: impl Fn(ElementRef) + 'static,
) -> View {
    ghost_with_body(None, label, target, on_press)
}

/// [`ghost_button_with`] 的带图标版。
pub fn ghost_button_with_icon(
    markup: &'static str,
    label: &'static str,
    target: ElementRef,
    on_press: impl Fn(ElementRef) + 'static,
) -> View {
    ghost_with_body(Some(markup), label, target, on_press)
}

/// [`ghost_button_with`] 与 [`ghost_button_with_icon`] 的同一个身体。
fn ghost_with_body(
    markup: Option<&'static str>,
    label: &'static str,
    target: ElementRef,
    on_press: impl Fn(ElementRef) + 'static,
) -> View {
    view().child(
        button()
            .on_press(move || on_press(target))
            .h(px(CONTROL_SM))
            .px_3()
            .rounded(move || rounded_md())
            .flex_row()
            .items_center()
            .justify_center()
            .gap_2()
            .cursor_pointer()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .border_1()
            .border_color(move || theme().input)
            .bg(AdaptiveColor::TRANSPARENT)
            .hover(|this| this.bg(theme().accent))
            .children(markup.map(|markup| icon(markup, 16.0, move || theme().foreground)))
            .child(
                text(label)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().foreground),
            ),
    )
}

/// 次要按钮，标签是现算的（「已复制 N 行」这种）。
pub fn ghost_button_label(
    label: impl Fn() -> String + 'static,
    on_press: impl Fn() + 'static,
) -> View {
    ghost_label_body(None, label, on_press)
}

/// [`ghost_button_label`] 的带图标版。
pub fn ghost_button_label_icon(
    markup: &'static str,
    label: impl Fn() -> String + 'static,
    on_press: impl Fn() + 'static,
) -> View {
    ghost_label_body(Some(markup), label, on_press)
}

/// [`ghost_button_label`] 与 [`ghost_button_label_icon`] 的同一个身体。
fn ghost_label_body(
    markup: Option<&'static str>,
    label: impl Fn() -> String + 'static,
    on_press: impl Fn() + 'static,
) -> View {
    view().child(
        button()
            .on_press(on_press)
            .h(px(CONTROL_SM))
            .px_3()
            .rounded(move || rounded_md())
            .flex_row()
            .items_center()
            .justify_center()
            .gap_2()
            .cursor_pointer()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .border_1()
            .border_color(move || theme().input)
            .bg(AdaptiveColor::TRANSPARENT)
            .hover(|this| this.bg(theme().accent))
            .children(markup.map(|markup| icon(markup, 16.0, move || theme().foreground)))
            .child(
                text(label)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().foreground),
            ),
    )
}

/// 危险动作的次要按钮：`destructive` 的字与描边，同一个尺寸，跟
/// [`ghost_button`] 摆在一起不会跳行。用在「确认删除」这一步上——先变红再变
/// 字，第二次点才真的删。
pub fn danger_button(label: &'static str, on_press: impl Fn() + 'static) -> View {
    danger_body(None, label, on_press)
}

/// [`danger_button`] 的带图标版。
pub fn danger_button_icon(
    markup: &'static str,
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> View {
    danger_body(Some(markup), label, on_press)
}

/// [`danger_button`] 与 [`danger_button_icon`] 的同一个身体。
fn danger_body(
    markup: Option<&'static str>,
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> View {
    view().child(
        button()
            .on_press(on_press)
            .h(px(CONTROL_SM))
            .px_3()
            .rounded(move || rounded_md())
            .flex_row()
            .items_center()
            .justify_center()
            .gap_2()
            .cursor_pointer()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .border_1()
            .border_color(move || danger_color())
            .bg(AdaptiveColor::TRANSPARENT)
            .hover(|this| this.bg(theme().accent))
            .children(markup.map(|markup| icon(markup, 16.0, move || danger_color())))
            .child(
                text(label)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || danger_color()),
            ),
    )
}

/// 次要按钮的可禁用版本：禁用交给 `Button` 的 `disabled`，按下不成立、
/// 无障碍状态也说成禁用，外观退到 50% 不透明。
///
/// 「灰着但还能点」是最容易让人点半天没反应的做法，所以 `disabled` 一定要
/// 真的传给组件，而不是只把颜色调淡。
pub fn ghost_button_maybe(
    label: &'static str,
    enabled: bool,
    on_press: impl Fn() + 'static,
) -> View {
    ghost_maybe_body(None, label, enabled, on_press)
}

/// [`ghost_button_maybe`] 的带图标版。
pub fn ghost_button_maybe_icon(
    markup: &'static str,
    label: &'static str,
    enabled: bool,
    on_press: impl Fn() + 'static,
) -> View {
    ghost_maybe_body(Some(markup), label, enabled, on_press)
}

/// [`ghost_button_maybe`] 与 [`ghost_button_maybe_icon`] 的同一个身体。
fn ghost_maybe_body(
    markup: Option<&'static str>,
    label: &'static str,
    enabled: bool,
    on_press: impl Fn() + 'static,
) -> View {
    view().child(
        button()
            .on_press(on_press)
            .disabled(!enabled)
            .disabled_style(|this| this.opacity(0.5))
            .h(px(CONTROL_SM))
            .px_3()
            .rounded(move || rounded_md())
            .flex_row()
            .items_center()
            .justify_center()
            .gap_2()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .border_1()
            .border_color(move || theme().input)
            .bg(AdaptiveColor::TRANSPARENT)
            .when(enabled, |this| {
                this.cursor_pointer().hover(|this| this.bg(theme().accent))
            })
            .children(markup.map(|markup| icon(markup, 16.0, move || theme().foreground)))
            .child(
                text(label)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().foreground),
            ),
    )
}

/// 主按钮：shadcn 的 `default` 变体（`bg-primary`，`h-9`）。
pub fn primary_button(label: &'static str, on_press: impl Fn() + 'static) -> View {
    primary_body(None, label, on_press)
}

/// [`primary_button`] 的带图标版。
pub fn primary_button_icon(
    markup: &'static str,
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> View {
    primary_body(Some(markup), label, on_press)
}

/// [`primary_button`] 与 [`primary_button_icon`] 的同一个身体。
fn primary_body(
    markup: Option<&'static str>,
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> View {
    view().child(
        button()
            .on_press(on_press)
            .h(px(CONTROL_H))
            .px_4()
            .rounded(move || rounded_md())
            .flex_row()
            .items_center()
            .justify_center()
            .gap_2()
            .cursor_pointer()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .bg(move || theme().primary)
            .hover(|this| this.opacity(0.9))
            .children(markup.map(|markup| icon(markup, 16.0, move || theme().primary_foreground)))
            .child(
                text(label)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().primary_foreground),
            ),
    )
}

/// 主按钮的可禁用版本：禁用时同 [`ghost_button_maybe`]，
/// 「灰着但还能点」是最容易让人点半天没反应的做法。
pub fn primary_button_maybe(
    label: &'static str,
    enabled: bool,
    on_press: impl Fn() + 'static,
) -> View {
    primary_maybe_body(None, label, enabled, on_press)
}

/// [`primary_button_maybe`] 的带图标版。
pub fn primary_button_maybe_icon(
    markup: &'static str,
    label: &'static str,
    enabled: bool,
    on_press: impl Fn() + 'static,
) -> View {
    primary_maybe_body(Some(markup), label, enabled, on_press)
}

/// [`primary_button_maybe`] 与 [`primary_button_maybe_icon`] 的同一个身体。
fn primary_maybe_body(
    markup: Option<&'static str>,
    label: &'static str,
    enabled: bool,
    on_press: impl Fn() + 'static,
) -> View {
    view().child(
        button()
            .on_press(on_press)
            .disabled(!enabled)
            .disabled_style(|this| this.opacity(0.5))
            .h(px(CONTROL_H))
            .px_4()
            .rounded(move || rounded_md())
            .flex_row()
            .items_center()
            .justify_center()
            .gap_2()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .bg(move || theme().primary)
            .when(enabled, |this| this.cursor_pointer())
            .children(markup.map(|markup| icon(markup, 16.0, move || theme().primary_foreground)))
            .child(
                text(label)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().primary_foreground),
            ),
    )
}

/// 启停这类「一个大动作」的按钮：未运行时主色，运行中用 `destructive`，忙时
/// 禁用（`Button` 的 `disabled` 让点击在组件层面就不成立）。
pub fn state_button(
    label: &'static str,
    danger: bool,
    busy: bool,
    on_press: impl Fn() + 'static,
) -> View {
    state_body(None, label, danger, busy, on_press)
}

/// [`state_button`] 的带图标版：图标随按钮的前景色走（主色底上是
/// `primary-foreground`）。
pub fn state_button_icon(
    markup: &'static str,
    label: &'static str,
    danger: bool,
    busy: bool,
    on_press: impl Fn() + 'static,
) -> View {
    state_body(Some(markup), label, danger, busy, on_press)
}

/// [`state_button`] 与 [`state_button_icon`] 的同一个身体。
fn state_body(
    markup: Option<&'static str>,
    label: &'static str,
    danger: bool,
    busy: bool,
    on_press: impl Fn() + 'static,
) -> View {
    view().child(
        button()
            .on_press(on_press)
            .disabled(busy)
            .disabled_style(|this| this.opacity(0.5))
            .h(px(CONTROL_H))
            .px_6()
            .rounded(move || rounded_md())
            .flex_row()
            .items_center()
            .justify_center()
            .gap_2()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .bg(move || {
                if danger {
                    danger_color()
                } else {
                    theme().primary
                }
            })
            .when(!busy, |this| {
                this.cursor_pointer().hover(|this| this.opacity(0.9))
            })
            .children(markup.map(|markup| icon(markup, 16.0, move || theme().primary_foreground)))
            .child(
                text(label)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().primary_foreground),
            ),
    )
}

/// 悬停提示的气泡：一个带边框、圆角、popover 底的小字面板。
///
/// 气泡本身是 hint overlay，自己不画底——不给边框和底色，文字会直接浮在
/// 页面内容上。配色取 nsh 的 `popover` / `popover-foreground`，和下拉框、
/// 菜单是同一档面。
pub fn hint(label: impl Into<SharedString>) -> AnyElement {
    let label = label.into();
    view()
        .px_2()
        .py_1()
        .rounded(rounded_md())
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().border)
        .child(
            text(label)
                .text_xs()
                .text_color(move || theme().popover_foreground),
        )
        .into_element()
}

/// 只放一个图标的方形按钮：卡片头、「关闭」这类小动作。
///
/// 图标颜色由调用方给（`accent`），悬停底跟次要按钮一致。图标按钮没有可读
/// 的名字，`label` 既给读屏软件，也当悬停提示——收起后的侧栏只剩图标，名字
/// 全靠它交代。
pub fn icon_button(
    markup: &'static str,
    accent: impl IntoReactive<AdaptiveColor>,
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> View {
    view().tooltip(hint(label)).child(
        button()
            .on_press(on_press)
            .w(px(CONTROL_SM))
            .h(px(CONTROL_SM))
            .rounded(move || rounded_md())
            .items_center()
            .justify_center()
            .cursor_pointer()
            .transition_colors()
            .duration(120.0)
            .ease_out()
            .hover(|this| this.bg(theme().accent))
            // 图标按钮没有文字，读屏软件念的就是这句标签。
            .accessibility_label(label)
            .child(icon(markup, 16.0, accent)),
    )
}

/// 只放一个图标的方形按钮，可禁用（侧边栏那颗常驻的启停按钮：忙的时候点不动）。
///
/// 禁用时提示照旧挂着：点不动的时候，用户更想知道这颗按钮是干什么的。
pub fn icon_button_maybe(
    markup: &'static str,
    accent: impl IntoReactive<AdaptiveColor>,
    label: &'static str,
    enabled: bool,
    on_press: impl Fn() + 'static,
) -> View {
    view().tooltip(hint(label)).child(
        button()
            .on_press(on_press)
            .disabled(!enabled)
            .disabled_style(|this| this.opacity(0.5))
            .w(px(CONTROL_SM))
            .h(px(CONTROL_SM))
            .rounded(move || rounded_md())
            .items_center()
            .justify_center()
            .accessibility_label(label)
            .when(enabled, |this| {
                this.cursor_pointer()
                    .transition_colors()
                    .duration(120.0)
                    .ease_out()
                    .hover(|this| this.bg(theme().accent))
            })
            .child(icon(markup, 16.0, accent)),
    )
}

/// 开关：shadcn 的 `Switch`（36×20 的胶囊，16dp 的圆点）。
///
/// 用 `Button` 承载点击与禁用；圆点在左（关）或右（开）。没有用「开 / 关」
/// 两个字的按钮：这一页有几处开关是**组**级别的（三组内置清单），一排「开」
/// 字读下来分不清哪个是哪个，圆点的位置一眼就能扫。
pub fn toggle(on: bool, on_press: impl Fn() + 'static) -> View {
    view().child(
        button()
            .on_press(on_press)
            .w(px(36.0))
            .h(px(20.0))
            .p(px(2.0))
            .flex_row()
            .items_center()
            .rounded_full()
            .cursor_pointer()
            .transition_colors()
            .duration(160.0)
            .ease_out()
            .bg(move || {
                if on {
                    theme().primary
                } else {
                    // 关态用 `input`：`muted` 在卡片底上几乎同色，胶囊会整个
                    // 消失，只剩一个飘着的灰点。
                    theme().input
                }
            })
            .justify_start()
            .when(on, |this| this.justify_end())
            .child(
                view()
                    .w(px(16.0))
                    .h(px(16.0))
                    .rounded_full()
                    .bg(move || theme().background),
            ),
    )
}

/// 一行右对齐的操作按钮（保存这类动作用）。
///
/// **别把按钮放进 `card_head` 的 actions**：页面滚动之后，卡片头那一行的命中
/// 区还停在没滚动时的位置，点了没反应（内容流里的控件不受影响）。按钮放在
/// 输入框下面既能点得动，也更符合「改完再保存」的顺序。
pub fn action_row(buttons: Vec<View>) -> View {
    view()
        .flex_row()
        .items_center()
        .justify_end()
        .gap_2()
        .children(buttons)
}

/// 一句提示条（错误红、成功绿、普通灰）。
pub fn note(text_value: String, tone: AdaptiveColor) -> View {
    view().child(text(text_value).text_sm().text_color(move || tone))
}

/// 一次保存的结论：绿色是「存下了」，红色是「没存」。
#[derive(Clone, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub bad: bool,
}

impl Note {
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            bad: false,
        }
    }

    pub fn bad(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            bad: true,
        }
    }
}

/// 把一次保存的结论画成一行（没有结论时什么都不画）。
pub fn note_result(value: Option<Note>) -> View {
    match value {
        Some(result) => note(
            result.text,
            if result.bad {
                danger_color()
            } else {
                ok_color()
            },
        ),
        None => view(),
    }
}
