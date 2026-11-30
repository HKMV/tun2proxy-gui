//! 用户配置：多套「代理配置」的持久化、校验，以及转换成 tun2proxy 命令行参数。
//!
//! 分两层：
//!
//! * [`Config`] —— 应用级设置：一堆 [`Profile`]、当前选中的是第几套、以及
//!   「自动检查更新」这类与具体代理无关的选项。
//! * [`Profile`] —— 一套代理配置：上游代理地址、DNS 策略、MTU、绕过规则……
//!   用户可以保存多套（家里 / 公司 / 临时节点）随时切换。
//!
//! 点「启动」时由 [`Profile::cli_args`] 把选中的那套翻译成 tun2proxy 的
//! 命令行参数，因此参数映射只在一处维护。

use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::i18n::LangSetting;
use tproxy_config::IpCidr;

use super::i18n::t;
use super::split::settings::SplitSettings;
use crate::core::paths;
use crate::tr_format;

/// DNS 查询处理策略，对应 CLI 的 `--dns <strategy>`。
///
/// 默认是 [`DnsMode::Virtual`]：`direct` 要求上游代理能把 UDP 转发出去，
/// 而 SOCKS5 代理未必支持 UDP ASSOCIATE、HTTP 代理根本不支持 UDP。一旦
/// 转不出去，每条查询都要等满 `udp_timeout` 才超时，系统随即换服务器重试，
/// 几秒钟就能攒出上百条会话——日志里全是 `-> x.x.x.x:53 with "timed out"`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DnsMode {
    /// 交给隧道转发给 `--dns-addr` 指定的解析器（依赖代理的 UDP 能力）。
    Direct,
    /// Fake-IP：本地直接应答，把域名映射进虚拟地址池。
    Virtual,
    /// DNS 查询改走 TCP，绕过只拦截 UDP 53 的网络。
    OverTcp,
}

impl DnsMode {
    pub const ALL: [DnsMode; 3] = [DnsMode::Direct, DnsMode::Virtual, DnsMode::OverTcp];

    pub fn label(self) -> &'static str {
        match self {
            DnsMode::Direct => t("直连", "Direct"),
            DnsMode::Virtual => t("虚拟 IP", "Virtual IP"),
            DnsMode::OverTcp => t("走 TCP", "Over TCP"),
        }
    }

    pub fn flag(self) -> &'static str {
        match self {
            DnsMode::Direct => "direct",
            DnsMode::Virtual => "virtual",
            DnsMode::OverTcp => "over-tcp",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            DnsMode::Direct => t(
                "查询经隧道转发给上面的 DNS 服务器（需要代理支持 UDP）。",
                "Queries go through the tunnel to the DNS server above (the proxy must carry UDP).",
            ),
            DnsMode::Virtual => t(
                "本地立即应答，域名映射进虚拟池后再交给代理（推荐）。",
                "Answered locally; domains map into the virtual pool before reaching the proxy (recommended).",
            ),
            DnsMode::OverTcp => t(
                "改用 TCP 转发，可绕过只拦 UDP 53 的网络。",
                "Forwards over TCP, which bypasses networks that block UDP 53.",
            ),
        }
    }
}

/// 日志级别，对应 CLI 的 `--verbosity <level>`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verbosity {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl Verbosity {
    pub const ALL: [Verbosity; 5] = [
        Verbosity::Error,
        Verbosity::Warn,
        Verbosity::Info,
        Verbosity::Debug,
        Verbosity::Trace,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Verbosity::Error => t("错误", "Error"),
            Verbosity::Warn => t("警告", "Warning"),
            Verbosity::Info => t("信息", "Info"),
            Verbosity::Debug => t("调试", "Debug"),
            Verbosity::Trace => t("详细", "Trace"),
        }
    }

    pub fn flag(self) -> &'static str {
        match self {
            Verbosity::Error => "error",
            Verbosity::Warn => "warn",
            Verbosity::Info => "info",
            Verbosity::Debug => "debug",
            Verbosity::Trace => "trace",
        }
    }
}

/// 默认绕过的地址段：局域网与各类保留地址。
///
/// 这些地址本来就不该进代理：TUN 接管全局流量后，如果不绕过它们，
/// 打印机会连不上、NAS 找不到、投屏卡住，而且内网流量绕一圈上游代理再回来，
/// 既慢又可能被上游直接丢弃。
///
/// 每行一个 CIDR（`--bypass` 逐行透传）。不要在这里写注释：校验会把它当成
/// 非法地址拒绝。
pub const DEFAULT_BYPASS: &str = "10.0.0.0/8
172.16.0.0/12
192.168.0.0/16
127.0.0.0/8
169.254.0.0/16
100.64.0.0/10
224.0.0.0/4";

/// 默认的并发会话上限。
///
/// tun2proxy 自己的默认值是 200，那是给「单程序走代理」的量级。本应用接管
/// 整机流量，200 条并发连接在浏览器 + 系统服务 + DNS 查询面前撑不了几秒，
/// 顶到上限之后新连接会被丢掉（本程序不传 `--exit-on-fatal-error`，隧道本身
/// 不会下线——用户看到的是「某些网站打不开」，所以界面还会另挂一条提示条，
/// 见 [`crate::core::engine::Shared::sessions_full`]）。
///
/// 5000 的依据：`--max-sessions` 在 tun2proxy 里只是一个并发计数（每条会话
/// 一个 task，结束时减回去），不做预分配，真正的开销只有活跃会话自己那几十 KB
/// 缓冲；而整机流量的峰值并不温和——开发机（docker/WSL/npm）、下载器、多标签
/// 浏览器的并发能轻松破两千，2000 这点余量不够。5000 既不放弃「给整机流量兜个
/// 上限」的意义，也不会在正常使用中被顶到。
pub const DEFAULT_MAX_SESSIONS: usize = 5000;

/// 隧道网卡名的前缀。配置里留空时，每次启动随机生成一个（见
/// [`random_tun_name`]）。
///
/// 为什么随机：名字得是我们自己定死的那个，仪表盘的流量折线图才能按名字找到
/// 隧道网卡读收发计数；但定成一个固定常量又会和用户机器上自己跑的 tun2proxy、
/// 或别的 VPN 撞名。随机生成两头都占：名字确定，又不会撞。带前缀是为了在
/// 「网络连接」里一眼看出这张网卡是本程序建的（进程被强杀时它会残留下来）。
pub const TUN_NAME_PREFIX: &str = "t2p";

/// 前缀与随机部分之间的分隔符。
///
/// 有下划线之后 `t2p_3f9c1a04` 是「程序前缀 + 随机串」两段，在「网络连接」里
/// 一眼就能看出来，也不会和用户自己起的名字混在一起。
pub const TUN_NAME_SEPARATOR: &str = "_";

/// 生成一个本次启动专用的隧道网卡名，例如 `t2p_3f9c1a04`。
///
/// 不引入 `rand`：`RandomState` 每个实例的种子都由标准库从系统随机取，再掺上
/// 时间与进程号，连续两次调用不会重复。长度固定 12 个字符，也在 Linux 的
/// `IFNAMSIZ`（15）之内。
pub fn random_tun_name() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::time::{SystemTime, UNIX_EPOCH};

    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    hasher.write_u128(nanos);
    hasher.write_u32(std::process::id());
    format!(
        "{TUN_NAME_PREFIX}{TUN_NAME_SEPARATOR}{:08x}",
        hasher.finish() as u32
    )
}

/// 网卡名的长度上限。
///
/// Windows 的 Wintun 适配器名可以长一些（128 是它的实际上限），Linux 的接口名
/// 受 `IFNAMSIZ` 限制只有 15 个字符——超了 tun2proxy 会报一个跟名字无关的错，
/// 不如在配置校验里直接拦住。
#[cfg(target_os = "linux")]
pub const TUN_NAME_MAX: usize = 15;
#[cfg(not(target_os = "linux"))]
pub const TUN_NAME_MAX: usize = 128;

/// 一套代理配置。
///
/// 字段默认值与 tun2proxy CLI 的默认值保持一致；反序列化时容忍缺字段
/// （`#[serde(default)]`），这样旧版本配置文件升级后不会丢设置。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// 显示在配置列表里的名字，仅用于区分，不传给 tun2proxy。
    pub name: String,
    pub proxy_url: String,
    pub dns: DnsMode,
    pub dns_addr: String,
    pub virtual_dns_pool: String,
    /// 绕过地址，多行文本，每行一个 IP 或 CIDR。
    pub bypass: String,
    /// 隧道网卡名，对应 `--tun`。留空时每次启动随机生成一个（[`random_tun_name`]）。
    ///
    /// 这个名字不只是给用户看的：流量折线图按它找网卡，所以启动时**总是**显式
    /// 传给 tun2proxy，不留空让它自己起名。
    pub tun_name: String,
    pub mtu: u16,
    pub tcp_timeout: u64,
    pub udp_timeout: u64,
    /// 同时保持的会话上限，直接传给 `--max-sessions`。
    ///
    /// 这是**并发**上限，不是总量：一条 TCP 会话在 `tcp_timeout` 秒没有新包
    /// 之前一直占着名额。整机流量（浏览器 + 系统服务 + 每条 DNS 查询各算一个
    /// UDP 会话）很容易同时开几百条，所以 200 这种「单程序」尺度的值会把隧道
    /// 在启动几秒后顶到上限。
    ///
    /// 顶到上限只丢新连接、**不会**让隧道退出：本程序从不传
    /// `--exit-on-fatal-error`（那个开关曾经在本应用里暴露过，后来整个删掉了，
    /// 见 [`Profile::cli_args`] 的注释）。
    pub max_sessions: usize,
    pub verbosity: Verbosity,
    pub udpgw_server: String,
    pub udpgw_connections: usize,
    pub udpgw_keepalive: u64,
    /// 是否转发 IPv6（对应 `--ipv6-enabled`）。默认开。
    ///
    /// 关掉之后隧道只转 IPv4：客户端按 Happy Eyeballs 先试 IPv6，包进了隧道
    /// 被当成「不支持的协议」丢掉，只能干等超时才回落——实测一次
    /// `https://www.jd.com/` 要卡满 15 秒才出结果。
    pub ipv6: bool,
    pub setup: bool,
    pub unshare: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            name: t("默认配置", "Default profile").to_string(),
            proxy_url: "socks5://127.0.0.1:1080".to_string(),
            dns: DnsMode::Virtual,
            dns_addr: "8.8.8.8".to_string(),
            virtual_dns_pool: "198.18.0.0/15".to_string(),
            bypass: DEFAULT_BYPASS.to_string(),
            tun_name: String::new(),
            mtu: 1500,
            tcp_timeout: 600,
            udp_timeout: 10,
            max_sessions: DEFAULT_MAX_SESSIONS,
            verbosity: Verbosity::Info,
            udpgw_server: String::new(),
            udpgw_connections: 5,
            udpgw_keepalive: 30,
            ipv6: true,
            setup: true,
            unshare: false,
        }
    }
}

impl Profile {
    /// 界面上显示的名字。
    ///
    /// 和 [`Profile::name`] 的区别只有一处：名字是空的时候（用户正在清空
    /// 输入框，或者手改配置文件写了个空白）不能把空字符串摆到下拉框和列表里
    /// ——那看起来像控件坏了。真正落盘前 `normalize()` 会把空名字补成
    /// 「配置 N」，这里只是不给用户看那一瞬间的空白。
    pub fn display_name(&self) -> String {
        let name = self.name.trim();
        if name.is_empty() {
            t("未命名配置", "Untitled profile").to_string()
        } else {
            name.to_string()
        }
    }

    /// 用户填的网卡名；留空返回 `None`（启动时再随机生成）。
    ///
    /// 界面拿它区分「用户指定」和「本次随机」，引擎拿它决定要不要生成新名字。
    pub fn tun_name_configured(&self) -> Option<&str> {
        match self.tun_name.trim() {
            "" => None,
            name => Some(name),
        }
    }

    /// 列表里显示的一行摘要（代理地址 + DNS 策略）。
    pub fn summary(&self) -> String {
        let proxy = if self.proxy_url.trim().is_empty() {
            t("（未填写代理地址）", "(no proxy address)").to_string()
        } else {
            self.proxy_url.trim().to_string()
        };
        format!("{proxy} · DNS {}", self.dns.label())
    }

    /// 在把配置交给 CLI 之前做一次体检，尽早给出可读的中文错误。
    pub fn validate(&self) -> Result<(), String> {
        let proxy = self.proxy_url.trim();
        if proxy.is_empty() {
            return Err(t("请填写代理地址", "Enter a proxy address").to_string());
        }
        let lower = proxy.to_ascii_lowercase();
        if !(lower.starts_with("socks5://")
            || lower.starts_with("socks4://")
            || lower.starts_with("http://"))
        {
            return Err(t(
                "代理地址需要以 socks5:// 、socks4:// 或 http:// 开头",
                "The proxy address must start with socks5://, socks4:// or http://",
            )
            .to_string());
        }

        if self.dns_addr.trim().parse::<std::net::IpAddr>().is_err() {
            return Err(t(
                "DNS 服务器需要填写 IP 地址",
                "The DNS server must be an IP address",
            )
            .to_string());
        }

        if IpCidr::from_str(self.virtual_dns_pool.trim()).is_err() {
            return Err(t(
                "虚拟 DNS 池需要填写 CIDR，例如 198.18.0.0/15",
                "The virtual DNS pool must be a CIDR, e.g. 198.18.0.0/15",
            )
            .to_string());
        }

        for line in self.bypass_lines() {
            if IpCidr::from_str(line).is_err() {
                return Err(tr_format!(
                    "绕过地址「{line}」不是合法的 IP 或 CIDR",
                    "Bypass entry “{line}” is not a valid IP or CIDR"
                ));
            }
        }

        if !self.udpgw_server.trim().is_empty()
            && self
                .udpgw_server
                .trim()
                .parse::<std::net::SocketAddr>()
                .is_err()
        {
            return Err(t(
                "UDP 网关服务器需要填写 IP:端口",
                "The UDP gateway must be IP:port",
            )
            .to_string());
        }

        let tun = self.tun_name.trim();
        if tun.chars().count() > TUN_NAME_MAX {
            return Err(tr_format!(
                "网卡名称最长 {TUN_NAME_MAX} 个字符",
                "The adapter name can be at most {TUN_NAME_MAX} characters"
            ));
        }
        if tun.chars().any(|ch| ch.is_control() || ch == '/' || ch == '\\') {
            return Err(t(
                "网卡名称里不能有斜杠或控制字符",
                "The adapter name cannot contain slashes or control characters",
            )
            .to_string());
        }

        Ok(())
    }

    /// 绕过列表为空时填入默认的局域网与保留地址段；已经有内容就不动。
    ///
    /// 只在**完全为空**时补，不在「和默认值不同」时覆盖：清空列表是「什么都
    /// 不绕过」的合法意图，不能被悄悄改回去。
    pub fn fill_bypass_defaults(&mut self) {
        if self.bypass.trim().is_empty() {
            self.bypass = DEFAULT_BYPASS.to_string();
        }
    }

    /// 多行文本框里的绕过地址，去掉空行与首尾空白。
    pub fn bypass_lines(&self) -> impl Iterator<Item = &str> {
        self.bypass
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
    }

    /// 转换成 tun2proxy 的命令行参数（不包含可执行文件本身）。
    ///
    /// 映射规则集中在这里，界面层只负责维护 [`Profile`] 的字段值。
    pub fn cli_args(&self) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();

        fn push(args: &mut Vec<String>, flag: &str, value: &str) {
            args.push(flag.to_string());
            args.push(value.to_string());
        }

        push(&mut args, "--proxy", self.proxy_url.trim());
        push(&mut args, "--dns", self.dns.flag());
        push(&mut args, "--dns-addr", self.dns_addr.trim());
        push(
            &mut args,
            "--virtual-dns-pool",
            self.virtual_dns_pool.trim(),
        );

        for line in self.bypass_lines() {
            args.push("--bypass".to_string());
            args.push(line.to_string());
        }

        // 网卡名由引擎在启动前定好（用户填的，或本次随机生成的），这里只负责传下去：
        // 流量采样要按同一个名字找网卡。
        if let Some(tun) = self.tun_name_configured() {
            push(&mut args, "--tun", tun);
        }
        if self.ipv6 {
            args.push("--ipv6-enabled".to_string());
        }
        push(&mut args, "--mtu", &self.mtu.to_string());
        push(&mut args, "--tcp-timeout", &self.tcp_timeout.to_string());
        push(&mut args, "--udp-timeout", &self.udp_timeout.to_string());
        push(&mut args, "--max-sessions", &self.max_sessions.to_string());
        push(&mut args, "--verbosity", self.verbosity.flag());

        if !self.udpgw_server.trim().is_empty() {
            push(&mut args, "--udpgw-server", self.udpgw_server.trim());
            push(
                &mut args,
                "--udpgw-connections",
                &self.udpgw_connections.to_string(),
            );
            push(
                &mut args,
                "--udpgw-keepalive",
                &self.udpgw_keepalive.to_string(),
            );
        }

        #[cfg(target_os = "linux")]
        if self.unshare {
            args.push("--unshare".to_string());
        }

        // 从不传 `--exit-on-fatal-error`：它在 tun2proxy 0.8.6 里唯一的触发条件
        // 就是会话名额打满，等于用「整机断网」换掉「丢几条新连接」，桌面版没有
        // 理由把这个选择交给用户。打满时由界面挂提示条，让用户去调大
        // `--max-sessions`。旧配置里残留的 `exit_on_fatal` 字段会被 serde 忽略。
        let needs_setup = self.setup || (cfg!(target_os = "linux") && self.unshare);
        if needs_setup {
            args.push("--setup".to_string());
        }

        args
    }
}

/// 配置里存的主题偏好：跟随系统 / 强制浅色 / 强制深色。
///
/// 只记「想要哪一种」，不记具体的色板：`auto` 每次启动都重新问系统，
/// 用户白天在浅色系统上、晚上切了深色，程序下次启动就会跟上。
///
/// 放在 `core` 而不是 `ui` 层：它只是配置里的一个值，与 gpui 无关，
/// 换 UI 框架也不用动配置文件。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeSetting {
    #[default]
    Auto,
    Light,
    Dark,
}

impl ThemeSetting {
    pub const ALL: [ThemeSetting; 3] = [Self::Auto, Self::Light, Self::Dark];

    /// 下拉框里的文字。
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => t("跟随系统", "System"),
            Self::Light => t("浅色", "Light"),
            Self::Dark => t("深色", "Dark"),
        }
    }
}

/// 配色方案：同一套界面，几族不同的颜色。
///
/// 与 [`ThemeSetting`] 正交：那个决定「浅色还是深色」（还要不要跟随系统），
/// 这个决定「用哪族色」。每套配色在 `themes/<id>.json` 里都同时写了 light /
/// dark 两份值，所以任意组合都成立，界面代码一行不用改。
///
/// 和 [`ThemeSetting`] 一样放在 `core`：它只是配置里的一个名字，与 UI 框架
/// 无关；真正的色值在 `ui::palette` 里解析。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Palette {
    /// nsh 的默认主题（shadcn/ui 的中性色）：浅底深字，直连蓝、代理紫。
    #[default]
    Default,
    /// 赛博青：深空蓝 + 青色直连 / 紫色代理（第一版控台的配色）。
    Cyber,
    /// 矩阵绿：近黑 + 荧光绿，像终端里跑出来的。
    Matrix,
    /// 熔岩橙：炭黑 + 橙红。
    Ember,
    /// 极光紫：深紫 + 紫粉。
    Aurora,
}

impl Palette {
    pub const ALL: [Palette; 5] = [
        Self::Default,
        Self::Cyber,
        Self::Matrix,
        Self::Ember,
        Self::Aurora,
    ];

    /// 配置文件里存的名字，同时也是 `themes/<id>.json` 的文件名。
    pub fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Cyber => "cyber",
            Self::Matrix => "matrix",
            Self::Ember => "ember",
            Self::Aurora => "aurora",
        }
    }

    /// 从配置（或环境变量）里的名字找回配色。
    ///
    /// 认不出来就回到默认那套：手工改错的配置文件不该让程序起不来。
    pub fn from_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "cyber" => Self::Cyber,
            "matrix" => Self::Matrix,
            "ember" => Self::Ember,
            "aurora" => Self::Aurora,
            _ => Self::Default,
        }
    }

    /// 界面上的名字。
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => t("默认", "Default"),
            Self::Cyber => t("赛博青", "Cyber"),
            Self::Matrix => t("矩阵绿", "Matrix"),
            Self::Ember => t("熔岩橙", "Ember"),
            Self::Aurora => t("极光紫", "Aurora"),
        }
    }
}

/// 点标题栏的叉时怎么办。
///
/// 三态而不是「问不问」一个布尔：关窗弹窗里勾了「记住这个选择」之后，程序
/// 得知道用户当时选的是哪一边——「以后别问了」在「最小化到托盘」和「退出
/// 程序」两种答案下意思完全相反。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CloseAction {
    /// 每次先问一句（默认）。
    #[default]
    Ask,
    /// 直接藏进托盘，退出走托盘菜单。
    Minimize,
    /// 直接退出程序。
    Quit,
}

impl CloseAction {
    pub const ALL: [CloseAction; 3] = [Self::Ask, Self::Minimize, Self::Quit];

    /// 下拉框里的文字。
    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => t("每次询问", "Always ask"),
            Self::Minimize => t("最小化到托盘", "Minimize to tray"),
            Self::Quit => t("退出程序", "Quit"),
        }
    }
}

/// 应用级配置：多套代理配置 + 当前选中的下标 + 与代理无关的选项。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub profiles: Vec<Profile>,
    /// 当前使用的配置下标，始终指向 `profiles` 里的有效元素。
    pub active: usize,
    pub auto_check_update: bool,
    pub release_repo: String,
    /// 界面语言。
    pub language: LangSetting,
    /// 界面主题：跟随系统 / 浅色 / 深色。
    pub theme: ThemeSetting,
    /// 配色方案：赛博青 / 矩阵绿 / 熔岩橙 / 极光紫。
    pub palette: Palette,
    /// 点标题栏的叉时怎么办。
    ///
    /// 默认「每次询问」：tun2proxy 是常驻服务，误关窗口会把正在跑的隧道一起
    /// 停掉。关窗弹窗里勾上「记住这个选择」之后，这里会被改成用户当时选的
    /// 那一项（最小化到托盘 / 退出程序），下次点叉就不再问。
    pub close_action: CloseAction,
    /// 分流设置：国内 IP / 域名直连。
    ///
    /// 和 [`Profile`] 平级：分流规则描述的是「哪些站点不该走代理」，
    /// 与用哪套代理无关，换代理不该让用户重新勾一遍清单。
    pub split: SplitSettings,
    /// 配置文件格式版本，用来做一次性迁移（见 [`Config::migrate`]）。
    ///
    /// 注意 `#[serde(default = ...)]` 而不是跟着容器走：容器级的
    /// `#[serde(default)]` 是拿 `Config::default()` 当底，缺字段时会直接填成
    /// [`CONFIG_VERSION`]，迁移就永远不会跑了。这里必须显式回到 0。
    #[serde(default = "missing_config_version")]
    pub config_version: u32,
}

/// 旧文件里没有 `config_version` 这个键，一律当成 0（= 需要迁移）。
fn missing_config_version() -> u32 {
    0
}

/// 把 v5 及更早的 `confirm_close_to_tray`（布尔）翻译成 v6 的 `close_action`。
///
/// 旧字段的意思是「点叉时先问一句吗」：开着就是问，关掉就是「关窗即最小化
/// 到托盘」。用户设过的意图不能因为升级就丢掉——不翻译的话，那些特意关掉
/// 询问的人会突然又开始被问。
fn migrate_close_action(mut value: serde_json::Value) -> serde_json::Value {
    let Some(object) = value.as_object_mut() else {
        return value;
    };
    let old = object.remove("confirm_close_to_tray");
    // 已经有新字段就以新字段为准（手工改过配置的情况）。
    if object.contains_key("close_action") {
        return value;
    }
    if let Some(false) = old.as_ref().and_then(|flag| flag.as_bool()) {
        object.insert(
            "close_action".to_string(),
            serde_json::Value::String("minimize".to_string()),
        );
    }
    value
}

/// 当前配置文件格式版本。
///
/// * 1 —— 初始格式；
/// * 2 —— 曾经把 `--exit-on-fatal-error` 默认打开过（v3 撤回）；
/// * 3 —— `max_sessions` 默认从 200 抬到 [`DEFAULT_MAX_SESSIONS`]；
/// * 4 —— DNS 策略默认从 `direct` 改成 `virtual`；
/// * 5 —— `ipv6` 默认从关改成开；
/// * 6 —— `confirm_close_to_tray`（布尔）换成三态的 `close_action`。
///
/// `exit_on_fatal` 字段本身已经删了（见 [`Profile::cli_args`]），不需要为它
/// 再升一个版本号：旧文件里那一项会被 serde 忽略。
const CONFIG_VERSION: u32 = 6;

impl Default for Config {
    fn default() -> Self {
        Self {
            profiles: vec![Profile::default()],
            active: 0,
            auto_check_update: true,
            release_repo: "tun2proxy/tun2proxy".to_string(),
            language: LangSetting::Auto,
            theme: ThemeSetting::Auto,
            palette: Palette::default(),
            close_action: CloseAction::Ask,
            split: SplitSettings::default(),
            config_version: CONFIG_VERSION,
        }
    }
}

impl Config {
    /// 读取配置文件；文件不存在或损坏时回退到默认值。
    ///
    /// 兼容旧版「单配置」文件格式（字段直接平铺在根对象上），
    /// 读到时会自动包装成一套名为「默认配置」的配置。
    pub fn load() -> Self {
        let path = paths::config_path();
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(_) => return Config::default(),
        };
        let value: serde_json::Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(err) => {
                eprintln!(
                    "{}",
                    tr_format!(
                        "配置文件 {} 解析失败：{err}",
                        "Failed to parse the config file {}: {err}",
                        path.display()
                    )
                );
                return Config::default();
            }
        };
        // 旧字段要在反序列化**之前**翻译：`Config` 里已经没有
        // `confirm_close_to_tray` 了，serde 会直接把它当无关字段丢掉。
        let value = migrate_close_action(value);

        let mut config = if value.get("profiles").is_some() {
            // 反序列化失败时不能静默换成默认值：那样用户看到的是一份
            // 「配置丢了」的界面，却没有任何错误说明。至少要留下一条日志。
            match serde_json::from_value::<Config>(value) {
                Ok(config) => config,
                Err(err) => {
                    eprintln!(
                        "{}",
                        tr_format!(
                            "配置文件 {} 的字段无法识别：{err}",
                            "The config file {} has invalid fields: {err}",
                            path.display()
                        )
                    );
                    Config::default()
                }
            }
        } else {
            // 旧格式：整份文件就是一套配置。
            let profile: Profile = serde_json::from_value(value.clone()).unwrap_or_default();
            let mut config = Config {
                profiles: vec![profile],
                // 旧格式比 config_version 还老，强制当成 0，让迁移跑一遍。
                config_version: 0,
                ..Config::default()
            };
            if let Some(flag) = value.get("auto_check_update").and_then(|v| v.as_bool()) {
                config.auto_check_update = flag;
            }
            if let Some(repo) = value.get("release_repo").and_then(|v| v.as_str()) {
                config.release_repo = repo.to_string();
            }
            config
        };
        config.normalize();
        // 迁移改的是「用户没显式设过的东西」，所以必须立刻落盘：
        // 否则每次启动都会把用户手动关掉的选项再改回来。
        if config.migrate() {
            let _ = config.save();
        }
        config
    }

    /// 把旧版本的配置升级到 [`CONFIG_VERSION`]，返回是否真的改过。
    ///
    /// 只做「用户没有表态」的字段：迁移按版本号只跑一次，之后用户怎么改都
    /// 不会被改回去。
    fn migrate(&mut self) -> bool {
        if self.config_version >= CONFIG_VERSION {
            return false;
        }
        if self.config_version < 3 {
            // 200 是 v2 及更早的默认值，而在整机流量下它几秒就会被顶到：
            // 那时候还开着「打满即退出」，用户看到的就是「启动几秒就停了」。
            // 只改还停在旧默认值的配置——用户自己填过的数字一律不动。
            //
            // （「打满即退出」这个开关后来整个删掉了，见 [`Profile::cli_args`]，
            // 所以这里只剩会话上限要抬。）
            for profile in &mut self.profiles {
                if profile.max_sessions == 200 {
                    profile.max_sessions = DEFAULT_MAX_SESSIONS;
                }
            }
        }
        if self.config_version < 4 {
            // `direct` 是 v3 及更早的默认值，它要求上游代理能把 UDP 转发出去。
            // SOCKS5 未必支持 UDP ASSOCIATE、HTTP 代理根本不支持，转不出去时
            // 每条查询都要等满 `udp_timeout` 才超时，系统随即换服务器重试——
            // 日志里全是 `-> x.x.x.x:53 with "timed out"`，会话表几秒就满。
            // 只改还停在旧默认值的配置：用户主动选过「走 TCP」的保持原样。
            for profile in &mut self.profiles {
                if profile.dns == DnsMode::Direct {
                    profile.dns = DnsMode::Virtual;
                }
            }
        }
        if self.config_version < 5 {
            // 关掉 IPv6 时隧道只转 IPv4，而客户端（curl、浏览器、各种 SDK）
            // 默认按 Happy Eyeballs 先试 IPv6：包进了隧道被当成「不支持的
            // 协议」丢掉，只能干等超时才回落到 IPv4——实测 jd/baidu/zhihu
            // 全部卡满 15 秒。v4 及更早的默认值就是关，用户没得选，所以这里
            // 一律打开；确实想只走 IPv4 的人，在新版里再关一次就行。
            for profile in &mut self.profiles {
                profile.ipv6 = true;
            }
        }
        self.config_version = CONFIG_VERSION;
        true
    }

    /// 写回配置文件，返回实际写入路径。
    pub fn save(&self) -> Result<PathBuf, String> {
        let path = paths::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                tr_format!(
                    "无法创建 {}：{err}",
                    "Cannot create {}: {err}",
                    parent.display()
                )
            })?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|err| {
            tr_format!(
                "配置序列化失败：{err}",
                "Failed to serialize the config: {err}"
            )
        })?;
        std::fs::write(&path, text).map_err(|err| {
            tr_format!(
                "无法写入 {}：{err}",
                "Cannot write {}: {err}",
                path.display()
            )
        })?;
        Ok(path)
    }

    /// 保证「至少有一套配置、下标有效、名字非空、绕过列表不空」。
    pub fn normalize(&mut self) {
        if self.profiles.is_empty() {
            self.profiles.push(Profile::default());
        }
        if self.active >= self.profiles.len() {
            self.active = 0;
        }
        for (index, profile) in self.profiles.iter_mut().enumerate() {
            if profile.name.trim().is_empty() {
                profile.name = tr_format!("配置 {}", "Profile {}", index + 1);
            }
            // 绕过列表为空 = 一个地址都不绕过：TUN 接管全局后打印机、NAS、
            // 投屏全部失效，而这恰恰是旧版本留下的默认值（也解释了为什么
            // 界面上那个多行框一直是空的）。读盘时补上，用户不必先去点
            // 「填入默认值」才能正常用。
            profile.fill_bypass_defaults();
        }
    }

    /// 当前选中的那套配置（`normalize` 保证一定存在）。
    pub fn active_profile(&self) -> &Profile {
        &self.profiles[self.active.min(self.profiles.len() - 1)]
    }

    /// 当前选中的那套配置的可变引用。
    pub fn active_profile_mut(&mut self) -> &mut Profile {
        let index = self.active.min(self.profiles.len() - 1);
        &mut self.profiles[index]
    }

    /// 切换到第 `index` 套配置，越界时忽略。
    pub fn select(&mut self, index: usize) {
        if index < self.profiles.len() {
            self.active = index;
        }
    }

    /// 新增一套配置（默认值起步，名字自动编号），返回新下标。
    ///
    /// 从 [`Profile::default`] 起步而不是克隆当前项：这样「新建」和「复制
    /// 当前」才是两件不同的事——新建给你一套能直接跑的默认参数，复制以
    /// 当前这套为模板。两者都克隆的话，界面上两个按钮行为完全一样，用户
    /// 只能靠试。
    ///
    /// 绕过列表为空时补上默认值：一套没有绕过规则的配置，开起来会把内网
    /// 流量也塞进上游代理（打印机、NAS、投屏全断），而这恰好是新手第一次
    /// 点「新建」时最可能撞上的状态。
    pub fn add_profile(&mut self) -> usize {
        let mut profile = Profile::default();
        profile.name = self.next_name();
        profile.fill_bypass_defaults();
        self.profiles.push(profile);
        self.active = self.profiles.len() - 1;
        self.active
    }

    /// 复制当前配置（名字加「副本」），返回新下标。
    pub fn duplicate_active(&mut self) -> usize {
        let mut profile = self.active_profile().clone();
        profile.name = tr_format!("{} 副本", "{} copy", profile.name.trim());
        self.profiles.push(profile);
        self.active = self.profiles.len() - 1;
        self.active
    }

    /// 删除第 `index` 套配置；只剩一套时拒绝删除。返回是否真的删掉了。
    ///
    /// 删的不是当前项时，当前下标要往前挪一格，否则会默默指向别的那套。
    pub fn remove(&mut self, index: usize) -> bool {
        if self.profiles.len() <= 1 || index >= self.profiles.len() {
            return false;
        }
        self.profiles.remove(index);
        if index < self.active {
            self.active -= 1;
        } else if self.active >= self.profiles.len() {
            self.active = self.profiles.len() - 1;
        }
        true
    }

    /// 生成一个不与现有名字冲突的默认名。
    fn next_name(&self) -> String {
        let mut index = self.profiles.len() + 1;
        loop {
            let candidate = tr_format!("配置 {index}", "Profile {index}");
            if !self.profiles.iter().any(|p| p.name == candidate) {
                return candidate;
            }
            index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 旧文件里那个布尔必须翻译成三态：关掉「询问」的人升级后不该又被问。
    #[test]
    fn the_old_close_flag_becomes_a_close_action() {
        let read = |value: serde_json::Value| {
            serde_json::from_value::<Config>(migrate_close_action(value)).unwrap()
        };

        assert_eq!(
            read(serde_json::json!({ "profiles": [], "confirm_close_to_tray": false }))
                .close_action,
            CloseAction::Minimize,
            "关掉询问 = 关窗即最小化到托盘"
        );
        assert_eq!(
            read(serde_json::json!({ "profiles": [], "confirm_close_to_tray": true })).close_action,
            CloseAction::Ask,
            "开着询问还是每次问"
        );
        assert_eq!(
            read(serde_json::json!({
                "profiles": [],
                "confirm_close_to_tray": false,
                "close_action": "quit",
            }))
            .close_action,
            CloseAction::Quit,
            "新字段在场时以它为准"
        );
    }

    #[test]
    fn profile_management_keeps_state_valid() {
        let mut config = Config::default();
        assert_eq!(config.profiles.len(), 1);
        assert!(!config.remove(0));

        let index = config.add_profile();
        assert_eq!(index, 1);
        assert_eq!(config.profiles.len(), 2);
        assert_ne!(config.profiles[0].name, config.profiles[1].name);

        config.select(0);
        assert_eq!(config.active, 0);
        assert!(config.remove(0));
        assert_eq!(config.active, 0);
        assert_eq!(config.profiles.len(), 1);
    }

    #[test]
    fn old_config_files_ignore_the_removed_exit_flag() {
        // 「会话打满时退出」这个开关已经整体删掉：不再暴露，也不再传
        // `--exit-on-fatal-error`（打满只是丢新连接，不该把整条隧道下线）。
        // 旧文件里还留着 `"exit_on_fatal": true`，它必须被安静地忽略——
        // 不能因为一个不认识的键就让整份配置读不出来，那用户看到的就是
        // 一份「配置丢了」的界面。
        let old = r#"{
            "profiles": [{ "name": "旧", "proxy_url": "socks5://127.0.0.1:1080",
                           "max_sessions": 200, "exit_on_fatal": true }],
            "active": 0,
            "config_version": 2
        }"#;
        let mut config: Config =
            serde_json::from_str(old).expect("删掉的字段不许让整份配置读不出来");
        assert_eq!(config.profiles.len(), 1);
        assert!(config.migrate());
        assert_eq!(config.profiles[0].max_sessions, DEFAULT_MAX_SESSIONS);

        let args = config.profiles[0].cli_args();
        assert!(
            !args.iter().any(|arg| arg == "--exit-on-fatal-error"),
            "程序不许再传这个参数：名额打满只该丢连接"
        );
    }

    #[test]
    fn old_config_files_raise_the_session_limit() {
        // 200 是旧默认值：整机流量几秒就能顶到上限，之后新连接只会被丢掉
        // （隧道本身不会退出）。旧文件必须跟着新默认值一起抬。
        let old = r#"{
            "profiles": [
                { "name": "旧", "proxy_url": "socks5://127.0.0.1:1080", "max_sessions": 200 },
                { "name": "自己填过", "proxy_url": "socks5://127.0.0.1:1080", "max_sessions": 500 }
            ],
            "active": 0,
            "config_version": 2
        }"#;
        let mut config: Config = serde_json::from_str(old).expect("v2 config must still parse");
        assert!(config.migrate());
        assert_eq!(config.profiles[0].max_sessions, DEFAULT_MAX_SESSIONS);
        assert_eq!(
            config.profiles[1].max_sessions, 500,
            "用户自己填的数字不许被迁移改掉"
        );

        // 之后再手动改回 200 也不许被改回来：迁移只按版本号跑一次。
        config.profiles[0].max_sessions = 200;
        let saved = serde_json::to_string(&config).unwrap();
        let mut reloaded: Config = serde_json::from_str(&saved).unwrap();
        assert!(!reloaded.migrate());
        assert_eq!(reloaded.profiles[0].max_sessions, 200);
    }

    #[test]
    fn old_config_files_switch_dns_to_virtual() {
        // `direct` 要求上游代理能转发 UDP：转不出去时每条查询都要等满
        // `udp_timeout`，系统再换服务器重试，会话表几秒就满。旧文件跟着
        // 新默认值一起改成 virtual；用户自己选过「走 TCP」的不许动。
        let old = r#"{
            "profiles": [
                { "name": "旧", "proxy_url": "socks5://127.0.0.1:1080", "dns": "direct" },
                { "name": "自己选过", "proxy_url": "socks5://127.0.0.1:1080", "dns": "over-tcp" }
            ],
            "active": 0,
            "config_version": 3
        }"#;
        let mut config: Config = serde_json::from_str(old).expect("v3 config must still parse");
        assert!(config.migrate());
        assert_eq!(config.profiles[0].dns, DnsMode::Virtual);
        assert_eq!(
            config.profiles[1].dns,
            DnsMode::OverTcp,
            "用户自己选的策略不许被迁移改掉"
        );

        // 之后再手动选回直连也不许被改回来：迁移只按版本号跑一次。
        config.profiles[0].dns = DnsMode::Direct;
        let saved = serde_json::to_string(&config).unwrap();
        let mut reloaded: Config = serde_json::from_str(&saved).unwrap();
        assert!(!reloaded.migrate());
        assert_eq!(reloaded.profiles[0].dns, DnsMode::Direct);
    }

    #[test]
    fn old_config_files_enable_ipv6() {
        // 关着 IPv6 时隧道只转 IPv4，客户端先试 IPv6 的包会被丢掉，只能等
        // 超时才回落（实测每个站点卡 15 秒）。旧文件的默认值是关，跟着改开。
        let old = r#"{
            "profiles": [
                { "name": "旧", "proxy_url": "socks5://127.0.0.1:1080", "ipv6": false }
            ],
            "active": 0,
            "config_version": 4
        }"#;
        let mut config: Config = serde_json::from_str(old).expect("v4 config must still parse");
        assert!(config.migrate());
        assert!(config.profiles[0].ipv6);

        // 之后再手动关掉也不许被改回来：迁移只按版本号跑一次。
        config.profiles[0].ipv6 = false;
        let saved = serde_json::to_string(&config).unwrap();
        let mut reloaded: Config = serde_json::from_str(&saved).unwrap();
        assert!(!reloaded.migrate());
        assert!(!reloaded.profiles[0].ipv6);
    }

    #[test]
    fn normalize_fills_an_empty_bypass_list() {
        // 旧版本存下来的配置里 bypass 是空字符串；读盘后应该补上默认段，
        // 否则界面上的多行框一直是空的，而空列表意味着内网也走代理。
        let mut config = Config::default();
        config.active_profile_mut().bypass = "   \n ".to_string();
        config.normalize();
        assert_eq!(config.active_profile().bypass, DEFAULT_BYPASS);
    }

    #[test]
    fn a_new_profile_starts_from_defaults_not_from_the_active_one() {
        let mut config = Config::default();
        // 用户把当前配置改得面目全非之后点「新建」：新配置应该是一张白纸，
        // 而不是当前那套的克隆——想克隆有「复制」。
        config.active_profile_mut().bypass.clear();
        config.active_profile_mut().proxy_url = "socks5://10.0.0.1:1210".to_string();
        config.active_profile_mut().dns = DnsMode::Virtual;

        let index = config.add_profile();
        let fresh = &config.profiles[index];
        assert_eq!(fresh.proxy_url, Profile::default().proxy_url);
        assert_eq!(fresh.dns, Profile::default().dns);
        // 绕过列表也不能是空的，否则新建完直接启动会把内网流量也塞进上游代理。
        assert_eq!(fresh.bypass, DEFAULT_BYPASS);
        // 当前那套原样保留。
        assert!(config.profiles[0].bypass.is_empty());
    }

    #[test]
    fn an_empty_name_never_reaches_the_ui_as_blank() {
        // 名字被清空（用户正在删、或者手改配置文件）时，下拉框和列表里不能
        // 出现一格空白——那看起来像控件坏了。
        let mut profile = Profile::default();
        assert_eq!(profile.display_name(), profile.name.trim());

        profile.name = "   ".to_string();
        assert!(!profile.display_name().trim().is_empty());

        // 有名字时原样显示，只去掉首尾空白。
        profile.name = "  家里  ".to_string();
        assert_eq!(profile.display_name(), "家里");
    }

    #[test]
    fn cli_args_follow_profile() {
        let profile = Profile {
            proxy_url: "http://127.0.0.1:7890".to_string(),
            dns: DnsMode::Virtual,
            bypass: "192.168.0.0/16\n\n10.0.0.0/8\n".to_string(),
            ..Profile::default()
        };
        let args = profile.cli_args();
        assert_eq!(args[0], "--proxy");
        assert_eq!(args[1], "http://127.0.0.1:7890");
        assert!(args.windows(2).any(|w| w == ["--dns", "virtual"]));
        assert_eq!(args.iter().filter(|a| *a == "--bypass").count(), 2);
    }

    #[test]
    fn cli_args_pass_the_configured_tun_name() {
        // 留空时不塞 `--tun`：名字由引擎在启动前定下来（每次随机），这里要是
        // 自己编一个，两边名字不一致，流量采样就永远找不到网卡。
        let profile = Profile::default();
        assert!(!profile.cli_args().iter().any(|arg| arg == "--tun"));

        let named = Profile {
            tun_name: "  home-tun  ".to_string(),
            ..Profile::default()
        };
        assert!(
            named.cli_args().windows(2).any(|w| w == ["--tun", "home-tun"]),
            "用户填的名字要去掉首尾空白后原样传下去"
        );
    }

    #[test]
    fn an_unusable_adapter_name_is_rejected_up_front() {
        // 名字超长或带斜杠时 tun2proxy 报的错跟名字完全无关，不如在这里拦住。
        let longest = Profile {
            tun_name: "a".repeat(TUN_NAME_MAX),
            ..Profile::default()
        };
        assert!(longest.validate().is_ok());

        let too_long = Profile {
            tun_name: "a".repeat(TUN_NAME_MAX + 1),
            ..Profile::default()
        };
        assert!(too_long.validate().is_err());

        let slash = Profile {
            tun_name: "a/b".to_string(),
            ..Profile::default()
        };
        assert!(slash.validate().is_err());
    }

    #[test]
    fn removing_an_earlier_profile_moves_the_selection_with_it() {
        let mut config = Config::default();
        config.add_profile();
        config.add_profile();
        // 当前是第 2 套；删掉第 0 套后，第 2 套变成第 1 套，选中不能跑掉。
        config.select(2);
        assert!(config.remove(0));
        assert_eq!(config.active, 1);
        assert_eq!(config.profiles.len(), 2);

        // 删掉自己（下标越界）应该被拒绕。
        assert!(!config.remove(9));
        assert_eq!(config.active, 1);
    }
}
