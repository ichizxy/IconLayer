# A · 视图接口与 Explorer 委托

**决策：不放行 A。** 取得对象只说明可尝试路线 B。单次弹窗、返回字符串和出现对话框都不能证明 Explorer 针对准确对象执行且只执行一次。

## 私有 STA

仓库根目录，Windows 10 19045、zh-CN、rustc 1.95.0，debug。运行：

```powershell
cargo run --manifest-path src/Cargo.toml --bin icon-layer -- --check-menu-explorer
```

预期：仅挂载预览内的一次性 ExplorerBrowser，固定两个测试文件。背景 → 单选 → 同父双选 → 另一单选 → 清空。每轮校验夹具、焦点、窗口归属和选区身份，试取菜单接口及自动化接口，不显示菜单、不执行；最后销毁窗口。输出中的固定夹具名仅为合成样本。退出 0 表示完成观测，接口失败另看 hr。

## 真实桌面：显式授权的独立子进程

默认拒绝。测试构建、隔离线程或设置了 ICON_LAYER_TEST_ROOT 的环境即使提供确认也拒绝。仅在获准环境逐次运行；不写入父进程或用户环境。PowerShell 7，先按上面命令构建。完整保留 stdout、stderr 与退出码，按环境分组，分享前删除机器标识和路径。

```powershell
$p = [Diagnostics.ProcessStartInfo]::new((Resolve-Path src/target/debug/icon-layer.exe).Path)
$p.UseShellExecute = $false
$p.ArgumentList.Add('--probe-menu-explorer-dedicated')
$p.Environment['ICON_LAYER_A_CONFIRM'] = 'AUTHORIZED_REAL_DESKTOP'
$p.Environment['ICON_LAYER_A_CASE'] = 'observe'
$job = [Diagnostics.Process]::Start($p)
$job.WaitForExit()
$job.ExitCode
```

- **observe**：只读。沿用 shell/objects.rs 的 desktop_view（IShellWindows → SWC_DESKTOP → SID_STopLevelBrowser → QueryActiveShellView）。记录视图及列表 PID/TID、可见性、背景与当前选区 IContextMenu、背景 IDispatch → IShellFolderViewDual。无选区时的 selection 不是文件实验。对照两次读取的子 PIDL 字节集合、列表坐标、模式、尺寸、文件夹标志、排序列、前台及焦点窗口。只输出数量和比较结果；PIDL 字节变化需复核，不直接断定对象变更。成功值 SUCCEEDED 表示 windows 绑定未保留成功子码；失败保留十六进制 HRESULT。
- **popup**：只在获准创建一次性桌面文件、原选区为空且自动排列关闭时使用。每次全新进程；在菜单上仅手动按 Esc 或选「属性」。只绑定本次 CREATE_NEW 的随机零字节 txt，禁止其他路径；关闭句柄自动删除，其他句柄可延迟删除。共享限制也可能影响扩展可用性。记录弹出和对话框候选事件（含返回后 2 秒），另行核实所属窗口、作用对象、实际结果和次数；事件可能漏报或属于同时出现的其他窗口。返回值只记是否有文本；无文本不等于取消。内部调用未知，不补执行、不重试。若前置检查未通过，停止，不代为改选或改设置。
- **restart**：仅在另获重启许可的专用环境使用。看到 manual_restart_window_seconds 后由操作者在 30 秒内重启 Explorer；探针本身不重启。记录旧 GetWindow、重新获取及比较结果，并核实 PID 更换、原图标层及可见桌面恢复。
- **targets**：获准在真实桌面建立临时文件和目录后，以上例改为 targets。三路空选区且未自动排列才启动。以不可见、不激活的本进程窗口为 owner，分别查询桌面文件夹背景（desktop_folder_menu，CMF_NORMAL）与七组显式目标（context，CMF_ITEMMENU）。此电脑和回收站按 CLSID 绑定，回收站只读总占用布尔值，不枚举。随机空桌面目录用 NtCreateFile 的 FILE_CREATE，桌面和临时目录下的零字节 txt 用 create_new，均在创建时绑定删除句柄；同父组是桌面文件和目录，跨父组是两个文件。每次查样本前复核原图标位置、视图设置和空选区。关闭句柄后只检查路径不存在，不按路径补删。共享限制可能影响扩展，其他打开的句柄可能延迟清理。两秒后重取桌面快照。
- **watch**：以上例改为 watch，出现 watch_seconds 后由本人在真实桌面空白处正常右键一次，按 Esc，等待 20 秒窗口结束。探针监听系统弹出菜单开始、结束事件，不模拟输入。desktop_view 表示窗口与本次桌面视图同进程；icon_layer_name 只按 IconLayer.exe 或 icon-layer.exe 识别；#32768 为原生菜单窗口类。窗口消失或线程不匹配时归属未知。新版同时约每 25 ms 只按类名查找最多 32 个顶层 #32768 窗口，记录可见集合变化（native_sample），不与事件计数相加。可能包含已有菜单、无关事件、漏报，须对照操作者观察；不取远程 HMENU、标题或行数据。

targets 的 query_hr 是 QueryContextMenu 的原始 HRESULT，成功低位为命令编号跨度。root_rows 是本地 HMENU 根行数，enabled_nonseparator 包括启用的子菜单入口，owner_draw 是根层自绘标记数。bound 为假时不再查询该对象。未初始化分支、不弹窗、不派发；第三方独立接管后无法用本地返回值保证取消，因此不做自动背景弹窗。退出 0 也需核对各目标的绑定、查询和前后比较，不能据此判定能执行。

### 位置差异与退出码

**本轮禁止在真实桌面新增文件或目录，不运行 targets、popup。** 以下为探针契约，后文实机记录沿用当时版本。

各阶段均与初始快照比较。枚举不完整或前后计数不一致时快照失败。成功读取后：

- `observe`、`watch`、`restart` 只报告位置差异，不因差异返回失败。
- `targets` 在创建样本前、每组样本查询前和清理前分别输出 `targets.before_samples`、`targets.before_<target>`、`targets.before_cleanup`；`popup` 在创建后、调用前输出 `ready`。这些阶段允许新增键，但原键必须全部保留且坐标不变，视图设置须不变、选区须确认为空。两者最终重取视图（`after`），增键、缺键或共有键移位均返回失败。退出 0 仍须逐项核对选区、视图设置、可见性、前台和焦点。

`removed_keys`、`added_keys` 比较子 PIDL 字节，换键不等于移位；`moved_common_keys` 只统计共有键的坐标变化。即使 `same_position_multiset=true`，也不能排除图标互换。隔离测试 11 项通过（`work/super-agent/menu-p0/position-final.log`）：本机 Shell 在同一文件句柄下调整文件大小后返回不同的键；套用固定合成坐标，结果为缺键 1、新增 1、共有键移位 0。

## 本批观测与场景矩阵

私有实测：首次无菜单循环时，从空选区切换为单选后 ItemCount 未达 1（view_host/items.rs:268）。在 A 挂载后复用既有过滤消息泵 400 ms，再做完整身份检查，不放宽断言。上述命令通过，退出 0，PID 19596、TID 11412。终端关键输出摘录：

```jsonl
{"window":"local","pid":19596,"tid":11412,"visible":true}
{"phase":"beta","stale_rejected":[0]}
{"phase":"clear","stale_rejected":[1]}
{"result":"fixture_verified","delegation":"untested"}
{"check":"--check-menu-explorer","status":"pass"}
```

| 环境与场景 | 实际观测 | A 判定 |
|---|---|---|
| 私有 STA，本地浏览器背景、清空 | 2/2 背景菜单接口成功 | 仅返回对象 |
| 同一视图，两个单选、同父双选 | 3/3 选区菜单接口成功；两次陈旧选区均拒绝 | 仅返回对象 |
| 同一视图，自动化 | 5/5 背景 IDispatch 和 IShellFolderViewDual 成功，未调用 PopupItemMenu | 仅返回对象 |
| 真实背景与当前选区 | 三次 observe 的两个 IContextMenu 均失败，背景自动化成功 | 仅返回自动化对象 |
| 一次性桌面文件，计划取消 | PopupItemMenu 返回 E_NOTIMPL，未到可确认的选择环节 | 本机此入口不可用；属性与取消效果未验证 |
| 真实文件夹、同父及跨父多选、此电脑、回收站空与非空、非桌面文件 | 现入口不向这些目标发起委托；不清空回收站 | 未验证 |
| 图标层显示、隐藏 | 均能读取视图；未证明接管布局同步或选区不一致时可委托 | 仅返回对象 |
| Explorer 重启、旧引用失效、重连 | 本次只退出并重启 IconLayer | 待实机验证 |

## 本机只读观察

主验收记录位于 work/super-agent/menu-p0-20261218-2002/{desktop-managed,desktop-native,desktop-cleared}.txt。三次均见视图和列表 PID 8104 / TID 8108，92 项、模式 1、尺寸 49、排序列数 0。接管时列表不可见，另两次可见。每次内部前后位置、选区、视图、可见性、前台、焦点比较相同；未跨进程对比布局。背景与选区 IContextMenu 均为 0x80040155，背景 IDispatch → IShellFolderViewDual 均成功。

用户报告取消选中后，第三次 SVGIO_SELECTION 枚举仍为 1；仅凭此不能推断用户实际所见。新版同时输出 GetSelection(FALSE) 的 HRESULT 和数组数量、SelectedItems 的数量、原枚举数量及自动排列状态。空数组、S_FALSE 或 ERROR_NOT_FOUND 且空指针仍需另两路均为零才认定空；任何非零、分歧或未知都拒绝 popup。临时文件创建前后各核对一次，不改选。

## 本机 A · 选区复核与一次委托

同目录下三份追加记录，桌面仍为 PID 8104 / TID 8108、列表可见、92 项。每次前后六项比较均相同；探针调用执行接口 0 次，Explorer 内部次数未知。

| 记录 | 实际选区读数 | 接口与结果 |
|---|---|---|
| desktop-selection-check.txt | 枚举 1 | 背景和选区 IContextMenu 均 0x80040155；未委托 |
| desktop-crosscheck.txt | GetSelection(FALSE) 返回 S_OK，数组、自动化、枚举均 1 | 同上；自动排列关闭，空选区条件不满足 |
| desktop-cancel.txt | GetSelection(FALSE) 为 0x80070490，三个计数均 0；创建前、待调用时和结束后均确认空，自动排列关闭 | 背景 0x80040155，选区 0x80070490；自动化 Folder、ParseName、Path 成功，核对临时文件后仅调用一次 PopupItemMenu，返回 0x80004001 |

最后一次没有捕获弹窗或对话框候选事件，进程按结果不明报错退出。不能据此记录为取消成功，也未再次尝试属性或另起菜单。其他场景不能由此次单文件失败推断。没有场景达到完整委托门槛，继续 B。

实际代码见 src/src/check/explorer_probe.rs 及其子目录；私有检查沿用 shell_view.rs、view_host.rs，不涉及正式路由。

## 本机 B · 显式绑定与根菜单

同目录 desktop-targets.txt，真实桌面图标层可见，自动排列关闭，选区为空。8 组中 7 组取得菜单并查询成功，都支持 IContextMenu2/3，根层自绘与不可读行均为 0。样本路径均已消失，前后六项比较相同。未显示、无取消步骤、探针执行 0 次。

| 目标 | QueryContextMenu HRESULT | 根行 / 启用非分隔行 |
|---|---|---|
| 桌面文件夹背景 | 0x00000048 | 10 / 7 |
| 此电脑 | 0x00000035 | 13 / 10 |
| 非空回收站 | 0x00000026 | 8 / 6 |
| 桌面文件 | 0x00000075 | 21 / 16 |
| 桌面目录 | 0x00000074 | 23 / 18 |
| 同父双选 | 0x0000005C | 14 / 10 |
| 跨父双选 | context 绑定失败，未查询 | — |
| 非桌面文件 | 0x00000075 | 21 / 16 |

跨父组的两个样本分别可绑定，组合未取得菜单。现有封装未暴露精确失败调用，不能判定为某个接口失败。跨父场景不放行，也不缩小选区重试；其余仅支持继续验证 B 的呈现与派发。

### 回收站状态对照

已有测试命令：`cargo test --manifest-path src/Cargo.toml --target-dir target -p icon-layer --bin icon-layer shell_bin_ -- --ignored --nocapture --test-threads=1`。bin-baseline.txt 为 3 项通过，含私有弹窗与注入占用矩阵。真实状态仅看 shell_bin_menu：空时 Shell 与映射项均禁用；获准投递自建 1 字节文件后，仅以 shell_bin_menu 过滤复测（bin-nonempty.txt），非空时两者均启用。两次均未显示真实菜单，阻止原始偏移，命令 0 次，未清空。保留现有回收站适配。

### 正常右键的外部观察

desktop-watch-native.txt：首版 20 秒未捕获弹窗候选；前台和焦点变化，位置、选区、视图与可见性相同。无法据此确定是否弹出、由谁显示或是否取消。后续版本改为取出并分派消息，同时增加独立可见窗口采样；首版记录不覆盖新版。

### 发布版恢复与接管桌面右键

主验收用原 `dist/IconLayer.exe --restore` 正常退出（码 0），原生图标层可见。随后从原路径无参数重启，主进程 1596、守护进程 5516 均响应。desktop-restored.txt 显示 Explorer 图标层再次隐藏，92 项、空选区，位置、选区、视图、可见性、前台和焦点仅在该轮前后相同，不能证明跨轮布局恢复。

- **探针**（desktop-watch-managed.txt）：用户在接管桌面空白处右键。开始事件与第 19.901 秒的可见采样对应同一 #32768（PID 1596 / TID 21648），不是 Explorer 视图线程（8104 / 8108）。20 秒内未捕获结束；除焦点外五项相同，same_focus=false。探针执行 0 次。
- **人工反馈**：“菜单出现，Esc 已关闭”。未证实关闭后焦点恢复或外部执行次数。主进程实测加载 Nilesoft Shell 1.9.18，未切换插件开关；窗口归属不能证明接管者，也不能证明 A 完整委托。
