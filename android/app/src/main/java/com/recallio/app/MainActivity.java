package com.recallio.app;

import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.util.Log;
import android.widget.Toast;

import com.google.androidgamesdk.GameActivity;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.HashMap;
import java.util.Map;

/**
 * GameActivity host for the Rust Recallio library plus a small JNI bridge for
 * Android's Storage Access Framework (system file picker / save dialog).
 *
 * Rust calls the static methods pickFile / saveFile / finishSave; Java reports
 * results back through the nativeFileResult / nativeSaveReady callbacks
 * implemented in `src/platform/android.rs`.
 */
public class MainActivity extends GameActivity {
    private static final String TAG = "Recallio";
    private static final int REQUEST_OPEN = 41001;
    private static final int REQUEST_SAVE = 41002;

    private static MainActivity instance;
    private static String pendingOpenMime = "*/*";
    private static String pendingSaveName = "export.apkg";
    private static int activeRequestId = 0;
    private static final Map<String, Uri> pendingSaves = new HashMap<>();

    private static native void nativeFileResult(int requestId, String path);

    private static native void nativeSaveReady(int requestId, String path);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        instance = this;
    }

    @Override
    protected void onDestroy() {
        if (instance == this) {
            instance = null;
        }
        super.onDestroy();
    }

    /** Called from Rust: open the system document picker for an existing file. */
    public static void pickFile(int requestId, String mime) {
        final MainActivity activity = instance;
        if (activity == null) {
            nativeFileResult(requestId, "");
            return;
        }
        activeRequestId = requestId;
        pendingOpenMime = (mime == null || mime.isEmpty()) ? "*/*" : mime;
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType(pendingOpenMime);
        try {
            activity.startActivityForResult(intent, REQUEST_OPEN);
        } catch (Exception e) {
            Log.e(TAG, "pickFile failed", e);
            nativeFileResult(requestId, "");
        }
    }

    /** Called from Rust: ask the system where to save an exported deck. */
    public static void saveFile(int requestId, String fileName) {
        final MainActivity activity = instance;
        if (activity == null) {
            nativeSaveReady(requestId, "");
            return;
        }
        activeRequestId = requestId;
        pendingSaveName = (fileName == null || fileName.isEmpty())
                ? "export.apkg" : fileName;
        Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("*/*");
        intent.putExtra(Intent.EXTRA_TITLE, pendingSaveName);
        try {
            activity.startActivityForResult(intent, REQUEST_SAVE);
        } catch (Exception e) {
            Log.e(TAG, "saveFile failed", e);
            nativeSaveReady(requestId, "");
        }
    }

    /**
     * Called from Rust once the export job has written the file to the cache
     * path returned by saveFile. Copies it to the document the user picked.
     */
    public static void finishSave(String path) {
        final MainActivity activity = instance;
        if (activity == null) {
            return;
        }
        final Uri uri = pendingSaves.remove(path);
        if (uri == null) {
            Toast.makeText(activity, R.string.export_failed, Toast.LENGTH_LONG).show();
            return;
        }
        try (InputStream in = new FileInputStream(path);
             OutputStream out = activity.getContentResolver().openOutputStream(uri, "w")) {
            if (out == null) {
                throw new IllegalStateException("cannot open output stream");
            }
            copy(in, out);
            //noinspection ResultOfMethodCallIgnored
            new File(path).delete();
            Toast.makeText(activity, R.string.export_saved, Toast.LENGTH_SHORT).show();
        } catch (Exception e) {
            Log.e(TAG, "finishSave failed", e);
            String msg = activity.getString(R.string.export_failed) + ": " + e.getMessage();
            Toast.makeText(activity, msg, Toast.LENGTH_LONG).show();
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQUEST_OPEN) {
            int id = activeRequestId;
            if (resultCode != RESULT_OK || data == null || data.getData() == null) {
                nativeFileResult(id, "");
                return;
            }
            Uri uri = data.getData();
            try {
                String name = displayName(uri);
                File dir = new File(getCacheDir(), "picked");
                ensureDir(dir);
                File out = new File(dir, id + "_" + sanitize(name));
                try (InputStream in = getContentResolver().openInputStream(uri);
                     OutputStream os = new FileOutputStream(out)) {
                    if (in == null) {
                        throw new IllegalStateException("cannot open input stream");
                    }
                    copy(in, os);
                }
                nativeFileResult(id, out.getAbsolutePath());
            } catch (Exception e) {
                Log.e(TAG, "reading picked file failed", e);
                nativeFileResult(id, "");
            }
        } else if (requestCode == REQUEST_SAVE) {
            int id = activeRequestId;
            if (resultCode != RESULT_OK || data == null || data.getData() == null) {
                nativeSaveReady(id, "");
                return;
            }
            Uri uri = data.getData();
            try {
                File dir = new File(getCacheDir(), "outbox");
                ensureDir(dir);
                File out = new File(dir, id + "_" + sanitize(pendingSaveName));
                pendingSaves.put(out.getAbsolutePath(), uri);
                nativeSaveReady(id, out.getAbsolutePath());
            } catch (Exception e) {
                Log.e(TAG, "preparing export target failed", e);
                nativeSaveReady(id, "");
            }
        }
    }

    private static void ensureDir(File dir) {
        if (!dir.exists() && !dir.mkdirs()) {
            throw new IllegalStateException("cannot create " + dir);
        }
    }

    private String displayName(Uri uri) {
        String name = null;
        try (Cursor cursor = getContentResolver().query(uri, null, null, null, null)) {
            if (cursor != null && cursor.moveToFirst()) {
                int idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                if (idx >= 0) {
                    name = cursor.getString(idx);
                }
            }
        } catch (Exception ignored) {
            // fall back to the URI path below
        }
        if (name == null || name.isEmpty()) {
            String last = uri.getLastPathSegment();
            name = (last == null || last.isEmpty()) ? "file" : last;
        }
        return name;
    }

    private static String sanitize(String name) {
        if (name == null) {
            return "file";
        }
        String cleaned = name.replace('/', '_').replace('\\', '_').replace('\0', '_');
        return cleaned.isEmpty() ? "file" : cleaned;
    }

    private static void copy(InputStream in, OutputStream out) throws IOException {
        byte[] buffer = new byte[8192];
        int n;
        while ((n = in.read(buffer)) > 0) {
            out.write(buffer, 0, n);
        }
        out.flush();
    }
}
