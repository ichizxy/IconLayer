# 测试目录

2026-11-02 落点预览：四档 DPI 验证单选/多选、桌面换位/盒内自由放置、滚动后的预览矩形与提交位置一致；自建隐藏 HWND 检查空白穿透时提示可见、逻辑命中不扩大，以及取消后的像素恢复。完整测试 303 项通过、5 项忽略，未接管或注入鼠标操作真实桌面。

2026-11-02：新增 jumbo 图源留白判定、刷新保留图标/拒绝旧代次、四档 DPI 局部/完整帧逐像素对照和自建隐藏 HWND 不变帧/恢复回归；续修增加多选换位、最新松手坐标/越界取消/撤销、拖动遮盖测试。可选 Release 计时 `measure_desktop_damage_and_upload` 含拖动和窗口局部提交，不接管真实桌面；见[图标刷新与局部绘制](manual/图标刷新与局部绘制验证.md)。

2026-10-30：工作区/自由布局原生检查现在自动创建独立夹具，旧 PATH 参数仅兼容解析，不再读取该目录。结果和失败边界见[独立夹具与键盘回归](manual/独立夹具与键盘原生回归.md)。

2026-10-30 桌面去重候选实验：新增 `experiments/desktop_exclusion/` 独立 Cargo example，Debug/Release 各两轮运行四种机制。旧接口移除无效；选择性绘制可行但隐藏项仍可选；屏外停放刷新重现；原生围栏绘制/命中成立但布局刷新丢失。原桌面和夹具文件保持，资源稳定性未通过，未接入生产。运行脚本和限制见 [实验说明](experiments/desktop_exclusion/README.md)，实测证据见 [排除方案实验](manual/桌面项目排除方案实验.md)。

2026-10-30 原生事件桥续作：**226 项（43 单元 + 183 集成）**、fmt/check/Clippy -D warnings/release、完整原生套件及独立显隐/守卫退出 0，`output/native-input-20261030/full-suite.log`。`--native-collection-check` 新增实际选择回调、不可漂移默认选择快照、100 通知合并、八项上限、修订/关闭及外部视图隔离；collection-release.json，六轮 GDI 46→46 / USER 8→8，stderr 空。默认命令直接调用 COM，未执行打开、文件操作或物理手势，候选仍只读。[详细范围](manual/原生视图事件桥验证.md)。正式 PID 145928 的当前两表面及原生属性保持；配置实际为原生归属加一个盒子（后观察为 Dock），没有虚拟子级，期间配置差异另存且未回滚；首轮 Clippy 中止日志保留 first-suite.log，不记为通过。下文为历史阶段。

2026-10-30 节点隐藏续作：**226 项（43 单元 + 183 集成）**、fmt/check/Clippy -D warnings/release、完整原生套件及独立显隐/守卫退出 0，`output/folder-visibility-20261030/full-suite.log`。新增显式 folder_visibility 六项和实际灰度合成一项；实际 HWND/注册验证隐藏后代释放、旧源/迟到打开拒绝、预览往返不复活旧票据、撤销和本层恢复边界，workspace-debug.log / workspace-release.log。正式 PID 146192 的 8 表面和原生属性保持、stderr 空。[操作与人工步骤](manual/虚拟文件夹验证.md)。没有全局鼠标注入或节点物理文件操作，未新增真实手势/视觉/壁纸兼容通过结论；下文为历史阶段记录。

2026-10-30 节点拖动续作：**219 项（42 单元 + 177 集成）**、fmt/check/Clippy -D warnings/release、完整原生套件及独立显隐/守卫退出 0，`output/folder-drag-20261030/full-suite.log`。新增显式 folder_drag 六项、OLE 两项和局部提示合成一项。实际 IDropTarget 检查插入/移入/撤销/循环/真实目录隔离、重复投放/会话/改名往返及旧接收器隔离；未知对象 GetData=0，自身重建后的旧回调不改新窗口。正式 PID 139296 的 8 表面及原生属性保持、stderr 空。[操作/人工步骤](manual/虚拟文件夹验证.md)。没有全局鼠标注入，不把 COM/消息/位图等同于物理拖动或壁纸兼容；下文为前轮记录。

2026-10-30 虚拟文件夹续作：**210 项（39 单元 + 171 集成）**、fmt/check/Clippy -D warnings/release、完整原生套件及独立显隐/异常恢复检查退出 0，`output/folders-20261030/full-suite.log`。新增显式 folders 八项和实际位图合成一项；六轮实际 HWND/COM 的入口/区域/OLE 映射/松开打开/拖动不误开/多级双击/Esc 关闭/重挂/提升/释放及夹具字节保持通过，workspace-release.log。重构前结果保留在 pre-split-*，最终复跑验证拆分后的点击模块。正式 PID 145776 的 8 表面/原生属性保持，stderr 空。[操作和待验边界](manual/虚拟文件夹验证.md)。没有全局鼠标注入，不把消息/API 检查当成人工手势或壁纸视觉验收。

2026-10-30 空白显隐续作：**201 项（38 单元 + 163 集成）**、fmt/check/Clippy -D warnings/release 和完整原生套件退出 0，`output/desktop-blank-pass-20261030/full-suite.log`。新增 desktop_toggle 十项和恢复协议两项单元；默认原生套件新增 `--blank-input-check`，隔离 HWND/空输入区域/单项菜单/模拟恢复无轮询与监听生命周期通过，GDI 2→2、USER 4→4。独立 `--blank-desktop-check` 五条真实显隐路径、`--icon-guard-check` 六种原值/自建父进程终止情形通过，后台准备识别一个 Wallpaper Engine 进程；所有阶段原生属性保持、错误输出空。正式 PID 134776 的 8 表面/原生属性保持。[操作、证据与人工步骤](manual/桌面空白显隐验证.md)。未注入全局鼠标，不能据此声称物理手势、菜单点击或壁纸实际响应/视觉兼容通过。

`--blank-input-check` 不隐藏真实桌面；`--blank-desktop-check` 会短暂隐藏系统图标并创建各屏恢复入口，需先正常退出工作区，再单独运行并等待退出。后者不在默认 `verify.ps1 -Native` 中；本轮已实际执行并留档。两者均不重启 Explorer/壁纸、不改启动/显示配置、不移动/删除用户文件。

2026-10-30 Dock 放大续作：**189 项（36 单元 + 153 集成）**、fmt/check/Clippy -D warnings/release 和完整原生套件退出 0，`output/dock-zoom-20261030/full-suite.log`。新 dock_zoom 六项及实际合成单元覆盖排布/命中/预留穿透/首尾/滚动/有限插值/配置恢复和圆角裁剪；实际 HWND 逐像素区域、放大区 OLE、峰值栅格、停止/离开/隐藏释放时钟通过，workspace-release.log，stderr 空。表单非默认五项/DPI/草稿/默认/取消通过，六轮 GDI 4→4、USER 1→1。正式 PID 118472 的 8 表面/原生属性保持。[操作与人工边界](manual/Dock悬停放大验证.md)。真实鼠标、壁纸/混合 DPI/高刷新率及长期资源未新增通过结论。

2026-10-30 快捷方式目标续作：**182 项（35 单元 + 147 集成）**、fmt/check/Clippy -D warnings/release 和完整原生套件最终退出 0，`output/shortcut-targets-20261030/full-suite.log`。新显式 shortcut_targets 六项覆盖真实 .lnk 只读解析/字节、外部目标与父目录重建事件、无混入/无静止轮询/换根取消，以及警告/清理/恢复/备份边界；四项单元覆盖错误/未知路径、监听限额/边界及实际像素灰度。实际 HWND 的警告/提示/清理/撤销原窗口保持通过，workspace-release.log，stderr 空。初次夹具时间戳并发冲突已用原子序号修复，first-suite.log 保留。正式 PID 102604、8 表面与原生属性保持；[操作和范围](manual/快捷方式目标与清理验证.md)。其余原生视觉/选择性隐藏仍未验。

2026-10-30 原生多来源集合续作：**172 项（31 单元 + 141 集成）**、fmt/check/Clippy -D warnings/release 和完整原生套件退出 0，`output/native-collection-20261030/full-suite.log`。默认 `-Native` 新增 `--native-collection-check`：3 系统 + 4 工程项目 7→5→7、选择/原生数据完整身份、目录自身保持、源字节和原桌面位置/属性不变；六轮 Debug GDI/USER 49→49/9→9，Release 46→46/8→8。独立 direct/glass 回归和持续预览正常 `--quit` 退出通过；正式 PID 115808、8 表面/原生属性保持且 stderr 空。打印文件按唯一轮次留存；真实合成/输入与选择性隐藏仍未验、未接生产。[操作与失败记录](manual/原生多来源集合验证.md)。下文按阶段保留历史结果。

2026-10-30 最新续作：OLE 拖动源期间冻结目录投影、结束后应用最新一份，根修订校验拒绝捕获后过期的快照；新增一项 catalog_feed 和一项原生打印 alpha 单元，Debug 实际窗口延后/释放/选择/撤销通过。最终 **172 项（31 单元 + 141 集成）**、fmt/check/Clippy -D warnings/release 和完整原生套件退出 0，实际 DragScope 延后/释放后选择/撤销在 Release 通过。独立 direct/glass Release 命令也退出 0，glass 可见宿主/子视图和 DWM HRESULT 成功，仅证明 API/生命周期；日志 `output/native-alpha-20261030/full-suite.log`。正式 PID 73064、8 表面在原宿主/不置顶、原生属性保持且 stderr 空。[alpha/DWM 步骤](manual/原生视图Alpha与DWM验证.md)。原生透明诊断纠正：历史 background_preserved / style_transparency_passed 的失败推断来自 RGB 哨兵比较，不能证明不透明；直接视图空白实际 alpha=0，同时文字打印存在非预乘像素。新增自有顶层 DWM 宿主 API 成功，真实壁纸/文字仍未验、未接入生产。详见《原生视图Alpha与DWM验证.md》。

2026-10-30 文件身份阶段：新增显式 file_sync 七项已通过，包含工程夹具的实际 Windows 文件 ID/目录监听移动；Debug 原生控制器/既有窗口/选择锚点/Ctrl+Z 路径协调通过。最终 **170 项（30 单元 + 140 集成）**、fmt/check/Clippy -D warnings/release 和完整原生套件全部退出 0；Release 窗口回归也通过，`output/filesync-20261030/full-suite.log`。正式 PID 113272、8 表面在原宿主/不置顶、原生属性保持且 stderr 空。独立 Release 样式试验复现透明性未通过，单独记录 false。只移动本轮生成的工程夹具，不移动/删除用户文件；[步骤与边界](manual/文件身份与重命名验证.md)。原生过滤样式六项仍全部覆盖背景，未接生产，不能把进程成功退出当透明通过。

2026-10-30 图片阶段：新增 images 六项集成和四项 WIC/位图单元，**163 项（30 单元 + 133 集成）**、fmt/check/Clippy -D warnings/release 和完整原生套件最终全部退出 0。实际原生表单后台 WIC/草稿/失败/精度/取消，以及双盒共享像素/区域/重建/释放通过，六轮 GDI 4→4、USER 1→1。首次 EN_CHANGE 初始化精度缺陷已修复，失败日志保留；正式 PID 103452 的 8 表面仍在原宿主、不置顶、原生属性不变且 stderr 空。最终证据见开发进度和 `output/images-20261030/full-suite.log`；[图片步骤与限制](manual/背景图片与自动取色验证.md)。

2026-10-30 最新主题阶段：**153 项（26 单元 + 127 集成）**、fmt/check/Clippy -D warnings/release 和完整原生套件退出 0，证据 `output/themes-20261030/full-suite.log`。themes 十项覆盖格式、范围/限额、无覆盖/失败保留、后台往返/一次结果、阻塞关闭；实际设置窗口验证导出精确草稿、导入仅草稿、单任务、保存保护、后来编辑保留/失败/迟到消息，六轮 GDI/USER 不增。预览不读写文件；选择器手势待验。步骤见[主题导入导出](manual/主题导入导出验证.md)。前版外观 600 秒观察已完成并汇总，原始数据 `output/resources-20261030-061722`，不作新主题版本或合成增量达标依据。

2026-10-30 前轮外观阶段：**143 项（26 单元 + 117 集成）**、fmt/check/Clippy -D warnings/release 和完整原生套件退出 0，日志 `output/appearance-20261030/full-suite.log`。显式 appearance 八项及三项实际位图单元覆盖统一/覆盖/继承、原子拒绝、备份/撤销、六视图/比例/圆角/穿透、分色/强度/文字 alpha 和无隐藏标题像素。实际 HWND 检查无标题展开/区域、Alt 捕获移动、隐藏重建、边缘 OLE、预校验和统一撤销；七页表单检查身份、精度、输入保留、DPI 和六轮资源稳定。人工边界见[外观与无标题栏验证](manual/外观与无标题栏验证.md)。

2026-10-30 前轮 Dock 阶段：**132 项（23 单元 + 109 集成）**、fmt/check/Clippy -D warnings/release 和完整原生套件退出 0，日志 `output/dock-20261030/full-suite.log`。显式 dock 八项及原生五位置/逐点完整区域/OLE 映射/Ctrl+滚轮/撤销/原盒恢复通过；六页设置与独立 Dock 表单检查同名 ID、原精度、逐盒草稿、非法输入、默认/取消及模拟 DPI，六轮 GDI/USER 不增。两项位图单元验证超出 256px 缓存栅格的缩放、裁剪和透明灰度。没有实际打开/移动用户文件。人工边界与参考页面未完控制见 [Dock 验证](manual/Dock验证.md)。

2026-10-30 前轮层序阶段：**122 项（21 单元 + 101 集成）**、fmt/check/Clippy -D warnings/release 和完整原生套件退出 0，日志 `output/layers-20261030/full-suite.log`。新增显式 layers 6 项；真实 HWND 检查覆盖兄弟顺序/视觉输入成对、重叠标题、点击保持、隐藏重建、临时拖出接收面、设置保存与撤销、默认恢复，无变化的 100 次检查不重排。五页设置的草稿/按钮/默认/DPI/取消和六轮资源保持通过。正式启动前与运行中 77 项原生属性保持一致。步骤与人工限制见[盒子层级验证](manual/盒子层级验证.md)；以下按阶段保留历史记录。

- `integration/`：应用流程与适配边界的集成测试，已通过 Cargo 的 `[[test]]` 显式注册测试入口。
- `fixtures/`：测试专用输入、示例配置等数据，不放入用户真实桌面文件。
- `manual/`：Windows 10、Wallpaper Engine、多显示器等真机测试步骤与结果。

Rust 模块内部的单元测试可与源码放在一起，使用 `#[cfg(test)]`；本目录集中管理独立测试材料。

滚动测试包含分数行裁剪/点击、连续/反向/小幅滚轮、四档帧率和旧配置默认值。`--native-check` 还在实际消息循环中对比旧 WM_TIMER 与 30/60/90/120 档，输出帧间隔和绘制耗时，并检查 24 次取消句柄释放、隐藏停止、旧帧拒绝、单条待处理帧和空闲无帧。此检查仅驱动本程序合成项目；数据是 UI 提交速度，不能替代高刷新率屏幕或 Wallpaper Engine 的视觉验收。当前主/副屏系统报告为 60/59Hz，用户已确认 60/120 菜单切换与滚动正常。

`cargo test` 运行显式注册的 `integration/contracts.rs`，覆盖完整项目命中、透明度与穿透独立、折叠释放区域、屏幕变化布局恢复。`cargo run -- --native-check` 在当前桌面创建原型、检查实际几何和资源计数后退出；不重启 Explorer、不更改壁纸、不隐藏图标。

排序/视图扩展前共 69 项自动测试：18 项源码内单元测试覆盖拖放语义、Unicode 多来源路径交换、CIDA 父子 PIDL 和混合项目往返、畸形/重叠数据拒绝、完整 CIDA 优先于部分文件列表、混合选择仅链接、移动回执/取消、规则输入校验与重新分类、桌面图标状态守卫及恢复失败重试、恢复协议原状态保留/解除/无效输入、启动命令校验；独立集成测试共 51 项：contracts 11、files 14、windows_resources 3、shell_worker 4、workspace 6、icon_cache 4、catalog_feed 4、launch 2、history 3。覆盖命中/布局、分类/目录安全、选择同步、原生监听及动态根目录、配置备份和完整工作区（含修改后规则与快捷键偏好）重载、schema=1→2 迁移、资源释放、慢 Shell/扫描退出隔离和混合文件/系统项目的批量归属原子性；含对话框 DPI 往返、小视口滚动、全工作区图标预算及 GUI 子系统/重定向输出。

2026-10-30 选择与撤销变更：69 项自动测试通过；history 的 3 项验证选择/整理顺序、偏好保持、空操作、容量与失败原子性。新增 workspace/checks/undo.rs 原生检查，实际 HWND 的 Ctrl+Z、无焦点与非快捷键拒绝、框选合并、整理/布局、删除窗口焦点衔接、目录延迟选择均通过，夹具文件保持原字节。证据 test/output/undo-20261030/native.log / result.json；该轮并非重跑所有无关原生检查。用户确认选择和整理撤销正常，细分人工范围见 manual/桌面兼容验证.md。

前轮整套验证为 test/output/verify-launch-20261029.log：当时 64 项及全部原生检查通过。GUI exe 可能让 PowerShell 提前继续，verify.ps1 现对每个原生进程使用 Start-Process -Wait，检查实际退出码及非空输出，不依赖旧 LASTEXITCODE。launch-default.json 另验证无运行模式的真实工作区 smoke，launch-before/after.json 验证图标恢复；launch-icon-guard.json 的六种恢复保护检查再次通过，不在默认脚本中自动修改图标。

只读诊断新增 --running-status；launch 测试已覆盖 JSON 输出。test/output/verify-observation-20261029.log 为该变更后的 fmt/check、64 项测试、Clippy 和 target/validation release 构建通过记录。此轮保留用户正在运行的 target/release 实例，没有再次运行会创建工作区的整套 -Native。真实 Explorer 重启另在用户一次性授权后完成，窗口/托盘自动恢复和人工交互确认见 [桌面兼容验证](manual/桌面兼容验证.md)。

`measure-resources.ps1 -MainProcessId <编号>` 对现有 release 主进程只读采样，默认 600 秒/15 秒间隔；主进程退出即停止，不自行重启。记录进程创建时间以防 PID 复用，输出 metadata/samples/completion；采样期间不改变盒子或系统。完成后 `summarize-resources.ps1 -Path <test/output 下的输出目录>` 生成 summary。CPU 同时报单核和整机百分比；GPU 使用区间最忙引擎，异常/缺失不是零，显存不能跨进程直接相加。最新 10 分钟数据、计数异常和限制见 [资源采样记录](manual/资源采样记录.md)。

扫描阶段日志 verify-catalog-shutdown-20261029.log 为当时 62 项及原生通过。catalog_feed 使用受控阻塞的 FileCatalog 与原生监听，验证退出不等扫描、无迟到通知/剩余任务、同线程资源释放、换根目录拒绝旧结果及取消不提交半截成功；不访问真实慢盘或网络。windows_resources 另验证 12 轮监听创建/关闭最终回收句柄。配置保存退出仍等待最终写入，不能据此宣称所有存储挂起均无退出延迟。

icon_cache 测试使用内存合成像素，验证 40 个盒子共用预算、全局/单盒条目限制、按实际 Vec 容量计费、最近使用淘汰、所有者销毁释放和请求抑制。--native-check 通过 runtime/icon_check.rs 驱动实际 State/ShellWorker 路径：6 个项目争用单图标容量，100 次静止检查不重复请求，展开可重试，旧代次被拒绝，释放后预算为零；不访问文件、不注入全局输入。该阶段日志为 test/output/verify-icon-budget-20261029.log。

`fixtures/sample-desktop` 只含项目自建的 3 个顶层项目和一个嵌套文本，适用于 `--preview-directory`。涉及删除/移动的自动测试严格限定在各测试独有的 `test/output/` 子目录，清理前校验绝对路径。

`verify.ps1` 运行格式/编译/测试/Clippy/release 构建。依赖已缓存时加 `-Offline`。`-Native` 额外验证原型窗口/输入区域、原生表单、系统图标、只读系统项目枚举、样例预览、多盒子生命周期、OLE 协议及工程夹具真实复制/移动。验证会创建短时本程序窗口，未包含 Explorer/壁纸重启等需要额外授权的动作。

`--dialog-check` 创建实际命名/设置/规则表单，在本程序隐藏窗口上模拟 96/120/144/192/288 DPI 通知，核对坐标、字体、输入/选择/勾选保持，小视口中末尾按钮与顶部可达，并重复六轮检查 GDI/USER。另短暂显示一个不激活的小窗口，验证显式显示入口。脚本用 `Start-Process -WindowStyle Hidden` 启动此检查，防止控制台隐藏参数再次导致首个表单不可见。`--dialog-preview` 供人工依次操作三个表单，不提交任何草稿；当前双屏同为 150%，真实混合 DPI 仍未验证。

`--workspace-check --config test/output/check.json` 对实际窗口执行六轮创建、重命名、归属、移除，检查 HWND 已销毁并恢复模型；覆盖 OLE 标题/折叠拒绝、选择/撤销/展示、后台备份及桌面归属。现在还测试自己进程、自己控制窗口拥有的真实解散确认框，回送 No/Yes 并验证默认 No；不向其他程序注入输入、不打开或移动源文件。检查结束清空图标缓存，图标数为 0 不代表图标检查失败。

`--transfer-check` 在工程 `test/output/ole-transfer-*` 内创建独有临时目录，通过原生目录目标复制/移动自建文件，验证内容和源路径状态；另将自建文件与“此电脑”混合拖放到原生目标，验证生成两个 .lnk、各自目标正确且源文件不变。清理前解析路径并确认仍是指定输出目录的直接子目录。它不接受用户路径，也不使用用户真实文件，不打开链接。此检查验证系统数据交换，不代表鼠标手势通过。

混合拖放完整验证日志为 test/output/verify-shell-drag-20261029.log（57 项及原生检查通过）；最终内存边界修正后，再次通过 Clippy、OLE 单元测试、release 和原生传输/工作区检查，见 shell-drag-final-transfers.json / shell-drag-final-workspace.log。workspace-check 现在验证混合归属、未知系统项目整组拒绝、目录拒绝与 DragLeave 不改变归属。用户另确认“此电脑 + 拖放样例.txt”一起换组与 Esc 正常；这不代表拖往外部应用的鼠标手势已通过。

人工结果见 [桌面兼容验证](manual/桌面兼容验证.md)。已获得用户对完全透明输入原型显示/选择、分类标题栏换组及 Esc 取消、Ctrl+Alt+D 显隐、托盘打开设置与停用后重新启用的正常反馈；另确认实时壁纸、空白右键穿透、普通应用覆盖、60/120 切换及连续滚动正常。空白左键/滚轮、目录/外部应用拖放、规则编辑器和其余兼容场景仍需逐项验证。

测试产生的临时输出统一放在 `test/output/`，不纳入版本控制。

2026-10-30 前轮原生桌面阶段：自动测试 96 项（21 单元 + 75 集成），含本地备份 9 项、原生桌面归属/目标边界、原生源数据与回执隔离、后台定位/边界预检的生命周期。完整验证脚本新增只读桌面接口/边界、原坐标定位往返及 `native-desktop.ps1` 的真实桌面启动前中后属性比对。临时接收面在重绘后排除本机 77 项原生图标/文字，保留原生目录目标；真实鼠标仍待验。最终证据 `output/native-desktop-20261030/final-suite.log`，操作步骤与限制见 [原生桌面与拖出验证](manual/原生桌面与拖出验证.md)。旧隐藏/恢复守卫只保留显式诊断，当前工作区保留真正原生桌面。

`--shell-items-check` 只读访问 Explorer 实际桌面视图，重复枚举与读取系统项目图标，检查 GDI/USER 无增长；本机得到回收站、控制面板、此电脑。用户确认三项可见、双击此电脑可打开及停用/退出后原图标恢复。系统项目变化通知只确认已注册，实际增减和回收站状态更新未验证。workspace-check 另验证暂时读取失败后恢复不会意外显示用户先前隐藏的盒子。

workspace-check 还覆盖双表面显隐、隐藏后宿主恢复、隐藏 OLE 拒绝、停用/重新启用、模拟启动项写入失败回滚及已注册快捷键的释放/重新注册。所有启动项测试均使用模拟实现或纯命令解析，不写真实注册表。托盘注册成功不代表人工菜单已验收。

`--desktop-icons-check` 是单独显式运行的检查：6 轮短时隐藏/恢复真实系统图标，校验停用及 Drop 后恢复进入检查前状态；不移动文件、不重启 Explorer、不写启动项。它不包含在 verify.ps1 的默认 -Native 中。本机已通过，日志 test/output/desktop-icons-check-20261029.json。真实工作区 smoke 前后只读诊断也验证图标可见状态恢复；无法替代异常退出或 Explorer 重启测试。

`--icon-guard-check` 单独验证独立恢复进程：初始显示/隐藏，各测试正常退出、结束自己创建的主进程、停用并改变状态后结束。六种已全部通过，进入和结束时图标状态一致。测试仅改变瞬时可见性，不改注册表、不重启 Explorer、不改任何桌面文件；不包含在默认 -Native 中。该证据不覆盖同时结束整个进程树或真实 Explorer 挂起。


2026-10-30 排序/视图阶段：共 77 项测试通过，新增显式 `presentation` 入口 8 项。完整 fmt/check/test/Clippy/release 和原生套件见 `output/presentation-20261030/native-suite.log`。`verify.ps1` 可加 `-ReleaseTargetDirectory target/validation` 独立构建；`-Native` 仍需单实例锁空闲。原生 `workspace/checks/presentation.rs` 检查六档真实窗口区域、按视图/DPI 图标尺寸、Ctrl+滚轮和撤销、固定、隐藏恢复及目录内部 OLE 排序，外部同路径无修饰键仍拒绝；文件字节不变、不注入全局输入。第一轮测试把 Shift 当 Ctrl 发送导致失败，修正测试常量后整套重跑通过。实际菜单/拖动及壁纸交互仍待人工验收。

2026-10-30 最新续作：**103 项（21 单元 + 82 集成）** 全部通过，显式新增 `native_references` 7 项；完整 fmt/check/test/Clippy -D warnings/release/原生套件退出 0，证据 `output/native-reference-20261030/final-suite.log`。`--workspace-check` 另以模型注入缺失验证真实维护窗口、灰度原因、恢复回原生归属和解散清理，夹具原文件不变。`--native-filter-check` 已加入 `verify.ps1 -Native`：两种 Windows 原生视图验证过滤/选择/Refresh 和假 WorkerW 隔离，未替换真实桌面。

额外 `--native-filter-preview --smoke-test` 退出 0，但离屏白底 `background_preserved=false`，不是透明通过；`--native-system-view-check` 的 3 个系统项目只呈现 2 个，退出 1，未加入默认套件。两项退出前均核对实际原生属性和所有位置。release 日志 `preview-release.json`、`system-release-error.log`；来源/限制/人工步骤见[原生过滤视图试验](../archive/legacy-v1/docs/原生过滤视图试验.md)。

2026-10-30 最新吸附阶段：**111 项（21 单元 + 90 集成）** 及完整 fmt/check/Clippy/release/原生套件退出 0，日志 `output/native-system-20261030/final-suite.log`。显式新增 `snapping` 8 项；工作区检查增加实际 WM_LBUTTONUP、HWND 网格/折叠边界、单步撤销及 Alt/固定分支，未注入全局输入。详见[吸附验证](manual/盒子吸附与网格验证.md)。

独立 `--native-direct-view-check` 以 SHCreateShellFolderView 创建新的默认原生视图，自有只读宿主过滤当前系统三项，3→2→3、仅可见项选择、回调释放、原桌面属性/位置不变通过。release `direct-release.json` 同时明确 `background_preserved=false`；分层 WM_PRINT 仍覆盖背景，不能作为 Wallpaper Engine 或原生视觉兼容通过。新命令没有加入默认套件；旧 IExplorerBrowser 路径的缺项失败仍保留，见[试验记录](../archive/legacy-v1/docs/原生过滤视图试验.md)。

2026-10-30 最新快捷键/设置阶段：**116 项（21 单元 + 95 集成）**、完整 fmt/check/Clippy/release/原生套件退出 0，证据 `output/shortcuts-20261030/full-suite.log`。显式新增 shortcuts 5 项。表单检查增加目录树四页、隐藏页不显示、HOTKEY 值随 DPI 保持、实际保存重复拒绝/默认恢复/取消；六轮后 GDI 4→4、USER 1→1。

工作区检查自建隐藏窗口占用 Ctrl+Alt+Shift+F24，验证冲突保留旧组、F21/F22 暂存释放；备份冲突前拒绝和真实自定义备份往返、四动作映射/显隐启停分派、互换复用、录入期抑制及不同键值的迟到消息拒绝。所有注册由本进程拥有并释放，不注入全局键盘，不写启动项。硬件按键、打开设置/备份快捷键的真实手势与视觉未人工验收。操作见[分层设置与快捷键验证](manual/分层设置与快捷键验证.md)。
