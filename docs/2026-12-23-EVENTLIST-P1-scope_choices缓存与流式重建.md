# EVENTLIST-P1：作用域选项独立缓存与流式编辑重建节流

- 状态：方案 A 已施工（2026-12-23）
- 关联：事件列表卷帘同步调研（2026-12-23）、G1 量化代次修复（同日已落地）
- 原则：不刷新全量；页重建只付「归并到当前页 + 格式化当前页」的钱

## 1. 背景与调研结论

事件列表面板模型（`EventListState::panel_model`）每帧构建，缓存键包含
`track_notes_gen / event_data_gen / pc_index_gen / tracks_revision / ppq /
language / scope / filter_bits / document_key`。代次一致时 O(1) 返回缓存
`Arc`；任一代次变化时按页重建（归并到当前页、最多 300 行/页）。

调研确认主链路刷新正确：装载/重置、undo/redo、insert/remove/update、
粘贴批量插入、拖动流式应用、各类直写变换（翻转/移调/变速/批量编辑/连奏/
协作远端/异步提交）均 bump 相应代次。唯一确认缺口 G1（量化无重排不 bump）
已于同日修复（`commit_quantize_result` 在 restore 返回 false 时补
`record_update_ranges`，与拉伸路径 `released.rs` 同模式；回归测试
`test_quantize_in_place_bumps_track_notes_gen`）。

## 2. 问题定义（P1）

流式编辑路径逐帧 bump 代次：

- 移动拖动：`EditorData::apply_drag_state_streaming` 每帧改 document 并标记；
- 力度拖动：`update_note` 每 move 一次。

面板开启时，每次代次变化都走完整页重建。成本拆解：

| 成本项 | 量级 | 说明 |
|---|---|---|
| 归并到当前页 | O(已看页数 × 300 行) | 深页（如第 100 页）需从页 0 逐页归并游标 |
| 行格式化 | O(300 行) | `BarLookup` + detail 字符串，当前页固有成本 |
| `build_scope_choices` | **O(全部音轨) 条标签 clone** | 每次重建对每条音轨 `label.clone()`，25k 轨黑 MIDI 下每帧数万次分配，是大头 |

典型工程（<200 轨）无感；病态组合（万轨 + 深页 + 面板开启 + 连续拖动）可达
ms/帧级。注意面板关闭/其他页签时 `content()` 不构建模型，零成本，不在此列。

## 3. 方案 A：`scope_choices` 独立缓存（已定）

作用域下拉选项只依赖 `(tracks_revision, language)`，与当前页内容无关。
把它从页重建中剥离、独立缓存：

- `EventListState` 新增单槽缓存：
  `RefCell<Option<(ScopeChoicesKey, Arc<Vec<EventListScopeChoiceModel>>)>>`，
  `ScopeChoicesKey = (tracks_revision: u64, language_en: bool)`；
- `panel_model` 重建路径从槽位取 `Arc`（命中零构建，直接写入模型——与页模型
  共享同一 `Arc`，不复制）；未命中构建一次后存槽替换旧条目；
- 失效条件与现有页缓存键同源（`tracks_revision` 变化 = 改名/增删轨/显示标签
  变化；语言切换），无新增失效面。

### 3.1 内存占用控制（本方案的硬约束）

- **单条目**：槽位至多持有一份选项表；替换时旧 `Arc` 引用计数减 1，仅当无
  页模型引用时释放。峰值出现在重建瞬间（新旧两份被同时短暂持有），常态一份。
- **不新增常驻副本**：槽位与页缓存模型共享同一 `Arc<Vec>`（引用计数 +1，
  无数据复制）。此前每张缓存页模型也已各持一份 `Arc`，本方案不改变其量级。
- **上界估算**：选项表大小 ≈ 轨数 × (标签均长 + `String` 24B 头 + 枚举项)。

  | 轨数 | 估算上限 |
  |---|---|
  | 200 | ~20 KB |
  | 2,000 | ~200 KB |
  | 25,000 | ~2–3 MB |

- **不做多条目缓存**：语言来回切换会重建（次数罕见），不为省一次构建常驻第二份。
- `EventListState` 派生 `Clone`：槽位 `Arc` 克隆只是引用计数，整份状态拷贝不深拷贝选项表。

### 3.2 明确不做（否决备选）

- **备选 B（风暴节流/延迟重建）**：否决。改变「列表实时跟随编辑」的语义，
  且需要定义衰减/追赶策略，复杂度与收益不成比例。流式期列表位置列即时更新
  是正确行为，重建的贵部分由 A 消除即可。
- **跨代次复用归并游标**：否决。代次变化后旧游标不可信（行已移位），
  复用会读到错页；归并到当前页是下限成本，接受。
- **检测器快照节流（P2）**：不做。快照重建 O(选中数)，与编辑器拖动自身
  O(选中数) 同阶，边际成本可接受。

## 4. 实施步骤（待施工）

1. `EventListState`（`right_sidebar/event_list/state.rs`）新增槽位字段与
   `scope_choices_cached(tracks_revision, language_en, tracks)` 取值方法
   （构建逻辑复用现有 `build_scope_choices`，搬入或保留回调式构建）。
2. `build_panel_model` 改为接收已取的 `Arc<Vec<...>>`，不再内部构建。
3. 页缓存键不变；`panel_model` 快路径不变。
4. 测试：
   - 连续两次构建（代次变化触发页重建）后两模型 `scope_choices` 为同一 `Arc`
     （`Arc::ptr_eq`），证明零重算；
   - `tracks_revision` 变化或语言变化后槽位失效重建（标签随行更新）；
   - 现有 `test_scope_choices_*` 用例全过（global→conductor→普通轨顺序不变）。

## 5. 验收标准

- 受影响 crate（`lumino-ui`）nextest 全过，clippy `-D warnings`、fmt 通过；
- 新增测试单函数 ≤40 行；生产文件 ≤600 行；
- 手工抽查（可选）：25k 轨级工程开启面板连续拖动音符，帧时间无可感卡顿
  （槽位命中时靠 `Arc` 身份测试间接证明，不以人工计时作门禁）。

## 6. 风险与回滚

- 风险：某条路径改了音轨标签却不 bump `tracks_revision`——与现有页缓存
  共用同一假设，现状已依赖它；若将来发现漏 bump，应修 bump 点而非本缓存。
- 回滚：槽位为纯附加优化，删除字段与取值分支即回到现状行为。

## 7. 实施记录（2026-12-23）

- `state.rs`：新增 `ScopeChoicesKey` 与单槽字段 `scope_choices_cache`
  （`RefCell<Option<(ScopeChoicesKey, Arc<Vec<...>>)>>`）及借用访问器；
- `model.rs`：`PanelModelMeta` 增 `scope_choices` 字段，`build_panel_model`
  改为接收已取的 `Arc`（删除内部 `Arc::new(build_scope_choices(...))`）；
- `model/selection.rs`：新增取值自由函数 `scope_choices(state, input)`
  （命中 clone 引用、未命中构建一次并存槽替换，旧条目随引用计数释放）；
- 测试（`right_sidebar/event_list/tests/scope_choices.rs`）：跨页重建
  `Arc::ptr_eq` 零重算、代次/语言失效重建，均 ≤40 行；
- 验证：`lumino-ui` 1060 passed（含新增 2 例与既有 scope_choices 顺序用例）、
  clippy `-D warnings`、fmt 通过；`model.rs` 589 行（≤600）。
