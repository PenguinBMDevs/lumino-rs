# Lumino Android 壳工程

本目录是 lumino-rs 的 Android 打包壳，承载 egui 运行时的正式主程序
（`lumino-rs`，Rust 侧入口为 `src/lib.rs` 的 `android_main`）。壳只负责 Activity、
原生库加载、软键盘/剪贴板桥与主题；UI、渲染、日志全部在 Rust 侧。

## 前置条件

| 依赖 | 要求 | 说明 |
|---|---|---|
| JDK | 17 或 21 | `JAVA_HOME` 指向 JDK，Gradle 用 |
| Android SDK | `platforms/android-34` | `ANDROID_HOME` / `ANDROID_SDK_ROOT` 指向 SDK |
| Android NDK | r26+（本机 r30.0.14904198） | Rust 交叉编译需要 clang 与 ar |
| `cargo-ndk` | 4.x | `cargo install cargo-ndk` |
| Rust target | `aarch64-linux-android` + `x86_64-linux-android` | `rustup target add aarch64-linux-android x86_64-linux-android`（后者给模拟器） |

`local.properties`（`sdk.dir=...`）**不入库**，AGP 也可直接读 `ANDROID_HOME`。

## 构建

```bash
# Windows
scripts\build-android.bat            # 默认 arm64-v8a
# Linux / macOS
./scripts/build-android.sh

# 等价的手动两步（release 带 LTO，首次编译约 20 分钟）
cargo ndk -t arm64-v8a -P 28 -o android/app/src/main/jniLibs build -p lumino-rs --release
cd android && ./gradlew --no-daemon assembleDebug

# 设备迭代推荐 fast-release：opt-level 1、无 LTO，可跑且编译快
cargo ndk -t arm64-v8a -P 28 -o android/app/src/main/jniLibs build -p lumino-rs --profile fast-release
```

产物：`android/app/build/outputs/apk/debug/app-debug.apk`

> `fast-release` 保留调试符号，`.so` 近 1 GB、APK 安装会被 MIUI 拒绝；装之前先
> `llvm-strip --strip-debug app/src/main/jniLibs/arm64-v8a/liblumino.so`（约 60 MB）。
> 正式包走 `--release`（`strip = true`），无此问题。

## 安装与看日志

```bash
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
adb logcat -s lumino               # 本项目 tracing 日志（tag = lumino）
adb logcat -s lumino:W             # 只看 WARN 及以上（级别已按真实 tracing 级别落盘）
adb logcat -s RustStdoutStderr     # Rust panic / stdio
```

日志链路：`tracing::*` 事件与第三方 crate 的 `log` 记录（经 `LogTracer`）汇入同一条
`EnvFilter` 过滤链，再由 `src/logging/logcat.rs` 的 Layer 直写 liblog。**不要**改用
`android_logger`/`log::info!` 出口——`log` 门面已被 `LogTracer` 占用，会成环。

日志级别在**编译期**固化（Android 应用进程没有可用环境变量）：

```bash
RUST_LOG=debug ./scripts/build-android.sh          # 默认：debug 构建 debug / release info
RUST_LOG=lumino_gfx=trace ./scripts/build-android.sh
```

Windows 下同理：`set RUST_LOG=debug` 后运行 `scripts\build-android.bat`。

首屏应显示主界面。点按/拖动/双指缩放应即刻响应；点输入框弹出软键盘；中文不是豆腐块
（内置子集字体 + `/system/fonts` 回退）。

## 关键约定（改之前先读）

1. **`games-activity` 版本强绑定 `3.0.5`，别乱升降**：Java 侧的 `GameActivity` 必须与
   「`android-activity 0.6.1` 自带的 AGDK C++ glue」的 `RegisterNatives` 表签名逐一对上：
   - glue 要求 `initializeNativeCode(String,String,String,AssetManager,byte[],Configuration)J`
     与 `onTouchEventNative(J,MotionEvent,IIIIIJJIIIIIIFF)Z`；
   - `1.2.2` 连 `initializeNativeCode` 都少参数；`2.0.2` 的 Java 侧 `onTouchEventNative`
     只有 `(J,MotionEvent)` —— 两者都会在启动瞬间
     `SIGABRT: RegisterNatives failed for 'com/google/androidgamesdk/GameActivity'`；
   - `3.0.x` / `4.x` 签名才一致（`javap` 逐版本核对过，3.0.5 实测可跑）。
2. **`compileSdk 34`**：`3.0.5` 与 appcompat 的要求；需
   `sdkmanager "platforms;android-34"`。`targetSdk 34`。
3. **必须带 `androidx.appcompat`**：`GameActivity` 继承 `AppCompatActivity`，缺它 javac
   会报「无法访问 AppCompatActivity」，并连带所有继承方法（`getWindow()` 等）全部失踪；
   主题必须是 `Theme.AppCompat` 派生（见 `res/values/themes.xml`）。
4. **原生库名三处一致**：`cargo [lib] name = "lumino"` ⇄
   `AndroidManifest` 的 `android.app.lib_name` ⇄ `MainActivity` 的
   `System.loadLibrary("lumino")`。
5. **jniLibs 不入库**：`.so` 由 `cargo ndk -o app/src/main/jniLibs` 产出，已在
   `.gitignore` 排除。
6. **不做 C/C++ 编译**：没有 CMake/ndk-build，故 `build.gradle` 不声明 `ndkVersion`。

## 模拟器（已验证：Android 13 / API 33 / x86_64）

宿主为 x86_64，必须额外产出 `x86_64` 的 `.so`（`abiFilters` 已含两种 ABI）。

```bash
# 1) 装系统镜像（约 1.6GB）+ 建 AVD
sdkmanager --install "system-images;android-33;google_apis;x86_64"
avdmanager create avd -n lumino_api33 -k "system-images;android-33;google_apis;x86_64" -d pixel_5

# 2) 无窗口启动（Windows 需 WHPX；-accel-check 确认）
emulator -avd lumino_api33 -no-window -no-audio -no-boot-anim -no-snapshot \
         -gpu swiftshader_indirect -memory 2048 -cores 4

# 3) 等启动 → 装 → 拉日志与截图
adb wait-for-device && adb shell 'while [ "$(getprop sys.boot_completed)" != 1 ]; do sleep 2; done'
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
adb shell am start -n dev.penguinbm.lumino.probe/dev.penguinbm.lumino.MainActivity
adb logcat -s lumino
adb exec-out screencap -p > screen.png
```

**历史结果（2026-10-18，探针阶段，API 33 / x86_64 / SwiftShader）**：
下表验证的是已删除的 `crates/tools/android-probe`，只保留作环境基线参考（wgpu 建面、
字体、输入链路结论对正式版仍成立）。egui 运行时的真机结果见本节末尾。

| 检查项 | 结果 |
|---|---|
| `android_main` 被拉起、进程存活 | ✅ `pidof` 有值 |
| wgpu 建面 | ✅ `surface=1080x2340 scale=2.625 format=Rgba8UnormSrgb adapter="SwiftShader Device"` |
| 中文渲染 | ✅ 内置 Noto Sans SC（2211 KB / 2210 KB）注册成功，截图有字形像素 |
| 触摸→点击 | ✅ 连续 3 次 tap `+1`，计数文本区像素逐次变化（0→1→2→3） |
| 回前台重建 | ✅ HOME 后再进入，`resumed` 重建图形栈并继续渲染 |
| 软键盘/IME | ⚠️ `showSoftInput` 被系统忽略（`InputEnabledSurfaceView ... is not served`），需真机或后续接 GameTextInput 再验 |

## 真机验证（2026-12-04，egui 运行时）

设备：Redmi `2405CRPFDC`（dizi）/ Android 16 / arm64-v8a / Adreno 710（Vulkan）。
`dev` 与 `fast-release` 两种 profile 均实测通过。

| 检查项 | 结果 |
|---|---|
| 进程存活 | ✅ `pidof dev.penguinbm.lumino.probe` 有值 |
| tracing → logcat | ✅ `I/W/D/E` 级别、target、字段齐全；winit/wgpu 的 `log` 记录经 `LogTracer` 汇入 |
| 级别过滤 | ✅ `adb logcat -s lumino:W` 只剩 W/E，`:E` 只剩 ERROR |
| 文件日志 | ✅ `files/logs/lumino_*.log` 每行带时间戳/级别/target（不再是 63 字节空壳） |
| egui 首帧 | ✅ `egui 外壳首帧：size=[2560,1600] ppp=2 format=Rgba8UnormSrgb primitives=15 drawn=15` |
| 中文/字体 | ✅ 内置 Noto Sans SC 注入成功，界面中文正常 |
| MIDI/音频 | ⚠️ 系统 MIDI（midir）Android 不可用、未设音色库 → XSynth 未生效，播放无声（下一阶段） |

### 构建 profile 与 android_main 栈

`android_main` 运行在 AGDK 创建的线程上，**栈只有 1 MB**。`Runner` 初始化会把
`WindowState` / `RunnerInner` 这类大状态按值搬运，opt-level 0 不做返回值消除，实测
`resumed_start` 155KB + `init_inner` 518KB + `init_window_state` 302KB ≈ 975KB（还不含
winit 自身帧），真机启动即 `SIGSEGV / Cause: stack pointer is not in a rw map`。

因此 `Cargo.toml` 给根 crate 的 dev profile 固定 `opt-level = 1`（与 xsynth/export 的
dev 优化同理），`cargo ndk ... build` 的 debug APK 也能正常启动。修改 Runner 的
初始化结构（新增按值返回的大结构）时，必须重新量一遍这条链。

## 目录

```
android/
├── app/
│   ├── build.gradle           # compileSdk 34 / minSdk 28 / arm64-v8a + x86_64
│   └── src/main/
│       ├── AndroidManifest.xml
│       ├── java/dev/penguinbm/lumino/MainActivity.java
│       └── res/values/{strings,themes}.xml
├── gradle/wrapper/            # Gradle 8.10.2
├── build.gradle               # AGP 8.8.0
├── settings.gradle
└── gradle.properties
```
