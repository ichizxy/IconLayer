# 桌面绘制 · 交接

正式程序在 `app/`。它与原型共用 `desktop_surface` 和同一份 Win32 窗口源码；`organizer/` 提供独立模型。根目录的 `src/` 是上一版产品，不参与新版构建和运行。

## 从这里开始

[正式版 `ff1cbdc`](../target/desktop-drawing-placement-final/release/desktop-drawing.exe)于 2026-12-03 07:37 UTC 经授权启用，验收时双屏、托盘、守护和两只 Explorer 任务栏正常。当前会话状态以 `--status-desktop` 为准。以下命令从仓库根目录运行。

打开独立样例，不读取个人布局或接管桌面：

```powershell
& .\target\desktop-drawing-placement-final\release\desktop-drawing.exe --preview
```

查询当前接管状态：

```powershell
& .\target\desktop-drawing-placement-final\release\desktop-drawing.exe --status-desktop
```

退出本版接管时，从托盘选「恢复原生桌面并退出」、按 **Ctrl+Alt+Shift+D**，或运行：

```powershell
& .\target\desktop-drawing-placement-final\release\desktop-drawing.exe --restore-desktop
```

直接双击 EXE 或裸 `cargo run` 会尝试接管真实桌面。以后换版须取得授权；确认原生图标已可见、旧主进程和守护均已退出后再启动，勿覆盖运行中的 EXE。本次按授权未另存布局；恢复 Windows 原生桌面不依赖布局备份。[上线记录与旧版回退限制](开发与验证.md#本次正式版实机验收)。

从托盘 **桌面摆放 → 任意位置／对齐网格** 切换。任意位置跟手可叠放；对齐网格时抓住的图标占目标位，挡路图标依次让位。主屏两种内部摆放都不显示红框。网格全满时，点左下数字可找到被压住的项目。[预览切换、Agent 命令和测试](开发与验证.md#验证桌面摆放与原位回拖)。

## 桌面收纳与 Dock

从通知区「桌面绘制 → 新建盒子…」或按 **Ctrl+Shift+B** 新建，原 **Ctrl+Shift+N** 仍可用。拖标题移动，拖右下角缩放，**⋯ → 背景…** 可选透明、半透明或不透明。桌面内部拖入／拖出只改收纳；**Ctrl+M** 可换盒或移出，**Ctrl+Z** 撤销，解散不会删除原文件。副屏沿用原有桌面操作。

**盒子手势修复预览。** [`8311547`](../target/desktop-drawing-box-gesture-final/release/desktop-drawing.exe) 可用 `--preview` 单独试用，尚未换入实桌。从盒内空白拖框，只选本盒当前页的图标和引用。拖动整组，或在目标盒菜单选「将选中项目移入此盒」，都保留纯引用的原项目归属。移开标题或缩放柄，光标由当前指向的窗口决定。[操作与证据](开发与验证.md#验证盒内框选与光标)。

拖动时可在目标盒上滚轮翻页，按短线插入，同盒跨页也可用。把盒内「控制面板」等项目拖到桌面，松手按当前摆放模式落位，原盒自动补格。拖经外部窗口再回主屏，普通成员仍按短线或桌面预览放置；盒内纯引用只移动引用，Dock 的引用不改变主归属。[操作与复测](开发与验证.md#在盒内盒间和桌面移动)。

盒子移动或缩放时，散放图标留在原处。透明盒内可点到未被遮挡的散放图标；两个文件名重叠时只显示前景名称，移开盒子后恢复。盒里无图标的地方仍属于盒子，可收纳投放，不当作空白壁纸。投放不会穿过盒体写入下层真实文件夹。

盒菜单 **⋯ → 转为 Dock**；Dock 菜单 **⋯ → 转为盒子**。两个形态共用顺序、分隔线和图标，回到盒子时恢复原矩形。**Ctrl+Shift+D** 可新建 Dock 或固定所选项目，也可以从桌面或 Explorer 拖入。Dock 只固定引用：文件留在原处，另一盒对该项目的归属不变。点文件夹浏览内容；右键可取消固定、更换图标或选择 Windows 项目操作。

在任一屏双击真正空白的壁纸，可临时隐藏所有自绘内容；再双击恢复布局、选区和 Dock 展开状态。盒内空处、图标和 Dock 唤起边都不算空白；任务栏、托盘和其他窗口不受影响。用 `--organizer-help` 查看 Agent 命令；见 [显隐与隔离复测](开发与验证.md#验证桌面显隐)和 [Dock 操作](开发与验证.md#验证正式-dock)。

## 外来引用、实际拖放和图标外观 · M2

主屏可从 Explorer 将项目拖入散放区或盒子，只添加引用；拖入 Dock 只固定。把源项目从散放、盒或 Dock 拖到 Explorer 窗口时，复制、移动和创建快捷方式遵循 Windows 的规则。源是 `.lnk` 时拖的是快捷方式本身，不是它指向的程序或文档。

从应用拖到主屏的真实文件夹图标时，保持 **Ctrl**（复制）、**Shift**（移动）或 **Ctrl+Shift**（创建快捷方式）直到松鼠标；没有按键或提前松键不会操作磁盘。Dock 引用拖出后回到桌面，不会改变主归属；回到 Dock 仍只重排或固定。第三方应用无法确认移动完成时，会提示未完成，不自行删除源文件。

项目右键提供「更换图标…」「恢复默认图标」「打开所在位置」，与系统「删除」「重命名」分开。

[外观和 OLE 隔离复测](开发与验证.md#外来引用与实际文件拖放)不需要接管实桌。实际 Explorer 跨窗拖放尚待授权后现场验证。

## 正式桌面双击打开

正式接管下，双击所选图标（或按 Enter）由 Windows Shell 执行该项目的默认操作，不再按扩展名拒绝快捷方式或文件。普通预览仍只打开受限的夹具目标。

[复现与验证](开发与验证.md#在自建样例中验证正式双击)。

## 桌面图标设置

正式桌面的通知区域图标菜单提供「设置」。左栏进入「桌面图标」，可以一起或分别调整快捷方式箭头和管理员盾牌。更改立即应用并按用户保存；关闭设置窗口不会退出桌面绘制。要退出仍选「恢复原生桌面并退出」。

[隔离验证](开发与验证.md#在隔离桌面验证图标角标设置)。

## 正式桌面右键菜单

正式接管时，空白处由 Explorer 弹菜单，沿用 Explorer 已生效的扩展。单选或同一 Shell 父目录多选保留原生项目菜单。跨目录多选的「删除」仅在每个选定的源文件身份均能确认时可用；任何一项无法核验，都不提交这批删除。可合并的 Windows「属性」仍可用。「移出盒子」只改收纳，「删除」才操作源文件。

背景菜单关闭后，自绘用完整快照重读所有屏幕，保留仍显示项目的会话位置和选区；空白右键本身仍会清除所在图层的选择。普通预览仍用隔离样例。

[Explorer 空白菜单的实机证据与复测](开发与验证.md#验证-explorer-空白菜单与刷新)。

## 按任务找源码

| 改动方向 | 源码入口 |
| --- | --- |
| 正式入口与托盘 | [app/src/main.rs](../app/src/main.rs)、[application.rs](../test/experiments/self_draw_desktop/window/application.rs)：在托盘就绪后才允许接管，退出沿独立守护的恢复路径。 |
| 桌面图标设置 | [settings.rs](../test/experiments/self_draw_desktop/window/settings.rs) 的左栏与页面映射、[badge_settings.rs](../test/experiments/self_draw_desktop/badge_settings.rs) 的角标规则和用户设置；[attached.rs](../test/experiments/self_draw_desktop/window/attached.rs) 将角标应用到各屏。 |
| 归属、布局、Dock 引用、图标覆盖记录 | [organizer/src/lib.rs](../organizer/src/lib.rs)：`Command` 提交模型变更，返回带版本的 `Commit`；无变化不发增量。 |
| 主屏图标摆放 | [desktop_arrangement.rs](../test/experiments/self_draw_desktop/window/organization/desktop_arrangement.rs)：从同一个抓取锚点生成预览、网格让位和提交。 |
| Dock 的顺序、边缘、动效和菜单 | [模型](../organizer/src/dock.rs)、[窗口与布局](../test/experiments/self_draw_desktop/window/dock.rs)、[绘制](../test/experiments/self_draw_desktop/render/dock.rs)。 |
| 真实项目投影 | [live.rs](../test/experiments/self_draw_desktop/live.rs)：Explorer 提供清单、名称和位置；模型快照提供可显示项目及身份，绘制会话分配临时编号。 |
| 自绘窗口 | [window.rs](../test/experiments/self_draw_desktop/window.rs)：现有 Win32 输入、绘制、命中和窗口动作。 |
| 整桌临时显隐 | [visibility.rs](../test/experiments/self_draw_desktop/window/visibility.rs)：真正空白的双击、会话共享显隐和各图层的同步重绘。 |
| Explorer 空白右键与同步 | [explorer.rs](../test/experiments/self_draw_desktop/shell/background/explorer.rs) 绑定真实 DefView 并等待菜单会话结束；[attached.rs](../test/experiments/self_draw_desktop/window/attached.rs) 保留旧帧直至各屏准备完毕。 |
| 跨目录项目菜单 | [selection.rs](../test/experiments/self_draw_desktop/shell/selection.rs)：保留源 PIDL，验证完整的 Windows 项目数组和删除完成回执。 |

主屏窗口分别合成散放、盒和 Dock。布局和外观独立保存。副屏仍按原桌面方式处理。见[产品与架构](产品与架构.md)。

原型的 `cargo run --example self_draw_desktop` 仍默认打开夹具；它只有在显式传入 `--takeover-desktop` 时才接管。正式程序和原型都保留 `--status-desktop`、`--restore-desktop`，恢复时选用实际启动会话的程序。
