//! 构建脚本：把图标与版本信息编进 Windows 可执行文件的资源段，并把界面图标
//! 的 PNG 编成内联的 data URI。
//!
//! 为什么需要资源段：`#![windows_subsystem = "windows"]` 只是「不建控制台」，
//! 资源管理器 / 任务栏显示的图标来自 exe 里的 `ICON` 资源，而不是运行时的
//! 任何代码。没有这一步，程序在任务栏和资源管理器里就是系统默认的空白图标。
//!
//! 标题栏与任务栏的图标都取自这份资源，运行时不需要再做任何事——
//! 曾经有一条「把内嵌图标落到数据目录再交给界面框架」的旧路径，GPUI 下
//! 窗口图标由 exe 资源决定，那条路径已经删除。

use std::fmt::Write as _;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    icons(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/png")));

    #[cfg(windows)]
    {
        // 第二个参数是「要不要顺带嵌一个 manifest」：这里不嵌（DPI 由
        // `platform::init` 在运行时声明）。返回的是编译结果，失败会在里面 panic，
        // 这里显式忽略以避开 `must_use` 警告。
        let _ = embed_resource::compile("app.rc", embed_resource::NONE);
    }
}

/// 把 `dir` 下的 PNG 图标生成为 `OUT_DIR/icon_png.rs`：一张图一个常量，值是
/// `data:image/png;base64,…`。
///
/// 图标按 16dp 画，之前是把 Radix 的 SVG 内联进来、由 nsh 的 SVG 渲染器光栅
/// 化——那套渲染器（usvg + tiny-skia + harfrust + fontdb）在 exe 里独占
/// 2.11 MiB。改成构建期先渲染成 32×32 的 PNG，运行时只剩一次 WIC 解码
/// （平台层本来就要解 PNG，半个字节都不用多带）。
///
/// 颜色**没有**烘死在 PNG 里：图是描边形状的 alpha 掩膜（RGB 是黑的也没关系），
/// 具体颜色由界面用 `tintColor` 给——Direct2D 那边是一个 ColorMatrix，按输入
/// 的 alpha 涂上目标色。所以换配色、切明暗都不受影响。
fn icons(dir: &Path) {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("读不到图标目录 {}：{error}", dir.display()))
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
        .collect();
    // 文件名排序：生成出来的常量顺序稳定，diff 才不会因为目录顺序乱跳。
    names.sort();

    let mut source = String::from("// 由 build.rs 从 assets/icons/png 生成，不要手改。\n");
    for path in names {
        let stem = path
            .file_stem()
            .expect("图标文件名")
            .to_string_lossy()
            .to_ascii_uppercase()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "_");
        let bytes = std::fs::read(&path).expect("读图标 PNG");
        writeln!(
            source,
            "/// `{}`\npub const {stem}: &str = \"data:image/png;base64,{}\";",
            path.file_name().unwrap().to_string_lossy(),
            base64(&bytes),
        )
        .expect("写 icon_png.rs");
    }

    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("icon_png.rs");
    std::fs::write(&out, source).expect("写 icon_png.rs");
}

/// 标准字母表的 base64（带 `=` 补齐）。
///
/// 不引 `base64` crate：这段二十行、只在构建期跑一次，多一个依赖不值得。
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let tail = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let bits = (u32::from(tail[0]) << 16) | (u32::from(tail[1]) << 8) | u32::from(tail[2]);
        out.push(char::from(ALPHABET[(bits >> 18) as usize & 0x3f]));
        out.push(char::from(ALPHABET[(bits >> 12) as usize & 0x3f]));
        out.push(if chunk.len() > 1 {
            char::from(ALPHABET[(bits >> 6) as usize & 0x3f])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(ALPHABET[bits as usize & 0x3f])
        } else {
            '='
        });
    }
    out
}
