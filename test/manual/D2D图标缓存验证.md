# D2D 图标缓存验证

2026-10-30，M0 绘制开销增量；SD-16 未通过。

## 改动

已有 Shell 像素缓存之外，原 D2D 路径每次绘制都重新 CreateBitmap 并传入同一份像素。新增当前目标独占的位图缓存，正常和灰度图分开缓存；命中时直接 DrawBitmap。缓存持有不可变 Rc 图源，防止地址复用导致旧图错配，也阻止缓存期间通过 Rc::get_mut 原地改像素；源图替换获得新身份。

每个目标最多 128 项，计费上限 2 MiB，保守计入源 Vec 容量及 D2D 像素成本；正常/灰度共同引用时重复计费。该值不代表驱动/对象元数据或整个进程内存上限。超大图仍可绘制但不驻留。LRU 处理预算压力；帧开始时清除没有外部拥有者的图源，含正常/灰度成对引用。目标、字体/DPI 资源重建或渲染失败会清除该目标缓存；无 TLS 或进程级静态 COM 缓存。

## 自动证据

真实 D2D 绘制测试中，同一红色图源跨 20 张输出 DIB 绘制，上传 1 次、命中 19 次，输出像素一致。灰度、蓝色替换图源分别创建新位图；字号触发目标重建及显式 reset 后重新上传。小预算测试验证 LRU、超大图不驻留、清空外部图源后计费归零；灰度双引用能正确退休，缓存期间不能原地改源像素。

预览 smoke 输出增加 d2d_bitmap_cache_before_teardown，记录当前目标在销毁前的创建/命中次数、项数和计费字节。计数随目标重建重置，不是全进程累计，更不是呈现帧率。

## 仍需验证

多窗口总缓存预算、极端大图/多图导致的缓存抖动、实际呈现延迟和输入延迟、长时间资源回落仍待测。DC target 仍为软件桥接，不能据此声称硬件合成或 Windows 原生性能达标。动态壁纸/混合 DPI 的人工视觉、M1 整体接管与完整迁移仍未完成。

最终版本运行方式：

```powershell
.\target\d2d-icon-cache\release\desktop-organizer.exe --self-draw-grid-preview test/fixtures/sample-desktop --config test/output/d2d-icon-cache/manual.json
```

## 最终版本与实际进程证据

245 项测试（54 单元 + 191 集成）、fmt/check、Clippy -D warnings 和 Release 构建通过，日志 test/output/d2d-icon-cache/verify.log。SHA256: 9CF3FA0034F434465DF5ECCA4B23089C51AE402A8526FA01177386A3EB9CDA6E。

实际 30 文件独立网格 smoke.log 退出 0：6 个可见 Shell 图源，D2D 创建 6 次、命中 30 次、6 个缓存项、计费 248832 字节。测试目录文件哈希未变。--native-check 和完整 --workspace-check 均退出 0，错误日志空，独立夹具完整性通过。原生检查 30 次重绘平均 2532 μs，GDI 4→4、USER 10→10；此为 UI 绘制/上传，不是显示扫描，也不与前一节点采样作确定性速度提升比较。

检查后按原配置恢复 0A549B2A 网格预览，当前人工问题仍对应该版本。未重启 Explorer/壁纸或修改系统设置。
