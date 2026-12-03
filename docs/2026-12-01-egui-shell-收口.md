# egui 外壳收口：overlay 形状的集成遗留

> 2026-12-01 · 分支 `refactor/egui-native-shell`
>
> 关联：#345（REF-006 crate 改名）、#346（REF-007 窗口宿主收口）、#347（DEBT-24 App 层归属）
>
> 本文件只处理「egui 集成仍是 overlay 形状」这一批问题。窗口与交换链从哪来，仍在 #346；
> 应用状态与业务动作归谁，仍在 #347。

## 一、结论（2026-12-01 诊断时）

分三层看，结论不一样：

| 层 | 诊断时的现状 | 判定 |
|---|---|---|
| 合成（一帧怎么出图） | `Host::render_ui` 永远传 `Some(clear)`；gfx 离屏纹理交给 egui 采样，不再直接 blit 到 surface | 已是主窗口 |
| 交互（谁吃事件） | `Host::egui_owns_pointer` = 手工矩形表 `pointer_blocked` ∪ `ctx.layer_id_at != Background`；键盘用上一帧的 `text_edit_focused` 让位 | 仍是 overlay |
| 运行时 / API | 没有 `egui-winit`（全仓 0 处）；`OverlayInput`（486 行）手写事件翻译；`ime.rs` 手写 IME；每个窗口自建 `egui::Context`；`Overlay*` 命名；`clear=None` 死分支 | 仍是 overlay 遗产 |

也就是说：**画是 egui 画的，输入和运行时还活在上一代的叠加模型里。**

本表是诊断当时的快照，不回填：P1–P5 落地之后的实际状态见第五节的阶段表。

## 二、根因

`docs/2026-11-06-egui-ui-rewrite-execution-plan.md` Task 1.2「真实窗口叠加验证」写明：

> 在 上一代 `present` 之后、`frame.present()` 之前绘制……`chrome::show_bands()` 只画两条
> 不透明 band，其余区域完全不绘制，因此下层 上一代 画面保持可见，**输入仍全部由 上一代 处理**。

上一代整体移除后，绘制顺序反转了，**「输入仍由 上一代 处理」这条没有反转**：
于是变成 egui 画全部，输入先给 egui 筛一遍，剩下的交还画布。
`clear = None` 的叠加语义与 `pointer_blocked` 的 occlude 清单都是这条遗留的直接产物。

## 三、已经落地的缺陷（不是命名洁癖）

### 1. egui 文本框没有剪贴板

- 全仓 `egui::Event::Paste` / `Event::Copy` / `Event::Cut` / `output.copied_text` **0 处**；
- `platform_output` 只取了 `cursor_icon` 与 `ime` 两个字段，`commands` 从未读取。

后果：设置页、音轨重命名、素材重命名这些 egui `TextEdit` 里 Ctrl+C / Ctrl+V 不工作。
画布的复制粘贴走的是 `EditorAction::Copy` 另一条路，所以不会暴露问题。
粘贴所需的文本读取在 `egui_winit::State::on_window_event` 内部完成，
复制所需的 `PlatformOutput::commands` 需要交给 `handle_platform_output` 才会落盘。

### 2. 手写 IME / 光标与 egui 输出重复

`ime.rs` 的 `apply_ime_to_window` 与 `apply_egui_cursor` 各自维护一份状态缓存；
`egui_winit` 已实现同样语义（`set_ime_allowed` 去抖、`ime_cursor_rect_px` 去重、光标图标缓存）。
两份实现只在「谁先写」上不同，不构成第二套能力。

### 3. 命中判定有两份真相

`pointer_blocked` 是绘制侧手工登记的矩形（菜单、音频导出、形状抽屉、视频导出、形状画布），
`layer_id_at` 是 egui 自己的图层栈。面板布局一改，只要忘了登记，就会出现
「菜单下面点得到画布」或「面板里点不动」。egui 的 `Response` 已经是唯一真相，却没有被使用。

### 4. `clear: Option<wgpu::Color>` 是死参数

生产路径 `Host::render_ui` 恒传 `Some(clear)`；`None`（`LoadOp::Load` 叠加）只有测试构造。
保留它等于保留一条已无调用方的语义分支。

### 5. `Overlay*` 命名

`EguiOverlay` / `OverlayInput` / `OverlayFrame` / `OverlayActions` / `OverlayOutput` /
`render_egui_overlay` / `egui_overlay` 模块。这些名字描述的是「叠加在别人画面上」，
而现在的语义是「独占整窗的 egui 外壳」。

### 6. `PlatformOutput::commands` 整体未处理

除剪贴板外，`OutputCommand::OpenUrl` 也一并丢弃。当前 UI 没有 `Hyperlink`，
属于预防性修复：交给 `egui_winit::State::handle_platform_output` 即自然获得。

## 四、目标架构

```text
窗口宿主（ui-runtime / dialog / overlay_window）
  ├─ winit::Window + gfx surface          （#346 的范围）
  ├─ lumino_ui_runtime::EguiInput         ← P1 新增：egui_winit::State 包装
  │    ├─ on_window_event -> EventResponse { consumed, repaint }
  │    ├─ take_input      -> egui::RawInput
  │    └─ handle_platform_output -> 光标 / IME / 剪贴板 / OpenUrl
  └─ lumino_ui::Host
       ├─ egui::Context（由 Host 持有并暴露）
       ├─ EguiShell：绘制 + 纹理 + 画布命中模型
       └─ 只消费已翻译好的 RawInput / consumed，不再持有输入缓冲
```

三条约束：

1. `egui-winit` 需要真实 `&winit::Window`（`State::new` 要 display handle，
   `on_window_event` / `take_egui_input` / `handle_platform_output` 都要 `&Window`），
   因此 `EguiInput` 只能放在窗口宿主，不能放进只依赖 `dyn HostWindow` 的 `Host`。
2. `Host` 保留 `egui::Context` 的创建与主题 / 字体安装：`ui-runtime` 不反向依赖 `lumino-ui-egui`。
3. 画布不是 egui widget（亿级音符不走 widget 布局），但需要一个 `Sense::hover()` 的
   `Response` 来让 egui 拥有光标：`refresh_canvas_cursor` 算出的图标经 chrome channel 下发给
   `show_base_texture`，由 `on_hover_cursor` 落到 `platform_output.cursor_icon`。
   本期不把画布的按下 / 拖拽改成 `Response` 驱动——那是另一张卡（涉及 `CanvasEvent` 重构）。

## 五、阶段划分

| 阶段 | 内容 | 状态 |
|---|---|---|
| P1 | `ui-runtime` 引入 `egui-winit`，新增 `EguiInput` 包装（不接线） | ✅ `9232ae20` |
| P2 | 画布 hover `Response` + 光标通道（行为不变，为 egui 接管光标铺路） | ✅ `0a9c2613` |
| P3 | 三个窗口接入 `EguiInput`：事件翻译 + `RawInput` 进 `Host`；删除 `OverlayInput` / `clock.rs` | ✅ `3636e93b` |
| P4 | `PlatformOutput` 全量交 `egui-winit`：剪贴板 / OpenUrl / IME / 光标；删除 `ime.rs` / `apply_egui_cursor` / `apply_cursor_interaction` | ✅ `dc81fc2f` |
| P5a | 命名 `Overlay*` → `Shell*`：`EguiShell` / `ShellFrame` / `ShellActions` / `render_egui_shell` / `present_shell_frame` / `egui_shell` 模块（零行为变化） | ✅ `8ba266c8` |
| P5b | `Screen::clear` 改必选，删除 `LoadOp::Load` 叠加分支与两条叠加用例；文档与注释校正 | ✅ `6be379ce` |

P5 之后仍叫 `Overlay` 的都是真语义：`OverlayWindow` / `OverlaySpec`（进度窗、设备警告窗这类
真实浮窗）、`editor_overlay`（切割线 / 刀框 / 角度柔化预览）、`video_overlay`（导出遮挡层）、
`shape_overlay_panels` / `export_overlay_panels`（覆盖内容区的面板）。
`docs/2026-11-*` 的历史文档保留当时的旧名，不回改——它们记录的是当时的事实与度量。

每个阶段独立提交，提交前跑：

```bash
cargo fmt
cargo clippy -p <改动 crate> --all-targets -- -D warnings
cargo nextest run -p <改动 crate>
```

`lumino-ui-runtime` 目前没有默认测试（探针测试在 `probe` 特性下），
本 crate 的验收用 `cargo nextest run -p lumino-ui-runtime --no-tests pass`，
真正的行为覆盖落在 P3 / P4 的 `lumino-ui` / `lumino-dialog` / `lumino-rs` 用例。

## 六、手工冒烟（CI 无法覆盖）

2026-12-03 由用户在真机执行，未报告问题：

- [x] 设置页文本框：Ctrl+C / Ctrl+V / Ctrl+X / 右键菜单复制粘贴
- [x] 音轨重命名、素材重命名：同上（走 egui `TextEdit`，不是画布动作）
- [x] 输入法：中文预编辑串可见、候选窗跟随光标、失焦后裸字母快捷键恢复
- [x] 画布光标：卷帘内抓取 / 缩放 / 十字；`Interaction::Hidden` 后离开画布能恢复显示
- [x] 对话框（设置 / 形状抽屉）与浮窗（进度 / 设备警告）：光标与 IME 不串窗
- [x] 拖动窗口、连续点击播放按钮：无自旋（`LUMINO_CLICK_DIAG=1` 下不出现连续 flush）

## 七、设置页输入框「删除无效」的排查结论（2026-12-02）

真机反馈：输入框输入后全选删除，文字仍然存在，删除无效。

排查顺序与结论：

1. **不是输入桥。** 用临时探针（`winit` + `egui-winit` + 一个 `TextEdit`，未提交、
   用完即删）在本机实测：拼音组合期内按键被 `egui-winit` 的
   `NamedKey::Process` 过滤丢弃——这是**正确**行为，文本走 `Event::Ime(Commit)`；
   组合结束（空格 / 回车提交）之后再按 `Ctrl+A` 与 `Delete`，egui 事件队列里
   分别收到 `Key { key: A, ctrl }` 与 `Key { key: Delete }`，文本被清空。
   **键盘入口无罪**，P4 的 `allow_ime` 不是本次根因。
2. **不是行内重命名。** `sidebar_rename_bands.rs` 新增「全选 + Delete」用例：
   草稿按空串回传，跨帧成立。
3. **是「值回到模型」这一层。** 设置页数值输入框每帧把模型里的解析结果重新
   格式化成文本（`editing.history_total_limit.to_string()`），而生产侧用
   `parse_setting` 收口（`ui-settings/panel/update_groups.rs`）：空串解析失败
   → 不写回 → 下一帧仍旧值。于是「删除」在控件里生效了，又被模型顶回去。
   同形状还有 `HistoryEntryLimit` / `MergeWindowMs`、音频页文本行，以及
   `if let Ok(..) = parse` 的 `AutoScroll*` 一类处理器。

修复落在控件层而不是状态层：`widgets::draft_text_input` 在**聚焦期间**把文本
存在 `ctx.data`（键 = 输入框 id + `"draft"`），失焦后仍以模型为唯一真相，
聚焦瞬间用模型值重建草稿。这样「输入框原文归控件、合法性归落盘」成为一条
可复用规则（`ui-settings` 对 `AutosaveIntervalMinsChanged` 本来就是这么写的）。
`numeric_input` 随之要求调用方给**稳定 id**——自动 id 在行重排后会漂移，
焦点与草稿都会错位。

回归用例：`crates/editor/ui-egui/tests/settings_text_draft.rs`
（全选删除后输入框不再显示旧值；合法值仍然写回模型）。

## 八、不做

- 不改 #346 的窗口 / surface 创建路径（本批只改 egui 运行时状态）。
- 不改 #347 的 App 层归属。
- 不把画布输入改成 `Response` 驱动（只做 hover 光标）。
- 不动 DSP 只读区、不动落盘格式。
- 不引入 `accesskit`（`egui-winit` 默认不带；无障碍是独立决策）。
