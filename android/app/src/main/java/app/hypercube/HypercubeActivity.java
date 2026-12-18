package app.hypercube;

import android.Manifest;
import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.Matrix;
import android.net.Uri;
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

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.nio.ByteBuffer;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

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
 *   {@link #pastePictures}), printing ({@link #printPdf}) and opening a
 *   web page ({@link #openPage});
 * - the camera on the Scan screen: preview frames for the live page
 *   outline ({@link #cameraStart}) and full-size photos
 *   ({@link #cameraCapture}).
 *
 * Rust calls the public methods by name through JNI, from its own thread;
 * answers go back through the native methods, which Rust hands to the
 * window's thread. Chosen and received files are copied into the app's
 * own folders first, so Rust only ever sees plain file paths.
 *
 * The only network use is {@link #webGet}: the update check reads the
 * latest release number from api.github.com, and nothing else is asked.
 */
public class HypercubeActivity extends NativeActivity implements LifecycleOwner {
    private static final String TAG = "Hypercube";
    private static final int PICK = 41;
    private static final int CAMERA_PERMISSION = 42;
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

    private final LifecycleRegistry lifecycle = new LifecycleRegistry(this);
    private final ExecutorService work = Executors.newSingleThreadExecutor();
    private final ExecutorService cameraWork = Executors.newSingleThreadExecutor();
    private final Object openedLock = new Object();
    private final List<String> opened = new ArrayList<>();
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
        synchronized (openedLock) {
            opened.addAll(copyIn(getIntent()));
        }
        super.onCreate(savedInstanceState);
        lifecycle.setCurrentState(Lifecycle.State.CREATED);
        Log.i(TAG, "activity created" + (savedInstanceState != null ? " again (restored)" : ""));
        testAction(getIntent());
    }

    /**
     * The emulator check (scripts/android-smoke.sh) presses buttons by
     * sending {@code --es hypercube.test open|scan|camera}: the same as
     * pressing Open, Scan photos or Camera. Nothing else reads it.
     */
    private void testAction(Intent intent) {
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
            unpackModels(models);
        } catch (Exception e) {
            Log.w(TAG, "OCR models could not be unpacked", e);
        }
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
            try (InputStream in = getAssets().open("ocr-models/" + name);
                 OutputStream out = new FileOutputStream(new File(dir, name))) {
                int n;
                while ((n = in.read(buf)) > 0) {
                    out.write(buf, 0, n);
                }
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

    /** Files sent to the app when it started, one path a line (Rust asks once). */
    public String takeOpened() {
        synchronized (openedLock) {
            String out = String.join("\n", opened);
            opened.clear();
            return out;
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        testAction(intent);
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
        return copyAll(uris);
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
            List<String> paths = copyAll(uris);
            Log.i(TAG, "picked " + paths.size() + " of " + uris.size() + " files");
            onPicked(id, String.join("\n", paths));
        });
    }

    /** Copies each document into the app's "Opened" folder. */
    private List<String> copyAll(List<Uri> uris) {
        List<String> out = new ArrayList<>();
        File dir = new File(documents(), "Opened");
        dir.mkdirs();
        for (Uri uri : uris) {
            try {
                if ("file".equals(uri.getScheme()) && uri.getPath() != null) {
                    out.add(uri.getPath());
                    continue;
                }
                long size = -1;
                String name = null;
                try (Cursor c = getContentResolver().query(uri, null, null, null, null)) {
                    if (c != null && c.moveToFirst()) {
                        int n = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                        int s = c.getColumnIndex(OpenableColumns.SIZE);
                        if (n >= 0) {
                            name = c.getString(n);
                        }
                        if (s >= 0 && !c.isNull(s)) {
                            size = c.getLong(s);
                        }
                    }
                }
                if (name == null || name.isEmpty()) {
                    name = "File";
                }
                name = name.replace('/', '_');
                File target = new File(dir, name);
                // the same file chosen again: use the copy already there
                if (target.exists() && size >= 0 && target.length() == size) {
                    out.add(target.getPath());
                    continue;
                }
                target = freeName(dir, name);
                try (InputStream in = getContentResolver().openInputStream(uri);
                     OutputStream o = new FileOutputStream(target)) {
                    if (in == null) {
                        continue;
                    }
                    byte[] buf = new byte[1 << 16];
                    int n;
                    while ((n = in.read(buf)) > 0) {
                        o.write(buf, 0, n);
                    }
                }
                out.add(target.getPath());
            } catch (Exception e) {
                Log.w(TAG, "could not copy " + uri, e);
            }
        }
        return out;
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
                String ext = MimeTypeMap.getFileExtensionFromUrl(Uri.fromFile(file).toString());
                String type = ext == null ? null
                        : MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext.toLowerCase(Locale.ROOT));
                Intent send = new Intent(Intent.ACTION_SEND);
                send.setType(type != null ? type : "application/octet-stream");
                send.putExtra(Intent.EXTRA_STREAM, uri);
                send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                startActivity(Intent.createChooser(send, getString(R.string.share_with)));
            } catch (Exception e) {
                Log.w(TAG, "could not share " + path, e);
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
        return String.join("\n", copyAll(uris));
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
        if (!url.startsWith("https://")) {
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

    // ----- update check -----------------------------------------------

    /**
     * The update check's one request: {@code GET https://api.github.com}
     * followed by {@code path}. Called from Rust's own thread, never the
     * window's. Gives the status, a new line and the reply's text, or "!"
     * and why it failed. Nothing about the person or their files is sent.
     */
    public String webGet(String path) {
        if (!path.startsWith("/repos/")) {
            return "!only release lookups are asked";
        }
        HttpURLConnection c = null;
        try {
            String version = getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
            c = (HttpURLConnection) new URL("https://api.github.com" + path).openConnection();
            c.setConnectTimeout(10000);
            c.setReadTimeout(10000);
            c.setInstanceFollowRedirects(true);
            c.setRequestProperty("User-Agent", "Hypercube/" + version);
            c.setRequestProperty("Accept", "application/vnd.github+json");
            int status = c.getResponseCode();
            InputStream in = status >= 400 ? c.getErrorStream() : c.getInputStream();
            ByteArrayOutputStream body = new ByteArrayOutputStream();
            if (in != null) {
                try (InputStream r = in) {
                    byte[] buf = new byte[1 << 14];
                    int n;
                    while ((n = r.read(buf)) > 0 && body.size() < (1 << 20)) {
                        body.write(buf, 0, n);
                    }
                }
            }
            return status + "\n" + new String(body.toByteArray(), StandardCharsets.UTF_8);
        } catch (Exception e) {
            return "!" + e;
        } finally {
            if (c != null) {
                c.disconnect();
            }
        }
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
