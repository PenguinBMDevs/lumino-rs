# UI H 系列：god object 有界切片计划

> 日期：2026-12-05
> 分支：`refactor/ui-h-series`（基线 `d5e75b99`，UI M 系列合并后的 `dev`）
> 关联：`docs/2026-12-04-UI-crate-质量扫描报告.md` §3.2 / §4、
> `docs/2026-11-26-DEBT-10-结构减法与尺寸治理.md` T-30 / T-30b、
> `docs/2026-11-27-DEBT-10-T-30-状态归属表.md`

## 1. 问题与基线

扫描报告把 H2/H3 定义为三个 god object：

| 类型 | 报告基线（12-03） | 本分支实测（12-05） | 私有 helper | DEBT-10 目标 |
|---|---:|---:|---:|---:|
| `Root` | 427 | **428** | **107** | ≤150 |
| `Editor` | 397 | **428** | **47** | ≤390（T-30 修订） |
| `Host` | 314 | **314** | **74** | ≤150 |

> 口径：`python scripts/debt_metrics.py --root . --json` 的 `god_objects`；
> 私有 helper 为 `impl Type` 块内无 `pub` 修饰的 `fn`，由同口径脚本统计。
> `Editor` 从 397 增至 428 的增量来自 12-03 之后的 H4–H7 正确性修复与形状绘制批次，
> 不是本轮引入。

根因在报告 §3.2 已写明：**不是文件没拆，是职责没搬**。文件数已经很多
（`Root` 98、`Editor` 93、`Host` 43），继续拆文件不会降低任何计数。

## 2. 原则

1. **沿用 T-30 已验证的模式**：私有 helper 改为同模块自由函数，首参 `&mut Root` /
   `&mut Editor` / `&mut Host`；不再计入该类型的 `impl` 方法数，也不改变调用顺序。
   T-30 对 `Editor` 的验收口径就是「`impl Editor` 私有 `fn` 为 0」，本轮把同一口径
   推广到 `Root` / `Host`。
2. **公开 API 只在有界切片里迁**：一次一个域（≤20 个方法），迁移状态与行为一起走，
   调用点同片更新；不做「保留同名薄委托」的假迁移。
3. **状态跟着行为走**：方法迁到哪，读写该状态的所有权就归哪；不把状态留在原类型、
   只把函数搬到别处。
4. **不按行数拆文件**：不为凑数字新建空模块；拆分必须能说清「哪一段职责」。
5. **零新增 `allow` / `deny`**：不用 lint 开关换绿；`too_many_lines` 维持 warn-only。
6. **不碰 DSP 只读区、`traits/`、工程文件格式、导出映射**。
7. **每片独立可回滚**：一个提交只做一个切片；验证不过就不进入下一片。

## 3. 切片总表

### 阶段 A：私有 helper 外移（零公开 API 变更，优先执行）

| 片 | 范围 | 迁出方法 | 预期计数 | 风险 |
|---|---|---:|---:|---|
| H-A1 | `root/handlers/sidebar/right_sidebar.rs` 全部 `on_*` | 26 | Root 428 → 402 | Low |
| H-A2 | `root/handlers/editor_action.rs`、`editor_action/shape_ops_menu.rs`、`handlers/sidebar.rs` | 20 | Root → 382 | Low |
| H-A3 | `root/view/egui_chrome/` 的 `plan_*` / `*_model` / 布局助手 | 28 | Root → 354 | Low |
| H-A4 | Root 剩余私有：协作远端、设置同步、视频片段、素材放置、录制、`set_dialog*`、文件对话框 | 33 | Root → **321（仅公开）** | Low–Med |
| H-A5 | `ui-editor/src/interaction/events/{released,pressed,moved}.rs` 及其余交互私有 helper | 47 | Editor → **约 381** | Med |
| H-A6 | `host/event/keyboard.rs`、`render/**` 私有 helper、触摸/画布/消息路由 | 74 | Host → **240（仅公开）** | Med |

阶段 A 完成后三个类型只剩公开 API；这一步不改任何签名、不改调用顺序、
不改消息臂序，验证以现有测试为准。

**阶段 A 执行结果（2026-12-05）**：

| 片 | 提交 | 迁出 | 实测 |
|---|---|---:|---|
| H-A1 | `1f542ba9` | 26 | Root 428 → 402 |
| H-A2 | `2baeefe9` | 20 | Root 402 → 382 |
| H-A3 | `eff92e6c` | 28 | Root 382 → 354 |
| H-A4a | `539553ef` | 22 | Root 354 → 332 |
| H-A4b | `cf852e25` | 10 | Root 332 → 322 |
| H-A5a | `7773b46f` | 24 | Editor 428 → 404 |
| H-A5b | `fc87744d` | 18 | Editor 404 → 386 |
| H-A5c | `f330012d` | 4 | Editor 386 → 382 |
| H-A6a | `19f86f00` | 29 | Host 314 → 285 |
| H-A6b | `58d981bd` | 39 | Host 285 → 246 |
| H-A6c | `ebf9cb78` | 6 | Host 246 → 240 |

- `impl Root/Editor/Host` 私有 `fn`：Root 107 → 0（`from_params` 为构造函数，
  不算 helper，保留）、Editor 47 → 0（`Default::default` 属 trait impl，不计）、
  Host 74 → 0。
- 计数：Root 428 → **322**、Editor 428 → **382**、Host 314 → **240**；
  合计减少 226 个方法。
- 公开 API 未变：所有移动只涉及私有方法，调用臂序、提前 return、脏区 take 时机、
  渲染顺序均未改。
- 单测调用点同步：`host/event/keyboard.rs` 的 7 个无 self 判定函数改为直接调用
  自由函数，测试模块改用 `use super::*`。

> 注：`Root::from_params` 与 `Editor` 的 `Default::default` 是构造/trait 实现，
> 按「状态与行为归属」保留在类型上，不为凑 0 而外移。

### 阶段 B：公开 API 有界迁移（T-30b）

| 片 | 范围 | 做法 | 预期 |
|---|---|---|---|
| H-B1 | `Host` 对话框门面 52 方法 | 22 个纯转发 + 9 个查询先改走 `root()` / `update_root()`；21 个带逻辑的下沉 `Root`；`apply_tempo_max_bpm` / `update_progress` 走消息路由的保留 | Host 314 → 约 210 |
| H-B2 | `Editor` 配置 / 播放 / 剪贴板域 | 每片 ≤20 个公开方法，状态类型长出行为；调用点同片更新 | Editor 每片 −10~20 |
| H-B3 | `Root` 对话框开关 23 方法 | 开关与 `dialog_type` 的对应关系移入 `RootState`，Root 只保留派发入口 | Root 每片 −20 左右 |
| H-B3a | 15 个纯 `(open: bool)` 开关 | 已合并为 `Root::set_dialog_open`，映射进 `RootState` | 350 → 336 ✅ |
| H-B3b | 4 个数据类注入方法 | 待做：素材删除 / BPM 上限 / 端口音色库 / 自动保存恢复 | Root −4 左右 |

> H-B1 的 `update_root` 不是又一个门面：它只有「执行一次 Root 变更 + 置脏 + 请求重绘」
> 一个职责，替代 52 个同构转发；带返回值的签名用 `update_root<R>` 保留原有语义。

**H-B1 执行结果（2026-12-05）**：

| 片 | 提交 | 内容 | 实测 |
|---|---|---|---|
| H-B1a | `9671430c` | 22 个纯转发删除，新增 `host::{update_root, update_root_if_changed, invalidate}` | Host 240 → 218 |
| H-B1b | `08515859` | 9 个查询改走 `root()`；工程标记/工程设置查询落到 `Root` | Host 218 → 209，Root 322 → 328 |
| H-B1c | `b81be7dc` | 18 个带逻辑方法下沉 `Root`；新增 `status`/`shape_drawer`/`brush_settings` 子模块 | Host 209 → 191，Root 328 → 342 |
| H-B1d | `955c031f` | apply 16 个纯转发 + 视频导出 5 个方法下沉；删除 `host/dialog/video.rs` | Host 191 → 170，Root 342 → 350 |
| H-B1e | `62f7725b` | 混音台 6 + 协作 4；新增 `update_root_redraw`（只重绘不置脏） | Host 170 → 160 |
| H-B3a | `1d15801a` | 15 个纯开关合并为 `Root::set_dialog_open`，映射移入 `RootState::apply_dialog_toggle` | Root 350 → 336 |

- `Host` 只保留 3 个对话框方法：`set_settings_dialog_open`（`last_midi_devices_scan`
  是 Host 字段）、`apply_tempo_max_bpm` / `update_progress`（必须走消息路由）。
- `dialog/state.rs` 从 52 个方法降到 3 个；`state/tests.rs` 的历史投影测试随
  `history_kind` 迁到 `root/editor_ops/dialog/tests.rs`。
- 零调用的 `Host::set_custom_precision` / `Host::set_collaboration_dialog_open`
  / `Host::open_collaboration_dialog_with_state` 随 H-B1 删除（原本没有任何调用点）。
- 失效契约收敛为三种：`update_root`（改 Root + 置脏 + 重绘）、
  `update_root_if_changed`（值变了才失效）、`update_root_redraw`（只重绘，
  用于远端音符批次等高频路径，禁止顺手置脏）。
- **Root 在阶段 B 期间允许临时上升**：H-B1 把 18+21 个行为随状态下沉，Root 峰值 350；
  H-B3a 收口 15 个开关后回到 336。这不是指标倒退，是「先归位、再减法」的顺序。

### H-B2 盘点（2026-12-05）：Editor 不是门面，按域迁移

`impl Editor` 的生产方法共 **382** 个，分布在 94 个文件，单文件最多 18 个——
没有 H-B1 那种「一个文件 52 个同构转发」的结构，不能靠删门面收口，必须逐域判断
「状态类型是否应该长出行为」。实测前列：

| 方法数 | 文件 | 形态 | 迁移判断 |
|---:|---|---|---|
| 18 | `interaction/shape_compose/ops.rs` | 形状组合会话 | 会话状态已独立，方法可随状态下沉；需先确认调用点 |
| 13 | `impls/config.rs` | getter/setter/委托 | `set_tool` 是跨字段事务（55 行），不能机械外移；其余小 setter 可随 `EditorState` |
| 13 | `interaction/text_tool/tool.rs` | 文本工具会话 | 随 `text_tool` 状态类型下沉 |
| 11 | `interaction/tools/area_paint.rs` | 区域着色会话 | 随 `shape_tools.area_paint` 下沉 |
| 10 | `interaction/shape_bake_placement.rs` | Bake 放置态 | 随 `shape_tools.bake_placement` 下沉 |
| 8 | `clipboard/paste.rs` | 剪贴板 | 需要独立 `ClipboardState`，涉及 Domino 互粘 |
| 8 | `impls/editor_impl/history.rs` | 历史委托 | 已部分在 `HistoryView`，剩余是提交时机 |

建议切片顺序（每片 ≤20 个方法，且必须先写调用点清单）：

1. **H-B2a**：`shape_tools` 会话三件套（area_paint + bake_placement + slice_cut），
   共约 20 个方法，状态已独立，风险低；
2. **H-B2b**：`impls/config.rs` 的小 setter（`set_fill_enabled` / `set_fill_division` /
   `set_min_note_division` / playback key colors / domino flag），`set_tool` 保持不动；
3. **H-B2c**：`clipboard/paste.rs` + `copy`，先抽 `ClipboardState` 再迁调用点；
4. **H-B2d**：`text_tool` / `line_tool` 会话，需与绘制预览一起验证。

> 2026-12-05 本轮只完成盘点，不动 Editor 代码：Editor 被 `ui`、`runner` 与大量测试
> 直接调用，盲目迁移会把「拆骨」和「改行为」混在一个提交里，回滚时无法区分。

> **2026-12-05 复核（阶段 E 之后）**：B2a 的 area_paint / bake_placement / slice_cut
> 方法都同时读写 `editor_state` 与 `shape_tools`；下沉成 `impl <StateType>` 需要把
> `&mut Editor` 传进去，形成同一对象的双重可变借用，拆参数又会把六个域重新拉平。
> 这与 H-B1 删除 Host 门面时的结论相同：**公开 facade 保留，私有 helper 已经外移**。
> 后续若继续 B2，必须先设计跨域事务的入参结构（例如显式的 `&mut` 分域 bundle），
> 不在本轮盲目迁移；`set_tool`（55 行、跨 6 个域）同理保持不动。

> **2026-12-05 设计落地**：跨域入参形态与迁移顺序见
> `docs/2026-12-05-UI-B2-跨域事务入参设计.md`。结论：单域方法走 Pattern A（可减计数），
> 跨顶层字段走 Pattern B（公开 facade 保留，只拆自由函数）；B2b1 起逐片执行，
> 设计稿落地时本轮不改 Editor 代码。

> **2026-12-05 B2b1 完成**：`set_fill_enabled` 与 Domino 开关/字段迁入 `EditorState`，
> `Editor` 378 → **375**；调用点全量替换、行为不变。提交 `03d96cd3`。
> 下一片 B2b2（`notes_changed` 三方法）先盘全部调用点，再按同口径迁移。

> **2026-12-05 B2b2 复核否决**：`mark_notes_changed` 同时负责置脏与空间索引缓存失效，
> 迁走字段会把状态与行为拆到两个类型；只迁 getter/clear 属计数游戏。三方法整体保留在
> `Editor`，记录见 B2 设计稿 §8.2。下一片转 B2d1（文本工具纯状态方法）。

> **2026-12-05 B2d1 完成**：文字工具 4 个纯状态方法迁入 `TextToolState`，
> `Editor` 375 → **371**；`set_text_params` 因 ab_glyph 单位换算保留 facade。
> 提交 `156353f4`。下一片 B2d2（`cancel_text_tool` / `confirm_text_tool`）先列字段清单。

> **2026-12-05 H-B2 收口**：B2d2 / B2a / B2c 复核后否决——`cancel_text_tool` /
> `confirm_text_tool` 跨 data/history/shape_store/渲染缓存；形状三件套调用图横跨 5~9 个
> `Editor` helper 且无 >100 函数；剪贴板没有可抽的长期状态。B2b1 + B2d1 为实际执行片，
> `Editor` 378 → **371**。逐条理由见 `docs/2026-12-05-UI-B2-跨域事务入参设计.md` §8.4–§8.7。

### 阶段 B 追加：函数长度硬限（DEBT-10）

H-B1 审计顺带发现 runner 侧两个函数超过 100 行硬限，先修硬限再做下一片：

| 片 | 提交 | 内容 | 结果 |
|---|---|---|---|
| H-B4 | `90ac9aa3` | `apply_dialog_result_to_ui` 104 → 分派 + 具名自由函数 | `functions_over_100` 10 → 9，RunnerInner 266 → 264 |
| H-B5 | `6931ebe3` | 提取 `midi_notes_for_track`（释放力度配对） | `build_midi_export_data_from_editor` 105 → 86，9 → 8 |

剩余 8 个 `>100` 函数全部超出可改范围：DSP 只读区 4 个（`limit_block` /
`to_gpu_stages` / `spawn_voices` / `apply_cc`）、i18n 数据表 2 个、导出音频链路 1 个
（`dispatch_event`）、midi-io 解码 1 个（`decode_mp3_bytes`）。按 AGENTS 规则
「i18n 表是数据」且 DSP/导出音频为只读区，**不再动**。

### H-B3b 决策：不做

计划里列了「4 个数据类对话框注入方法 → Root −4」。实测后否决：
`set_material_delete_dialog(index, name)` / `set_tempo_max_bpm_dialog(bpm)` /
`set_port_soundfonts_dialog(map, max_port)` / `set_autosave_recover_dialog(path, modified_at)`
都携带载荷。要删掉它们只能（a）把 `RootState` 升为 pub 让调用方直接写字段，
或（b）做运行时分派的 `open_dialog_with(ty, payload)`。前者暴露 38 个字段，
后者把类型检查换成运行期 panic。**4 个方法的收益不值得拿类型安全换**——记录在案，
不再按原计划执行。

### H-B6：零调用点公开方法（已执行）

逐方法核对全仓引用（含宏、测试、runner）后删除 **17 个死 API**：

| 类型 | 删除 | 计数 |
|---|---|---:|
| `Host` | `clear_playback_midi_output` / `has_playback_manager` / `separate_render_stats` / `has_notes_changed` | 160 → 156 |
| `Root` | `state_mut` / `open_collaboration_dialog_with_state` / `set_editor_canvas_offset` / `recording_state(_mut)` / `set_collaboration_dialog_open` / `update_remote_note` / `set_custom_precision` / `apply_egui_menu_action` | 336 → 327 |
| `Editor` | `cycle_auto_scroll_mode` / `auto_scroll_mode` / `selection_assign` / `pending_insert_rect` | 382 → 378 |

- 误报排除：`velocity_panel_message` / `editor_button_message` / `text_tool_message` /
  `piano_roll_context_menu_message` 等 mapper 由 `push_always!` 宏以 ident 调用，
  文本扫描看不到调用点，**未删**。
- 停放特性保留：`waterfall.rs` 的 `generate_texture_waterfall` / `force_waterfall_regen`
  / 三个 getter 无调用方，但文件内已注明「该叠加层尚未接线 / 供未来按需重生成」，
  属有意的停放 API，不在死代码清理范围。
- 删除后由编译器复核宏与关联调用；`cargo clippy --workspace --all-targets` 通过。

### H-C1 决策：不拆 `ShellActions`（T-30 例外）

实测 `ShellActions` 51 个字段的消费方式：`plan_egui_blurs`（3 通道）、
`plan_egui_before_canvas`（**17** 通道）、`plan_egui_after_canvas_chrome`（7）、
`_dialogs`（6）、`_prefs`（10）、`_timeline`（6）、`_toolbar`（3）。
消费端按**绘制阶段**分组，不是按域；`before_canvas` 一帧同时跨
titlebar / menu / dialog / project / 编辑按钮 / 力度面板。按
transport / dialogs / panels / canvas 拆包会让每个 planner 同时持有多个 bundle，
并把 `push_*!` 宏的 `$actions:ident` 改造成 `$bundle:ident + $field:ident`——
消费者变复杂、宏变复杂、收益只有字段计数。

按 AGENTS 的「纯 DTO 必须注明为什么这么宽」例外处理：在结构体文档里写明
「一字段一通道 / `take` 唯一构造点 / 消费按阶段 / 通道覆盖有守卫」。
`RootState`（38 字段）同属状态快照 DTO，按同一口径处理，不再单开拆包。
逐字段的消费者/生命周期归属见 `docs/2026-12-05-UI-C2-RootState归属表.md`；
归属表同时约定了「新增字段先登记」与「不得回流 Root」。

### 阶段 C：宽状态收口

| 片 | 范围 | 目标 |
|---|---|---|
| H-C1 | `ShellActions` 51 字段 | **不拆**：按绘制阶段消费，拆 bundle 反而提高耦合；按 DTO 例外在结构体文档写明理由 |
| H-C2 | `RootState` 38 字段 | ✅ 归属表完成，同样按 DTO 例外**不拆包**：`docs/2026-12-05-UI-C2-RootState归属表.md` |

### 阶段 D：App 层收口（F1）

| 片 | 范围 | 产出 |
|---|---|---|
| H-D1 | App 层收口（F1） | 设计文档：Action 规则、谁持有窗口/设备/后台任务、迁移顺序与回滚点；本轮**只写设计**，不改代码 | ✅ `docs/2026-12-05-UI-D1-App层职责边界.md` |

D1a~D1e 按设计稿逐片执行。

- **D1a 已完成**（2026-12-05）：MIDI / WinMM 设备枚举移交 Runner，Root 只留请求位；
  多窗口结果注入走 `DialogManager::apply_*_all`；提交 `6a992712`。
- **D1b 已完成**（2026-12-05）：路径对话框任务改为 Root 队列 + Runner 起线程，
  结果按发起窗口注入；提交 `e2f80e05`。
- **D1c 已完成**（2026-12-05）：素材扫描 / 导入移交 Runner，`MaterialImportOutcome`
  与导入流程移入 `right_sidebar::material`；素材重命名/删除登记为 D1c2。提交 `deed4e9d`。
- **D1d 已完成**（2026-12-05）：图片转 MIDI 转换移交 Runner，Root 零线程、零接收端；
  提交 `ae758983`。
- **D1c2 已完成**（2026-12-05）：素材重命名/删除的阻塞 IO 移交 Runner 串行队列；
  提交 `744cbb81`。
- **D1e 已完成**（2026-12-05）：`host::invalidate` 成为「置脏 + 重绘」唯一入口，
  23 处两件套收敛，守卫测试 `invalidate_pairs_do_not_reappear` 冻结规则。
  提交 `87edd54a` / `689dd5ee` / `1617ef0e`。

### 阶段 E：长尾 L1

| 片 | 范围 | 目标 | 状态 |
|---|---|---|---|
| H-E1 | 13 个 `>100` 测试函数 | 按 T-41 拆到单测试 ≤40 行，不动生产代码 | ✅ 指标 `test_functions_over_100` 13 → 0 |
| H-E2 | `dialog` 的 `unreachable!` | 改为显式错误路径 + 回归测试 | ✅ `c7842d54`（metadata 返回 Option，2 条回归测试） |
| H-E3 | 平台 SAFETY 注释缺口 | 逐条补「为什么安全」的说明 | ✅ `e1a5d66d`（32 处 unsafe，检查器 missing=0） |

E1 逐片（全部 ≤40 行，断言与日志逐条保留）：

| 文件 | 原行数 | 拆后主测试 | 提交 |
|---|---:|---:|---|
| `ui/.../midi_output/cc.rs` | 128 / 105 | 27 / 26 | `aa018bc6` |
| `ui-editor/.../pending_copy/copy_flow.rs` | 115 | 27 | `4477e4d6` |
| `ui-egui/tests/chrome_bands.rs` | 113 | 10 | `9b00a744` |
| `ui-egui/tests/first_screen_bands.rs` | 109 | 11 | `7226d279` |
| `ui/.../egui_chrome/tests/settings_page.rs` | 109 | 8 | `55c9ac31` |
| `ui-editor/tests/flow/batch.rs` | 106 | 23 | `5bed13ed` |
| `gfx/miditrail_renderer/tests/preview.rs` | 106 | 21 | `202fdbab` |
| `ui-egui/tests/settings_bands.rs` | 105 | 10 | `f78482df` |
| `gfx/note_renderer/tests/depth/gpu.rs` | 103 | 30 | `cc958ce4` |
| `ui/.../egui_chrome/tests/tool_panel.rs` | 101 | 12 | `c5b597a2` |
| `ui/.../egui_chrome/tests/part2.rs` | 101 | 9 | `a9857bb5` |
| `ui/tests/midi_input_manual.rs` | 104 | 45 | `c3f081a8` |

`midi_input_manual.rs` 是 `#[ignore]` 的真实硬件脚本，本次只做编译与 `nextest list` 验证；
两个 gfx 用例为 GPU 渲染断言，已在可用适配器上跑通。

## 4. 执行顺序与门禁

顺序：**H-A1 → H-A6（按文件独立提交）→ H-B1 → 重新量测 → 决定 B2/B3 的下一片**。

每片固定门禁：

```bash
cargo fmt --all -- --check
cargo clippy -p <受影响 crate> --all-targets -- -D warnings
cargo nextest run -p <受影响 crate> --no-fail-fast
```

跨 crate 的片（H-B1、H-C1）追加：

```bash
cargo nextest run -p lumino-ui -p lumino-ui-egui -p lumino-ui-editor \
  -p lumino-core -p lumino-ui-runtime -p lumino-dialog --no-fail-fast
```

不跑 workspace 全量测试；全量留给 CI。每片提交信息带切片编号，便于单独 revert。

## 5. 验收与记录

- 每完成一片，在 `docs/2026-12-04-UI-crate-质量扫描报告.md` §3.2 更新实测计数，
  并在本文件对应行标注提交号。
- 分支阶段目标：`impl Root/Editor/Host` 私有 `fn` = 0（构造/trait 实现除外）；
  `Editor` ≤382、`Host` ≤160（已达成）；`Root` 现为 336，距 ≤322 还差 14 个，
  由 H-B3b（数据类对话框注入方法）或 H-B2 的域迁移继续收。
  公开 API 的 ≤150/≤200 不在本轮承诺，按 T-30b 继续分片。
- 若某片无法保持行为等价，停止并在本文件记录原因，不用 allow 或删测试绕过。

## 6. 非目标

- 不重写 `Runner`、不合并 `ui` / `ui-egui`、不动 crate 边界；
- 不为了计数把私有方法改成 `pub(crate)` 再挪到别的 `impl`；
- 不做跨域的「大爆炸」重构；每片一个提交；
- 不改 DSP、导出管线、工程文件格式与默认合成后端。
