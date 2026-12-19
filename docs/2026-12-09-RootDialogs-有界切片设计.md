# RootDialogs 有界切片设计（6.4 / T-30b）

> 状态：设计先行，随后按本文迁移。目标是把 `RootState` 里 20 个对话框状态从
> 扁平字段收进 `RootDialogs`，并把开关行为一起搬过去；**不改任何 UI 行为**。

## 1. 现状与问题

`crates/editor/ui/src/state/root_state.rs` 的 `RootState` 同时承担：

- 模式与全局标志（`current_mode`、`is_menu_open`、`pending_theme_apply`…）；
- 20 个对话框状态（自定义精度、工程设置、导出、协作、历史、帮助…）；
- 对话框开关的唯一入口 `apply_dialog_toggle`；
- 与形状抽屉、帮助提示、视频剪辑等面板状态的混合。

后果：`RootState` 字段数量持续上升，任何新增对话框都要改同一个结构体与
`new()`，并且「对话框开关语义」散落在状态结构里，阅读时难以与其它 UI 状态区分。
全仓对 20 个字段的引用约 606 处，其中 `video_export_dialog` / `audio_export_dialog`
占大头。

> 实现补漏（2026-12-10）：首轮机械迁移漏掉了 `help_dialog` 与 `history_dialog`。
> 复核时已补入 `RootDialogs`（7 个文件、15 处引用），因此最终是 20 个状态。

## 2. 目标与非目标

**目标**

- 新增 `RootDialogs`，拥有 20 个 `*_dialog` 字段；
- `RootState` 只保留 `pub dialogs: RootDialogs` 一个字段；
- `apply_dialog_toggle` 行为迁到 `impl RootDialogs`，`RootState` 仅做委托；
- 引用统一变为 `state.dialogs.<field>`；
- 测试迁移到 `root_state/dialogs.rs` 的 `#[cfg(test)]` 模块。

**非目标**

- 不重命名字段（保持 606 处引用的后半段不变，降低 review 成本）；
- 不合并、不删除任何对话框状态；
- 不引入序列化（`RootState` 是运行时状态）；
- 不改 `DialogType`、不改变开关语义、不改 UI 绘制。

## 3. 不变量（迁移必须保持）

1. `dialog_type` 仍是「当前打开的对话框」的唯一来源；`is_open` 位与它同源。
2. `apply_dialog_toggle` 的关闭语义：`is_open` 总清零，`dialog_type` 只在
   「当前就是该类型」时归零，避免关闭 A 抹掉刚打开的 B。
3. 携带数据的对话框（`MaterialDelete` / `TempoMaxBpm` / `PortSoundfonts` 等）
   继续被统一入口拒绝，必须走各自的注入方法。
4. `RootState::new()` 的初始化顺序与默认值完全不变。

## 4. 迁移步骤

1. 新建 `state/root_state/dialogs.rs`：定义 `RootDialogs`（20 字段）、
   `impl Default`（沿用原初始化器）、`pub(crate) fn apply_dialog_toggle`。
2. `root_state.rs`：删除 20 个字段声明与初始化，改为 `pub dialogs: RootDialogs`；
   `RootState::new()` 用 `RootDialogs::default()`；`apply_dialog_toggle` 委托。
3. 机械替换：`crates/editor/ui` 内所有 `.FIELD` → `.dialogs.FIELD`（20 个字段名）。
   只替换带前导点号的字段访问，不改结构体字面量的 `FIELD:` 形式。
4. 迁移测试：`root_state.rs` 的两个 `apply_dialog_toggle` 测试移到 `dialogs.rs`。
5. 编译 → clippy → nextest；编译器负责找出所有漏改的字段访问。

## 5. 风险与回滚

- **风险**：606 处机械替换可能误伤同名字段。缓解：只替换 20 个精确字段名，
  替换后由 `cargo check` 全量兜底；若出现同名不同结构，编译器会报字段不存在。
- **回滚**：单提交可整体 revert；迁移期间不改变任何行为，回滚无数据风险。
- **验收**：`cargo nextest run -p lumino-ui` 全量通过；`apply_dialog_toggle`
  的两个回归测试原样通过；clippy `-D warnings` 通过。

## 6. 后续（不在本次切片）

- 若 `RootDialogs` 仍需继续拆分，可按「导出类 / 协作类 / 设置类」再分，
  但必须先有第二个使用方或明确的边界，不为行数而拆。
