# 把 assets/icons/*.svg 渲染成 assets/icons/png/*.png（界面用的图标）。
#
# 为什么要预先渲染：nsh 的 SVG 渲染器（usvg + tiny-skia + harfrust + fontdb）
# 在 exe 里要占 2.11 MiB，而界面只用到 Radix 那套 15×15 的描边图标。渲染成
# PNG 之后运行时只走平台层的 WIC 解码。细节见 src/ui/icons.rs 的模块注释。
#
# 颜色不进 PNG：图只是描边形状的 alpha 掩膜（这里是黑描边 + 透明底），颜色由
# 界面用 tintColor 在运行时给，所以换配色、切明暗都不需要重新渲染。
#
# 用法：装好 resvg（cargo install resvg），在仓库根目录跑
#   pwsh -NoProfile -File tools/render-icons.ps1
param(
  # 边长（像素）。16dp 的图标取 2 倍，100% 缩放下按 2:1 缩一半。
  [int]$Size = 32
)

$root = Split-Path -Parent $PSScriptRoot
$svgDir = Join-Path $root "assets/icons"
$pngDir = Join-Path $svgDir "png"
New-Item -ItemType Directory -Force -Path $pngDir | Out-Null

$resvg = Get-Command resvg -ErrorAction SilentlyContinue
if (-not $resvg) {
  "找不到 resvg：先 `cargo install resvg`，再重跑这个脚本。"
  exit 1
}

$count = 0
Get-ChildItem $svgDir -Filter *.svg | ForEach-Object {
  $out = Join-Path $pngDir ($_.BaseName + ".png")
  & $resvg.Source -w $Size -h $Size $_.FullName $out 2>&1 | Out-Null
  if (Test-Path $out) {
    $count++
  } else {
    "渲染失败：$($_.Name)"
  }
}
"$count 张 PNG 写到 assets/icons/png（${Size}x${Size}）"
