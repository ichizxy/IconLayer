# 主题预览、逐帧回放与窗口测量

**切换主题**：在项目根目录用 Windows PowerShell 5.1 / PowerShell 7 运行 `.\src\tools\Preview-Motion.ps1`，按 **1 / 2 / 3** 切换默认白天、默认黑夜和原生。样本预览不读取壁纸。只有主动选择壁纸试镜才会请求播放器画面。两个入口都不接管桌面，也不保存设置。

| 从当前源码运行 | 已有 icon-layer.exe 或 IconLayer.exe 时单独传入 | 旧版附带启动脚本时 |
| --- | --- | --- |
| `.\src\tools\Preview-Motion.ps1` | `--preview-motion` | `Preview.cmd` |
| `.\src\tools\Preview-Motion.ps1 -Wallpaper` | `--preview-wallpaper` | `Wallpaper.cmd` |

发行版 `IconLayer.exe` 无参运行会接管真实桌面，预览时务必传入表中参数。两个 `.cmd` 只启动同目录的 `icon-layer.exe`，不随源码更新。

## 样本预览

样本只使用程序自有的「晨光」和「暮色」背景，不查找播放器、不读取壁纸。**「保存」和「确定」都只在本次预览有效，关闭主窗后丢弃改动。**

1. 默认打开「白天」。点窗顶「切到晨光」或按 **L**，过渡中再按一次切回暮色。来回扫过下方「常用」Dock，看放大中心跟随指针折返。高对比度下不切换背景。
2. 窗顶一次显示三条对比轨道，点边缘项继续切换。按 **F3** 打开「全局设置」，进入「主题」页，选「默认」后切换白天或黑夜，再选「原生」，明暗选项应消失。点「保存」，再打开核对。盒内的字体和图标大小由局部设置控制。
3. 点「收纳盒设置」或按 **F2** 打开当前对象的编辑窗；选中「常用」后按钮名为「常用设置」。也可直接右键点目标。悬停「确定」左侧的「快速样式」入口，再点开面板。圆形入口会伸成胶囊，也可长按向上拖到样片上松手，松在空白处取消。Tab / Shift+Tab 在面板内循环；展开途中按 **Esc** 收起，随即按 **Space** 重开，观察面板是否就地换向。
4. 选「松青」，将透明度横拖到右端，再立即反向拖回一半。对照数值和主窗预览。「外观」页复用主透明度轨，其他页在面板内显示短横轨。聚焦后可用方向键，也支持 Ctrl 拖动精调和滚轮调节。点「确定」保留本次局部编辑，点「取消」恢复编辑前的状态。
5. 回到主窗，用 Tab 聚焦「工作 / 图库」收纳盒。按 **Space** 折叠或展开，← / → 切页。还可悬停在折叠标题上，用滚轮预览其他页。试拖手柄、标签或图标，按 **F5** 重建样例并恢复暮色，清除局部编辑，保留当前设计和全局设置。

预览主窗和沉浸式设置窗都可拖动窗顶空白处移动，点右上角 **×** 关闭。主窗还可点 **−** 最小化。

**试切排列与滚动**：右键「常用」→「布局」，从横向 Dock 改成列表，再切回横向 Dock。选「适应内容」，把最大宽度改为 240，在「标题与图标」选「悬停显示」，点「确定」。在图标上滚动，确认内容沿长轴移动，停下后才恢复放大和名称；再切成纵向 Dock 试一次。拖图标靠近内容边缘可连续滚动。要换页，在有多个标签页的盒子标题上滚动。

**正式桌面**：默认白天。原生跟随系统明暗，使用 Windows 原生右键菜单。在已运行的正式桌面上右键空白处 →「桌面管理」→「设置」→「主题」，选择后点「保存」。切换主题保留收纳盒内容、位置和局部设置；「冰川、松青、墨夜、素纸」只改当前对象的样式。右键菜单跟随全局主题，不单独设置颜色或材质。

## 壁纸试镜（仅白天）

让壁纸播放，拖动试镜顶栏到明暗变化处。按 **空格** 关掉采样，再按一次对比，**Esc** 退出。试镜只取壁纸层，移到其他应用上方也不会模糊那个应用。

- **已连接**：拿到了画面。只有试镜当前位置的模糊画面变化才显示「实时」，静止后退回「已连接」。拖动试镜或另一屏播放都不算。
- **暂无壁纸画面**：没有可用帧，保留着色和轮廓，不截取整屏。换播放器后可用空格关闭采样再开启，立即重试。
- **无玻璃面板**：所有面板都是实色、完全透明或完全不透明。此时和高对比度模式下都停用采样。

**正式启用**：右键正式桌面空白处 →「桌面管理」→「设置」→「主题」，选「默认」，勾选「实时模糊壁纸」并保存。默认关闭，只作用于支持此效果的主题的半透明收纳盒和 Dock。白天和黑夜都可使用。试镜的开关与它互不影响。

**换播放器时**，先看它能否提供独立的壁纸窗口。当前识别经典 `WorkerW` 下的 Wallpaper Engine 视频或场景，以及标准安装的 `Lively Wallpaper\plugins\mpv\mpv.exe`（仅用模拟数据验证）。同一播放器的独立叶窗口必须无缝、不重叠地铺满虚拟桌面；未知窗口、混用播放器或缺屏都不采样。匹配成功也要看播放器能否通过 `PrintWindow` 返回变化的画面。每个窗口变化时按 33 ms 目标间隔采样，静止时逐步放宽至 500 ms，实际间隔可更长。

**接入新播放器**：在 [provider.rs](../src/wallpaper/source/provider.rs) 注册窗口类、可执行文件与多屏进程规则，在 [source/tests.rs](../src/wallpaper/source/tests.rs) 覆盖有效布局、同名误匹配、混用及进程替换。复用[来源复核](../src/wallpaper/source.rs)和[取帧](../src/wallpaper/capture.rs)，再用试镜确认播放与暂停的状态变化。

## 离线回放：先看横轨折返

预览、导出和测量脚本都用 Cargo `--offline --locked`。本机还没缓存依赖时先联网运行 `cargo fetch --locked --manifest-path src/Cargo.toml`。**实测或导出收纳盒与 Dock** 时，`CARGO_TARGET_DIR` 须位于项目的 `target/` 内（可用子目录）。若指向外部目录，在项目根目录新开 PowerShell，先运行 `$env:CARGO_TARGET_DIR = 'target'`。预览、`-Palette` 导出和 `-Csv` 重算无需调整。

```powershell
$palette = .\src\tools\Export-Motion.ps1 -Design Night -Palette
Invoke-Item "$palette\index.html"
$board = .\src\tools\Export-Motion.ps1 -Design Night
Invoke-Item "$board\index.html"
```

单轨 `-Design` 默认 `Day`。按 Tab 补全，或运行 `.\src\tools\Get-MotionDesign.ps1` 查看参数名（`variant`）、书签 ID 和显示名。播放器暂停后用 ← / → 单步。帧号从 0 起，在黑夜快速样式的地址末尾加 `#frame=183&design=night` 可直达回拖起点；单轨可省略 `&design=night`。

| 轨道 | 默认 120 Hz、144 DPI 下看哪里 | 每套设计的输出 |
| --- | --- | --- |
| 快速样式（`-Palette`） | 固定 360 帧。12 打开，24 打断，33 重开，85 松青，139 按下，140–182 从 10% 拖至 96%，**183–205 回拖至 50%**，206 松开，235 墨夜，315 收起。 | `palette-000.png` 起，不计时 |
| 收纳盒与 Dock（默认） | 单轨 308 帧，含切页、折叠、展开和 Dock 扫过、折返与复位。多轨共用 380 帧时间轴：51 折叠，87 悬停，116 看白天缩略预览，123 移开，159 展开。 | `frame-0000.png` 起、`frames.csv` |

将 `-Design Night` **替换为** `-Compare` 可对比全部组合，支持 `-Palette`。每个普通主题按白天、黑夜展开为两轨，原生只占一轨。用 **1–9**、**A–H** 顺序切轨，或打开 `index.html#frame=116&design=night`。分享时带上脚本返回的整个目录（多轨按组合 ID 分目录，单轨直接写入根目录）。单轨收纳盒跳过悬停与移出，和多轨的帧号不同。只有收纳盒轨可改 `-Fps`（60–240）和 `-Dpi`（96、120、144、168、192）。

仅加 `-Video` 时需要 PATH 中有支持 libx264 的 FFmpeg，例如 `.\src\tools\Export-Motion.ps1 -Video` 会额外生成 `motion.mp4`；与 `-Compare` 合用时每轨一份。导出在独立的非输入桌面生成样本，不录屏。

**找出 Dock 折返时最慢的一帧：**

```powershell
$run = .\src\tools\Export-Motion.ps1 -Design Day -Fps 144 -Dpi 120
$worst = Import-Csv "$run\frames.csv" |
    Where-Object { $_.scene -eq 'reverse' -and $_.painted -eq 'true' } |
    Sort-Object { [double]$_.total_us } -Descending | Select-Object -First 1
$worst
"$run\frame-{0:D4}.png" -f [int]$worst.frame
```

导出 CSV 中，`at_us` 是模拟时间，`total_us` 是预热后模型更新与 Canvas 绘制的耗时之和（微秒）。静止帧沿用上张图，终端各场景的 p50、p95 和最大值只算 `painted=true`。末五列记录网格宽高、选中页标记左沿（无标记为 -1）和 Dock 图标布局框宽度，单位为像素。`dock_left_size`、`dock_right_size` 分别对应第 2、第 7 个图标。计时后再重放导出，不计写盘、编码或窗口提交。**采样率不是实测 FPS。**

## 测量真实窗口提交

```powershell
$probe = .\src\tools\Measure-Motion.ps1 -Design Night -Layout Adaptive -BudgetHz 120 -Json | ConvertFrom-Json
$probe.session
$probe.metrics | Format-Table
.\src\tools\Measure-Motion.ps1 -Csv $probe.csv -BudgetHz 240
```

第一次在独立的非输入桌面上用样本驱动真实分层窗口和消息队列；第二次用同一份数据重算预算。计时截止到 `UpdateLayeredWindow` 成功返回，不含 DWM 合成和显示器呈现。**提交频率不是显示 FPS，超预算也不能证明丢帧。**

- 与导出共用 `-Design` 选项，默认 `Day`。默认 release，`-Dev` 用开发构建。比较版本时先对齐 `session` 里的设计、构建、显示器、画布大小和目标 DPI。
- `-Layout Adaptive`（默认）用 34 个样本，需一个至少 864 × 480 DIP 的工作区。`-Layout Reference` 用 91 个样本并跨屏拖动，要求原双屏布局：总计 5120 × 1440，两屏均为 144 DPI，工作区左沿分别为 0、2560。
- `-BudgetHz` 默认 144，可选 24–480。它只改比较阈值（120 Hz 约 8.33 ms），不改刷新率或定时器。原始 CSV 的 `_us` 是微秒；摘要的 p50 / p95 是毫秒，按最近秩取值，`over_budget` 是超过阈值的样本数。
- 先看 `timer.draw+ulw` 的 p95，再分看 `timer.draw` 和 `timer.ulw`，按 `scene_draw_ulw` 定位场景。`drag.post_to_ulw` 从拖动消息投递起算，包含排队时间。
- `tick.gap` 是唤醒间隔，`timer.submit_gap` 是同一场景同一轮中相邻定时提交的间隔。其他提交会截断区间，没提交的唤醒不会。`mean_hz` 为间隔数除以间隔总秒数。空闲唤醒、空闲提交和空白处移动提交另见 `session`。
- `-Csv` 只收 `layered_motion` 的原始 `frames.csv`，不能传导出播放器的同名文件，也不与 `-Design`、`-Layout`、`-Dev` 混用。历史 CSV 不含设计、构建、布局和空闲检查，`-Json` 中 `session` 为 `null`；做回归比较时请连同首次采集的 JSON 一起保留。

## 对比动态玻璃对 Dock 的影响（仅白天）

```powershell
.\src\tools\Measure-Glass.ps1
.\src\tools\Measure-Glass.ps1 -Renderer CPU
.\src\tools\Measure-Glass.ps1 -Renderer D3D11
.\src\tools\Measure-Glass.ps1 -Layout Reference -Json
```

默认 `-Renderer Auto` 会先交替试跑 CPU 和 GPU。用 `-Json` 查看 `cases[].gpu_patches`：它统计活动期间 GPU 完成合成并读回的区域数，包括试跑，不是帧数。

沿用上面的布局条件：默认 Adaptive（34 项，单块工作区至少 864 × 480 DIP），Reference 需指定的双屏布局（91 项）。在非输入桌面用 release 版白天先测无源（`none`），再测 30 Hz 合成色带（`motion`），各用 3.2 秒扫过 40 个悬停目标。实际执行模糊、绘制和窗口提交，不含播放器、取帧、缩图或实屏呈现。

先对比两行的 **Gap**（同一次输入内相邻图标宽度变化的间隔）和 **Draw+ULW**（所有提交的绘制加上传耗时），均为 P95 毫秒。**First ULW / First width** 从发送输入算到首次提交 / 首次宽度变化，可能包含上次未结束的动效。

按输出目录或 JSON 的 `cases[].csv` 打开 `none.csv`、`motion.csv`。每行一次提交，只统计 `phase=active`：对照 `w0`–`w9` 核实 `moved=1`，在这些行中按 `step` 分组取相邻 `t_us` 之差，绘制加上传看全部活动行的 `total_us`（微秒）。`pixels` 统计已提交画面中网格玻璃固定点的换色次数（`colour` 变化、`bg_pixel=1`），与背景绘制（`bg_paint`）或通知次数不一定相同。

## 测量白天窗口的连续折返

```powershell
cargo test --manifest-path src/Cargo.toml --target-dir target --release --offline --locked -j2 -p icon-layer measure_frost_motion -- --ignored --nocapture --test-threads=1
```

在刷新率最高的可用工作区，用非输入桌面的样本窗口分别切光、切换全局分段、拖动透明度轨。每组 12 次直接输入，最多 11 次折返。只有换向时弹簧仍在运动，且前后两段都采到沿目标方向的位移，才计入 `reversals`。系统动画不可用、高对比度或无法确认显示模式时会报错，不改系统设置。

`clock_gap` 是窗口收到相邻帧时钟消息的间隔，`gaps_over_1.5_periods` 统计超过 1.5 个刷新周期的间隔。`wm_paint_group` 按唤醒汇总父子窗口非空的 WM_PAINT 派发耗时；`direct_input` 是同步输入耗时，均为微秒。稳定后再观察约 300 ms 的唤醒和重绘。**这些数据不代表屏幕呈现帧率。**

## 主题与动效入口

在 [themes](../src/ui_core/themes) 下新增 `<id>.rs`，仿照[默认](../src/ui_core/themes/default.rs)导出 `DAY`、`NIGHT` 两个 `ThemeDefinition`，在 [designs.tsv](../src/ui_core/designs.tsv) 末尾追加主题名、稳定 ID、显示名与壁纸模糊能力。内置主题与外部样式的边界见[开发计划](../../doc/开发计划.md#内置主题与壁纸)。重新构建后，[预览](../src/motion_preview/rail.rs)、[导出](Export-Motion.ps1)和[测量](Measure-Motion.ps1)共用清单顺序。最多 9 个主题包（含默认、原生），17 条轨道。首个新增包占 **4 / 5**，第 10–17 轨按 **A–H**，前九轨也支持小键盘。

- [主题定义](../src/ui_core/themes/definition.rs)里的 `background.panel` 和 `background.dock` 分别指定盒体和 Dock 的上下两端 RGB，`local_tint` 控制局部颜色的混入量。未指定渐变，或混色后任一端与面板明暗不符时，使用对应明暗的材质配方。局部实色不混入主题渐变，透明度与强调色仍由对象控制。`shadow` 决定外阴影和重绘范围，`panel_radius` 只在新建或重置时写入局部圆角。
- `background.preview` 可将样本的暮色和晨光替换为一对 RGB；不会替换桌面壁纸，也不授予采样权限。高对比度使用系统色。实际采样还取决于已保存的用户授权、玻璃材质和宿主运行条件。
- [运动参数](../src/ui_core/motion.rs)分两组：`control_motion` 调控件弹簧，`panel_motion` 调容器折叠、换页、悬停放大和滚动。对比导出在同一份样本布局上换主题；单轨导出使用所选主题的新建默认值。

| 要改什么 | 入口与约束 |
| --- | --- |
| 设置与滑轨 | 两种设置窗的[窗顶拖动](../src/settings/frame/drag.rs)按当前屏幕指针定位，松手取抬起点，Esc 撤回移动。关闭按钮、系统菜单和键盘移动保留原生行为。[Controls](../src/settings/motion.rs) 先处理 `message`，切设计用 `set_design`，系统设置变化时调用 `preferences`。[宿主](../src/settings/theme/controls/value.rs)保留命中、焦点和键盘，把原生滑块几何传给 [Slider / Painter](../src/ui_core/slider.rs)，拖动期间直接跟随原生抓点，不附加弹簧拖尾。自绘轨道以 [style_track](../src/settings/theme.rs) 在原生绘制前扩大刷新范围，避免旧滑块边缘残留。收纳盒滑动时同步数值，按帧合并预览，松手或保存前提交末值。 |
| 弹性和调度 | [Spring](../src/ui_core/spring.rs) 的 `response_ms` 是无阻尼周期，不是结束时刻。`retarget` 先按旧目标推进到输入时刻，再保留速度换向。每窗共用一个按需唤醒的 [FrameClock](../src/animation/clock.rs)，同帧取同一 `Instant`。`tick` 返回 false 时仍画最后一帧，之后不再申请唤醒；停用后也让 `take` 排空过期消息。 |
| 快速样式 | 数值先写入[草稿](../src/settings/containers/palette.rs)，动画只追随它。[Frame::layout](../src/settings/containers/palette/frame.rs) 用同一 `QUICK` 节点展开和收起，[输入](../src/settings/containers/palette/input.rs)与[绘制](../src/settings/containers/palette/paint.rs)共用[当帧投影](../src/ui_core/scene.rs)。改变[输入序列](../src/settings/containers/palette/tests.rs)时同步 [Write-Viewer](Export-Motion.ps1) 的帧号。 |
| 收纳盒和 Dock | [Board](../src/desktop_core/model/board/motion.rs) 从当前几何重定向，按折叠、预览和换页分别推进。[液态拖拽](../src/desktop_core/model/board/liquid.rs) 把黏连与实际抓点分开，[玻璃边缘](../src/ui_core/material/cpu/optics.rs) 只折射程序自有的不透明背景，不抓取其他窗口。调输入序列看[离线时间轴](../src/check/visual/motion/scene.rs)。 |

[内容滚动](../src/desktop_core/model/board/scroll.rs)按标签页记住首项和不足一行的位移。正式窗口和预览都把滚轮原始增量交给 `Board::wheel_delta`，只有换页才累积整格。内容区每格（120）移动 44 DIP，小于一格的输入直接跟手；整格输入从当前画面向累计目标减速，时长为局部动效时长 × `scroll_duration`（默认 0.5），最长 140 ms。最后一次输入后至少 130 ms 且滚动结束才恢复悬停效果。

Windows 的「动画效果」开关由 `SPI_GETCLIENTAREAANIMATION` 读取；关闭动画或启用高对比度时，预览和设置控件直接到位。容器「动效」时长设为 0 时，滚轮直接到位，快速样式也不做过渡。无悬停时直接展开、点标签。

在项目根目录核对清单顺序，先测动效涉及的两个库，再运行 Windows 宿主的定向测试。改动跨库边界时，按[开发计划的验证入口](../../doc/开发计划.md#性能基线与验证入口)检查五个库及完整工作区。

```powershell
.\src\tools\Get-MotionDesign.ps1
cargo test --manifest-path src/Cargo.toml --target-dir target --offline --locked -p desktop-core -p ui-core
cargo test --manifest-path src/Cargo.toml --target-dir target --offline --locked -p icon-layer animation::tests::
cargo test --manifest-path src/Cargo.toml --target-dir target --offline --locked -p icon-layer motion_preview::tests:: -- --test-threads=1
cargo test --manifest-path src/Cargo.toml --target-dir target --offline --locked -p icon-layer settings::containers::palette::tests::scene:: -- --test-threads=1
cargo test --manifest-path src/Cargo.toml --target-dir target --offline --locked -p icon-layer settings::containers::palette::tests::design_sessions -- --exact --test-threads=1
```

## 为什么保留 Win32

所有主题共用业务命令和同一份草稿。

[ui-core 的两个直接依赖](../src/ui_core/Cargo.toml)分工明确：[springs 0.1.2](https://docs.rs/springs/0.1.2/springs/)（[MIT 声明](../THIRD-PARTY-NOTICES.md)）按实际经过时间推进弹簧，直接嵌入已有 Rust 消息循环；`unicode-segmentation` 让[标签布局](../src/ui_core/text.rs)按字素簇断行和截断。离线播放器独立于程序，应用不加载 WebView。其余方案只作对照：

| 参考 | 取舍 |
| --- | --- |
| [Motion](https://motion.dev/docs/react-layout-animations)、[React Spring](https://github.com/pmndrs/react-spring/releases)（均为 MIT）与 [GSAP Flip](https://gsap.com/docs/v3/Plugins/Flip/)（[专用许可](https://gsap.com/standard-license)） | 对照 motion-dom 15.0.2、React Spring 10.1.2 的投影和保速换向，以及 [GSAP 3.15 系列的更新](https://github.com/greensock/GSAP/commits)。保留现有绘制链，避免维护 DOM、React 或第二套时间轴。 |
| [Magic UI Dock](https://magicui.design/docs/components/dock)、[shadcn/ui](https://ui.shadcn.com/docs/changelog)（MIT）、[Animate UI](https://animate-ui.com/docs/changelog)（MIT + Commons Clause）、[Aceternity UI](https://ui.aceternity.com/components/floating-dock)（[按产品条款](https://ui.aceternity.com/pricing)） | 对比距离放大、焦点和微交互。网页组件易改外观，但复制后需跟进各自更新，还要重做原生命中与无障碍接入。 |
| [Rive](https://github.com/rive-app/rive-runtime)（C++ 运行时 MIT）、[liquid-rust](https://github.com/al1h3n/liquid-rust)（MIT 或 Apache-2.0） | 前者适合独立动效资产，后者适合 GPU 材质。为局部控件引入资产制作链或 wgpu 渲染管线成本较高，改用已有 Canvas 做局部形变和[边缘折射](https://kube.io/blog/liquid-glass-css-svg/)。 |

本机离线阅读入口：`参考代码/ui-motion-2026/README.md`、`参考代码/ui-languages-2026/README.md`。这些目录由 Git 忽略，不参与构建；第二批中的用户附件 `1.html` 仅作设计参考。
