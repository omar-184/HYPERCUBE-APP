package app.hypercube;

import android.Manifest;
import android.app.NativeActivity;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.IntentSender;
import android.content.SharedPreferences;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.Matrix;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.CancellationSignal;
import android.os.ParcelFileDescriptor;
import android.print.PageRange;
import android.print.PrintAttributes;
import android.print.PrintDocumentAdapter;
import android.print.PrintDocumentInfo;
import android.print.PrintManager;
import android.provider.OpenableColumns;
import android.system.Os;
import android.util.Log;
import android.util.Size;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.InputMethodManager;
import android.webkit.MimeTypeMap;

import androidx.annotation.NonNull;
import androidx.camera.core.CameraSelector;
import androidx.camera.core.ImageAnalysis;
import androidx.camera.core.ImageCapture;
import androidx.camera.core.ImageCaptureException;
import androidx.camera.core.ImageProxy;
import androidx.camera.core.resolutionselector.ResolutionSelector;
import androidx.camera.core.resolutionselector.ResolutionStrategy;
import androidx.camera.lifecycle.ProcessCameraProvider;
import androidx.core.content.ContextCompat;
import androidx.core.content.FileProvider;
import androidx.lifecycle.Lifecycle;
import androidx.lifecycle.LifecycleOwner;
import androidx.lifecycle.LifecycleRegistry;

import com.google.common.util.concurrent.ListenableFuture;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.ByteBuffer;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Hypercube on Android. The whole app is Rust (libhypercube.so, from
 * crates/hc-android) drawn by Slint inside this NativeActivity; this class
 * only does what needs Android's Java interfaces:
 *
 * - points the Rust side at its libraries and OCR models (environment
 *   variables, set before the native side starts);
 * - the system file picker ({@link #pickFiles}), files sent to the app
 *   ("Open with" and Share to Hypercube), the share sheet
 *   ({@link #shareFile}), the clipboard ({@link #copyText},
 *   {@link #clipboardText}, {@link #pastePictures}), printing ({@link #printPdf}) and opening a
 *   web page ({@link #openPage});
 * - the camera on the Scan screen: preview frames for the live page
 *   outline ({@link #cameraStart}) and full-size photos
 *   ({@link #cameraCapture}).
 *
 * Rust calls the public methods by name through JNI, from its own thread;
 * answers go back through the native methods, which Rust hands to the
 * window's thread. Chosen and received files are copied into the app's
 * own folders first, so Rust only ever sees plain file paths; a copy that
 * was saved is written back to its document ({@link #saveBack}).
 *
 * The only network use is {@link #webOpen}: the update check reads the
 * latest release from api.github.com, and an update the person asked for
 * is downloaded from this app's releases ({@link #installUpdate} then
 * installs it).
 */
public class HypercubeActivity extends NativeActivity implements LifecycleOwner {
    private static final String TAG = "Hypercube";
    private static final int PICK = 41;
    private static final int SAVE = 91;
    /** Keys in {@link #homes} beside the paths. */
    private static final String STAMP = "as saved: ";
    private static final String SAVING = "saving";
    private static final int CAMERA_PERMISSION = 42;
    private static final int MICROPHONE_PERMISSION = 43;
    /** Preview frames sent to Rust at most this often (milliseconds). */
    private static final long FRAME_GAP = 120;

    static {
        // NativeActivity loads the library its own way, which does not
        // register it for Java's native methods; this does.
        System.loadLibrary("hypercube");
    }

    // Answers to Rust (implemented in crates/hc-android).
    private native void onPicked(int id, String paths);
    private native void onFrame(byte[] rgba, int width, int height);
    private native void onPhoto(String path);
    private native void onTest(String action);
    private native void onInstall(String answer);
    private native void onAside();
    private native void onCopying(String name, boolean failed);
    private native void onSavedBack(String path, String answer);

    private final LifecycleRegistry lifecycle = new LifecycleRegistry(this);
    private final ExecutorService work = Executors.newSingleThreadExecutor();
    private final ExecutorService cameraWork = Executors.newSingleThreadExecutor();
    private boolean started;
    private int pickId;

    private ProcessCameraProvider cameraProvider;
    private ImageCapture capture;
    private volatile boolean cameraWanted;
    private long lastFrame;
    private boolean sentFrame;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        setUpEnvironment();
        super.onCreate(savedInstanceState);
        // Neither may hold up the screen: a file can be large, and the
        // models are unpacked once after each installation.
        openFrom(getIntent());
        work.execute(this::unpackModels);
        lifecycle.setCurrentState(Lifecycle.State.CREATED);
        Log.i(TAG, "activity created" + (savedInstanceState != null ? " again (restored)" : ""));
        testAction(getIntent());
    }

    /**
     * The emulator check (scripts/android-smoke.sh) presses buttons by
     * sending {@code --es hypercube.test open|save|scan|camera|sheet|
     * leftovers|update}: the same as pressing Open, Scan photos, Camera, New
     * spreadsheet or, with an update of this app put in its Documents folder
     * as update.apk, Install now ({@code leftovers} makes the folders 0.4.0
     * could leave). Only the emulator's build listens: other apps can send this too.
     */
    private void testAction(Intent intent) {
        if (!BuildConfig.TEST_BUTTONS) {
            return;
        }
        String action = intent != null ? intent.getStringExtra("hypercube.test") : null;
        if (action == null || action.isEmpty()) {
            return;
        }
        Log.i(TAG, "test: " + action);
        new android.os.Handler(android.os.Looper.getMainLooper())
                .postDelayed(() -> work.execute(() -> onTest(action)), 2000);
    }

    @Override
    protected void onStart() {
        super.onStart();
        lifecycle.setCurrentState(Lifecycle.State.STARTED);
    }

    @Override
    protected void onResume() {
        super.onResume();
        lifecycle.setCurrentState(Lifecycle.State.RESUMED);
    }

    @Override
    protected void onPause() {
        lifecycle.setCurrentState(Lifecycle.State.STARTED);
        onAside();
        super.onPause();
    }

    @Override
    protected void onStop() {
        lifecycle.setCurrentState(Lifecycle.State.CREATED);
        super.onStop();
    }

    @Override
    protected void onDestroy() {
        lifecycle.setCurrentState(Lifecycle.State.DESTROYED);
        if (installStatus != null) {
            unregisterReceiver(installStatus);
        }
        work.shutdown();
        cameraWork.shutdown();
        super.onDestroy();
    }

    @NonNull
    @Override
    public Lifecycle getLifecycle() {
        return lifecycle;
    }

    // ----- setting up -------------------------------------------------

    /**
     * Tells the Rust side where PDFium, ONNX Runtime and the OCR models
     * are, and gives it a temporary folder it may write to.
     */
    private void setUpEnvironment() {
        String libs = getApplicationInfo().nativeLibraryDir;
        File models = new File(getFilesDir(), "ocr-models");
        try {
            Os.setenv("HC_PDFIUM_DIR", libs, true);
            Os.setenv("HC_ORT_LIB", new File(libs, "libonnxruntime.so").getPath(), true);
            Os.setenv("HC_OCR_MODELS", models.getPath(), true);
            Os.setenv("TMPDIR", getCacheDir().getPath(), true);
        } catch (Exception e) {
            Log.w(TAG, "could not set the environment", e);
        }
    }

    /**
     * Copies the OCR models out of the APK once per installed version
     * (ONNX Runtime reads them as files).
     */
    private void unpackModels() {
        try {
            unpackModels(new File(getFilesDir(), "ocr-models"));
        } catch (Exception e) {
            Log.w(TAG, "OCR models could not be unpacked", e);
        }
    }

    private void unpackModels(File dir) throws Exception {
        PackageInfo info = getPackageManager().getPackageInfo(getPackageName(), 0);
        String stamp = info.versionName + " " + info.lastUpdateTime;
        File mark = new File(dir, ".unpacked");
        if (mark.exists() && stamp.equals(readSmall(mark))) {
            return;
        }
        dir.mkdirs();
        String[] names = getAssets().list("ocr-models");
        if (names == null) {
            return;
        }
        byte[] buf = new byte[1 << 16];
        for (String name : names) {
            // Under another name until it is whole: the app may be reading.
            File part = new File(dir, name + ".part");
            try (InputStream in = getAssets().open("ocr-models/" + name);
                 OutputStream out = new FileOutputStream(part)) {
                int n;
                while ((n = in.read(buf)) > 0) {
                    out.write(buf, 0, n);
                }
            }
            if (!part.renameTo(new File(dir, name))) {
                throw new java.io.IOException("could not put " + name + " in place");
            }
        }
        try (OutputStream out = new FileOutputStream(mark)) {
            out.write(stamp.getBytes("UTF-8"));
        }
    }

    private static String readSmall(File f) {
        try (InputStream in = new java.io.FileInputStream(f)) {
            byte[] b = new byte[256];
            int n = in.read(b);
            return n > 0 ? new String(b, 0, n, "UTF-8") : "";
        } catch (Exception e) {
            return "";
        }
    }

    /** The app's Documents folder (the same one the Rust side saves to). */
    private File documents() {
        File base = getExternalFilesDir(null);
        if (base == null) {
            base = getFilesDir();
        }
        File dir = new File(base, "Documents");
        dir.mkdirs();
        return dir;
    }

    // ----- files ------------------------------------------------------

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        testAction(intent);
        openFrom(intent);
    }

    /** Copies the files an intent carries, then has Rust open them. */
    private void openFrom(Intent intent) {
        work.execute(() -> {
            List<String> paths = copyIn(intent);
            if (!paths.isEmpty()) {
                onPicked(0, String.join("\n", paths));
            }
        });
    }

    /** Copies the files an "Open with" or Share intent carries. */
    @SuppressWarnings("deprecation") // the typed getters need Android 13
    private List<String> copyIn(Intent intent) {
        List<Uri> uris = new ArrayList<>();
        if (intent != null) {
            String action = intent.getAction();
            if (Intent.ACTION_VIEW.equals(action) && intent.getData() != null) {
                uris.add(intent.getData());
            } else if (Intent.ACTION_SEND.equals(action)) {
                Uri u = intent.getParcelableExtra(Intent.EXTRA_STREAM);
                if (u != null) {
                    uris.add(u);
                }
            } else if (Intent.ACTION_SEND_MULTIPLE.equals(action)) {
                ArrayList<Uri> list = intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
                if (list != null) {
                    uris.addAll(list);
                }
            }
        }
        return copyAll(uris, true);
    }

    /**
     * Opens the system file picker. {@code mimes} is a comma-separated
     * list of content types; the answer goes to Rust as request {@code id}.
     */
    public void pickFiles(String mimes, boolean multiple, int id) {
        runOnUiThread(() -> {
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            intent.addCategory(Intent.CATEGORY_OPENABLE);
            String[] types = mimes.isEmpty() ? new String[] {"*/*"} : mimes.split(",");
            intent.setType(types.length == 1 ? types[0] : "*/*");
            if (types.length > 1) {
                intent.putExtra(Intent.EXTRA_MIME_TYPES, types);
            }
            intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, multiple);
            pickId = id;
            try {
                startActivityForResult(intent, PICK);
            } catch (Exception e) {
                Log.w(TAG, "no file picker", e);
                onPicked(id, "");
            }
        });
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == SAVE) {
            placeChosen(resultCode == RESULT_OK && data != null ? data.getData() : null);
            return;
        }
        if (requestCode != PICK) {
            return;
        }
        int id = pickId;
        Log.i(TAG, "picker answered: request " + id + ", result " + resultCode);
        List<Uri> uris = new ArrayList<>();
        if (resultCode == RESULT_OK && data != null) {
            if (data.getClipData() != null) {
                ClipData clip = data.getClipData();
                for (int i = 0; i < clip.getItemCount(); i++) {
                    uris.add(clip.getItemAt(i).getUri());
                }
            } else if (data.getData() != null) {
                uris.add(data.getData());
            }
        }
        work.execute(() -> {
            List<String> paths = copyAll(uris, true);
            Log.i(TAG, "picked " + paths.size() + " of " + uris.size() + " files");
            onPicked(id, String.join("\n", paths));
        });
    }

    /**
     * Copies each document into the app's "Opened" folder. With
     * {@code remember}, Save later writes to the document itself too.
     */
    private List<String> copyAll(List<Uri> uris, boolean remember) {
        List<String> out = new ArrayList<>();
        for (Uri uri : uris) {
            String name = "File";
            try {
                if ("file".equals(uri.getScheme()) && uri.getPath() != null) {
                    out.add(uri.getPath());
                    continue;
                }
                name = nameOf(uri);
                if (remember) {
                    onCopying(name, false);
                }
                out.add(copyOne(uri, name, remember).getPath());
            } catch (Exception e) {
                Log.w(TAG, "could not copy " + uri, e);
                if (remember) {
                    onCopying(name, true);
                }
            }
        }
        return out;
    }

    private String nameOf(Uri uri) {
        String name = null;
        try (Cursor c = getContentResolver().query(uri, null, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                int n = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                if (n >= 0) {
                    name = c.getString(n);
                }
            }
        }
        return name == null || name.isEmpty() ? "File" : name.replace('/', '_');
    }

    /**
     * Copies a document in, always: one with the same name and size may
     * hold other results. A copy of the same document from before is
     * replaced, unless it holds changes that never reached the document.
     */
    private File copyOne(Uri uri, String name, boolean remember) throws Exception {
        File dir = new File(documents(), "Opened");
        dir.mkdirs();
        File part = File.createTempFile("coming", ".part", dir);
        try {
            try (InputStream in = getContentResolver().openInputStream(uri);
                 OutputStream o = new FileOutputStream(part)) {
                if (in == null) {
                    throw new java.io.IOException("nothing to read");
                }
                pour(in, o);
            }
            File target = new File(dir, name);
            for (Map.Entry<String, ?> e : homes().getAll().entrySet()) {
                File copy = new File(e.getKey());
                if (uri.toString().equals(e.getValue()) && copy.exists()) {
                    target = copy;
                }
            }
            if (target.exists() && !sameBytes(target, part)) {
                String path = target.getPath();
                boolean ours = uri.toString().equals(homes().getString(path, null))
                        && stamp(target).equals(homes().getString(STAMP + path, null));
                if (!ours) {
                    target = freeName(dir, name);
                }
            }
            if (!sameBytes(target, part) && !part.renameTo(target)) {
                throw new java.io.IOException("could not put the copy in place");
            }
            if (remember) {
                remember(target, uri);
            }
            return target;
        } finally {
            part.delete();
        }
    }

    private static void pour(InputStream in, OutputStream out) throws java.io.IOException {
        byte[] buf = new byte[1 << 16];
        int n;
        while ((n = in.read(buf)) > 0) {
            out.write(buf, 0, n);
        }
    }

    private static boolean sameBytes(File a, File b) throws java.io.IOException {
        if (!a.exists() || a.length() != b.length()) {
            return false;
        }
        try (InputStream x = new java.io.BufferedInputStream(new FileInputStream(a), 1 << 16);
             InputStream y = new java.io.BufferedInputStream(new FileInputStream(b), 1 << 16)) {
            int c;
            while ((c = x.read()) >= 0) {
                if (c != y.read()) {
                    return false;
                }
            }
            return true;
        }
    }

    // ----- saving to where a file came from ----------------------------

    /** Which document each copy belongs to, and its state when they were last the same. */
    private SharedPreferences homes() {
        return getSharedPreferences("documents", MODE_PRIVATE);
    }

    private static String stamp(File f) {
        return f.length() + " " + f.lastModified();
    }

    /** The copy {@code file} and the document {@code uri} are the same now. */
    private void remember(File file, Uri uri) {
        try {
            // So that Save still works after the phone was restarted. Only
            // the system's file picker gives this; others allow it for now.
            getContentResolver().takePersistableUriPermission(uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
        } catch (SecurityException e) {
            Log.i(TAG, "a document that may not be kept");
        }
        homes().edit()
                .putString(file.getPath(), uri.toString())
                .putString(STAMP + file.getPath(), stamp(file))
                .apply();
    }

    /**
     * The copies in the "Opened" folder that may go, one a line: unchanged
     * since they and their document were the same, the document still there,
     * and not among {@code open} (one a line). What is known about copies
     * that are gone is forgotten.
     */
    public String finishedCopies(String open) {
        List<String> inUse = java.util.Arrays.asList(open.split("\n"));
        List<String> out = new ArrayList<>();
        SharedPreferences.Editor forget = homes().edit();
        for (Map.Entry<String, ?> e : homes().getAll().entrySet()) {
            String path = e.getKey();
            String stampThen = homes().getString(STAMP + path, null);
            if (stampThen == null || !(e.getValue() instanceof String)) {
                continue;
            }
            File copy = new File(path);
            if (!copy.exists()) {
                forget.remove(path).remove(STAMP + path);
            } else if ("Opened".equals(copy.getParentFile().getName())
                    && !inUse.contains(path)
                    && stamp(copy).equals(stampThen)
                    && isThere(Uri.parse((String) e.getValue()))) {
                out.add(path);
            }
        }
        forget.apply();
        return String.join("\n", out);
    }

    /** Whether a document still exists, as far as its app tells. */
    private boolean isThere(Uri uri) {
        try (Cursor c = getContentResolver().query(uri, null, null, null, null)) {
            return c != null && c.moveToFirst();
        } catch (SecurityException e) {
            // Its app let this one read it only once: it was handed over,
            // and nothing says that it went away.
            return true;
        } catch (RuntimeException e) {
            return false;
        }
    }

    /**
     * A file in the app's folder was saved: writes it to the document it is
     * a copy of. Without one, asks where to put it when {@code ask}. The
     * answer goes to {@link #onSavedBack}.
     */
    public void saveBack(String path, boolean ask) {
        work.execute(() -> {
            String home = homes().getString(path, null);
            if (home != null) {
                writeTo(path, Uri.parse(home));
            } else if (ask) {
                saveTo(path);
            } else {
                onSavedBack(path, "inside");
            }
        });
    }

    /** Android's own "Save to" screen for a file in the app's folder. */
    public void saveTo(String path) {
        runOnUiThread(() -> {
            Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
            intent.addCategory(Intent.CATEGORY_OPENABLE);
            intent.setType(typeOf(path));
            intent.putExtra(Intent.EXTRA_TITLE, new File(path).getName());
            // Android may end the app while its screen is open.
            homes().edit().putString(SAVING, path).commit();
            try {
                startActivityForResult(intent, SAVE);
            } catch (Exception e) {
                Log.w(TAG, "no screen to choose a place", e);
                onSavedBack(path, "inside");
            }
        });
    }

    /** The answer of {@link #saveTo}; null when it was left. */
    private void placeChosen(Uri uri) {
        String path = homes().getString(SAVING, null);
        homes().edit().remove(SAVING).apply();
        if (path == null) {
            return;
        }
        work.execute(() -> {
            if (uri == null) {
                onSavedBack(path, "inside");
            } else {
                writeTo(path, uri);
            }
        });
    }

    private void writeTo(String path, Uri uri) {
        File file = new File(path);
        // "wt" empties the document first: a shorter file must not keep
        // the end of the longer one.
        try (InputStream in = new FileInputStream(file);
             OutputStream out = getContentResolver().openOutputStream(uri, "wt")) {
            if (out == null) {
                throw new java.io.IOException("nothing to write to");
            }
            pour(in, out);
            out.flush();
        } catch (Exception e) {
            Log.w(TAG, "could not write the document", e);
            onSavedBack(path, "failed");
            return;
        }
        remember(file, uri);
        onSavedBack(path, "saved");
    }

    private static String typeOf(String path) {
        int dot = path.lastIndexOf('.');
        String ext = dot < 0 ? "" : path.substring(dot + 1).toLowerCase(Locale.ROOT);
        String type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext);
        return type != null ? type : "application/octet-stream";
    }

    /** {@code name}, or "name (2)" and so on if it is taken. */
    private static File freeName(File dir, String name) {
        File f = new File(dir, name);
        int dot = name.lastIndexOf('.');
        String stem = dot > 0 ? name.substring(0, dot) : name;
        String ext = dot > 0 ? name.substring(dot) : "";
        for (int i = 2; f.exists(); i++) {
            f = new File(dir, stem + " (" + i + ")" + ext);
        }
        return f;
    }

    /** Sends a file to another app through the share sheet. */
    public void shareFile(String path) {
        runOnUiThread(() -> {
            try {
                File file = new File(path);
                Uri uri = FileProvider.getUriForFile(this, getPackageName() + ".files", file);
                Intent send = new Intent(Intent.ACTION_SEND);
                send.setType(typeOf(path));
                send.putExtra(Intent.EXTRA_STREAM, uri);
                send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                startActivity(Intent.createChooser(send, getString(R.string.share_with)));
            } catch (Exception e) {
                Log.w(TAG, "could not share " + path, e);
            }
        });
    }

    /**
     * Opens the screen keyboard again after the person closed it. Slint's
     * view for typed text lies over the native one and is still the one
     * being typed into; nothing changes when the keyboard is open.
     */
    public void showKeyboard() {
        runOnUiThread(() -> {
            ViewGroup content = findViewById(android.R.id.content);
            InputMethodManager keyboard = getSystemService(InputMethodManager.class);
            for (int i = 0; content != null && i < content.getChildCount(); i++) {
                View view = content.getChildAt(i);
                if (view.onCheckIsTextEditor()) {
                    view.requestFocus();
                    keyboard.showSoftInput(view, 0);
                    return;
                }
            }
        });
    }

    /** Puts text on the clipboard. */
    public void copyText(String text) {
        runOnUiThread(() -> {
            ClipboardManager cm = getSystemService(ClipboardManager.class);
            if (cm != null) {
                cm.setPrimaryClip(ClipData.newPlainText("Hypercube", text));
            }
        });
    }

    /**
     * The pictures on the clipboard, copied into the app's folder, one path
     * a line; empty when there are none.
     */
    public String pastePictures() {
        ClipboardManager cm = getSystemService(ClipboardManager.class);
        List<Uri> uris = new ArrayList<>();
        ClipData clip = cm == null ? null : cm.getPrimaryClip();
        if (clip != null) {
            for (int i = 0; i < clip.getItemCount(); i++) {
                Uri u = clip.getItemAt(i).getUri();
                if (u == null) {
                    continue;
                }
                String type = getContentResolver().getType(u);
                if (type != null && type.startsWith("image/")) {
                    uris.add(u);
                }
            }
        }
        return String.join("\n", copyAll(uris, false));
    }

    /** The text on the clipboard, or "". */
    public String clipboardText() {
        ClipData clip = clip();
        StringBuilder all = new StringBuilder();
        for (int i = 0; clip != null && i < clip.getItemCount(); i++) {
            CharSequence text = clip.getItemAt(i).getText();
            if (text != null) {
                all.append(all.length() > 0 ? "\n" : "").append(text);
            }
        }
        return all.toString();
    }

    /** The same with its looks, where the app it comes from gave them, or "". */
    public String clipboardHtml() {
        ClipData clip = clip();
        String html = clip == null || clip.getItemCount() != 1
                ? null : clip.getItemAt(0).getHtmlText();
        return html == null ? "" : html;
    }

    private ClipData clip() {
        ClipboardManager cm = getSystemService(ClipboardManager.class);
        return cm == null ? null : cm.getPrimaryClip();
    }

    /** Shows Android's print dialog for a PDF; Android draws the pages. */
    public void printPdf(String path) {
        runOnUiThread(() -> {
            PrintManager pm = getSystemService(PrintManager.class);
            if (pm == null) {
                return;
            }
            File file = new File(path);
            String name = file.getName();
            pm.print(name, new PrintDocumentAdapter() {
                @Override
                public void onLayout(PrintAttributes oldAttributes, PrintAttributes newAttributes,
                        CancellationSignal cancel, LayoutResultCallback callback, Bundle extras) {
                    if (cancel.isCanceled()) {
                        callback.onLayoutCancelled();
                        return;
                    }
                    PrintDocumentInfo info = new PrintDocumentInfo.Builder(name)
                            .setContentType(PrintDocumentInfo.CONTENT_TYPE_DOCUMENT)
                            .build();
                    callback.onLayoutFinished(info, !newAttributes.equals(oldAttributes));
                }

                @Override
                public void onWrite(PageRange[] pages, ParcelFileDescriptor destination,
                        CancellationSignal cancel, WriteResultCallback callback) {
                    try (InputStream in = new FileInputStream(file);
                         OutputStream out = new FileOutputStream(destination.getFileDescriptor())) {
                        byte[] buf = new byte[1 << 16];
                        int n;
                        while ((n = in.read(buf)) > 0) {
                            if (cancel.isCanceled()) {
                                callback.onWriteCancelled();
                                return;
                            }
                            out.write(buf, 0, n);
                        }
                        callback.onWriteFinished(new PageRange[] {PageRange.ALL_PAGES});
                    } catch (Exception e) {
                        callback.onWriteFailed(e.getMessage());
                    }
                }
            }, null);
        });
    }

    /** Opens an https page in the browser. */
    public void openPage(String url) {
        String low = url.toLowerCase(java.util.Locale.ROOT);
        if (!low.startsWith("https://") && !low.startsWith("http://") && !low.startsWith("mailto:")) {
            return;
        }
        runOnUiThread(() -> {
            try {
                startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
            } catch (Exception e) {
                Log.w(TAG, "no browser for " + url, e);
            }
        });
    }

    // ----- updates ----------------------------------------------------

    /** Where the app may ask: release lookups, and this app's release files. */
    private static final String LOOKUPS = "https://api.github.com/repos/";
    private static final String RELEASES =
            "https://github.com/omar-184/HYPERCUBE-APP/releases/download/";
    private static final String INSTALL_STATUS = "app.hypercube.INSTALL_STATUS";

    private final Map<Integer, HttpURLConnection> webCalls = new ConcurrentHashMap<>();
    private final AtomicInteger nextWebCall = new AtomicInteger(1);
    private BroadcastReceiver installStatus;

    /**
     * Starts a {@code GET} for the update check or an update's download;
     * nothing else is asked. Called from Rust's own threads, never the
     * window's. Gives the status, a space and the call's number (for
     * {@link #webRead} and {@link #webClose}), or "!" and why it failed.
     * Nothing about the person or their files is sent.
     */
    public String webOpen(String url) {
        if (!url.startsWith(LOOKUPS) && !url.startsWith(RELEASES)) {
            return "!only this app's releases are asked for";
        }
        HttpURLConnection c = null;
        try {
            String version = getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
            c = (HttpURLConnection) new URL(url).openConnection();
            c.setConnectTimeout(10000);
            c.setReadTimeout(15000);
            // (never from https to http)
            c.setInstanceFollowRedirects(true);
            c.setRequestProperty("User-Agent", "Hypercube/" + version);
            if (url.startsWith(LOOKUPS)) {
                c.setRequestProperty("Accept", "application/vnd.github+json");
            }
            int status = c.getResponseCode();
            int call = nextWebCall.getAndIncrement();
            webCalls.put(call, c);
            return status + " " + call;
        } catch (Exception e) {
            if (c != null) {
                c.disconnect();
            }
            return "!" + e;
        }
    }

    /**
     * The next piece of a reply: null at its end, and an empty array when
     * the connection failed.
     */
    public byte[] webRead(int call) {
        HttpURLConnection c = webCalls.get(call);
        if (c == null) {
            return new byte[0];
        }
        try {
            InputStream in = c.getResponseCode() >= 400 ? c.getErrorStream() : c.getInputStream();
            if (in == null) {
                return null;
            }
            byte[] buf = new byte[1 << 17];
            int n = in.read(buf);
            return n < 0 ? null : Arrays.copyOf(buf, n);
        } catch (Exception e) {
            Log.w(TAG, "the connection was cut", e);
            return new byte[0];
        }
    }

    /** Ends a call started with {@link #webOpen}. */
    public void webClose(int call) {
        HttpURLConnection c = webCalls.remove(call);
        if (c != null) {
            c.disconnect();
        }
    }

    /**
     * Installs a downloaded update of this app over it. Android asks the
     * person first (from Android 12 it may skip that when the app has
     * updated itself before), checks that the update is signed like the
     * app, and closes the app when it replaces it. If it does not, the
     * reason goes to Rust ({@link #onInstall}).
     */
    public void installUpdate(String path) {
        work.execute(() -> {
            PackageInstaller installer = getPackageManager().getPackageInstaller();
            int id = -1;
            try {
                PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(
                        PackageInstaller.SessionParams.MODE_FULL_INSTALL);
                // nothing but this app can be installed this way
                params.setAppPackageName(getPackageName());
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    params.setRequireUserAction(
                            PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
                }
                File file = new File(path);
                params.setSize(file.length());
                id = installer.createSession(params);
                try (PackageInstaller.Session session = installer.openSession(id)) {
                    try (InputStream in = new FileInputStream(file);
                         OutputStream out = session.openWrite("update", 0, file.length())) {
                        byte[] buf = new byte[1 << 17];
                        int n;
                        while ((n = in.read(buf)) > 0) {
                            out.write(buf, 0, n);
                        }
                        session.fsync(out);
                    }
                    session.commit(installStatusSender(id));
                }
            } catch (Exception e) {
                Log.w(TAG, "the update could not be installed", e);
                if (id != -1) {
                    try {
                        installer.abandonSession(id);
                    } catch (Exception gone) {
                        Log.i(TAG, "session " + id + " is gone already");
                    }
                }
                onInstall("failed");
            }
        });
    }

    /** Where Android says how the installation goes: only it can send there. */
    private synchronized IntentSender installStatusSender(int session) {
        if (installStatus == null) {
            installStatus = new BroadcastReceiver() {
                @Override
                public void onReceive(Context context, Intent intent) {
                    installAnswer(intent);
                }
            };
            ContextCompat.registerReceiver(this, installStatus, new IntentFilter(INSTALL_STATUS),
                    ContextCompat.RECEIVER_NOT_EXPORTED);
        }
        Intent intent = new Intent(INSTALL_STATUS).setPackage(getPackageName());
        // Android adds its answer to the intent, so it must be changeable
        int flags = PendingIntent.FLAG_UPDATE_CURRENT
                | (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S ? PendingIntent.FLAG_MUTABLE : 0);
        return PendingIntent.getBroadcast(this, session, intent, flags).getIntentSender();
    }

    @SuppressWarnings("deprecation") // the typed getter needs Android 13
    private void installAnswer(Intent intent) {
        int status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS,
                PackageInstaller.STATUS_FAILURE);
        Log.i(TAG, "update: status " + status + " "
                + intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE));
        String answer = null;
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            Intent ask = intent.getParcelableExtra(Intent.EXTRA_INTENT);
            try {
                startActivity(ask);
            } catch (Exception e) {
                Log.w(TAG, "Android's question could not be shown", e);
                answer = "failed";
            }
        } else if (status == PackageInstaller.STATUS_FAILURE_ABORTED) {
            answer = "cancelled";
        } else if (status != PackageInstaller.STATUS_SUCCESS) {
            answer = "failed";
        }
        if (answer != null) {
            String a = answer;
            work.execute(() -> onInstall(a));
        }
    }

    // ----- microphone -------------------------------------------------

    /** "yes" when the microphone may be used; else asks the person for it. */
    public String microphoneAllowed() {
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                == PackageManager.PERMISSION_GRANTED) {
            return "yes";
        }
        runOnUiThread(() -> requestPermissions(
                new String[] {Manifest.permission.RECORD_AUDIO}, MICROPHONE_PERMISSION));
        return "asked";
    }

    // ----- camera -----------------------------------------------------

    /** Starts the camera (asking for permission the first time). */
    public void cameraStart(String unused) {
        cameraWanted = true;
        runOnUiThread(() -> {
            if (!getPackageManager().hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)) {
                onPhoto("!none");
            } else if (checkSelfPermission(Manifest.permission.CAMERA)
                    != PackageManager.PERMISSION_GRANTED) {
                requestPermissions(new String[] {Manifest.permission.CAMERA}, CAMERA_PERMISSION);
            } else {
                openCamera();
            }
        });
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(requestCode, permissions, results);
        if (requestCode != CAMERA_PERMISSION) {
            return;
        }
        if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) {
            if (cameraWanted) {
                openCamera();
            }
        } else {
            onPhoto("!denied");
        }
    }

    private void openCamera() {
        ListenableFuture<ProcessCameraProvider> future = ProcessCameraProvider.getInstance(this);
        future.addListener(() -> {
            try {
                cameraProvider = future.get();
                if (!cameraWanted) {
                    return;
                }
                ResolutionSelector small = new ResolutionSelector.Builder()
                        .setResolutionStrategy(new ResolutionStrategy(new Size(640, 480),
                                ResolutionStrategy.FALLBACK_RULE_CLOSEST_LOWER_THEN_HIGHER))
                        .build();
                ImageAnalysis analysis = new ImageAnalysis.Builder()
                        .setOutputImageFormat(ImageAnalysis.OUTPUT_IMAGE_FORMAT_RGBA_8888)
                        .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                        .setResolutionSelector(small)
                        .build();
                analysis.setAnalyzer(cameraWork, this::frame);
                capture = new ImageCapture.Builder()
                        .setCaptureMode(ImageCapture.CAPTURE_MODE_MAXIMIZE_QUALITY)
                        .build();
                CameraSelector which = cameraProvider.hasCamera(CameraSelector.DEFAULT_BACK_CAMERA)
                        ? CameraSelector.DEFAULT_BACK_CAMERA
                        : CameraSelector.DEFAULT_FRONT_CAMERA;
                cameraProvider.unbindAll();
                cameraProvider.bindToLifecycle(this, which, analysis, capture);
                Log.i(TAG, "camera started");
            } catch (Exception e) {
                Log.w(TAG, "camera failed", e);
                onPhoto("!none");
            }
        }, ContextCompat.getMainExecutor(this));
    }

    /** A preview frame: turned upright and sent to Rust as RGBA. */
    private void frame(ImageProxy image) {
        try {
            long now = System.currentTimeMillis();
            if (!cameraWanted || now - lastFrame < FRAME_GAP) {
                return;
            }
            lastFrame = now;
            Bitmap bmp = image.toBitmap();
            int turn = image.getImageInfo().getRotationDegrees();
            if (turn != 0) {
                Matrix m = new Matrix();
                m.postRotate(turn);
                bmp = Bitmap.createBitmap(bmp, 0, 0, bmp.getWidth(), bmp.getHeight(), m, true);
            }
            if (bmp.getConfig() != Bitmap.Config.ARGB_8888) {
                bmp = bmp.copy(Bitmap.Config.ARGB_8888, false);
            }
            // ARGB_8888 bitmaps hold their pixels as R, G, B, A bytes
            ByteBuffer buf = ByteBuffer.allocate(bmp.getWidth() * bmp.getHeight() * 4);
            bmp.copyPixelsToBuffer(buf);
            if (!sentFrame) {
                sentFrame = true;
                Log.i(TAG, "first camera frame " + bmp.getWidth() + "x" + bmp.getHeight());
            }
            onFrame(buf.array(), bmp.getWidth(), bmp.getHeight());
        } catch (Throwable e) {
            Log.w(TAG, "camera frame failed", e);
        } finally {
            image.close();
        }
    }

    /** Takes a full-size photo into Documents/Camera; Rust gets its path. */
    public void cameraCapture(String unused) {
        runOnUiThread(() -> {
            if (capture == null) {
                onPhoto("!none");
                return;
            }
            File dir = new File(documents(), "Camera");
            dir.mkdirs();
            String stamp = new SimpleDateFormat("yyyyMMdd-HHmmss", Locale.ROOT).format(new Date());
            File file = freeName(dir, "Photo " + stamp + ".jpg");
            ImageCapture.OutputFileOptions options =
                    new ImageCapture.OutputFileOptions.Builder(file).build();
            capture.takePicture(options, cameraWork, new ImageCapture.OnImageSavedCallback() {
                @Override
                public void onImageSaved(@NonNull ImageCapture.OutputFileResults results) {
                    onPhoto(file.getPath());
                }

                @Override
                public void onError(@NonNull ImageCaptureException e) {
                    String why = e.getMessage();
                    onPhoto("!" + (why != null ? why : "camera error " + e.getImageCaptureError()));
                }
            });
        });
    }

    /** Stops the camera. */
    public void cameraStop(String unused) {
        cameraWanted = false;
        runOnUiThread(() -> {
            if (cameraProvider != null) {
                cameraProvider.unbindAll();
            }
            capture = null;
        });
    }
}
