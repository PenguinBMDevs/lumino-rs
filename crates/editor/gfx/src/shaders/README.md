# gfx 着色器说明（滚动音符族）

> 这些内容原先以长注释写在 `onion_note.wgsl` 里。为守住「单文件 ≤600 行」的硬线，
> 完整背景迁到本文，shader 内只保留**必要短契约**。代码语义未做任何改动。

## onion_note.wgsl — 统一全量音符渲染（洋葱皮 + 主音轨一体）

### 数据模型

GPU buffer 持有**所有轨全部音符**：`NoteInstance.border_width` 低 16 位 = 每侧边框
像素宽（生产值 1 ⇒ 每侧 2px），高 16 位 = `track_idx + 1`。「哪个轨是主音轨」由
`ViewState.current_track` uniform 低频更新（切轨**零重传**）。着色器内：

| 轨道身份 | 颜色 | 深度区 | 几何 |
|---|---|---|---|
| 主音轨（`track_enc == current_track`） | 强制主轨蓝 `MAIN_TRACK_COLOR` | 主音轨区（最前） | 正常 quad |
| 静音且非主音轨 | — | — | 退化为视口外同一点（零面积，不产生片元） |
| 非主音轨且洋葱皮开关关闭（`ViewState.onion_visible == 0`） | — | — | 同退化（零面积） |
| 其余（洋葱皮） | 实例固化的调色板色 | 洋葱皮区（PFA 反向 start_tick 深度） | 正常 quad |

`ViewState.onion_visible`（2026-11-04）是工具栏的洋葱皮全局开关：关闭时**只画主音轨**，
GPU 常驻实例数据不卸载、段表不失效，重新打开只需把该 uniform 字写回 1 ⇒ 零重传、
即时生效（用户硬约束：GPU 模式下关闭洋葱皮不卸载数据，只是不显示）。三条顶点入口
（`vs_main` / `vs_direct` / `vs_point`）共用
`common/onion_note_common.wgsl::resolve_track_note` 的同一谓词
`is_main || (onion_enabled(track_enc) && !is_muted)`——判据只有一处实源，
改它即三处同步，不会再出现各路径画面不一致。

`ViewState.onion_first` / `onion_last`（2026-11-05）是**显示范围**：track_enc 闭区间，
`first > last` 表示空区间。工具栏下拉的四种模式（全部 / 上一个 / 下一个 / 指定）由 UI
侧解析成区间（`ui::host::render::onion_skin::range::onion_track_range`），shader 只做
区间比较、**不懂业务模式**。切范围与切开关同理：只写 uniform，数据零重传。
范围只作用于 GPU 实例层；CPU 后端的叠加层由 CPU 光栅器合成，不消费该区间。

### 轨道闸门前移到 compute cull（2026-11-04）

`cull.wgsl` / `cull_vertical.wgsl` 通过 binding 5 也读同一个 `ViewState`（与 render
bind group 的 binding 1 是**同一个 buffer**，零额外显存），用 `track_visible()` 在
裁剪阶段就丢掉隐藏实例。相比「只在 VS 里退化成零面积」，这省掉被隐藏实例的**整趟
顶点着色器**与可见索引写，并让 `indirect` 实例数里不再含它们（cull 成本约 0.10 ns/实例，
VS 约 0.65 ns/实例 ⇒ 大工程关洋葱皮即省一档 VS 时间）。

三条豁免必须保留，否则误杀：

1. **预览哨兵** `border_width == 0xFFFF_FFFF` 恒保留——预览层 `note.wgsl` 不走轨道语义，
   且 `renderers.note` 在产出环境从不调用 `set_view_state`；
2. `current_track == 0`（视图状态未建立：视频导出变体、首帧）**不做任何过滤**，
   保持接入本闸门之前的行为；
3. 主音轨恒保留（主音轨被静音时仍显示，与 VS 同口径）。

**顺序保证**：`SetViewState` 由 UI 在 `Full` 会话**之前**发出（`instance_stream.rs`）——
渲染线程的 drain 在 `Done` 处 `break`，排在 `Done` 之后的消息会晚一帧生效，那样
首帧既没有段表也没有正确的闸门。改这个发送顺序前先读该注释。

与旧 `note.wgsl` 的差异：**无预览哨兵分支**（预览音符走独立渲染器 `note.wgsl`）。
2026-08-07 起顶点输入从完整 `NoteInstance` 改为 `u32` 可见索引。

三条顶点入口（其余语义必须逐字一致，否则各路径画面不一致）：

| 入口 | 顶点输入 | 可见性判定 | 用途 |
|---|---|---|---|
| `vs_main` | 可见索引（cull 产出） | `cull.wgsl` compute pass（含轨道闸门，隐藏实例连 VS 都不跑） | 默认路径 |
| `vs_direct` | `@builtin(instance_index)`（源索引） | 本入口自判（轨道/静音/视口谓词与 `cull.wgsl` 同口径，隐藏实例在此退化为零面积） | 省掉整趟 cull pass（PREF-005） |
| `vs_point` | `@builtin(instance_index)` | 本入口自判 | 亚像素档位点图元（PREF-004 P1） |

### 深度语义：PFA 反向深度 + 有序源索引绘制（2026-12 钢琴卷帘顺序重写）

根因（旧实现）：

1. `cull.wgsl` 每个 workgroup 由线程 0 抢占式 `atomicAdd` 输出槽位，可见实例的
   **输出顺序**由 GPU 调度决定、帧间不稳定；
2. 管线为 `LessEqual` + `depth_write_enabled = true`（见 `constants.rs`），同深度
   「后画者胜」⇒ 赢家随可见缓冲顺序逐帧随机 ⇒ 重叠区描边闪烁；
3. 旧解法把深度设为「区域 + 全局源索引」，实现的是**索引小者（先起/低轨/早事件）
   first-wins**，与 Piano From Above 画家序相反。

现解法（保持当前轨道优先 + 其他图层按 PFA 画家序）：

1. **分层不变**：预览（`note.wgsl` 的 `0.0`，最前）`<` 主音轨区
   `MAIN_DEPTH_REGION_BITS` `<` 洋葱皮区 `ONION_DEPTH_REGION_BITS` —— **当前轨恒
   覆盖洋葱皮**（主轨区整体位模式恒小于洋葱区）。
2. **区内 PFA 反向深度**：`pfa_region_depth(region_bits, start_tick)` 把
   `start_tick` 线性倒序映射到区内槽位（`rank = 槽数 - 1 - min(tick, 槽数-1)`）：
   `start_tick` 越大 bit 模式越小 → 深度越靠前，**后起音符覆盖先起音符**。
3. **同起点决胜**：`start_tick` 相同则深度相同；渲染线程按**源索引升序**发出
   有序绘制（`draw_direct` / `draw_points`，`cull_ranges` 只裁剪候选实例区间），
   `LessEqual` 下「后画覆盖」得到：高轨下标胜出、同轨晚事件序胜出——与 PFA
   `(start_tick, track, event order)` 升序画家序等价。
4. **容量与值域**：每区 `DEPTH_REGION_SLOTS` 槽（约 5.2 亿 tick）；超过槽数的
   起点饱和到区底（确定性）。区域起点取最小正规格数 2^-126，洋葱区顶
   0.25 < 远平面 1.0，全程正规格数、无 denormal、不越远平面。

CPU 孪生与精度契约见 `crates/editor/gfx/src/note_renderer/tests/depth/`。

### 边框判定：屏幕像素空间（2026-10-30，BORDER_PIXEL_SPACE）

旧实现按 UV 边距判边框：

```wgsl
let horiz_margin = 1.0 / half_width_pixels * border_px;   // 已废弃
is_border = uv.x < horiz_margin || uv.x > 1.0 - horiz_margin || …;
```

两个问题：

1. **等号归属不确定**：当填充边界恰好落在某个像素中心（fractional zoom / scroll
   下常见，例如 125% 缩放下 `sx + sw - 2 = 10.5` 正是像素 10 的中心），`uv == margin`
   的判定落在硬件重心插值的末位噪声上。实测同一行、`uv.y` 与纵向边距**逐位相同**
   的 f32（`0.1599999964237213`）的两个实例，一个判填充、一个判边框。
   而 CPU 光栅（`lumino-cpu-onion`）是确定性的「等号归填充」⇒ 出现 1px 边框/填充
   分歧（Step 6b 全像素对比抓到 125% 48 处、150% 36 处）。
2. **无法用固定 UV epsilon 修**：`eps_uv` 的等效像素宽度是 `eps * sw` —— 1e-4 UV 在
   1e6 px 宽音符上等于 100 px，会把整条边框吃光。

现实现：三条 quad 入口把矩形左上角 `rect_min`（屏幕像素）与尺寸 `screen_size` 以
**flat** varying 透传；FS 用 `@builtin(position).xy`（片元中心 = 精确 `x + 0.5`）做
纯像素域比较：

```wgsl
let border_px = f32(input.border_width & 0xFFFFu);
let side_px = border_px * 2.0;
let local = input.position.xy - input.rect_min;
is_border = local.x < side_px
         || local.x > input.screen_size.x - side_px
         || local.y < side_px
         || local.y > input.screen_size.y - side_px;
```

等号（`local == side_px` / `local == size - side_px`）归**填充**，与 CPU
`lumino-cpu-onion::notes::{fill_start, fill_end}` 同义。判定里没有任何插值量
⇒ 与音符宽度无关、没有宽度相关的 epsilon、退化几何下也确定。

回归证据：`crates/editor/gfx/tests/cpu_gpu_parity`（100%/125%/150% 含退化等号几何、
125%+0.3px 半像素滚动、1e6px 超宽音符）—— 全部逐像素严格 0 差异。

### 亚像素档位：点图元直绘入口（PREF-004 P1，2026-10-01）

背景（真机 RTX 2060 / 1920×1080 分段实测）：缩小全景时每帧成本 =
cull `1.39 ms` + draw `11.97 ms`（16M 音符全部可见）。瓶颈不是 cull 的读取带宽，
而是**图元装配 + 小三角形光栅化**（每个音符 quad 只有零点几像素宽，仍要付
4 顶点 / 2 三角形的固定成本）。点图元把「4 顶点 2 三角形」降为「1 顶点 1 点」，
并顺带省掉整趟 cull pass（可见性判定移入本入口），是这一档位唯一能显著压低 `T` 的杠杆。

与 `vs_main` 的差异（其余语义必须逐字一致）：

1. 顶点输入改为 `@builtin(instance_index)` 直接索引源缓冲——点直绘不产出可见索引
   列表（无 cull），渲染侧因此不设顶点缓冲；
2. 落点取音符**长度/键高的中点**（与 quad 的视觉中心一致）；
3. 视口相交 / 静音轨 / 长度 ≤ 0 判定全部在本入口完成，不可见者输出视口外点；
4. 深度公式不变：`pfa_region_depth(region_bits, instance.start_length.x)`（只看
   start_tick）⇒ 与 quad 路径逐位一致，重叠裁决语义不回退；
5. 片元不画描边——亚像素宽度下描边没有物理意义（quad 路径在此时每侧 2px 的描边
   会吃掉整个矩形，整块都变成描边色，反而更失真）。

### VS cull 直绘入口（PREF-005，2026-10-01）

背景：`cull.wgsl` 的可见索引由 workgroup 间抢占式 `atomicAdd` 写入，输出顺序由
GPU 调度决定 ⇒ 重叠片元按**随机深度序**到达，`LessEqual + depth_write` 下无处早拒，
每个片元全额付 FS + blend。实测（RTX 2060 / 1920×1080）：panorama 16M 全可见 =
compute cull `1.60 ms` + draw `13.44 ms`。

本入口把可见性判定搬进 VS，于是：

1. 不再需要 compute cull pass（省掉全量读 + 可见索引写 + indirect）；
2. 同起点顺序由**有序源索引绘制**保证：`draw_direct` / `draw_direct_vertical` /
   `draw_points` 按源索引升序（`cull_ranges` 裁剪候选区间）发出 draw，
   `instance_index` 升序 = 高轨/晚事件后到 ⇒ `LessEqual` 覆盖；跨起点则由 PFA
   反向深度决定；
3. 配合不透明管线（无 blend ROP），early-Z 不再被混合路径拖累。

与 `vs_main` 的差异（其余语义必须逐字一致）：

1. 顶点输入改为 `@builtin(instance_index)`（无顶点缓冲）；
2. 视口相交判定在本入口完成（谓词与 `cull.wgsl` 逐字一致），不可见 / 静音 /
   长度 ≤ 0 一律退化为视口外零面积点（净效果：不产生任何片元）。

**硬约束**：不得在此引入 LOD 剔除（「1px 以下音符仍绘制」，见 `cull.wgsl` 注释）。

## 共享拼装（2026-12，DEBT-22）

横向 / 纵向变体不再各自复制声明与入口，改为编译期 `concat!` 拼装，拼装后的完整
源码才是 naga 校验与 wgpu 创建模块的输入（见 `crate::shader`）：

| 共享文件 | 内容 | 拼进哪些变体 |
|---|---|---|
| `common/note_contract.wgsl` | `NoteInstance` / `CameraUniform` / `ViewState` / `ChunkInfo` 布局、深度常量与 `pfa_region_depth`、取色、角点与 NDC | cull / note / onion_note 全部变体 |
| `common/view_state_gate.wgsl` | `is_muted_track` / `onion_enabled`（按名引用各家族的 `view_state` 绑定） | cull / onion_note（预览不走轨道语义） |
| `common/note_cull_common.wgsl` | 裁剪专属：`CullUniform`、indirect、workgroup 暂存、`track_visible` | `cull` / `cull_vertical` |
| `common/note_common.wgsl` | 音符两方向的共享入口：`vs_main` / `vs_direct` / `fs_main` | `note` / `note_vertical` |
| `common/onion_note_common.wgsl` | 洋葱皮两方向的声明与 `resolve_track_note` | `onion_note` / `onion_note_vertical` |
| `common/infinite_grid_common.wgsl` | 网格相机布局、全屏三角、拍号查询、LOD 淡出 | `infinite_grid` / `infinite_grid_vertical` |

变体文件只保留方向相关部分：`note*` 是投影函数 `note_quad`，`onion_note*` 是投影 +
入口 + 片元（横向像素域描边、纵向 UV 边距），`infinite_grid*` 是 `fs_main`
（纵向另有 `is_c_key` 八度线）。

## 相关文件

- `onion_note_vertical.wgsl`：纵向转置版（瀑布流/纵向卷帘）。**仍使用 UV 边距判边框**
  ——CPU 洋葱皮后端下纵向入口被禁用，故未与横向一起改；这是一处记录在案的不一致。
- `note.wgsl`：主轨/预览层，含预览哨兵分支（`border_width == 0xFFFF_FFFF` → 70% alpha、
  无边框）。
- `cull.wgsl` / `cull_vertical.wgsl`：可见性裁剪，输出可见索引 + indirect 参数。
