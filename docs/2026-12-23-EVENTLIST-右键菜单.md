# EVENTLIST 右键菜单：剪切 / 复制 / 粘贴 / 删除 / 批量编辑

- 状态：已施工（2026-12-23）
- 关联：事件列表与钢琴卷帘双向选区同步（同日已落地）、EVENTLIST-P1（同日）

## 1. 行为定义（已与需求方确认）

- 右键行打开菜单，条目固定五项：剪切 / 复制 / 粘贴 / 删除 / 批量编辑。
- 右键行不在当前选区内时，先单选该行并同步卷帘选区（与钢琴卷帘右键菜单
  「右键未选音符先单选」一致）；行在选区内时保持整段选区；仅卷帘标记
  选中（无列表临时区间）时保持既有选区不变。右键不触发跳转 / 切轨。
- 无选中音符时：剪切 / 复制 / 删除 / 批量编辑置灰并带原因说明（复用卷帘
  `ContextMenuAvailability` 同一判据）；粘贴始终可用。
- 操作范围：仅当前轨已同步选区（与列表拖动同步既有语义一致）。Global
  作用域下跨轨选中行中非当前轨音符仅显示，不删不改。
- 批量编辑：菜单打开与卷帘同一对话框，确认后作用于已同步的编辑器选区，
  即列表批量选中的那批（当前轨）音符。

### 粘贴锚点（唯一列表专属行为）

- 锚点 = 右键行音符的**结束 tick**（全局位置）；粘贴片段原点（相对偏移 0
  处）精确对齐该 tick，不吸附。
- 右键行为非音符事件行时无音符锚点，回退现行行为：吸附后的演奏指示线。
- 除 tick 平移外逐字段保留（key 绝对值 / 力度 / 通道 / 时长），走带多轨
  载荷的相对轨偏移按现行规则路由，落点轨为当前轨。

## 2. 与普通复制粘贴的关系：同一套，不新建存储

列表的剪切 / 复制 / 粘贴与钢琴卷帘**完全同一路径**（系统剪贴板同一
二进制 / JSON 载荷、同一编解码、跨视图跨实例互通）。不新增任何剪贴板
数据存储；`ui-editor` 仅新增显式锚点入口
`paste_notes_from_clipboard_at(Option<f32>)`，旧入口签名保留为包装，
三条粘贴路径（二进制 / JSON / Domino）共享同一锚点参数。

已知既有限制（全产品一致，非本次引入）：剪贴板载荷不带
`release_velocity`，列表复制 → 卷帘粘贴与卷帘内复制粘贴同样归零。
如需保真须升剪贴板格式版本，另行立项。

## 3. 实现结构

| 层 | 内容 |
|---|---|
| 消息层 `lumino-message` | `RightSidebarAction` 新增 `EventListContextMenuOpened/Closed/ItemClicked`；条目复用 `PianoRollContextMenuItem` 单一来源（文案 / 启用规则同源） |
| ui-editor | `paste_notes_from_clipboard_at(Option<f32>)` + `paste_binary_payload_at` / `paste_json_payload_at` 显式锚点；`parse_clipboard_notes` / Domino 路径锚点参数化 |
| ui-egui 模型 | `EventListContextMenuModel`（坐标 + 条目快照）挂 `EventListPanelModel.context_menu` |
| ui-egui 渲染 | `rows.rs` 副键命中与选区载荷计算（菜单打开时抑制行点击收集）；菜单绘制经通用模板 `crate::context_menu`（见 §5 后续统一）；内联测试抽到 `rows/tests.rs` 控行数 |
| 生产状态 | `EventListState.context_menu`（条目 / 锚点打开时快照）；菜单不进页缓存键，`panel_model` 尾部 overlay 叠加（与选区 overlay 同纪律） |
| handler | `event_list/menu.rs`：打开时复用 `on_event_list_selection_changed(from_drag=false)` 同步选区；项点击分发 Cut/Copy/DeletePressed/BatchEdit 与卷帘菜单同路径，Paste 走显式锚点；列表来源操作后刷新同步基线（不让检测器误判为卷帘外部变化而跳作用域） |

## 4. 验证

- 新增测试：ui-editor 显式锚点（二进制 / JSON 各一）、rows 选区载荷纯
  函数 2 例、handler 打开同步 / 置灰 / 删除分发 3 例、动作映射 2 例、
  bands 右键打开 / 条目分发 / 背板关闭 2 例，均 ≤40 行。
- 受影响四 crate（lumino-message / lumino-ui-editor / lumino-ui-egui /
  lumino-ui）nextest 全量、clippy `-D warnings`、fmt 通过（数字见交付记录）。

## 5. 后续统一：通用右键菜单模板（同日）

初版事件列表菜单与卷帘菜单在图层、配色、键盘、关闭语义上不一致；
已抽通用模板 `crates/editor/ui-egui/src/context_menu.rs`（+ `geometry.rs`
/ `render.rs`）统一：调用方传锚点 + 可用区 + 分组条目快照 + 模式
（文字行 / 图标列双模式）+ 盐值，模板负责前景图层、实测宽、贴边翻转、
hover/按下底色、禁用光标与说明、↑↓Enter 焦点环、溢出滚轮滚动条、
外点/Esc 关闭与占用登记。已迁移：钢琴卷帘（原 geometry/render 删除，
piano 模块降为条目适配器）、侧栏轨菜单、侧栏面板菜单、素材菜单、
事件列表菜单，各自 bands 测试全绿。标题栏菜单栏（含子菜单）按决策
延后收编，模板 doc comment 已登记。同日续迁右键链路残余：侧栏数值
选择器改模板单列（当前值行强调色，模板新增 `selected` 行态）、取色器
保留色块网格仅改走统一浮层与外点/Esc 关闭语义；工具栏下拉与标题栏
按决策不动。其后应反馈将侧栏轨/面板菜单与素材菜单由图标列改为文字
行式（与卷帘完全一致），并修复素材菜单可用区误传滚动内容全高导致
的下缘溢出（回归测试先红后绿，模板 IconColumn 模式保留未用）。

位置与重开行为再统一（同日）：全部右键菜单落点统一为「光标快照 +
模板 OFFSET 东南 16px」（此前侧栏为贴边右对齐伪锚、素材/事件列表为
4px、事件列表另有坐标基 mismatch 使菜单偏 NW 约 30px，均已改正）；
菜单打开期间在别行/别条目继续右键一律在新位置重开并换目标（此前素材
`menu_closed` 门禁、事件列表行命中收集在打开态直接跳过，副键被吞；
侧栏轨菜单无光标快照只能锚行，现按面板菜单同款由 Host 在打开事件前
捕获写入 `mouse_pos`，打开处理器只写目标保留快照）。数值选择器由菜单
项点击触发、锚目标行，不适用光标口径，doc 已注明例外。其后再收敛：
重开探测与淡入动画下沉为模板内置功能——可用区内任意位置再次右键，
模板即把锚点移到本次光标原地重开（目标/条目不变、焦点归零、120ms
淡入重启；锚点覆盖暂存于模板焦点态，指纹随调用方位置变化自动失效，
点击/关闭收尾清暂存防同指纹残留），适配器零改动；面板外点选别的目标
仍走子控件路径换目标。纯几何/命中矩形不变，动画只调制颜色。再收敛
配色：模板弃全套硬编码深色（面板 15,15,20 + 近白字 + 白叠 hover），
改由 `context_menu/palette.rs::MenuPalette` 每帧从主题色板派生（面板底
`card_bg` + `border` 边框、正文 `text`、置灰 `text_dim`、hover/按下/
滚动条为文字色低 alpha 叠加、焦点环 `accent`、提示框弱底 + `text_on_weak`），
暗亮主题自动黑白翻转；选中行文字按强调色填充亮度走 `contrast_text`
黑白判定。侧栏取色器同步收编到同一色板，不另维护深色值。
