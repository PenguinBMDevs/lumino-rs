package dev.penguinbm.lumino;

import android.app.Activity;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.DocumentsContract;
import android.provider.Settings;
import android.util.Log;

import java.io.File;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/**
 * 系统文件管理器桥（SAF）。
 *
 * <p>Rust 侧通过 JNI 调 {@link #pick}，本方法在 Rust 的 native 线程上阻塞等待，
 * 真正的 {@code launcher.launch} 投递到 UI 线程，因此不会卡死界面。
 *
 * <p>返回的是**真实路径**而不是 {@code content://} URI：Lumino 的存储层、Ctrl+S
 * 与音色库扫描全部基于 {@code std::fs::Path}，只有解析成真实路径才能保持原有
 * 语义。解析依赖 {@code MANAGE_EXTERNAL_STORAGE}（所有文件访问），未授权时先
 * 跳系统设置页；用户拒绝则返回 {@code null}（按取消处理）。
 */
public final class FilePicker {
    private static final String TAG = "lumino";
    private static final int REQUEST_CODE = 0x4c55; // 'LU'

    /** 选择文件（ACTION_OPEN_DOCUMENT）。 */
    public static final int MODE_OPEN = 0;
    /** 选择保存位置（ACTION_CREATE_DOCUMENT）。 */
    public static final int MODE_SAVE = 1;
    /** 选择目录（ACTION_OPEN_DOCUMENT_TREE）。 */
    public static final int MODE_DIR = 2;

    private static final Object LOCK = new Object();
    private static boolean busy;
    private static CountDownLatch resultLatch;
    private static String resultPath;
    private static CountDownLatch permissionLatch;

    private FilePicker() {}

    /**
     * JNI 入口：唤起系统文件管理器并等待结果。
     *
     * @param activity      MainActivity 实例（由 ndk-context 提供）
     * @param mime          MIME 过滤，空串按 {@code * / *}（无空格）
     * @param suggestedName 保存对话框的默认文件名，可为空
     * @param mode          {@link #MODE_OPEN} / {@link #MODE_SAVE} / {@link #MODE_DIR}
     * @return 真实路径；取消、未授权或无法解析时返回 {@code null}
     */
    public static String pick(Activity activity, String mime, String suggestedName, int mode) {
        synchronized (LOCK) {
            if (busy) {
                Log.w(TAG, "FilePicker: 已有选择器在等待结果，忽略本次请求");
                return null;
            }
            busy = true;
        }
        try {
            if (!ensureAllFilesAccess(activity)) {
                Log.w(TAG, "FilePicker: 未授予「所有文件访问」权限，按取消处理");
                return null;
            }
            CountDownLatch latch = new CountDownLatch(1);
            synchronized (LOCK) {
                resultLatch = latch;
                resultPath = null;
            }
            activity.runOnUiThread(() -> startPicker(activity, mime, suggestedName, mode, latch));
            try {
                if (!latch.await(10, TimeUnit.MINUTES)) {
                    Log.w(TAG, "FilePicker: 等待文件选择结果超时");
                }
            } catch (InterruptedException interrupted) {
                Thread.currentThread().interrupt();
            }
            synchronized (LOCK) {
                String path = resultPath;
                resultPath = null;
                resultLatch = null;
                return path;
            }
        } finally {
            synchronized (LOCK) {
                busy = false;
            }
        }
    }

    /** 由 MainActivity.onActivityResult 转发；返回 true 表示已消费。 */
    public static boolean onActivityResult(Activity activity, int requestCode, int resultCode, Intent data) {
        if (requestCode != REQUEST_CODE) {
            return false;
        }
        String path = null;
        if (resultCode == Activity.RESULT_OK && data != null) {
            Uri uri = data.getData();
            if (uri != null) {
                path = resolvePath(activity, uri);
                if (path == null) {
                    Log.w(TAG, "FilePicker: 无法把 URI 解析为真实路径: " + uri);
                }
            }
        }
        CountDownLatch latch;
        synchronized (LOCK) {
            resultPath = path;
            latch = resultLatch;
        }
        if (latch != null) {
            latch.countDown();
        }
        return true;
    }

    /** 由 MainActivity.onResume 转发：从系统设置页返回时唤醒权限等待。 */
    public static void onResume() {
        CountDownLatch latch;
        synchronized (LOCK) {
            latch = permissionLatch;
        }
        if (latch != null) {
            latch.countDown();
        }
    }

    /** 确保已授予「所有文件访问」；Android 11 以下按旧存储模型直接放行。 */
    private static boolean ensureAllFilesAccess(Activity activity) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            return true;
        }
        if (Environment.isExternalStorageManager()) {
            return true;
        }
        CountDownLatch latch = new CountDownLatch(1);
        synchronized (LOCK) {
            permissionLatch = latch;
        }
        activity.runOnUiThread(() -> {
            try {
                Intent intent = new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION);
                intent.setData(Uri.parse("package:" + activity.getPackageName()));
                activity.startActivity(intent);
            } catch (Exception error) {
                Log.e(TAG, "FilePicker: 打开「所有文件访问」设置页失败", error);
                latch.countDown();
            }
        });
        try {
            latch.await(2, TimeUnit.MINUTES);
        } catch (InterruptedException interrupted) {
            Thread.currentThread().interrupt();
        }
        synchronized (LOCK) {
            permissionLatch = null;
        }
        return Environment.isExternalStorageManager();
    }

    private static void startPicker(
            Activity activity, String mime, String suggestedName, int mode, CountDownLatch latch) {
        Intent intent;
        String resolvedMime = (mime == null || mime.isEmpty()) ? "*/*" : mime;
        switch (mode) {
            case MODE_SAVE:
                intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
                intent.addCategory(Intent.CATEGORY_OPENABLE);
                intent.setType(resolvedMime);
                if (suggestedName != null && !suggestedName.isEmpty()) {
                    intent.putExtra(Intent.EXTRA_TITLE, suggestedName);
                }
                break;
            case MODE_DIR:
                intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
                break;
            case MODE_OPEN:
            default:
                intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                intent.addCategory(Intent.CATEGORY_OPENABLE);
                intent.setType(resolvedMime);
                break;
        }
        try {
            activity.startActivityForResult(intent, REQUEST_CODE);
        } catch (Exception error) {
            Log.e(TAG, "FilePicker: 启动系统文件管理器失败", error);
            synchronized (LOCK) {
                resultPath = null;
            }
            latch.countDown();
        }
    }

    /** {@code content://} → 真实路径；无法解析返回 null。 */
    private static String resolvePath(Context context, Uri uri) {
        try {
            if (ContentResolver.SCHEME_FILE.equals(uri.getScheme())) {
                return uri.getPath();
            }
            if (DocumentsContract.isDocumentUri(context, uri)) {
                String authority = uri.getAuthority();
                String documentId = DocumentsContract.getDocumentId(uri);
                // 系统文件管理器（设备存储 / SD 卡）唯一支持的解析分支。
                if ("com.android.externalstorage.documents".equals(authority)) {
                    String[] parts = documentId.split(":", 2);
                    if (parts.length == 2) {
                        File root = "primary".equalsIgnoreCase(parts[0])
                                ? Environment.getExternalStorageDirectory()
                                : new File("/storage/" + parts[0]);
                        return new File(root, parts[1]).getAbsolutePath();
                    }
                }
                // 「下载内容」页：系统把真实路径编码成 `raw:/storage/...`。
                if ("com.android.providers.downloads.documents".equals(authority)) {
                    if (documentId.startsWith("raw:")) {
                        return documentId.substring("raw:".length());
                    }
                    // 少数版本用 `msf:<id>`：按 MediaStore 反查 `_data`。
                    String rawId = documentId.startsWith("msf:")
                            ? documentId.substring("msf:".length())
                            : documentId;
                    Uri publicDownloads =
                            Uri.parse("content://downloads/public_downloads");
                    try (android.database.Cursor cursor = context.getContentResolver().query(
                            publicDownloads,
                            new String[] {"_data"},
                            "_id=?",
                            new String[] {rawId},
                            null)) {
                        if (cursor != null && cursor.moveToFirst()) {
                            int column = cursor.getColumnIndex("_data");
                            if (column >= 0) {
                                return cursor.getString(column);
                            }
                        }
                    } catch (Exception ignored) {
                        // 查询失败继续走最后的 null，由调用方按取消处理。
                    }
                }
            }
        } catch (Exception error) {
            Log.w(TAG, "FilePicker: 解析 URI 失败: " + uri, error);
        }
        return null;
    }
}
