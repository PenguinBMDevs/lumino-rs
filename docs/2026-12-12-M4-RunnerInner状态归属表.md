# M4：RunnerInner 状态归属表与有界切片

> 日期：2026-12-12
> 分支：`dev` @ `4d6bab41`
> 关联：`2026-12-05-UI-D1-App层职责边界.md`、`2026-11-27-DEBT-10-T-30-状态归属表.md`、
> `2026-12-12-全仓重构状态与MAW短切片.md`
> 范围：`src/runner`（应用策略层）。不触碰 DSP 审查放行区。

---

## 0. 结论先行

1. **`RunnerInner` 是当前唯一没有状态归属表的 god object**：手数 **35 个字段**、
   **266 个方法**分布在 **54 个 `impl RunnerInner` 文件**；`debt_metrics` 的 36 / 272
   是脚本口径差（字段解析与 `pub(super)` 方法计数），以本表人工核对为准。
2. **字段不是 35 个独立概念，而是 16 个状态组**：`window/midi/file` 三个已有 bundle 之外，
   云、保存门、关闭流、自动保存、启动提示、UI 任务、GPU 检测都还是散字段。
3. **第一刀选关闭流**：`pending_close_action` + `run_pending_after_save` 决定
   "保存中退出 / 放弃更改 / 保存失败"三条高风险路径，且可以完全脱离窗口做单元测试。
4. **方法数不是第一目标**：先按状态组收字段、再按域迁方法；目标 ≤20 字段、≤200 方法、
   app 层测试比 0.26 → ≥0.4。

---

## 1. 基线（2026-12-12 实测）

| 指标 | 数值 |
|---|---:|
| `src/runner` 行数 / 文件数 | 21,138 / 117 |
| `impl RunnerInner` 文件数 | 54 |
| `impl RunnerInner` 方法数（人工口径） | 266 |
| `RunnerInner` 字段数（人工口径） | 35 |
| app 层测试比（测试行 / 生产行） | 0.26 |
| `src/runner` 内 `#[test]` 行 | 210 |

### 1.1 方法热点（按文件）

| 方法数 | 文件 |
|---:|---|
| 17 | `src/runner/menu/window/dialog/open.rs` |
| 16 | `src/runner/menu/window/collaboration.rs` |
| 15 | `src/runner/inner/persist.rs` |
| 13 | `src/runner/menu/window/dialog/close.rs` |
| 13 | `src/runner/menu/file.rs` |
| 13 | `src/runner/cloud.rs` |
| 12 | `src/runner/menu/file/load.rs` |
| 11 | `src/runner/lifecycle/midi.rs` |
| 10 | `src/runner/menu/window.rs` |
| 10 | `src/runner/lifecycle/dialog.rs` |

> 这些文件是"M4 方法切片"的顺序依据，不是按行数拆文件的依据。

---

## 2. 状态归属规则（沿用 D1 / T-30）

| 规则 | 内容 |
|---|---|
| R1 线程与阻塞 IO | `Root` / `Editor` 不得起线程、不得做阻塞文件 IO、不得持 `Receiver`；应用层副作用归 `Host` / `Runner` |
| R2 OS/GPU 句柄 | 只在 `Host` / `WindowManager` / `DialogWindow`；`Root` 只持纹理 id 或快照 |
| R3 设备真值 | 设备枚举/连接/重试权威在 `Runner`；`Root.settings.midi` 只是只读快照 |
| R4 窗口生命周期 | 主窗 `WindowManager`、对话框 `DialogManager` 单一入口 |
| R5 保存门 | `saving` / `cloud_saving` 是 `WindowManager` 与 `RunnerInner` 共享的 `Arc<AtomicBool>`，不得复制成第二份真值 |
| R6 云状态 | `cloud` 业务锁只允许后台线程持有；UI 只读 `cloud_status` 无锁快照 |
| R7 关闭流 | 挂起动作与"保存后继续"只属于 `RunnerInner`，不得放进 `Root` / `WindowManager` |

---

## 3. 字段归属表（35 → 16 组）

| 组 | 字段 | 类型 / 含义 | 生命周期 | 处置 |
|---|---|---|---|---|
| `window_state` | `window_state` | `WindowState`：窗口、对话框、存储、渲染/导出控制 | 跟随进程/窗口 | 保留 |
| `midi_state` | `midi_state` | `MidiState`：MIDI 管理器、设备扫描、当前文件、计时报告 | 跟随进程 | 保留 |
| `file_state` | `file_state` | `FileState`：文件处理器、文件服务、路径对话框、待加载/打开路径 | 跟随进程 | 保留 |
| `material` | `material` | `MaterialService`：素材扫描/导入在飞任务 | 跟随任务 | 保留 |
| `i2m` | `i2m` | `I2mService`：图片转 MIDI 在飞任务 | 跟随任务 | 保留 |
| `collab_state` | `collab_state` | `CollabState`：协作状态、服务、同步游标 | 跟随会话 | 保留 |
| `test_state` | `test_state` | `TestState`：FPS 测试、内存日志 | 跟随进程 | 保留 |
| `session_tracker` | `session_tracker` | 编辑计时 / 工程创建时间 | 跟随工程 | 保留 |
| **`cloud_state`（新）** | `cloud` | `CloudState`：业务锁 + 快照 + UI 瞬态 | 跟随进程 | **M4b ✅ 完成** |
| | ~~`cloud_status`~~ | 已收进 `CloudState.status` | 跟随进程 | M4b |
| | ~~`cloud_intent`~~ | 已收进 `CloudState.ui.intent` | 跟随会话 | M4b |
| | ~~`cloud_alert_shown`~~ | 已收进 `CloudState.ui.alert_shown` | 跟随会话 | M4b |
| **`save_gate`（新）** | `save_gate` | `SaveGateState`：本地保存 / 云上传共享标志 | 跟随任务 | **M4e ✅ 完成** |
| | ~~`saving`~~ | 已收进 `SaveGateState.saving` | 跟随任务 | M4e |
| | ~~`cloud_saving`~~ | 已收进 `SaveGateState.cloud_saving` | 跟随任务 | M4e |
| **`close_flow`（新）** | `pending_close_action` | 保存确认挂起的关闭类动作 | 跟随一次关闭请求 | **M4a ✅ 完成** |
| | `run_pending_after_save` | 保存完成后是否继续挂起动作 | 跟随一次关闭请求 | M4a |
| **`gpu_check_runtime`（新）** | `gpu_check_runtime` | `GpuCheckRuntime`：会话 + 灌注窗口 + 轮询节流 | 跟随进程 | **M4e ✅ 完成** |
| | ~~`gpu_check`~~ | 已收进 `GpuCheckRuntime.state` | 跟随会话 | M4e |
| | ~~`gpu_check_ui_window`~~ | 已收进 `GpuCheckRuntime.ui_window` | 跟随窗口 | M4e |
| | ~~`gpu_stats_last_poll`~~ | 已收进 `GpuCheckRuntime.stats_last_poll` | 跟随进程 | M4e |
| `midi_output_retry` | `midi_output_retry` | 播放输出创建失败的自愈重试状态 | 跟随进程 | 保留 |
| **`autosave`（新）** | `autosave` | `AutosaveState`：排程 + 在飞/清理/失败/可信标志 + 恢复瞬态 | 跟随进程 | **M4c ✅ 完成** |
| | ~~`autosave_next`~~ | 已收进 `AutosaveState.next` | 跟随会话 | M4c |
| | ~~`autosave_in_flight`~~ | 已收进 `AutosaveState.in_flight` | 跟随任务 | M4c |
| | ~~`autosave_cleanup_pending`~~ | 已收进 `AutosaveState.cleanup_pending` | 跟随退出 | M4c |
| | ~~`autosave_recovery`~~ | 已收进 `AutosaveState.recovery` | 跟随启动 | M4c |
| | ~~`autosave_failed`~~ | 已收进 `AutosaveState.failed` | 跟随任务 | M4c |
| | ~~`autosave_notice_shown`~~ | 已收进 `AutosaveState.notice_shown` | 跟随会话 | M4c |
| | ~~`autosave_prompt_pending`~~ | 已收进 `AutosaveState.prompt_pending` | 跟随启动 | M4c |
| | ~~`autosave_preserve_on_exit`~~ | 已收进 `AutosaveState.preserve_on_exit` | 跟随退出 | M4c |
| | ~~`autosave_main_trusted`~~ | 已收进 `AutosaveState.main_trusted` | 跟随会话 | M4c |
| **`startup`（新）** | `startup` | `StartupState`：首帧后执行的崩溃/恢复提示 | 跟随启动 | **M4d ✅ 完成** |
| | ~~`startup_prompt_at`~~ | 已收进 `StartupState.prompt_at` | 跟随启动 | M4d |
| | ~~`pending_crash_notice`~~ | 已收进 `StartupState.pending_crash_notice` | 跟随启动 | M4d |
| | ~~`pending_autosave_prompt`~~ | 已收进 `StartupState.pending_autosave_prompt` | 跟随启动 | M4d |
| **`ui_tasks`（新）** | `ui_tasks` | `UiTaskState`：找回音轨条目、抽屉回填、混音台开窗 | 跟随窗口操作 | **M4d ✅ 完成** |
| | ~~`pending_recover_track_entries`~~ | 已收进 `UiTaskState.recover_track_entries` | 跟随对话框 | M4d |
| | ~~`pending_drawer_return`~~ | 已收进 `UiTaskState.drawer_return` | 跟随窗口 | M4d |
| | ~~`mixer_open_requested`~~ | 已收进 `UiTaskState.mixer_open_requested` | 跟随窗口 | M4d |

> `pending_recover_track_entries` 与 `autosave_prompt_pending` 都是"对话框已弹/待填"状态，
> 但前者属于 UI 任务、后者属于自动保存恢复，不要合并。

---

## 4. 有界切片顺序

### M4a — `CloseFlowState`（本轮执行）

- 文件：`src/runner/inner/{close_flow,pending_close}.rs`、`inner.rs`、`menu/file/{close,save_flow}.rs`
- 改动：2 字段 → 1 个 `CloseFlowState`；`request/arm/take/clear` 四个纯方法；
  `close.rs` 与 `save_flow.rs` 只做调用替换。
- 测试：`close_flow.rs` 内 5 个单元测试，覆盖"有/无 pending、保存启动/未启动、取消、取走"。
- 验收：`cargo nextest run -p lumino-rs`；行为分支与旧代码逐条对齐。
- 风险：低。`saving` / `cloud_saving` 不动，`WindowManager` 的关闭拦截不受影响。

### M4b — `CloudState`（下一步）

- 字段：`cloud` / `cloud_status` / `cloud_intent` / `cloud_alert_shown`
- 文件：`cloud.rs`、`cloud_status.rs`、`cloud_files.rs`、`cloud_ops.rs`、`cloud_save.rs`
- 规则：`cloud` 业务锁只在后台持有；UI 只读 `cloud_status` 快照。
- 测试：`CloudStatusSnapshot` 的注入/读取、断连提醒只弹一次。

### M4c — `AutosaveState`

- 9 个字段收拢为一个 bundle；`autosave_*` 的读写集中在 `menu/file/auto_save*` 与 `save_flow`。
- 必须先补"保存失败 / 退出清理 / 恢复询问关闭"三条路径的测试，再迁字段。
- 注意：`autosave_in_flight` 等是共享 `Arc<AtomicBool>`，bundle 只收句柄，不复制真值。

### M4d — `StartupState` + `UiTaskState`

- 3 + 3 个字段；都是"一次启动/一次对话框"的短生命周期状态。
- 目标：`RunnerInner` 顶部字段从 35 → ≤20。

### M4e — `GpuCheckRuntime`

- `gpu_check` / `gpu_check_ui_window` / `gpu_stats_last_poll` 收拢；`GpuCheckState` 本身不动。

### M4f — 方法切片（按热点顺序）

1. `menu/window/dialog/open.rs`（17）
2. `menu/window/collaboration.rs`（16）
3. `inner/persist.rs`（15）
4. `menu/window/dialog/close.rs`（13）
5. `menu/file.rs`（13）
6. `cloud.rs`（13）
7. `menu/file/load.rs`（12）

做法沿用 H 系列：私有 helper 先外移为同模块自由函数（首参 `&mut RunnerInner`），
再按 `device_scan` / `material` / `i2m` / `cloud` / `autosave` 服务迁方法；
公开 API 迁移另立切片，不在状态收拢里夹带。

**执行结果（2026-12-12）**：`open.rs` / `close.rs` 的方法全部是 `pub(super)` 事件入口，
外移会牵动跨模块调用点，留给公开 API 切片；本轮只处理「私有 + 调用点同文件」的 helper，
覆盖 10 个文件、78 个方法，`RunnerInner` 方法数 **272 → 194**。

---

## 5. 验收门禁

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_lines
cargo nextest run -p lumino-rs --no-fail-fast
python scripts/debt_metrics.py --json
git diff --check
```

- 不新增生产 `unwrap()` / `expect()`；不新增 `#[allow]`。
- 不触碰 DSP 审查放行区；不改变公开 API；不新增依赖。
- 每个切片一个提交，可独立回滚。

---

## 6. M4a 执行记录（2026-12-12）

- 新增 `src/runner/inner/close_flow.rs`：`CloseFlowState` + 5 个单元测试。
- `pending_close_action` + `run_pending_after_save` 两个字段 → 一个 `close_flow` bundle。
- 字段数：`debt_metrics` 口径 **36 → 35**；人工口径 **35 → 34**。方法数仍 **272**。
- 行为等价性：`take_pending(None)` 会清 `run_after_save`，旧代码在该分支提前返回、不清标志。
  该状态不可达——不变式是 `run_after_save == true ⇒ pending.is_some()`；`request/arm/take/clear`
  是唯一迁移入口。正常路径（保存启动/未启动、放弃、取消、保存完成、保存失败）逐分支一致。
- 验证：
  - `cargo fmt --all -- --check`：通过；
  - `cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_lines`：**0 warning**；
  - `cargo nextest run -p lumino-rs --no-fail-fast`：**323 passed / 4 skipped**。

---

## 7. M4b 执行记录（2026-12-12）

- 新增 `src/runner/inner/cloud_state.rs`：`CloudState`（业务锁 + 快照 + UI 瞬态）+
  `CloudUiState`（intent / alert_shown）+ 3 个单测。
- 4 个裸字段 → 1 个 `CloudState`；`cloud_saving` 保持独立（与 `WindowManager` 共享）。
- 字段数：`debt_metrics` 口径 **35 → 31**；人工口径 **34 → 31**。方法数仍 **272**。
- 补充 `CloudStatusSnapshot` 3 个纯逻辑测试：`online_ids` / `mark_offline` /
  `remove_connection`，不依赖 `CloudManager` 或文件系统。
- 验证：
  - `cargo fmt --all -- --check`：通过；
  - `cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_lines`：**0 warning**；
  - `cargo nextest run -p lumino-rs --no-fail-fast`：**329 passed / 4 skipped**。

---

## 8. M4c 执行记录（2026-12-12）

- 新增 `src/runner/inner/autosave_state.rs`：`AutosaveState` + 5 个单元测试。
- 9 个裸字段 → 1 个 `AutosaveState`；`Arc<AtomicBool>` 只收句柄，后台任务仍持同一真值。
- 三条数据安全路径的判定集中到状态对象：
  - 失败提示：`take_failure_notice` 负责「清后台标志 + 每会话只提示一次」；
  - 恢复流程：`set_recovery` / `take_recovery` / `mark_prompt_pending` / `dismiss_prompt`；
  - 退出清理：`has_unresolved_recovery` 覆盖「加载中 / 对话框未回 / 关窗未决定」。
- 字段数：`debt_metrics` 口径 **31 → 23**；人工口径 **31 → 23**。方法数仍 **272**。
- 行为等价性：`take_failure_notice` 与旧 `swap && !notice_shown` 逐分支一致；
  `has_unresolved_recovery` 是原 5 条件中 3 个自动保存条件的等价布尔或，
  另 2 个启动条件（`pending_autosave_prompt` / `startup_prompt_at`）留在 M4d。
- 验证：
  - `cargo fmt --all -- --check`：通过；
  - `cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_lines`：**0 warning**；
  - `cargo nextest run -p lumino-rs --no-fail-fast`：**334 passed / 4 skipped**。

---

## 9. M4d 执行记录（2026-12-12）

- 新增 `src/runner/inner/startup_state.rs`：`StartupState` + `StartupPrompts` + 3 个单测。
- 新增 `src/runner/inner/ui_task_state.rs`：`UiTaskState` + 3 个单测。
- 3 个启动字段 → `StartupState`；3 个 UI 任务字段 → `UiTaskState`；合计 6 → 2。
- 字段数：`debt_metrics` 口径 **23 → 19**；人工口径 **23 → 19**。方法数仍 **272**。
- 行为等价性：
  - `take_due` 与旧「截止时刻判断 + 逐项清标志」逐分支一致，未到点不消费；
  - 退出清理的 `pending_autosave_prompt || startup_prompt_at.is_some()` 收为
    `StartupState::is_scheduled()`；两个标志只由 `schedule` 置位、只由 `take_due` 清空，
    因此「有待处理自动保存提示 ⇒ 有排程」恒成立；
  - 抽屉回填改为「无待回填时才从 UI 取走」，与旧赋值语义一致。
- 验证：
  - `cargo fmt --all -- --check`：通过；
  - `cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_lines`：**0 warning**；
  - `cargo nextest run -p lumino-rs --no-fail-fast`：**340 passed / 4 skipped**。

---

## 10. M4e 执行记录（2026-12-12）

- 新增 `src/runner/inner/save_gate.rs`：`SaveGateState` + 3 个单测。
- 新增 `src/runner/inner/gpu_check_runtime.rs`：`GpuCheckRuntime` + 3 个单测。
- `saving` / `cloud_saving` → `SaveGateState`；`gpu_check` / `gpu_check_ui_window` /
  `gpu_stats_last_poll` → `GpuCheckRuntime`；合计 5 → 2。
- 字段数：人工口径 **19 → 16**（`debt_metrics` 的 `wide_structs` 已不再收录 `RunnerInner`，
  说明其字段数低于脚本宽表阈值）。方法数仍 **272**。
- 边界保持：
  - `SaveGateState` 在窗口初始化前构造，`WindowManager` 与 `RunnerInner` 克隆同一份
    `Arc<AtomicBool>`，关闭拦截与保存任务共享真值；
  - `GpuCheckState` 本身未改，只换访问路径；统计轮询仍用 `elapsed()` 判定、
    轮询后立即 `Instant::now()`，与旧代码逐分支一致。
- 验证：
  - `cargo fmt --all -- --check`：通过；
  - `cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_lines`：**0 warning**；
  - `cargo nextest run -p lumino-rs --no-fail-fast`：**346 passed / 4 skipped**。

---

## 11. M4f 执行记录（2026-12-12）

- 范围：10 个文件，78 个「私有 + 调用点同文件」helper 外移为同模块自由函数
  （首参 `inner`）；`open.rs` / `close.rs` 全为 `pub(super)` 事件入口，未动。
- 明细：

  | 文件 | 外移 | 文件 | 外移 |
  |---|---:|---|---:|
  | `menu/window/collaboration.rs` | 15 | `lifecycle/dialog.rs` | 7 |
  | `cloud.rs` | 11 | `menu/file/load.rs` | 6 |
  | `inner/persist.rs` | 11 | `menu.rs` | 4 |
  | `menu/file.rs` | 11 | `menu/window.rs` | 4 |
  | `lifecycle/midi.rs` | 8 | `menu/window/track.rs` | 3 |

- 两处按纪律保留为方法：
  - `cloud::run_cloud_connect`：原 6 参数，外移后首参到 7 个，越过 DEBT-10 硬上限；
  - `persist::apply_language_diff`：`inner` 只在 macOS 分支使用，自由函数会在其他平台
    触发 `unused_variables`。
- 一处顺带修正：`persist::apply_font_diff` 原本 `&self` 完全未使用，外移时直接去掉 receiver，
  签名变为 `(diff, old, new)`。
- 指标：`RunnerInner` 方法数 **272 → 194**（`debt_metrics`）；字段保持 **16**。
  `src/runner` 公开 API 未变，所有被外移函数均为私有。
- 全工作区门禁发现一处**既有** i18n 缺登记（非本轮引入）：
  `video_clip_timeline.rs` 的 `"时长 {duration}s 位置 {position}s 缩放 {zoom}x {hint}"`
  没有英文条目；已在 `i18n/catalog/ui_view/tail.rs` 补登并删除同位置已失效的旧键。
- 验证：
  - `cargo fmt --all -- --check`：通过；
  - `cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_lines`：**0 warning**；
  - `cargo nextest run -p lumino-rs --no-fail-fast`：**346 passed / 4 skipped**；
  - `cargo nextest run --workspace --no-fail-fast`：**5372 passed / 33 skipped**。

---

## 12. 集成测试补充（2026-12-12）

`RunnerInner` 需要真实窗口，不能无头构造；这里以「状态对象 + 真实调用顺序」补
跨模块流程测试，覆盖 M4 收拢后最容易回归的交互。

- 新增 `src/runner/tests.rs` + `src/runner/tests/app_flow.rs`（4 个流程用例）：
  - 启动提示 → 恢复询问 → 关窗 → 正常退出：文件保留链；
  - 恢复候选被加载流程消费后，退出保留条件归零；
  - 保存门（本地 / 云）与 `autosave_due` 共享真值，任一进行中拒绝排程；
  - 关闭确认的保存 / 放弃 / 取消三条路径。
- `src/runner/inner/persist/tests.rs` 新增 6 个设置保存 diff 用例：
  - 面板与配置一致时 `config_diff` 必须为 `None`（防每帧误判写盘）；
  - 合成器后端切换、语言偏好变化必须进入 diff；
  - LGS 响度阈值只在 LGS 会话下生效；
  - WinMM 输出设备只在 System 后端下生效；
  - 洋葱皮后端差异受落盘守卫控制。
- 验证：
  - `cargo fmt --all -- --check`：通过；
  - `cargo clippy --workspace --all-targets -- -D warnings -A clippy::too_many_lines`：**0 warning**；
  - `cargo nextest run -p lumino-rs --no-fail-fast`：**356 passed / 4 skipped**。

---

## 13. 变更记录

| 日期 | 内容 |
|---|---|
| 2026-12-12 | 初版：35 字段 / 266 方法基线、16 组归属、M4a–M4f 切片顺序 |
| 2026-12-12 | M4a ✅ 完成：`CloseFlowState` 抽取 + 5 单测；字段 35 → 34（人工口径） |
| 2026-12-12 | M4b ✅ 完成：`CloudState` 收拢 + 6 单测；字段 34 → 31（人工口径） |
| 2026-12-12 | M4c ✅ 完成：`AutosaveState` 收拢 + 5 单测；字段 31 → 23（人工口径） |
| 2026-12-12 | M4d ✅ 完成：`StartupState` + `UiTaskState` 收拢 + 6 单测；字段 23 → 19（人工口径） |
| 2026-12-12 | M4e ✅ 完成：`SaveGateState` + `GpuCheckRuntime` 收拢 + 6 单测；字段 19 → 16（人工口径） |
| 2026-12-12 | M4f ✅ 完成：78 个私有 helper 外移 + i18n 补登；方法 272 → 194 |
| 2026-12-12 | 集成测试补充：4 个跨模块流程 + 6 个设置 diff 用例 |
