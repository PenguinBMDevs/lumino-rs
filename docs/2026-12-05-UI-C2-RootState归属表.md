# H-C2：`RootState` 字段归属表与分组决策

> 状态：**归属表完成；分组按 H-C1 口径否决（根因：字段计数不是耦合度量）**。
> 依据：2026-12-05 对 `crates/editor/ui/src` 的实测统计（38 字段）。
> 入口：H 系列切片计划 §3 阶段 C 的 H-C2。

## 1. 要解决的问题

H-C1 已判定 `ShellActions` 不拆 bundle：它的 51 个字段按**绘制阶段**消费，
拆包会让每个 planner 同时持多个 bundle，收益只有字段计数。H-C2 对 `RootState`
做同样的审计：**每个字段的消费者是谁、生命周期多长、归组是否真的降低耦合。**
结论先行：**不拆包**。对话框状态本身已经是独立类型，把它们再套一层只增加路径长度。

## 2. 实测证据

统计口径：`crates/editor/ui/src/**/*.rs` 中 `state.<字段>` 的出现次数与文件数
（`RootState` 自身方法里的 `self.<字段>` 不计入，故是保守下界）。

| 字段 | 引用 | 文件 | 归属域 |
|---|---:|---:|---|
| `video_export_dialog` | 98 | 11 | A 对话框 |
| `audio_export_dialog` | 80 | 6 | A 对话框 |
| `dialog_result` | 54 | 24 | A 对话框（跨窗口结果） |
| `shape_drawer` | 45 | 9 | E 抽屉 |
| `collaboration_dialog` | 44 | 6 | A 对话框 |
| `project_settings_dialog` | 43 | 5 | A 对话框 |
| `fill_division_dialog` | 38 | 9 | A 对话框 |
| `current_mode` | 35 | 15 | B 主界面模式 |
| `video_clip` | 35 | 5 | F 视频剪辑 |
| `toggle_animation` | 32 | 7 | B 主界面模式 |
| `echo_cave` | 31 | 5 | D 彩蛋/帮助 |
| `about_egg` | 29 | 7 | D 彩蛋/帮助 |
| `dialog_type` | 28 | 16 | A 对话框 |
| `custom_precision_dialog` | 18 | 3 | A 对话框 |
| `help_tips` | 15 | 5 | D 彩蛋/帮助 |
| `recover_track_dialog` | 12 | 5 | A 对话框 |
| `tempo_max_bpm_dialog` | 12 | 4 | A 对话框 |
| `help_dialog` | 11 | 4 | D 彩蛋/帮助 |
| `is_dialog_window` | 10 | 8 | A 对话框（窗口身份） |
| `speed_change_dialog` | 10 | 4 | A 对话框 |
| `batch_edit_dialog` | 9 | 3 | A 对话框 |
| `brush_settings_draft` | 9 | 4 | C 画刷草稿 |
| `load_confirm_dialog` | 8 | 5 | A 对话框 |
| `is_menu_open` | 6 | 4 | B 主界面模式 |
| `material_delete_dialog` | 6 | 4 | A 对话框 |
| `export_progress_dialog` | 5 | 2 | A 对话框 |
| `brush_settings_tracks` | 4 | 3 | C 画刷草稿 |
| `history_dialog` | 4 | 3 | E 抽屉 |
| `port_soundfonts_dialog` | 4 | 2 | A 对话框 |
| `autosave_recover_dialog` | 3 | 2 | A 对话框 |
| `save_confirm_dialog` | 3 | 1 | A 对话框 |
| `device_warning_action` | 2 | 1 | A 跨窗口交接 |
| `device_warning_detail` | 2 | 2 | A 跨窗口交接 |
| `device_warning_suppress_checked` | 2 | 2 | A 跨窗口交接 |
| `pending_theme_apply` | 2 | 1 | A 跨窗口交接 |
| `shape_drawer_return` | 2 | 2 | A 跨窗口交接 |
| `port_soundfonts_unsupported_dialog` | 1 | 1 | A 对话框 |
| `memory_monitor_dialog` | 0（仅 `self.`） | 1 | A 对话框 |

## 3. 六个归属域

| 域 | 字段 | 数量 | 消费者 | 生命周期 |
|---|---|---:|---|---|
| A 对话框 | `dialog_type`、`is_dialog_window`、`dialog_result`、20 个 `*_dialog` | 23 | 各对话框窗口的模型装配、`apply_dialog_toggle`、Host 结果回传 | 随对话框开/关 |
| B 主界面模式 | `current_mode`、`toggle_animation`、`is_menu_open` | 3 | egui chrome / 菜单 / 模式切换动画 | 主窗口全程 |
| C 画刷草稿 | `brush_settings_draft`、`brush_settings_tracks` | 2 | 画刷「绘制行为」独立窗口 | 对话框打开期间 |
| D 彩蛋/帮助 | `about_egg`、`echo_cave`、`help_dialog`、`help_tips` | 4 | 设置「关于」页、Help 窗口 | 面板/窗口内，动画可跨帧 |
| E 抽屉 | `shape_drawer`、`history_dialog` | 2 | 形状抽屉窗口、撤销历史面板 | 抽屉窗口 |
| F 视频剪辑 | `video_clip` | 1 | 瀑布流预览的 zoom/pan | 主窗口视图状态 |
| 交接字段 | `pending_theme_apply`、`shape_drawer_return`、`device_warning_*` | 5 | Runner 每帧取走 / 注入 | 一次性交接 |

注：交接字段在统计表里记入 A 域只是为了归类；它们**不随对话框生命周期**，决策时单列。

## 4. 分组决策：全部保持平铺

### 4.1 否决 `DialogStates` bundle（A 域）

- 20 个对话框状态**已经是独立类型**（`AudioExportDialogState`、`VideoExportDialogState`…），
  它们才是真正按域拆出去的部分；`RootState` 里的字段只是各窗口的持有位。
- 每个对话框只有一个模型装配消费者，再套一层 `state.dialogs.*` 只把路径从
  `state.audio_export_dialog` 变成 `state.dialogs.audio_export_dialog`，
  调用关系不变、耦合不变。
- 与 H-C1 的 `ShellActions` 相比，归组不会制造「一个 planner 持多个 bundle」的问题，
  但同样也不会减少任何耦合——收益只有 `RootState` 的字段计数，而计数已在
  `wide_structs` 里被 `VideoExportDialogState` 等独立类型分散，不是瓶颈。
- 结论：**否决**。按 AGENTS「纯 DTO 必须注明为什么这么宽」的例外处理，
  在 `RootState` 文档里写明「按窗口持有状态 / 每个对话框状态独立成型 / 不回流 Root」。

### 4.2 否决 `AboutHelpState` / 抽屉组（D、E 域）

- `ShapeDrawerState` 已是独立类型；`about_egg` / `echo_cave` / `help_dialog` /
  `help_tips` 各自只服务一个窗口或页面，四个字段归组只是换路径。
- 结论：**否决**，保持平铺；`shape_drawer` 与 `history_dialog` 同窗口消费但生命周期
  不同（抽屉文档 vs 主窗口历史面板），也不合并。

### 4.3 交接字段保持平铺

`pending_theme_apply`、`shape_drawer_return`、`device_warning_detail/suppress/action`
是 **Runner 与 UI 之间的一次性交接**，Runner 按字段名取走/注入。组 bundle 只会让
Runner 多知道一个中间类型，不减少任何耦合。

### 4.4 否决 B / C / F 域分组

- `current_mode` / `is_menu_open` 是高频单字段，被 chrome 与事件路由直接读写；
  包一层 `mode.{...}` 只增加路径长度。
- `brush_settings_*` 只有 2 个字段且只服务一个对话框，分组收益为零。
- `video_clip` 单字段，保留平铺。

### 4.5 对新增字段的约束

- 新增 `RootState` 字段必须先在本表登记「归属域 / 消费者 / 生命周期」，再进代码；
- 分组后的字段不得为了少写路径而复制回 `Root` 或 `Host`；访问只经 `RootState`；
- 对话框若升级为独立窗口，状态类型跟随窗口走，不塞回主窗口的 `RootState`。

## 5. 验收

- 归属表覆盖全部 38 个字段，消费者与生命周期已记录；
- `RootState` 字段数保持 38，不因本片增减；
- 不新增 `#[allow]`，不改 `DialogType` / 开关语义；
- 本片只改文档；代码门禁照常（`cargo fmt --all -- --check` + workspace clippy）不因纯文档跳过后续代码片的验证。

## 6. 非目标

- 不拆 `DialogStates` / `AboutHelpState` bundle；
- 不合并对话框窗口，不改 `DialogType` 的对外语义；
- 不动 `ShellActions`（H-C1 已按 DTO 例外结案）；
- 不动 DSP、工程格式、导出映射。

## 7. 与 H-C1 的关系

两片的结论一致：**宽状态快照按 DTO 例外处理，字段计数不是拆分理由。**
差异只在消费方式——`ShellActions` 一帧跨 17 个绘制阶段，`RootState` 每个对话框
一个装配点——但两者拆分后的收益都只有字段计数，因此都不拆。真正的解耦发生在
「独立窗口拥有自己的 Root / 对话框状态独立成型」这一层，而不是再套一层 bundle。
