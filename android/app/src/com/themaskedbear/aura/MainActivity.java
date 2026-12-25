package com.themaskedbear.aura;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.text.Editable;
import android.text.InputType;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.animation.DecelerateInterpolator;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.List;
import java.util.Locale;
import java.util.UUID;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Material 3 Expressive Android UI for AURA lossless audio:
 * - Warm sage-charcoal dark surfaces (#10130F / #1A1E18 / #A4DCA2) + optional sage-cream light mode
 * - Docked bottom bar with animated wavy progress edge & capsule-indicator navigation
 * - Full-bleed Now Playing sheet with dynamic pastel art tinting, Shuffle/Repeat, & live volume slider
 * - Searchable Library (title/artist/album) with underline tabs, sort pill, Shuffle All, & List/Grid toggle
 * - Smart auto-routing & BLAKE3-256 deduplication across file picker, open-with, and folder scan
 * - Cancelable batch converter preserving metadata drafts & scroll state
 * - In-app bottom sheet modals for Output/Signal Path, Sleep Timer, live Queue, and Track Actions
 */
public class MainActivity extends Activity implements MediaPlaybackService.Listener, SensorEventListener {
    private static final int REQ_PICK_CONVERT = 101;
    private static final int REQ_PICK_PLAY = 102;
    private static final int REQ_PICK_VERIFY = 103;
    private static final int REQ_PICK_REPAIR = 104;
    private static final int REQ_SCAN_CONVERT_DIR = 105;
    private static final int REQ_SCAN_AURA_DIR = 106;
    private static final int REQ_SAVE_AS = 107;
    private static final int REQ_NOTIF = 201;

    private static final int TAB_LIBRARY = 0;
    private static final int TAB_CONVERT = 1;
    private static final int TAB_VERIFY = 2;

    private static final int CAT_ALL = 0;
    private static final int CAT_HIRES = 1;
    private static final int CAT_DSD = 2;

    private static final int SORT_LATEST = 0;
    private static final int SORT_TITLE = 1;
    private static final int SORT_QUALITY = 2;

    private static final String[] LOSSLESS_EXTS = {
            ".flac", ".wav", ".wave", ".rf64", ".aiff", ".aif", ".aifc", ".au", ".snd", ".dsf", ".dff"
    };
    private static final String[] AURA_EXTS = { ".aura" };

    private SharedPreferences prefs;
    private AuraLibrary library;
    private AuraTheme theme;
    private int activeTab = TAB_LIBRARY;
    private int lastRenderedTab = -1;

    // Library view state
    private int libraryCategory = CAT_ALL;
    private int librarySort = SORT_LATEST;
    private boolean libraryGridMode = false;
    private String libraryQuery = "";
    private LinearLayout libraryResultsBox;
    private View libraryClearBtn;

    // Convert state
    private int presetCode = 1;
    private int parityK = 0;
    private int parityP = 0;
    private boolean autoSaveDownloads = true;
    private String draftTitle = "";
    private String draftArtist = "";
    private final List<JSONObject> convertResults = new ArrayList<>();
    private String convertStatus = "";
    private float convertProgress = 0f;
    private boolean converting = false;
    private final AtomicBoolean cancelConvert = new AtomicBoolean(false);
    private String pendingSaveAsPath = "";

    // Updater state
    private AuraUpdater.UpdateInfo availableUpdate;
    private File pendingInstallApk;
    private String updateBannerText = "";
    private boolean checkingUpdate = false;
    private boolean downloadingUpdate = false;

    // Verify / Heal state
    private JSONObject verifyResult;
    private JSONObject repairResult;
    private String repairedFilePath = "";
    private String verifyBusyMsg = "";

    // Playback state
    private MediaPlaybackService service;
    private boolean bound = false;
    private String pendingPlayPath = "";
    private boolean pendingOpenSheetOnTrack = false;
    private JSONObject nowInfo;
    private String nowPath = "";
    private Bitmap nowArt;
    private AuraTheme.TonalScheme nowScheme = AuraTheme.deriveTonal(null, "aura");
    private String nowOutputMode = "AUTO 32f";
    private int nowOutputPref = MediaPlaybackService.OUT_MODE_AUTO_32F;
    private boolean nowPlaying = false;
    private boolean nowIsSpatialMaster = false;
    private boolean shuffleEnabled = false;
    private int repeatMode = MediaPlaybackService.REPEAT_OFF;
    private long nowPos = 0;
    private long nowTotal = 0;
    private int nowSrcSr = 48000;
    private int nowOutSr = 48000;
    private int nowUnderruns = 0;
    private boolean spatialFx = false;
    private String drcProfile = "reference";

    // Mini-player swipe state
    private float miniTouchX = 0f;
    private boolean miniSwiped = false;

    // Optional gyro head tracking
    private SensorManager sensorManager;
    private Sensor rotSensor;
    private boolean gyroEnabled = false;
    private boolean gyroNeedZero = false;
    private float zeroYaw = 0f;
    private float zeroPitch = 0f;
    private long lastGyroPush = 0;

    // Equalizer tick for active Library row
    private final Handler uiHandler = new Handler(Looper.getMainLooper());
    private boolean activityVisible = false;
    private AuraWidgets.EqBarsView activeEqView;
    private final Runnable eqTick = new Runnable() {
        @Override public void run() {
            if (activityVisible && nowPlaying && activeEqView != null) {
                activeEqView.tick();
                uiHandler.postDelayed(this, 85);
            }
        }
    };

    // Shell views
    private FrameLayout rootFrame;
    private ScrollView mainScroll;
    private LinearLayout contentHost;
    private LinearLayout bottomDock;
    private LinearLayout miniPlayer;
    private AuraWidgets.WavyProgressView miniWavy;
    private AuraWidgets.ArtworkView miniArt;
    private TextView miniTitle;
    private TextView miniArtist;
    private FrameLayout miniPlayBtn;
    private ImageView miniPlayIcon;
    private FrameLayout miniNextBtn;
    private ImageView miniNextIcon;
    private LinearLayout bottomNav;
    private NowPlayingSheet nowPlayingSheet;

    // In-app modal bottom sheet overlay
    private FrameLayout modalOverlay;
    private View modalScrim;
    private LinearLayout modalCard;
    private ScrollView modalScroll;
    private LinearLayout modalContent;
    private boolean modalOpen = false;

    private TextView convertStatusView;
    private AuraWidgets.SleekProgressView convertProgressView;
    private EditText titleInput;
    private EditText artistInput;
    private TextView updateBanner;
    private int insetTop = 0, insetBottom = 0, imeBottom = 0;

    private final ServiceConnection conn = new ServiceConnection() {
        @Override public void onServiceConnected(ComponentName name, IBinder binder) {
            service = ((MediaPlaybackService.LocalBinder) binder).getService();
            bound = true;
            nowOutputPref = service.getOutputModePref();
            shuffleEnabled = service.isShuffleEnabled();
            repeatMode = service.getRepeatMode();
            nowPlayingSheet.setQueueModes(shuffleEnabled, repeatMode);
            syncServiceQueue();
            service.setListener(MainActivity.this);
            spatialFx = service.isSpatialFx();
            drcProfile = service.getProfile();
            if (!pendingPlayPath.isEmpty()) {
                String p = pendingPlayPath;
                pendingPlayPath = "";
                try { startService(new Intent(MainActivity.this, MediaPlaybackService.class)); } catch (Exception ignored) {}
                service.openAndPlay(p);
            }
        }
        @Override public void onServiceDisconnected(ComponentName name) {
            service = null;
            bound = false;
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        prefs = getSharedPreferences("aura_prefs", MODE_PRIVATE);
        theme = new AuraTheme(prefs.getBoolean("dark_mode_v3", true));
        autoSaveDownloads = prefs.getBoolean("auto_save_downloads", true);
        libraryGridMode = prefs.getBoolean("lib_grid_mode", false);
        librarySort = prefs.getInt("lib_sort", SORT_LATEST);
        nowOutputPref = prefs.getInt("output_mode", MediaPlaybackService.OUT_MODE_AUTO_32F);
        shuffleEnabled = prefs.getBoolean("shuffle_enabled", false);
        repeatMode = prefs.getInt("repeat_mode", MediaPlaybackService.REPEAT_OFF);
        library = new AuraLibrary(this);

        sensorManager = (SensorManager) getSystemService(Context.SENSOR_SERVICE);
        if (sensorManager != null) {
            rotSensor = sensorManager.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR);
            if (rotSensor == null) rotSensor = sensorManager.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR);
        }

        buildShell();
        nowPlayingSheet.setQueueModes(shuffleEnabled, repeatMode);
        applySystemBarStyle();
        renderTab();

        bindService(new Intent(this, MediaPlaybackService.class), conn, Context.BIND_AUTO_CREATE);
        handleIncomingIntent(getIntent());

        long lastCheck = prefs.getLong("last_update_check", 0L);
        if (System.currentTimeMillis() - lastCheck > 6L * 60L * 60L * 1000L) {
            checkUpdates(false);
        }
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handleIncomingIntent(intent);
    }

    @Override protected void onResume() {
        super.onResume();
        activityVisible = true;
        if (gyroEnabled && rotSensor != null) {
            sensorManager.registerListener(this, rotSensor, SensorManager.SENSOR_DELAY_GAME);
        }
        if (bound && service != null) {
            shuffleEnabled = service.isShuffleEnabled();
            repeatMode = service.getRepeatMode();
            nowPlayingSheet.setQueueModes(shuffleEnabled, repeatMode);
            service.setListener(this);
        }
        if (nowPlayingSheet != null) nowPlayingSheet.syncSystemVolume();
        restartEqLoop();
        if (pendingInstallApk != null && pendingInstallApk.exists()
                && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                && getPackageManager().canRequestPackageInstalls()) {
            File apk = pendingInstallApk;
            pendingInstallApk = null;
            AuraUpdater.launchInstaller(this, apk);
        }
    }

    @Override protected void onPause() {
        activityVisible = false;
        uiHandler.removeCallbacks(eqTick);
        super.onPause();
        if (sensorManager != null) sensorManager.unregisterListener(this);
    }

    @Override protected void onDestroy() {
        uiHandler.removeCallbacks(eqTick);
        if (bound) {
            if (service != null) service.setListener(null);
            unbindService(conn);
            bound = false;
        }
        super.onDestroy();
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if ((keyCode == KeyEvent.KEYCODE_VOLUME_UP || keyCode == KeyEvent.KEYCODE_VOLUME_DOWN)
                && nowPlayingSheet != null && nowPlayingSheet.isOpen()) {
            uiHandler.postDelayed(() -> nowPlayingSheet.syncSystemVolume(), 60);
        }
        return super.onKeyDown(keyCode, event);
    }

    @SuppressWarnings("deprecation")
    @Override public void onBackPressed() {
        if (modalOpen) {
            dismissModalSheet();
            return;
        }
        if (nowPlayingSheet != null && nowPlayingSheet.handleBack()) {
            return;
        }
        super.onBackPressed();
    }

    private void hideKeyboard() {
        View cur = getCurrentFocus();
        if (cur == null) cur = rootFrame;
        if (cur != null) {
            cur.clearFocus();
            InputMethodManager imm = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
            if (imm != null) imm.hideSoftInputFromWindow(cur.getWindowToken(), 0);
        }
    }

    private void restartEqLoop() {
        uiHandler.removeCallbacks(eqTick);
        if (activityVisible && nowPlaying && activeEqView != null) {
            uiHandler.post(eqTick);
        }
    }

    private void syncServiceQueue() {
        if (!bound || service == null) return;
        List<AuraLibrary.TrackEntry> items = library.load();
        List<String> paths = new ArrayList<>(items.size());
        for (AuraLibrary.TrackEntry e : items) paths.add(e.filePath);
        service.setQueue(paths);
    }

    private void toggleShuffle() {
        shuffleEnabled = !shuffleEnabled;
        prefs.edit().putBoolean("shuffle_enabled", shuffleEnabled).apply();
        if (bound && service != null) service.setShuffle(shuffleEnabled);
        nowPlayingSheet.setQueueModes(shuffleEnabled, repeatMode);
        toast(shuffleEnabled ? "Shuffle on" : "Shuffle off");
    }

    private void cycleRepeat() {
        repeatMode = (repeatMode + 1) % 3;
        prefs.edit().putInt("repeat_mode", repeatMode).apply();
        if (bound && service != null) service.setRepeatMode(repeatMode);
        nowPlayingSheet.setQueueModes(shuffleEnabled, repeatMode);
        String msg = repeatMode == MediaPlaybackService.REPEAT_ONE ? "Repeat one track"
                : (repeatMode == MediaPlaybackService.REPEAT_ALL ? "Repeat queue" : "Repeat off");
        toast(msg);
    }

    // =========================================================================
    // SHELL, DOCKED MINI-PLAYER & M3 PILL NAV BAR
    // =========================================================================

    @SuppressWarnings("deprecation")
    private void applySystemBarStyle() {
        Window w = getWindow();
        if (w == null) return;
        w.setStatusBarColor(Color.TRANSPARENT);
        int navColor = (nowInfo != null && theme.dark) ? nowScheme.deepBg : theme.surface();
        w.setNavigationBarColor(navColor);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            w.setDecorFitsSystemWindows(false);
            WindowInsetsController ctrl = w.getInsetsController();
            if (ctrl != null) {
                int mask = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                        | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                ctrl.setSystemBarsAppearance(theme.dark ? 0 : mask, mask);
            }
        }
        rootFrame.setBackgroundColor(theme.bg());
        bottomDock.setBackgroundColor(navColor);
    }

    private void buildShell() {
        rootFrame = new FrameLayout(this);
        rootFrame.setBackgroundColor(theme.bg());

        mainScroll = new ScrollView(this);
        mainScroll.setVerticalScrollBarEnabled(false);
        mainScroll.setClipToPadding(false);
        contentHost = new LinearLayout(this);
        contentHost.setOrientation(LinearLayout.VERTICAL);
        mainScroll.addView(contentHost);
        rootFrame.addView(mainScroll, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));

        // Edge-to-edge docked bottom container
        bottomDock = new LinearLayout(this);
        bottomDock.setOrientation(LinearLayout.VERTICAL);
        bottomDock.setBackgroundColor(theme.surface());
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP) {
            bottomDock.setElevation(dp(8));
        }

        // Mini-Player with animated wavy top border & horizontal swipe skip
        miniPlayer = new LinearLayout(this);
        miniPlayer.setOrientation(LinearLayout.VERTICAL);
        miniPlayer.setVisibility(View.GONE);

        miniWavy = new AuraWidgets.WavyProgressView(this, false);
        miniPlayer.addView(miniWavy, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, dp(7)));

        LinearLayout mpRow = new LinearLayout(this);
        mpRow.setOrientation(LinearLayout.HORIZONTAL);
        mpRow.setGravity(Gravity.CENTER_VERTICAL);
        mpRow.setPadding(dp(14), dp(7), dp(14), dp(9));

        miniArt = new AuraWidgets.ArtworkView(this, 10, 128, false);
        mpRow.addView(miniArt, new LinearLayout.LayoutParams(dp(46), dp(46)));

        LinearLayout mpMeta = new LinearLayout(this);
        mpMeta.setOrientation(LinearLayout.VERTICAL);
        miniTitle = new TextView(this);
        AuraTheme.styleHeading(miniTitle, 14.5f, Color.WHITE);
        miniTitle.setMaxLines(1);
        miniTitle.setEllipsize(TextUtils.TruncateAt.END);
        mpMeta.addView(miniTitle);
        miniArtist = new TextView(this);
        AuraTheme.styleBody(miniArtist, 12f, 0xB8FFFFFF);
        miniArtist.setMaxLines(1);
        miniArtist.setEllipsize(TextUtils.TruncateAt.END);
        mpMeta.addView(miniArtist);
        LinearLayout.LayoutParams mmlp = new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f);
        mmlp.leftMargin = dp(12);
        mmlp.rightMargin = dp(10);
        mpRow.addView(mpMeta, mmlp);

        miniPlayBtn = new FrameLayout(this);
        miniPlayIcon = AuraIcons.view(this, AuraIcons.Kind.PLAY, 0xFF1A1014, 20);
        miniPlayBtn.addView(miniPlayIcon, new FrameLayout.LayoutParams(dp(22), dp(22), Gravity.CENTER));
        AuraWidgets.attachScalePress(miniPlayBtn, 0.90f);
        miniPlayBtn.setOnClickListener(v -> {
            if (bound && service != null) service.togglePlayPause();
        });
        mpRow.addView(miniPlayBtn, new LinearLayout.LayoutParams(dp(48), dp(42)));

        miniNextBtn = new FrameLayout(this);
        miniNextIcon = AuraIcons.view(this, AuraIcons.Kind.NEXT, Color.WHITE, 19);
        miniNextBtn.addView(miniNextIcon, new FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER));
        AuraWidgets.attachScalePress(miniNextBtn, 0.90f);
        miniNextBtn.setOnClickListener(v -> {
            if (bound && service != null) service.playNext();
        });
        LinearLayout.LayoutParams mnlp = new LinearLayout.LayoutParams(dp(42), dp(42));
        mnlp.leftMargin = dp(8);
        mpRow.addView(miniNextBtn, mnlp);

        miniPlayer.addView(mpRow);
        miniPlayer.setOnTouchListener((v, e) -> {
            int a = e.getActionMasked();
            if (a == MotionEvent.ACTION_DOWN) {
                miniTouchX = e.getRawX();
                miniSwiped = false;
                return false;
            } else if (a == MotionEvent.ACTION_MOVE) {
                float dx = e.getRawX() - miniTouchX;
                if (Math.abs(dx) > dp(52) && !miniSwiped) {
                    miniSwiped = true;
                    if (bound && service != null) {
                        if (dx < 0) service.playNext();
                        else service.playPrev();
                    }
                    return true;
                }
            }
            return miniSwiped;
        });
        miniPlayer.setOnClickListener(v -> {
            if (!miniSwiped && nowInfo != null && nowPlayingSheet != null) {
                hideKeyboard();
                nowPlayingSheet.show();
            }
        });
        bottomDock.addView(miniPlayer);

        // Bottom M3 Navigation Bar
        bottomNav = new LinearLayout(this);
        bottomNav.setOrientation(LinearLayout.HORIZONTAL);
        bottomNav.setGravity(Gravity.CENTER_VERTICAL);
        bottomNav.setPadding(dp(12), dp(8), dp(12), dp(6));
        bottomDock.addView(bottomNav, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, dp(68)));

        rootFrame.addView(bottomDock, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, LayoutParamsWrap(), Gravity.BOTTOM));

        // Full-screen Now Playing Sheet
        nowPlayingSheet = new NowPlayingSheet(this, new NowPlayingSheet.Callbacks() {
            @Override public void onDismiss() { updateMiniPlayer(); applySystemBarStyle(); }
            @Override public void onTogglePlay() { if (bound && service != null) service.togglePlayPause(); }
            @Override public void onPrev() { if (bound && service != null) service.playPrev(); }
            @Override public void onNext() { if (bound && service != null) service.playNext(); }
            @Override public void onSeekFrame(long frame) { if (bound && service != null) service.seekFrame(frame); }
            @Override public void onToggleShuffle() { toggleShuffle(); }
            @Override public void onCycleRepeat() { cycleRepeat(); }
            @Override public void onOpenQueue() { showQueueSheet(); }
            @Override public void onOpenSignalPath() { showSignalPathSheet(); }
            @Override public void onToggleSpatialFx() {
                spatialFx = !spatialFx;
                if (bound && service != null) service.setSpatialOptions(spatialFx, drcProfile, 1.0f);
                nowPlayingSheet.setSpatialState(spatialFx, gyroEnabled);
            }
            @Override public void onToggleGyro() { toggleGyro(); }
            @Override public void onRecenterHead() {
                gyroNeedZero = true;
                nowPlayingSheet.setHeadAngles(0f, 0f);
                if (bound && service != null) service.setHead(0f, 0f, 0f);
            }
            @Override public void onHeadChange(float yaw, float pitch) {
                if (bound && service != null) service.setHead(yaw, pitch, 0f);
            }
        });
        rootFrame.addView(nowPlayingSheet, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));

        // In-app Bottom Sheet Modal Overlay
        modalOverlay = new FrameLayout(this);
        modalOverlay.setVisibility(View.GONE);
        modalScrim = new View(this);
        modalScrim.setBackgroundColor(0x99000000);
        modalScrim.setOnClickListener(v -> dismissModalSheet());
        modalOverlay.addView(modalScrim, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));

        modalCard = new LinearLayout(this);
        modalCard.setOrientation(LinearLayout.VERTICAL);
        modalCard.setClickable(true);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP) {
            modalCard.setElevation(dp(20));
        }

        View dragPill = new View(this);
        dragPill.setBackground(AuraWidgets.roundRect(0x45FFFFFF, dp(3), 0, 0));
        LinearLayout.LayoutParams dplp = new LinearLayout.LayoutParams(dp(38), dp(4.5f));
        dplp.gravity = Gravity.CENTER_HORIZONTAL;
        dplp.topMargin = dp(10);
        dplp.bottomMargin = dp(10);
        modalCard.addView(dragPill, dplp);

        modalScroll = new ScrollView(this);
        modalScroll.setVerticalScrollBarEnabled(false);
        modalContent = new LinearLayout(this);
        modalContent.setOrientation(LinearLayout.VERTICAL);
        modalContent.setPadding(dp(20), dp(4), dp(20), dp(24));
        modalScroll.addView(modalContent);
        modalCard.addView(modalScroll, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LayoutParamsWrap()));

        modalOverlay.addView(modalCard, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, LayoutParamsWrap(), Gravity.BOTTOM));
        rootFrame.addView(modalOverlay, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));

        rootFrame.setOnApplyWindowInsetsListener((v, insets) -> {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                android.graphics.Insets sb = insets.getInsets(
                        WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                android.graphics.Insets ime = insets.getInsets(WindowInsets.Type.ime());
                insetTop = sb.top;
                insetBottom = sb.bottom;
                imeBottom = ime.bottom;
            } else {
                @SuppressWarnings("deprecation")
                int top = insets.getSystemWindowInsetTop();
                @SuppressWarnings("deprecation")
                int bot = insets.getSystemWindowInsetBottom();
                insetTop = top;
                insetBottom = bot;
                imeBottom = 0;
            }
            boolean kbOpen = imeBottom > insetBottom + dp(80);
            bottomDock.setVisibility(kbOpen ? View.GONE : View.VISIBLE);
            bottomDock.setPadding(0, 0, 0, insetBottom);
            modalContent.setPadding(dp(20), dp(4), dp(20), insetBottom + dp(20));
            ((FrameLayout.LayoutParams) modalCard.getLayoutParams()).topMargin = insetTop + dp(56);
            nowPlayingSheet.applyInsets(insetTop, insetBottom);
            updateContentPadding();
            return insets;
        });

        setContentView(rootFrame);
        rootFrame.requestApplyInsets();
    }

    private void updateContentPadding() {
        boolean kbOpen = imeBottom > insetBottom + dp(80);
        int extraBottom = kbOpen
                ? (imeBottom + dp(24))
                : ((nowInfo != null ? dp(146) : dp(82)) + insetBottom);
        contentHost.setPadding(dp(18), insetTop + dp(10), dp(18), extraBottom);
    }

    private void updateBottomNav() {
        bottomNav.removeAllViews();
        boolean tintedDock = (nowInfo != null && theme.dark);
        int dockBg = tintedDock ? nowScheme.deepBg : theme.surface();
        bottomDock.setBackgroundColor(dockBg);
        int pillFill = tintedDock
                ? AuraTheme.blend(nowScheme.deepBg, nowScheme.accentPastel, 0.24f)
                : theme.primCont();
        int activeFg = tintedDock ? nowScheme.accentPastel : theme.primary();
        int idleFg = tintedDock ? AuraTheme.withAlpha(Color.WHITE, 165) : theme.textSub();

        String[] labels = {"Library", "Convert", "Integrity"};
        AuraIcons.Kind[] icons = {AuraIcons.Kind.LIBRARY, AuraIcons.Kind.CONVERT, AuraIcons.Kind.VERIFY};
        for (int i = 0; i < 3; i++) {
            final int idx = i;
            boolean sel = (activeTab == i);
            LinearLayout item = new LinearLayout(this);
            item.setOrientation(LinearLayout.VERTICAL);
            item.setGravity(Gravity.CENTER);

            FrameLayout pill = new FrameLayout(this);
            if (sel) {
                pill.setBackground(AuraWidgets.roundRect(pillFill, dp(16), 0, 0));
            }
            pill.addView(AuraIcons.view(this, icons[i], sel ? activeFg : idleFg, 21),
                    new FrameLayout.LayoutParams(dp(22), dp(22), Gravity.CENTER));
            item.addView(pill, new LinearLayout.LayoutParams(dp(64), dp(32)));

            TextView tv = new TextView(this);
            tv.setText(labels[i]);
            if (sel) AuraTheme.styleHeading(tv, 11.5f, activeFg);
            else AuraTheme.styleBody(tv, 11.5f, idleFg);
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(LayoutParamsWrap(), LayoutParamsWrap());
            tlp.topMargin = dp(4);
            item.addView(tv, tlp);

            AuraWidgets.attachScalePress(item, 0.93f);
            item.setOnClickListener(v -> {
                if (activeTab == idx) return;
                hideKeyboard();
                activeTab = idx;
                renderTab();
            });
            bottomNav.addView(item, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f));
        }
    }

    private void updateMiniPlayer() {
        if (nowInfo == null) {
            miniPlayer.setVisibility(View.GONE);
            miniWavy.setPlaying(false);
            applySystemBarStyle();
            updateBottomNav();
            updateContentPadding();
            return;
        }
        miniPlayer.setVisibility(View.VISIBLE);
        int bgTint = theme.dark ? nowScheme.deepBg : AuraTheme.blend(theme.surface(), nowScheme.seedA, 0.08f);
        miniPlayer.setBackgroundColor(bgTint);
        bottomDock.setBackgroundColor(theme.dark ? nowScheme.deepBg : theme.surface());

        miniArt.setArtwork(nowArt, nowScheme);
        String t = nowInfo.optString("title", "");
        if (t.isEmpty()) t = new File(nowPath).getName();
        miniTitle.setText(t);
        miniTitle.setTextColor(theme.dark ? Color.WHITE : theme.text());
        String artist = nowInfo.optString("artist", "");
        miniArtist.setText(artist.isEmpty() ? nowOutputMode : artist);
        miniArtist.setTextColor(theme.dark ? 0xB8FFFFFF : theme.textSub());

        miniPlayBtn.setBackground(AuraWidgets.roundRect(
                theme.dark ? nowScheme.accentPastel : theme.primary(), dp(nowPlaying ? 21 : 14), 0, 0));
        miniPlayIcon.setImageDrawable(AuraIcons.make(
                this, nowPlaying ? AuraIcons.Kind.PAUSE : AuraIcons.Kind.PLAY,
                theme.dark ? nowScheme.onAccent : Color.WHITE, 20));

        miniNextBtn.setBackground(AuraWidgets.roundRect(
                theme.dark ? nowScheme.tonalButton : theme.surface2(), dp(14), 0, 0));
        miniNextIcon.setImageDrawable(AuraIcons.make(
                this, AuraIcons.Kind.NEXT,
                theme.dark ? nowScheme.onTonalButton : theme.text(), 19));

        float frac = nowTotal > 0 ? Math.max(0f, Math.min(1f, (float) nowPos / nowTotal)) : 0f;
        miniWavy.setColors(theme.dark ? nowScheme.accentPastel : theme.primary(),
                theme.dark ? 0x33FFFFFF : 0x20000000);
        miniWavy.setProgress(frac);
        miniWavy.setPlaying(nowPlaying);

        applySystemBarStyle();
        updateBottomNav();
        updateContentPadding();
    }

    private void renderTab() {
        final boolean sameTab = (lastRenderedTab == activeTab);
        final int savedScrollY = sameTab && mainScroll != null ? mainScroll.getScrollY() : 0;
        lastRenderedTab = activeTab;

        activeEqView = null;
        libraryResultsBox = null;
        libraryClearBtn = null;
        convertStatusView = null;
        convertProgressView = null;
        titleInput = null;
        artistInput = null;
        updateBanner = null;

        contentHost.removeAllViews();
        rootFrame.setBackgroundColor(theme.bg());
        updateMiniPlayer();

        if (activeTab == TAB_LIBRARY) buildLibraryTab();
        else if (activeTab == TAB_CONVERT) buildConvertTab();
        else buildVerifyTab();

        if (mainScroll != null) {
            mainScroll.post(() -> mainScroll.scrollTo(0, sameTab ? savedScrollY : 0));
        }
        restartEqLoop();
    }

    // =========================================================================
    // HEADER BUILDER
    // =========================================================================

    private LinearLayout buildPageHeader(String title, String subtitle, boolean showFolderAction) {
        LinearLayout wrap = new LinearLayout(this);
        wrap.setOrientation(LinearLayout.VERTICAL);

        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);

        TextView t = new TextView(this);
        t.setText(title);
        AuraTheme.styleDisplay(t, 30, theme.text());
        row.addView(t, new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f));

        if (showFolderAction) {
            FrameLayout fBtn = iconCircleBtn(AuraIcons.Kind.FOLDER, theme.text(), false);
            fBtn.setOnClickListener(v -> openFolderPicker(REQ_SCAN_AURA_DIR));
            row.addView(fBtn, new LinearLayout.LayoutParams(dp(40), dp(40)));
        }

        boolean hasUpd = availableUpdate != null && availableUpdate.isNewer;
        FrameLayout uBtn = iconCircleBtn(AuraIcons.Kind.UPDATE, hasUpd ? theme.primary() : theme.text(), hasUpd);
        uBtn.setOnClickListener(v -> {
            if (hasUpd) showUpdateDialog(availableUpdate);
            else checkUpdates(true);
        });
        LinearLayout.LayoutParams ulp = new LinearLayout.LayoutParams(dp(40), dp(40));
        ulp.leftMargin = dp(4);
        row.addView(uBtn, ulp);

        FrameLayout tBtn = iconCircleBtn(theme.dark ? AuraIcons.Kind.SUN : AuraIcons.Kind.MOON, theme.text(), false);
        tBtn.setOnClickListener(v -> {
            theme.dark = !theme.dark;
            prefs.edit().putBoolean("dark_mode_v3", theme.dark).apply();
            applySystemBarStyle();
            renderTab();
        });
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(dp(40), dp(40));
        tlp.leftMargin = dp(4);
        row.addView(tBtn, tlp);
        wrap.addView(row);

        if (subtitle != null && !subtitle.isEmpty()) {
            TextView st = new TextView(this);
            st.setText(subtitle);
            AuraTheme.styleBody(st, 13f, theme.textSub());
            wrap.addView(st, topLp(3));
        }

        updateBanner = new TextView(this);
        AuraTheme.styleHeading(updateBanner, 12.5f, theme.dark ? theme.primary() : theme.text());
        updateBanner.setPadding(dp(16), dp(11), dp(16), dp(11));
        updateBanner.setBackground(AuraWidgets.roundRect(theme.primCont(), dp(18), 0, 0));
        updateBanner.setVisibility(updateBannerText.isEmpty() ? View.GONE : View.VISIBLE);
        updateBanner.setText(updateBannerText);
        if (hasUpd) updateBanner.setOnClickListener(v -> showUpdateDialog(availableUpdate));
        wrap.addView(updateBanner, topLp(10));
        return wrap;
    }

    private FrameLayout iconCircleBtn(AuraIcons.Kind kind, int color, boolean showDot) {
        FrameLayout wrap = new FrameLayout(this);
        wrap.addView(AuraIcons.view(this, kind, color, 20),
                new FrameLayout.LayoutParams(dp(22), dp(22), Gravity.CENTER));
        if (showDot) {
            View dot = new View(this);
            dot.setBackground(AuraWidgets.circle(theme.primary(), theme.bg(), dp(1.5f)));
            FrameLayout.LayoutParams dlp = new FrameLayout.LayoutParams(dp(9), dp(9), Gravity.TOP | Gravity.END);
            dlp.topMargin = dp(7);
            dlp.rightMargin = dp(7);
            wrap.addView(dot, dlp);
        }
        AuraWidgets.attachScalePress(wrap, 0.88f);
        return wrap;
    }

    // =========================================================================
    // TAB 0: LIBRARY
    // =========================================================================

    private void buildLibraryTab() {
        List<AuraLibrary.TrackEntry> all = library.load();
        int hiResCount = 0, dsdCount = 0;
        for (AuraLibrary.TrackEntry e : all) {
            if (e.isDsd) dsdCount++;
            else if (e.sampleRate > 48000 || e.bitsPerSample > 16) hiResCount++;
        }

        contentHost.addView(buildPageHeader("Library", null, true));

        // Rounded pill search bar
        LinearLayout searchBar = new LinearLayout(this);
        searchBar.setOrientation(LinearLayout.HORIZONTAL);
        searchBar.setGravity(Gravity.CENTER_VERTICAL);
        searchBar.setPadding(dp(16), dp(2), dp(10), dp(2));
        searchBar.setBackground(AuraWidgets.roundRect(theme.surface(), dp(28), 0, 0));
        searchBar.addView(AuraIcons.view(this, AuraIcons.Kind.SEARCH, theme.textSub(), 19),
                new LinearLayout.LayoutParams(dp(20), dp(20)));

        EditText searchEt = new EditText(this);
        searchEt.setHint("Search songs, artists, albums");
        searchEt.setHintTextColor(theme.textMute());
        searchEt.setTextColor(theme.text());
        searchEt.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14.8f);
        searchEt.setSingleLine(true);
        searchEt.setBackground(null);
        searchEt.setPadding(dp(12), dp(12), dp(8), dp(12));
        searchEt.setText(libraryQuery);
        searchBar.addView(searchEt, new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f));

        FrameLayout clearWrap = new FrameLayout(this);
        clearWrap.addView(AuraIcons.view(this, AuraIcons.Kind.CLOSE, theme.textSub(), 17),
                new FrameLayout.LayoutParams(dp(18), dp(18), Gravity.CENTER));
        clearWrap.setVisibility(libraryQuery.isEmpty() ? View.GONE : View.VISIBLE);
        clearWrap.setOnClickListener(v -> {
            libraryQuery = "";
            searchEt.setText("");
            clearWrap.setVisibility(View.GONE);
            populateLibraryResults();
        });
        libraryClearBtn = clearWrap;
        searchBar.addView(clearWrap, new LinearLayout.LayoutParams(dp(36), dp(36)));
        contentHost.addView(searchBar, topLp(14));

        searchEt.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int st, int c, int a) {}
            @Override public void onTextChanged(CharSequence s, int st, int b, int c) {}
            @Override public void afterTextChanged(Editable s) {
                libraryQuery = s == null ? "" : s.toString();
                if (libraryClearBtn != null) {
                    libraryClearBtn.setVisibility(libraryQuery.isEmpty() ? View.GONE : View.VISIBLE);
                }
                populateLibraryResults();
            }
        });

        // Underline category tab strip
        LinearLayout tabStrip = new LinearLayout(this);
        tabStrip.setOrientation(LinearLayout.HORIZONTAL);
        String[] catNames = {"Songs " + all.size(), "Hi-Res " + hiResCount, "DSD " + dsdCount};
        for (int i = 0; i < 3; i++) {
            final int cat = i;
            boolean sel = (libraryCategory == i);
            LinearLayout col = new LinearLayout(this);
            col.setOrientation(LinearLayout.VERTICAL);
            col.setGravity(Gravity.CENTER_HORIZONTAL);
            col.setPadding(0, dp(10), 0, 0);

            TextView tv = new TextView(this);
            tv.setText(catNames[i]);
            if (sel) AuraTheme.styleHeading(tv, 13.5f, theme.primary());
            else AuraTheme.styleBody(tv, 13.5f, theme.textSub());
            tv.setPadding(dp(4), 0, dp(4), dp(9));
            col.addView(tv);

            View indicator = new View(this);
            indicator.setBackground(AuraWidgets.roundRect(sel ? theme.primary() : Color.TRANSPARENT, dp(2), 0, 0));
            col.addView(indicator, new LinearLayout.LayoutParams(dp(44), dp(2.5f)));

            col.setOnClickListener(v -> {
                if (libraryCategory == cat) return;
                hideKeyboard();
                libraryCategory = cat;
                renderTab();
            });
            tabStrip.addView(col, new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f));
        }
        contentHost.addView(tabStrip, topLp(8));
        View tabLine = new View(this);
        tabLine.setBackgroundColor(theme.hairline());
        contentHost.addView(tabLine, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 1));

        // Sort + Shuffle + Open + List/Grid controls
        LinearLayout controls = new LinearLayout(this);
        controls.setOrientation(LinearLayout.HORIZONTAL);
        controls.setGravity(Gravity.CENTER_VERTICAL);

        String[] sortLabels = {"Latest", "Title", "Quality"};
        LinearLayout sortPill = new LinearLayout(this);
        sortPill.setOrientation(LinearLayout.HORIZONTAL);
        sortPill.setGravity(Gravity.CENTER_VERTICAL);
        sortPill.setPadding(dp(11), dp(8), dp(12), dp(8));
        sortPill.setBackground(AuraWidgets.roundRect(theme.surface(), dp(20), 0, 0));
        sortPill.addView(AuraIcons.view(this, AuraIcons.Kind.SORT, theme.textSub(), 15),
                new LinearLayout.LayoutParams(dp(16), dp(16)));
        TextView sortTv = new TextView(this);
        sortTv.setText(sortLabels[librarySort]);
        AuraTheme.styleHeading(sortTv, 12f, theme.text());
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(LayoutParamsWrap(), LayoutParamsWrap());
        slp.leftMargin = dp(6);
        sortPill.addView(sortTv, slp);
        AuraWidgets.attachScalePress(sortPill, 0.94f);
        sortPill.setOnClickListener(v -> {
            librarySort = (librarySort + 1) % 3;
            prefs.edit().putInt("lib_sort", librarySort).apply();
            renderTab();
        });
        controls.addView(sortPill);

        if (!all.isEmpty()) {
            FrameLayout shufBtn = new FrameLayout(this);
            shufBtn.setBackground(AuraWidgets.roundRect(theme.primCont(), dp(18), 0, 0));
            shufBtn.addView(AuraIcons.view(this, AuraIcons.Kind.SHUFFLE, theme.primary(), 16),
                    new FrameLayout.LayoutParams(dp(17), dp(17), Gravity.CENTER));
            AuraWidgets.attachScalePress(shufBtn, 0.90f);
            shufBtn.setOnClickListener(v -> shuffleAndPlayAll());
            LinearLayout.LayoutParams shLp = new LinearLayout.LayoutParams(dp(38), dp(34));
            shLp.leftMargin = dp(8);
            controls.addView(shufBtn, shLp);
        }

        controls.addView(new View(this), new LinearLayout.LayoutParams(0, dp(1), 1f));

        LinearLayout openPill = new LinearLayout(this);
        openPill.setOrientation(LinearLayout.HORIZONTAL);
        openPill.setGravity(Gravity.CENTER_VERTICAL);
        openPill.setPadding(dp(11), dp(8), dp(12), dp(8));
        openPill.setBackground(AuraWidgets.roundRect(theme.surface(), dp(20), 0, 0));
        openPill.addView(AuraIcons.view(this, AuraIcons.Kind.PLUS, theme.primary(), 15),
                new LinearLayout.LayoutParams(dp(15), dp(15)));
        TextView openTv = new TextView(this);
        openTv.setText("Open");
        AuraTheme.styleHeading(openTv, 12f, theme.text());
        LinearLayout.LayoutParams olp = new LinearLayout.LayoutParams(LayoutParamsWrap(), LayoutParamsWrap());
        olp.leftMargin = dp(5);
        openPill.addView(openTv, olp);
        AuraWidgets.attachScalePress(openPill, 0.94f);
        openPill.setOnClickListener(v -> openFilePicker(REQ_PICK_PLAY, false));
        LinearLayout.LayoutParams opLp = new LinearLayout.LayoutParams(LayoutParamsWrap(), LayoutParamsWrap());
        opLp.rightMargin = dp(8);
        controls.addView(openPill, opLp);

        LinearLayout viewToggle = new LinearLayout(this);
        viewToggle.setOrientation(LinearLayout.HORIZONTAL);
        FrameLayout listBtn = new FrameLayout(this);
        listBtn.setBackground(AuraWidgets.roundCorners(
                !libraryGridMode ? theme.primCont() : theme.surface(),
                dp(18), dp(5), dp(5), dp(18), 0, 0));
        listBtn.addView(AuraIcons.view(this, AuraIcons.Kind.LIST,
                !libraryGridMode ? theme.primary() : theme.textSub(), 17),
                new FrameLayout.LayoutParams(dp(18), dp(18), Gravity.CENTER));
        listBtn.setOnClickListener(v -> {
            if (!libraryGridMode) return;
            libraryGridMode = false;
            prefs.edit().putBoolean("lib_grid_mode", false).apply();
            renderTab();
        });
        viewToggle.addView(listBtn, new LinearLayout.LayoutParams(dp(38), dp(34)));
        viewToggle.addView(new View(this), new LinearLayout.LayoutParams(dp(2.5f), dp(1)));

        FrameLayout gridBtn = new FrameLayout(this);
        gridBtn.setBackground(AuraWidgets.roundCorners(
                libraryGridMode ? theme.primCont() : theme.surface(),
                dp(5), dp(18), dp(18), dp(5), 0, 0));
        gridBtn.addView(AuraIcons.view(this, AuraIcons.Kind.GRID,
                libraryGridMode ? theme.primary() : theme.textSub(), 16),
                new FrameLayout.LayoutParams(dp(17), dp(17), Gravity.CENTER));
        gridBtn.setOnClickListener(v -> {
            if (libraryGridMode) return;
            libraryGridMode = true;
            prefs.edit().putBoolean("lib_grid_mode", true).apply();
            renderTab();
        });
        viewToggle.addView(gridBtn, new LinearLayout.LayoutParams(dp(38), dp(34)));
        controls.addView(viewToggle);
        contentHost.addView(controls, topLp(14));

        libraryResultsBox = new LinearLayout(this);
        libraryResultsBox.setOrientation(LinearLayout.VERTICAL);
        contentHost.addView(libraryResultsBox, topLp(14));
        populateLibraryResults();
    }

    private void shuffleAndPlayAll() {
        List<AuraLibrary.TrackEntry> items = getFilteredLibrary();
        if (items.isEmpty()) return;
        List<String> paths = new ArrayList<>(items.size());
        for (AuraLibrary.TrackEntry e : items) paths.add(e.filePath);
        Collections.shuffle(paths);
        shuffleEnabled = true;
        prefs.edit().putBoolean("shuffle_enabled", true).apply();
        if (bound && service != null) {
            service.setQueue(paths);
            service.setShuffle(true);
        }
        nowPlayingSheet.setQueueModes(true, repeatMode);
        playLocalFile(paths.get(0), true);
    }

    private List<AuraLibrary.TrackEntry> getFilteredLibrary() {
        List<AuraLibrary.TrackEntry> raw = library.load();
        List<AuraLibrary.TrackEntry> items = new ArrayList<>();
        String q = libraryQuery.trim().toLowerCase(Locale.US);
        for (AuraLibrary.TrackEntry e : raw) {
            if (libraryCategory == CAT_HIRES && (e.isDsd || (e.sampleRate <= 48000 && e.bitsPerSample <= 16))) continue;
            if (libraryCategory == CAT_DSD && !e.isDsd) continue;
            if (!q.isEmpty()) {
                String hay = (safe(e.title) + " " + safe(e.artist) + " " + safe(e.album) + " " + safe(e.filePath)).toLowerCase(Locale.US);
                if (!hay.contains(q)) continue;
            }
            items.add(e);
        }
        if (librarySort == SORT_TITLE) {
            Collections.sort(items, (a, b) -> safe(a.title).compareToIgnoreCase(safe(b.title)));
        } else if (librarySort == SORT_QUALITY) {
            Collections.sort(items, Comparator.comparingInt((AuraLibrary.TrackEntry e) ->
                    (e.isDsd ? 10_000_000 : e.sampleRate * Math.max(1, e.bitsPerSample))).reversed());
        } else {
            Collections.sort(items, (a, b) -> Long.compare(b.addedAt, a.addedAt));
        }
        return items;
    }

    private void populateLibraryResults() {
        if (libraryResultsBox == null) return;
        activeEqView = null;
        libraryResultsBox.removeAllViews();

        List<AuraLibrary.TrackEntry> raw = library.load();
        List<AuraLibrary.TrackEntry> items = getFilteredLibrary();
        String q = libraryQuery.trim();

        if (items.isEmpty()) {
            LinearLayout empty = new LinearLayout(this);
            empty.setOrientation(LinearLayout.VERTICAL);
            empty.setGravity(Gravity.CENTER_HORIZONTAL);
            empty.setPadding(dp(18), dp(40), dp(18), dp(24));

            AuraWidgets.ArtworkView hero = new AuraWidgets.ArtworkView(this, 24, 192, false);
            hero.setArtwork(null, AuraTheme.deriveTonal(null, q.isEmpty() ? "aura-default" : q));
            empty.addView(hero, new LinearLayout.LayoutParams(dp(136), dp(136)));

            TextView et = new TextView(this);
            et.setText(raw.isEmpty() ? "Your lossless shelf is ready" : "No matching tracks");
            AuraTheme.styleDisplay(et, 19, theme.text());
            empty.addView(et, topLp(18));

            TextView es = new TextView(this);
            es.setText(raw.isEmpty()
                    ? "Convert FLAC or WAV files into bit-exact .aura tracks, or scan a folder on your device."
                    : "Try clearing your search or switching category tabs.");
            AuraTheme.styleBody(es, 13.5f, theme.textSub());
            es.setGravity(Gravity.CENTER);
            es.setLineSpacing(dp(3), 1f);
            empty.addView(es, topLp(8));

            if (raw.isEmpty()) {
                LinearLayout row = new LinearLayout(this);
                row.setOrientation(LinearLayout.HORIZONTAL);
                row.setGravity(Gravity.CENTER);
                LinearLayout convBtn = pillButton(AuraIcons.Kind.CONVERT, "Convert Music", theme.primary(), theme.onPrimary());
                convBtn.setOnClickListener(v -> { activeTab = TAB_CONVERT; renderTab(); });
                row.addView(convBtn, new LinearLayout.LayoutParams(LayoutParamsWrap(), dp(44)));
                LinearLayout scanBtn = pillButton(AuraIcons.Kind.FOLDER, "Scan", theme.surface2(), theme.text());
                scanBtn.setOnClickListener(v -> openFolderPicker(REQ_SCAN_AURA_DIR));
                LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(LayoutParamsWrap(), dp(44));
                slp.leftMargin = dp(10);
                row.addView(scanBtn, slp);
                LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(LayoutParamsWrap(), LayoutParamsWrap());
                rlp.topMargin = dp(20);
                empty.addView(row, rlp);
            }
            libraryResultsBox.addView(empty);
            return;
        }

        if (libraryGridMode) {
            buildLibraryGrid(items);
        } else {
            for (int i = 0; i < items.size(); i++) {
                libraryResultsBox.addView(buildLibraryRow(items.get(i)));
                if (i < items.size() - 1) {
                    View div = new View(this);
                    div.setBackgroundColor(theme.hairline());
                    LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(
                            LinearLayout.LayoutParams.MATCH_PARENT, 1);
                    dlp.leftMargin = dp(66);
                    libraryResultsBox.addView(div, dlp);
                }
            }
        }
        restartEqLoop();
    }

    private void buildLibraryGrid(List<AuraLibrary.TrackEntry> items) {
        int sw = getResources().getDisplayMetrics().widthPixels;
        int cellW = Math.max(dp(120), (sw - dp(36) - dp(12)) / 2);

        for (int i = 0; i < items.size(); i += 2) {
            LinearLayout row = new LinearLayout(this);
            row.setOrientation(LinearLayout.HORIZONTAL);
            row.addView(buildGridCard(items.get(i), cellW), new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f));
            row.addView(new View(this), new LinearLayout.LayoutParams(dp(12), dp(1)));
            if (i + 1 < items.size()) {
                row.addView(buildGridCard(items.get(i + 1), cellW), new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f));
            } else {
                row.addView(new View(this), new LinearLayout.LayoutParams(0, dp(1), 1f));
            }
            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT, LayoutParamsWrap());
            rlp.bottomMargin = dp(18);
            libraryResultsBox.addView(row, rlp);
        }
    }

    private View buildGridCard(AuraLibrary.TrackEntry e, int artSize) {
        boolean active = nowPath.equals(e.filePath);
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        AuraWidgets.attachScalePress(card, 0.96f);
        card.setOnClickListener(v -> { hideKeyboard(); playLocalFile(e.filePath, true); });
        card.setOnLongClickListener(v -> { hideKeyboard(); showTrackMenuSheet(e); return true; });

        FrameLayout artWrap = new FrameLayout(this);
        AuraWidgets.ArtworkView art = new AuraWidgets.ArtworkView(this, 18, 256, true);
        bindThumbAsync(art, e.filePath, e.isDsd);
        artWrap.addView(art, new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, artSize));

        TextView badge = new TextView(this);
        badge.setText(e.isDsd ? "DSD1" : (e.bitsPerSample + "/" + shortRate(e.sampleRate)));
        AuraTheme.styleTabular(badge, 9.5f, Color.WHITE, true);
        badge.setPadding(dp(7), dp(3), dp(7), dp(3));
        badge.setBackground(AuraWidgets.roundRect(0xA610130F, dp(10), 0, 0));
        FrameLayout.LayoutParams blp = new FrameLayout.LayoutParams(
                LayoutParamsWrap(), LayoutParamsWrap(), Gravity.BOTTOM | Gravity.END);
        blp.rightMargin = dp(8);
        blp.bottomMargin = dp(8);
        artWrap.addView(badge, blp);

        card.addView(artWrap, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, artSize));

        TextView title = new TextView(this);
        title.setText(safe(e.title).isEmpty() ? new File(e.filePath).getName() : e.title);
        AuraTheme.styleHeading(title, 14f, active ? theme.primary() : theme.text());
        title.setMaxLines(1);
        title.setEllipsize(TextUtils.TruncateAt.END);
        card.addView(title, topLp(8));

        TextView sub = new TextView(this);
        sub.setText(safe(e.artist).isEmpty() ? AuraLibrary.fmtTime(e.duration) : e.artist);
        AuraTheme.styleBody(sub, 12f, theme.textSub());
        sub.setMaxLines(1);
        sub.setEllipsize(TextUtils.TruncateAt.END);
        card.addView(sub, topLp(1));
        return card;
    }

    private View buildLibraryRow(AuraLibrary.TrackEntry e) {
        boolean active = nowPath.equals(e.filePath);
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(2), dp(10), 0, dp(10));
        row.setOnClickListener(v -> { hideKeyboard(); playLocalFile(e.filePath, true); });
        AuraWidgets.attachScalePress(row, 0.98f);

        AuraWidgets.ArtworkView thumb = new AuraWidgets.ArtworkView(this, 12, 128, false);
        bindThumbAsync(thumb, e.filePath, e.isDsd);
        row.addView(thumb, new LinearLayout.LayoutParams(dp(52), dp(52)));

        LinearLayout meta = new LinearLayout(this);
        meta.setOrientation(LinearLayout.VERTICAL);

        LinearLayout titleLine = new LinearLayout(this);
        titleLine.setOrientation(LinearLayout.HORIZONTAL);
        titleLine.setGravity(Gravity.CENTER_VERTICAL);
        if (active) {
            AuraWidgets.EqBarsView eq = new AuraWidgets.EqBarsView(this);
            eq.setState(theme.primary(), nowPlaying);
            activeEqView = eq;
            LinearLayout.LayoutParams eqlp = new LinearLayout.LayoutParams(dp(12), dp(12));
            eqlp.rightMargin = dp(6);
            titleLine.addView(eq, eqlp);
        }
        TextView title = new TextView(this);
        title.setText(safe(e.title).isEmpty() ? new File(e.filePath).getName() : e.title);
        AuraTheme.styleHeading(title, 15f, active ? theme.primary() : theme.text());
        title.setMaxLines(1);
        title.setEllipsize(TextUtils.TruncateAt.END);
        titleLine.addView(title, new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f));
        meta.addView(titleLine);

        String spec = e.isDsd ? "DSD1" : (e.bitsPerSample + "-bit · " + AuraLibrary.fmtRate(e.sampleRate));
        TextView sub = new TextView(this);
        sub.setText(safe(e.artist).isEmpty() ? spec : (e.artist + " · " + spec));
        AuraTheme.styleBody(sub, 12.2f, theme.textSub());
        sub.setMaxLines(1);
        sub.setEllipsize(TextUtils.TruncateAt.END);
        meta.addView(sub, topLp(2));

        LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f);
        mlp.leftMargin = dp(13);
        mlp.rightMargin = dp(8);
        row.addView(meta, mlp);

        TextView dur = new TextView(this);
        dur.setText(AuraLibrary.fmtTime(e.duration));
        AuraTheme.styleTabular(dur, 11.5f, theme.textMute(), true);
        row.addView(dur);

        FrameLayout more = new FrameLayout(this);
        more.addView(AuraIcons.view(this, AuraIcons.Kind.MORE_VERT, theme.textMute(), 19),
                new FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER));
        more.setOnClickListener(v -> { hideKeyboard(); showTrackMenuSheet(e); });
        row.addView(more, new LinearLayout.LayoutParams(dp(36), dp(38)));
        return row;
    }

    private void bindThumbAsync(AuraWidgets.ArtworkView view, String path, boolean isDsd) {
        Bitmap cached = AuraTheme.getCachedThumb(path);
        AuraTheme.TonalScheme sc = AuraTheme.deriveTonal(cached, path);
        view.setArtwork(cached, sc);
        if (cached == null && !isDsd) {
            new Thread(() -> {
                Bitmap b = AuraTheme.extractThumbSync(getApplicationContext(), path, 256);
                if (b != null) {
                    AuraTheme.TonalScheme bsc = AuraTheme.deriveTonal(b, path);
                    runOnUiThread(() -> view.setArtwork(b, bsc));
                }
            }, "aura-thumb").start();
        }
    }

    // =========================================================================
    // TAB 1: CONVERT
    // =========================================================================

    private void buildConvertTab() {
        contentHost.addView(buildPageHeader("Convert", "Bit-exact lossless .aura encoder", false));

        LinearLayout infoCard = new LinearLayout(this);
        infoCard.setOrientation(LinearLayout.HORIZONTAL);
        infoCard.setGravity(Gravity.TOP);
        infoCard.setPadding(dp(16), dp(14), dp(16), dp(14));
        infoCard.setBackground(AuraWidgets.roundRect(theme.surface(), dp(20), 0, 0));
        infoCard.addView(AuraIcons.view(this, AuraIcons.Kind.INFO, theme.primary(), 18),
                new LinearLayout.LayoutParams(dp(20), dp(20)));
        TextView infoTv = new TextView(this);
        infoTv.setText("Streams FLAC, WAV, AIFF, AU, DSF & DFF under 4 MiB RAM with BLAKE3-256 checksums. Lossy formats (MP3, AAC, Opus, Vorbis) are strictly blocked.");
        AuraTheme.styleBody(infoTv, 12.8f, theme.textSub());
        infoTv.setLineSpacing(dp(3), 1f);
        LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f);
        ilp.leftMargin = dp(12);
        infoCard.addView(infoTv, ilp);
        contentHost.addView(infoCard, topLp(14));

        LinearLayout ctaRow = new LinearLayout(this);
        ctaRow.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout pickBtn = pillButton(AuraIcons.Kind.PLUS,
                converting ? "Converting…" : "Choose Files",
                theme.primary(), theme.onPrimary());
        pickBtn.setBackground(AuraWidgets.roundCorners(theme.primary(), dp(24), dp(8), dp(8), dp(24), 0, 0));
        pickBtn.setEnabled(!converting);
        pickBtn.setAlpha(converting ? 0.55f : 1f);
        pickBtn.setOnClickListener(v -> openFilePicker(REQ_PICK_CONVERT, true));
        ctaRow.addView(pickBtn, new LinearLayout.LayoutParams(0, dp(52), 1.3f));
        ctaRow.addView(new View(this), new LinearLayout.LayoutParams(dp(4), dp(1)));

        LinearLayout scanBtn = pillButton(
                converting ? AuraIcons.Kind.CLOSE : AuraIcons.Kind.FOLDER,
                converting ? "Cancel" : "Scan Folder",
                converting ? AuraTheme.withAlpha(AuraTheme.ACCENT_CORAL, 45) : theme.surface2(),
                converting ? AuraTheme.ACCENT_CORAL : theme.text());
        scanBtn.setBackground(AuraWidgets.roundCorners(
                converting ? AuraTheme.withAlpha(AuraTheme.ACCENT_CORAL, 45) : theme.surface2(),
                dp(8), dp(24), dp(24), dp(8), 0, 0));
        scanBtn.setOnClickListener(v -> {
            if (converting) {
                cancelConvert.set(true);
                toast("Cancelling after current file…");
            } else {
                openFolderPicker(REQ_SCAN_CONVERT_DIR);
            }
        });
        ctaRow.addView(scanBtn, new LinearLayout.LayoutParams(0, dp(52), 1f));
        contentHost.addView(ctaRow, topLp(14));

        if (converting || !convertStatus.isEmpty()) {
            LinearLayout progCard = new LinearLayout(this);
            progCard.setOrientation(LinearLayout.VERTICAL);
            progCard.setPadding(dp(16), dp(14), dp(16), dp(14));
            progCard.setBackground(AuraWidgets.roundRect(theme.surface(), dp(20), 0, 0));
            convertProgressView = new AuraWidgets.SleekProgressView(this);
            convertProgressView.setState(converting ? convertProgress : 1f, theme.surface3(), theme.primary());
            progCard.addView(convertProgressView, new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT, dp(6)));
            convertStatusView = new TextView(this);
            convertStatusView.setText(convertStatus);
            AuraTheme.styleTabular(convertStatusView, 11.8f, theme.textSub(), true);
            progCard.addView(convertStatusView, topLp(8));
            contentHost.addView(progCard, topLp(12));
        }

        TextView sec = new TextView(this);
        sec.setText("Encoding Options");
        AuraTheme.styleHeading(sec, 13.5f, theme.primary());
        contentHost.addView(sec, topLp(22));

        LinearLayout c1 = groupCard(true, false);
        TextView pLbl = new TextView(this);
        pLbl.setText("Compression Level");
        AuraTheme.styleHeading(pLbl, 15, theme.text());
        c1.addView(pLbl);
        TextView pSub = new TextView(this);
        pSub.setText("All presets decode 100% bit-exact");
        AuraTheme.styleBody(pSub, 12.2f, theme.textSub());
        c1.addView(pSub, topLp(2));
        c1.addView(connectedChoiceRow(new String[]{"Fast", "Balanced", "Max"}, presetCode, idx -> {
            presetCode = idx; renderTab();
        }), topLp(10));
        contentHost.addView(c1, topLp(8));

        LinearLayout c2 = groupCard(false, false);
        TextView fLbl = new TextView(this);
        fLbl.setText("Self-Healing Parity (FEC)");
        AuraTheme.styleHeading(fLbl, 15, theme.text());
        c2.addView(fLbl);
        TextView fSub = new TextView(this);
        fSub.setText("Reed-Solomon recovery frames against bit rot");
        AuraTheme.styleBody(fSub, 12.2f, theme.textSub());
        c2.addView(fSub, topLp(2));
        int fecSel = (parityK == 16 && parityP == 2) ? 1 : ((parityK == 16 && parityP == 4) ? 2 : 0);
        c2.addView(connectedChoiceRow(new String[]{"Off", "RS 16:2", "RS 16:4"}, fecSel, idx -> {
            int[][] map = {{0, 0}, {16, 2}, {16, 4}};
            parityK = map[idx][0]; parityP = map[idx][1];
            renderTab();
        }), topLp(10));
        contentHost.addView(c2, topLp(3.5f));

        LinearLayout c3 = groupCard(false, false);
        LinearLayout swRow = new LinearLayout(this);
        swRow.setOrientation(LinearLayout.HORIZONTAL);
        swRow.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout swTxt = new LinearLayout(this);
        swTxt.setOrientation(LinearLayout.VERTICAL);
        TextView swt = new TextView(this);
        swt.setText("Auto-save to Downloads/AURA");
        AuraTheme.styleHeading(swt, 15, theme.text());
        swTxt.addView(swt);
        TextView sws = new TextView(this);
        sws.setText("Keep a public .aura copy in Downloads");
        AuraTheme.styleBody(sws, 12.2f, theme.textSub());
        swTxt.addView(sws, topLp(2));
        swRow.addView(swTxt, new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f));

        AuraWidgets.CheckToggleView toggle = new AuraWidgets.CheckToggleView(this, autoSaveDownloads);
        toggle.setState(autoSaveDownloads, theme.dark, theme.primary(), theme.onPrimary());
        c3.setOnClickListener(v -> {
            autoSaveDownloads = !autoSaveDownloads;
            prefs.edit().putBoolean("auto_save_downloads", autoSaveDownloads).apply();
            toggle.setState(autoSaveDownloads, theme.dark, theme.primary(), theme.onPrimary());
        });
        swRow.addView(toggle, new LinearLayout.LayoutParams(dp(52), dp(32)));
        c3.addView(swRow);
        contentHost.addView(c3, topLp(3.5f));

        LinearLayout c4 = groupCard(false, true);
        TextView mLbl = new TextView(this);
        mLbl.setText("Optional Tag Overrides");
        AuraTheme.styleHeading(mLbl, 15, theme.text());
        c4.addView(mLbl);
        TextView mSub = new TextView(this);
        mSub.setText("Leave blank to keep source FLAC metadata");
        AuraTheme.styleBody(mSub, 12.2f, theme.textSub());
        c4.addView(mSub, topLp(2));

        titleInput = makeCleanInput("Title");
        titleInput.setText(draftTitle);
        titleInput.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int st, int c, int a) {}
            @Override public void onTextChanged(CharSequence s, int st, int b, int c) {}
            @Override public void afterTextChanged(Editable s) { draftTitle = s == null ? "" : s.toString(); }
        });
        c4.addView(titleInput, topLp(10));

        artistInput = makeCleanInput("Artist");
        artistInput.setText(draftArtist);
        artistInput.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int st, int c, int a) {}
            @Override public void onTextChanged(CharSequence s, int st, int b, int c) {}
            @Override public void afterTextChanged(Editable s) { draftArtist = s == null ? "" : s.toString(); }
        });
        c4.addView(artistInput, topLp(8));
        contentHost.addView(c4, topLp(3.5f));

        if (!convertResults.isEmpty()) {
            LinearLayout resHead = new LinearLayout(this);
            resHead.setOrientation(LinearLayout.HORIZONTAL);
            resHead.setGravity(Gravity.CENTER_VERTICAL);
            TextView rl = new TextView(this);
            rl.setText("Recent Results (" + convertResults.size() + ")");
            AuraTheme.styleHeading(rl, 13.5f, theme.primary());
            resHead.addView(rl, new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f));
            TextView clr = new TextView(this);
            clr.setText("Clear");
            AuraTheme.styleHeading(clr, 12.2f, theme.textSub());
            clr.setPadding(dp(10), dp(4), dp(4), dp(4));
            clr.setOnClickListener(v -> {
                convertResults.clear();
                if (!converting) convertStatus = "";
                renderTab();
            });
            resHead.addView(clr);
            contentHost.addView(resHead, topLp(22));
            for (int i = 0; i < convertResults.size(); i++) {
                contentHost.addView(buildConvertResultCard(convertResults.get(i)), topLp(i == 0 ? 8 : 10));
            }
        }
    }

    private View buildConvertResultCard(JSONObject r) {
        boolean ok = r.optBoolean("ok", false);
        int tone = ok ? AuraTheme.ACCENT_EMERALD : AuraTheme.ACCENT_CORAL;
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(18), dp(16), dp(18), dp(16));
        card.setBackground(AuraWidgets.roundRect(theme.surface(), dp(22),
                ok ? 0 : AuraTheme.withAlpha(tone, 110), ok ? 0 : 1));

        LinearLayout top = new LinearLayout(this);
        top.setOrientation(LinearLayout.HORIZONTAL);
        top.setGravity(Gravity.CENTER_VERTICAL);
        FrameLayout icWrap = new FrameLayout(this);
        icWrap.setBackground(AuraWidgets.circle(AuraTheme.withAlpha(tone, 38), 0, 0));
        icWrap.addView(AuraIcons.view(this, ok ? AuraIcons.Kind.CHECK : AuraIcons.Kind.CLOSE, tone, 16),
                new FrameLayout.LayoutParams(dp(17), dp(17), Gravity.CENTER));
        top.addView(icWrap, new LinearLayout.LayoutParams(dp(30), dp(30)));

        TextView name = new TextView(this);
        name.setText(r.optString("fileName", "file"));
        AuraTheme.styleHeading(name, 14.5f, theme.text());
        name.setMaxLines(1);
        name.setEllipsize(TextUtils.TruncateAt.END);
        LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f);
        nlp.leftMargin = dp(10);
        top.addView(name, nlp);

        TextView tag = new TextView(this);
        tag.setText(ok ? (r.optBoolean("isDsd", false) ? "DSD1" : "EXACT") : "BLOCKED");
        AuraTheme.styleTabular(tag, 9.5f, ok ? theme.onPrimary() : 0xFF3E0A07, true);
        tag.setPadding(dp(8), dp(3), dp(8), dp(3));
        tag.setBackground(AuraWidgets.roundRect(tone, dp(10), 0, 0));
        top.addView(tag);
        card.addView(top);

        if (!ok) {
            TextView err = new TextView(this);
            String diag = r.optString("diag", "");
            err.setText(r.optString("error", "Conversion failed.") + (diag.isEmpty() ? "" : "\n" + diag));
            AuraTheme.styleBody(err, 12.2f, AuraTheme.ACCENT_CORAL);
            card.addView(err, topLp(8));
            return card;
        }

        String outPath = r.optString("outputPath", "");
        String saved = r.optString("savedTo", "");
        String stats = r.optString("sourceFormat", "")
                + " · " + AuraLibrary.fmtTime(r.optDouble("duration", 0.0))
                + "\n" + AuraLibrary.fmtBytes(r.optLong("inputBytes", 0))
                + " → " + AuraLibrary.fmtBytes(r.optLong("outputBytes", 0))
                + String.format(Locale.US, " (%.1f%% of PCM)", r.optDouble("ratioPct", 100.0))
                + (saved.isEmpty() ? "" : "\n" + saved);
        TextView stv = new TextView(this);
        stv.setText(stats);
        AuraTheme.styleTabular(stv, 11.6f, theme.textSub(), false);
        stv.setLineSpacing(dp(2.5f), 1f);
        card.addView(stv, topLp(8));

        String hash = r.optString("blake3", "");
        if (!hash.isEmpty()) {
            TextView hv = new TextView(this);
            hv.setText("BLAKE3: " + shortHash(hash) + "  ·  tap to copy");
            AuraTheme.styleTabular(hv, 10.5f, theme.textMute(), false);
            hv.setOnClickListener(v -> copyText("AURA BLAKE3-256", hash));
            card.addView(hv, topLp(5));
        }

        LinearLayout acts = new LinearLayout(this);
        acts.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout pb = pillButton(AuraIcons.Kind.PLAY, "Play", theme.primary(), theme.onPrimary());
        pb.setBackground(AuraWidgets.roundCorners(theme.primary(), dp(20), dp(6), dp(6), dp(20), 0, 0));
        pb.setOnClickListener(v -> playLocalFile(outPath, true));
        acts.addView(pb, new LinearLayout.LayoutParams(0, dp(40), 1f));
        acts.addView(new View(this), new LinearLayout.LayoutParams(dp(3), dp(1)));

        LinearLayout sb = pillButton(AuraIcons.Kind.DOWNLOAD, "Save", theme.surface2(), theme.text());
        sb.setBackground(AuraWidgets.roundRect(theme.surface2(), dp(6), 0, 0));
        sb.setOnClickListener(v -> exportFile(outPath, new File(outPath).getName()));
        acts.addView(sb, new LinearLayout.LayoutParams(0, dp(40), 1f));
        acts.addView(new View(this), new LinearLayout.LayoutParams(dp(3), dp(1)));

        LinearLayout ab = pillButton(AuraIcons.Kind.FOLDER, "Save As", theme.surface2(), theme.text());
        ab.setBackground(AuraWidgets.roundCorners(theme.surface2(), dp(6), dp(20), dp(20), dp(6), 0, 0));
        ab.setOnClickListener(v -> launchSaveAs(outPath, new File(outPath).getName()));
        acts.addView(ab, new LinearLayout.LayoutParams(0, dp(40), 1f));
        card.addView(acts, topLp(12));
        return card;
    }

    // =========================================================================
    // TAB 2: INTEGRITY
    // =========================================================================

    private void buildVerifyTab() {
        contentHost.addView(buildPageHeader("Integrity", "BLAKE3-256 & Reed-Solomon archive tools", false));

        LinearLayout topCard = groupCard(true, false);
        topCard.addView(expressiveActionRow(AuraIcons.Kind.SHIELD, theme.primary(),
                "Verify .aura Integrity",
                "Streaming check of every sample against BLAKE3-256"));
        topCard.setOnClickListener(v -> openFilePicker(REQ_PICK_VERIFY, false));
        AuraWidgets.attachScalePress(topCard, 0.98f);
        contentHost.addView(topCard, topLp(16));

        LinearLayout botCard = groupCard(false, true);
        botCard.addView(expressiveActionRow(AuraIcons.Kind.HEAL, AuraTheme.ACCENT_SKY,
                "Repair Damaged File",
                "Reconstruct bit-rotted frames via embedded FPAR parity"));
        botCard.setOnClickListener(v -> openFilePicker(REQ_PICK_REPAIR, false));
        AuraWidgets.attachScalePress(botCard, 0.98f);
        contentHost.addView(botCard, topLp(3.5f));

        if (!verifyBusyMsg.isEmpty()) {
            LinearLayout b = new LinearLayout(this);
            b.setOrientation(LinearLayout.VERTICAL);
            b.setPadding(dp(18), dp(16), dp(18), dp(16));
            b.setBackground(AuraWidgets.roundRect(theme.surface(), dp(20), 0, 0));
            TextView tv = new TextView(this);
            tv.setText(verifyBusyMsg);
            AuraTheme.styleHeading(tv, 13.8f, theme.text());
            b.addView(tv);
            AuraWidgets.SleekProgressView pg = new AuraWidgets.SleekProgressView(this);
            pg.setState(0.55f, theme.surface3(), AuraTheme.ACCENT_SKY);
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT, dp(5));
            lp.topMargin = dp(10);
            b.addView(pg, lp);
            contentHost.addView(b, topLp(16));
        }

        if (verifyResult != null) contentHost.addView(buildVerifyReport("Integrity Report", verifyResult, ""), topLp(16));
        if (repairResult != null) contentHost.addView(buildVerifyReport("Repair Report", repairResult, repairedFilePath), topLp(16));
    }

    private View expressiveActionRow(AuraIcons.Kind icon, int tint, String title, String sub) {
        LinearLayout r = new LinearLayout(this);
        r.setOrientation(LinearLayout.HORIZONTAL);
        r.setGravity(Gravity.CENTER_VERTICAL);

        FrameLayout ic = new FrameLayout(this);
        ic.setBackground(AuraWidgets.roundRect(AuraTheme.withAlpha(tint, 40), dp(14), 0, 0));
        ic.addView(AuraIcons.view(this, icon, tint, 21),
                new FrameLayout.LayoutParams(dp(22), dp(22), Gravity.CENTER));
        r.addView(ic, new LinearLayout.LayoutParams(dp(44), dp(44)));

        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        TextView tv = new TextView(this);
        tv.setText(title);
        AuraTheme.styleHeading(tv, 15.2f, theme.text());
        col.addView(tv);
        TextView sv = new TextView(this);
        sv.setText(sub);
        AuraTheme.styleBody(sv, 12.2f, theme.textSub());
        col.addView(sv, topLp(2));
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f);
        clp.leftMargin = dp(14);
        clp.rightMargin = dp(8);
        r.addView(col, clp);

        r.addView(AuraIcons.view(this, AuraIcons.Kind.CHEVRON_RIGHT, theme.textMute(), 18),
                new LinearLayout.LayoutParams(dp(18), dp(18)));
        return r;
    }

    private View buildVerifyReport(String heading, JSONObject r, String path) {
        boolean ok = r.optBoolean("ok", false);
        int col = ok ? AuraTheme.ACCENT_EMERALD : AuraTheme.ACCENT_CORAL;
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(18), dp(16), dp(18), dp(16));
        card.setBackground(AuraWidgets.roundRect(theme.surface(), dp(22), AuraTheme.withAlpha(col, 90), 1));

        LinearLayout top = new LinearLayout(this);
        top.setOrientation(LinearLayout.HORIZONTAL);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.addView(AuraIcons.view(this, ok ? AuraIcons.Kind.CHECK : AuraIcons.Kind.CLOSE, col, 18));
        TextView h = new TextView(this);
        h.setText(heading + (ok ? " · Verified" : " · Failed"));
        AuraTheme.styleHeading(h, 15, col);
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f);
        hlp.leftMargin = dp(8);
        top.addView(h, hlp);
        card.addView(top);

        if (!ok) {
            TextView er = new TextView(this);
            er.setText(r.optString("error", "Verification failed."));
            AuraTheme.styleBody(er, 12.5f, theme.textSub());
            card.addView(er, topLp(8));
            return card;
        }
        StringBuilder sb = new StringBuilder();
        if (r.has("repairedFrames")) {
            sb.append("Repaired frames: ").append(r.optInt("repairedFrames"))
                    .append("\nStripes checked: ").append(r.optInt("stripesChecked"))
                    .append("\nFooter re-signed: ").append(r.optBoolean("footerReSigned"))
                    .append("\nBLAKE3 valid: ").append(r.optBoolean("verified"));
        } else {
            sb.append("Format: ").append(r.optBoolean("isDsd", false) ? "1-bit DSD1 lossless" : "PCM / Spatial lossless")
                    .append("\nChunks: ").append(r.optInt("chunks"))
                    .append(" · Frames/bits: ").append(r.optLong("frames"))
                    .append("\nFEC stripes: ").append(r.optInt("fecStripes"));
        }
        TextView tv = new TextView(this);
        tv.setText(sb.toString());
        AuraTheme.styleTabular(tv, 12, theme.textSub(), false);
        tv.setLineSpacing(dp(3), 1f);
        card.addView(tv, topLp(10));

        String hash = r.optString("blake3", "");
        if (!hash.isEmpty()) {
            TextView hv = new TextView(this);
            hv.setText("BLAKE3-256: " + shortHash(hash) + "  (tap to copy)");
            AuraTheme.styleTabular(hv, 10.5f, theme.textMute(), false);
            hv.setOnClickListener(v -> copyText("AURA BLAKE3-256", hash));
            card.addView(hv, topLp(6));
        }
        if (r.has("repairedFrames") && !path.isEmpty() && new File(path).exists()) {
            LinearLayout acts = new LinearLayout(this);
            acts.setOrientation(LinearLayout.HORIZONTAL);
            LinearLayout pb = pillButton(AuraIcons.Kind.PLAY, "Play Healed", theme.primary(), theme.onPrimary());
            pb.setOnClickListener(v -> playLocalFile(path, true));
            acts.addView(pb, new LinearLayout.LayoutParams(0, dp(42), 1f));
            LinearLayout eb = pillButton(AuraIcons.Kind.DOWNLOAD, "Save", theme.surface2(), theme.text());
            eb.setOnClickListener(v -> exportFile(path, new File(path).getName()));
            LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(0, dp(42), 1f);
            elp.leftMargin = dp(8);
            acts.addView(eb, elp);
            card.addView(acts, topLp(12));
        }
        return card;
    }

    // =========================================================================
    // IN-APP BOTTOM SHEET MODALS (Signal Path / Sleep Timer / Queue / Menu)
    // =========================================================================

    private void presentModalSheet(int sheetBg) {
        hideKeyboard();
        modalScrim.animate().cancel();
        modalCard.animate().cancel();
        modalCard.setBackground(AuraWidgets.roundCorners(sheetBg, dp(28), dp(28), 0, 0, 0, 0));
        modalOverlay.setVisibility(View.VISIBLE);
        modalOpen = true;
        modalScrim.setAlpha(0f);
        modalScrim.animate().alpha(1f).setDuration(200).start();
        modalCard.setTranslationY(dp(420));
        modalCard.animate().translationY(0f).setDuration(250).setInterpolator(new DecelerateInterpolator(2.0f)).start();
    }

    private void dismissModalSheet() {
        if (!modalOpen) return;
        modalOpen = false;
        modalScrim.animate().cancel();
        modalCard.animate().cancel();
        modalScrim.animate().alpha(0f).setDuration(150).start();
        modalCard.animate().translationY(dp(480)).setDuration(180).withEndAction(() -> {
            if (!modalOpen) modalOverlay.setVisibility(View.GONE);
        }).start();
    }

    private void showSignalPathSheet() {
        if (nowInfo == null) return;
        modalContent.removeAllViews();

        boolean useArtTint = theme.dark;
        int sheetBg = useArtTint ? AuraTheme.blend(nowScheme.deepBg, Color.WHITE, 0.05f) : theme.surface();
        int cardBg = useArtTint ? AuraTheme.blend(nowScheme.deepBg, Color.WHITE, 0.11f) : theme.bg();
        int accent = useArtTint ? nowScheme.accentPastel : theme.primary();
        int onAccent = useArtTint ? nowScheme.onAccent : theme.onPrimary();
        int txt = useArtTint ? Color.WHITE : theme.text();
        int sub = useArtTint ? 0xB8FFFFFF : theme.textSub();

        TextView head = new TextView(this);
        head.setText("Audio Output & Signal Path");
        AuraTheme.styleDisplay(head, 20, txt);
        modalContent.addView(head);

        String hash = nowInfo.optString("blake3", "");
        String diag = "Source: " + AuraLibrary.fmtRate(nowSrcSr)
                + " · " + nowInfo.optInt("bitsPerSample", 0) + "-bit · "
                + nowInfo.optInt("channels", 2) + " ch\n"
                + "Active Path: " + nowOutputMode + "\n"
                + "Buffer Underruns: " + nowUnderruns;
        LinearLayout diagBox = new LinearLayout(this);
        diagBox.setOrientation(LinearLayout.VERTICAL);
        diagBox.setPadding(dp(16), dp(13), dp(16), dp(13));
        diagBox.setBackground(AuraWidgets.roundRect(cardBg, dp(18), 0, 0));
        TextView dv = new TextView(this);
        dv.setText(diag);
        AuraTheme.styleTabular(dv, 12, sub, false);
        dv.setLineSpacing(dp(3), 1f);
        diagBox.addView(dv);
        if (!hash.isEmpty()) {
            TextView hv = new TextView(this);
            hv.setText("BLAKE3-256: " + shortHash(hash) + "  (tap to copy)");
            AuraTheme.styleTabular(hv, 10.5f, accent, true);
            hv.setOnClickListener(v -> copyText("AURA BLAKE3-256", hash));
            diagBox.addView(hv, topLp(6));
        }
        modalContent.addView(diagBox, topLp(12));

        TextView engLbl = new TextView(this);
        engLbl.setText("Output Engine");
        AuraTheme.styleHeading(engLbl, 13, accent);
        modalContent.addView(engLbl, topLp(16));

        String[] engTitles = {"Auto 32-bit Float", "16-bit PCM Native", "48 kHz Safe Mode"};
        String[] engSubs = {
                "Matches source rate with 32-bit float headroom",
                "Wide DAC compatibility at native track rate",
                "Fallback lock for devices with HAL crackle"
        };
        for (int i = 0; i < 3; i++) {
            final int mode = i;
            boolean sel = (nowOutputPref == i);
            LinearLayout r = new LinearLayout(this);
            r.setOrientation(LinearLayout.HORIZONTAL);
            r.setGravity(Gravity.CENTER_VERTICAL);
            r.setPadding(dp(16), dp(12), dp(16), dp(12));
            float topR = (i == 0) ? dp(20) : dp(7);
            float botR = (i == 2) ? dp(20) : dp(7);
            r.setBackground(AuraWidgets.roundCorners(
                    sel ? AuraTheme.blend(cardBg, accent, 0.22f) : cardBg,
                    topR, topR, botR, botR, 0, 0));
            LinearLayout col = new LinearLayout(this);
            col.setOrientation(LinearLayout.VERTICAL);
            TextView tt = new TextView(this); tt.setText(engTitles[i]);
            AuraTheme.styleHeading(tt, 14f, sel ? accent : txt);
            col.addView(tt);
            TextView ts = new TextView(this); ts.setText(engSubs[i]);
            AuraTheme.styleBody(ts, 11.6f, sub);
            col.addView(ts, topLp(1));
            r.addView(col, new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f));
            if (sel) {
                r.addView(AuraIcons.view(this, AuraIcons.Kind.CHECK, accent, 20),
                        new LinearLayout.LayoutParams(dp(20), dp(20)));
            }
            r.setOnClickListener(v -> {
                nowOutputPref = mode;
                prefs.edit().putInt("output_mode", mode).apply();
                if (bound && service != null) service.setOutputModePref(mode);
                dismissModalSheet();
            });
            modalContent.addView(r, topLp(i == 0 ? 8 : 3.5f));
        }

        TextView fxLbl = new TextView(this);
        fxLbl.setText("Signal Processing");
        AuraTheme.styleHeading(fxLbl, 13, accent);
        modalContent.addView(fxLbl, topLp(16));
        modalContent.addView(tintedChoiceRow(new String[]{"Direct (Bit-Exact)", "Spatial FX"},
                spatialFx ? 1 : 0, cardBg, accent, onAccent, txt, idx -> {
                    spatialFx = (idx == 1);
                    if (bound && service != null) service.setSpatialOptions(spatialFx, drcProfile, 1.0f);
                    nowPlayingSheet.setSpatialState(spatialFx, gyroEnabled);
                    dismissModalSheet();
                }), topLp(8));

        TextView drcLbl = new TextView(this);
        drcLbl.setText("Dynamic Range (DRC)");
        AuraTheme.styleHeading(drcLbl, 13, accent);
        modalContent.addView(drcLbl, topLp(14));
        int drcIdx = "cinema".equals(drcProfile) ? 1 : ("night".equals(drcProfile) ? 2 : 0);
        modalContent.addView(tintedChoiceRow(new String[]{"Reference", "Cinema", "Night"},
                drcIdx, cardBg, accent, onAccent, txt, idx -> {
                    String[] names = {"reference", "cinema", "night"};
                    drcProfile = names[idx];
                    if (bound && service != null) service.setSpatialOptions(spatialFx, drcProfile, 1.0f);
                    dismissModalSheet();
                }), topLp(8));

        // Sleep Timer section
        long remMs = (bound && service != null) ? service.getSleepRemainingMs() : 0L;
        boolean eot = bound && service != null && service.isSleepEndOfTrack();
        String sleepTitle = eot ? "Sleep Timer · End of Track"
                : (remMs > 0 ? ("Sleep Timer · " + Math.max(1, (remMs + 59999) / 60000) + " min left") : "Sleep Timer");
        TextView slLbl = new TextView(this);
        slLbl.setText(sleepTitle);
        AuraTheme.styleHeading(slLbl, 13, accent);
        modalContent.addView(slLbl, topLp(14));
        int curSleep = eot ? 4 : (remMs > 0 ? -1 : 0);
        modalContent.addView(tintedChoiceRow(new String[]{"Off", "15m", "30m", "60m", "Track"},
                curSleep, cardBg, accent, onAccent, txt, idx -> {
                    if (!bound || service == null) return;
                    if (idx == 0) { service.cancelSleepTimer(); toast("Sleep timer off"); }
                    else if (idx == 1) { service.setSleepTimerMinutes(15); toast("Sleep timer: 15 min"); }
                    else if (idx == 2) { service.setSleepTimerMinutes(30); toast("Sleep timer: 30 min"); }
                    else if (idx == 3) { service.setSleepTimerMinutes(60); toast("Sleep timer: 60 min"); }
                    else if (idx == 4) { service.setSleepEndOfTrack(true); toast("Stopping after this track"); }
                    dismissModalSheet();
                }), topLp(8));

        LinearLayout foot = new LinearLayout(this);
        foot.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout shareBtn = pillButton(AuraIcons.Kind.SHARE, "Share", cardBg, txt);
        shareBtn.setOnClickListener(v -> { dismissModalSheet(); shareAuraFile(nowPath); });
        foot.addView(shareBtn, new LinearLayout.LayoutParams(0, dp(46), 0.9f));
        foot.addView(new View(this), new LinearLayout.LayoutParams(dp(8), dp(1)));
        LinearLayout stopBtn = pillButton(AuraIcons.Kind.STOP, "Stop", AuraTheme.withAlpha(AuraTheme.ACCENT_CORAL, 40), AuraTheme.ACCENT_CORAL);
        stopBtn.setOnClickListener(v -> {
            dismissModalSheet();
            if (bound && service != null) service.stopPlayback();
        });
        foot.addView(stopBtn, new LinearLayout.LayoutParams(0, dp(46), 1f));
        foot.addView(new View(this), new LinearLayout.LayoutParams(dp(8), dp(1)));
        LinearLayout doneBtn = pillButton(AuraIcons.Kind.CHECK, "Done", accent, onAccent);
        doneBtn.setOnClickListener(v -> dismissModalSheet());
        foot.addView(doneBtn, new LinearLayout.LayoutParams(0, dp(46), 1f));
        modalContent.addView(foot, topLp(18));

        presentModalSheet(sheetBg);
    }

    private void showQueueSheet() {
        List<String> qPaths = (bound && service != null) ? service.getQueuePaths() : new ArrayList<>();
        List<AuraLibrary.TrackEntry> items = new ArrayList<>();
        if (qPaths.isEmpty()) {
            items.addAll(library.load());
        } else {
            for (String p : qPaths) {
                AuraLibrary.TrackEntry found = library.findByPath(p);
                if (found != null) items.add(found);
            }
        }
        modalContent.removeAllViews();

        int sheetBg = AuraTheme.blend(nowScheme.deepBg, Color.WHITE, 0.05f);
        int rowBg = AuraTheme.blend(nowScheme.deepBg, Color.WHITE, 0.10f);

        LinearLayout qHead = new LinearLayout(this);
        qHead.setOrientation(LinearLayout.HORIZONTAL);
        qHead.setGravity(Gravity.CENTER_VERTICAL);
        TextView head = new TextView(this);
        head.setText("Up Next · " + items.size() + (items.size() == 1 ? " track" : " tracks"));
        AuraTheme.styleDisplay(head, 19, Color.WHITE);
        qHead.addView(head, new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f));

        String repLabel = repeatMode == MediaPlaybackService.REPEAT_ONE ? "1"
                : (repeatMode == MediaPlaybackService.REPEAT_ALL ? "All" : "Off");
        LinearLayout shPill = pillButton(AuraIcons.Kind.SHUFFLE, "Shuffle",
                shuffleEnabled ? nowScheme.accentPastel : rowBg,
                shuffleEnabled ? nowScheme.onAccent : Color.WHITE);
        shPill.setOnClickListener(v -> { toggleShuffle(); showQueueSheet(); });
        qHead.addView(shPill, new LinearLayout.LayoutParams(LayoutParamsWrap(), dp(36)));
        qHead.addView(new View(this), new LinearLayout.LayoutParams(dp(6), dp(1)));
        LinearLayout rpPill = pillButton(
                repeatMode == MediaPlaybackService.REPEAT_ONE ? AuraIcons.Kind.REPEAT_ONE : AuraIcons.Kind.REPEAT,
                repLabel,
                repeatMode != MediaPlaybackService.REPEAT_OFF ? nowScheme.accentPastel : rowBg,
                repeatMode != MediaPlaybackService.REPEAT_OFF ? nowScheme.onAccent : Color.WHITE);
        rpPill.setOnClickListener(v -> { cycleRepeat(); showQueueSheet(); });
        qHead.addView(rpPill, new LinearLayout.LayoutParams(LayoutParamsWrap(), dp(36)));
        modalContent.addView(qHead);

        if (items.isEmpty()) {
            TextView empty = new TextView(this);
            empty.setText("Your queue is empty.");
            AuraTheme.styleBody(empty, 13.5f, 0xAAFFFFFF);
            modalContent.addView(empty, topLp(14));
        } else {
            for (int i = 0; i < items.size(); i++) {
                final AuraLibrary.TrackEntry e = items.get(i);
                boolean active = nowPath.equals(e.filePath);
                LinearLayout row = new LinearLayout(this);
                row.setOrientation(LinearLayout.HORIZONTAL);
                row.setGravity(Gravity.CENTER_VERTICAL);
                row.setPadding(dp(12), dp(10), dp(8), dp(10));
                float topR = (i == 0) ? dp(18) : dp(6);
                float botR = (i == items.size() - 1) ? dp(18) : dp(6);
                row.setBackground(AuraWidgets.roundCorners(
                        active ? AuraTheme.blend(rowBg, nowScheme.accentPastel, 0.24f) : rowBg,
                        topR, topR, botR, botR, 0, 0));

                AuraWidgets.ArtworkView th = new AuraWidgets.ArtworkView(this, 10, 96, false);
                bindThumbAsync(th, e.filePath, e.isDsd);
                row.addView(th, new LinearLayout.LayoutParams(dp(42), dp(42)));

                LinearLayout col = new LinearLayout(this);
                col.setOrientation(LinearLayout.VERTICAL);
                TextView t = new TextView(this);
                t.setText(safe(e.title).isEmpty() ? new File(e.filePath).getName() : e.title);
                AuraTheme.styleHeading(t, 14f, active ? nowScheme.accentPastel : Color.WHITE);
                t.setMaxLines(1); t.setEllipsize(TextUtils.TruncateAt.END);
                col.addView(t);
                TextView a = new TextView(this);
                a.setText(safe(e.artist).isEmpty() ? AuraLibrary.fmtRate(e.sampleRate) : e.artist);
                AuraTheme.styleBody(a, 11.8f, 0xB0FFFFFF);
                a.setMaxLines(1); a.setEllipsize(TextUtils.TruncateAt.END);
                col.addView(a);
                LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f);
                clp.leftMargin = dp(11);
                row.addView(col, clp);

                TextView dur = new TextView(this);
                dur.setText(AuraLibrary.fmtTime(e.duration));
                AuraTheme.styleTabular(dur, 11f, active ? nowScheme.accentPastel : 0x99FFFFFF, true);
                row.addView(dur);

                if (!active && bound && service != null) {
                    FrameLayout rm = new FrameLayout(this);
                    rm.addView(AuraIcons.view(this, AuraIcons.Kind.CLOSE, 0x88FFFFFF, 16),
                            new FrameLayout.LayoutParams(dp(16), dp(16), Gravity.CENTER));
                    rm.setOnClickListener(v -> {
                        service.removeFromQueue(e.filePath);
                        showQueueSheet();
                    });
                    row.addView(rm, new LinearLayout.LayoutParams(dp(34), dp(34)));
                }

                row.setOnClickListener(v -> {
                    dismissModalSheet();
                    playLocalFile(e.filePath, false);
                });
                modalContent.addView(row, topLp(i == 0 ? 12 : 3));
            }
        }
        presentModalSheet(sheetBg);
    }

    private void showTrackMenuSheet(AuraLibrary.TrackEntry e) {
        modalContent.removeAllViews();
        String title = safe(e.title).isEmpty() ? new File(e.filePath).getName() : e.title;

        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setGravity(Gravity.CENTER_VERTICAL);
        AuraWidgets.ArtworkView th = new AuraWidgets.ArtworkView(this, 12, 128, false);
        bindThumbAsync(th, e.filePath, e.isDsd);
        header.addView(th, new LinearLayout.LayoutParams(dp(48), dp(48)));
        LinearLayout meta = new LinearLayout(this);
        meta.setOrientation(LinearLayout.VERTICAL);
        TextView tv = new TextView(this);
        tv.setText(title);
        AuraTheme.styleHeading(tv, 16, theme.text());
        tv.setMaxLines(1); tv.setEllipsize(TextUtils.TruncateAt.END);
        meta.addView(tv);
        String spec = e.isDsd ? "DSD1 Lossless" : (e.bitsPerSample + "-bit · " + AuraLibrary.fmtRate(e.sampleRate));
        TextView sv = new TextView(this);
        sv.setText(safe(e.artist).isEmpty() ? spec : (e.artist + " · " + spec));
        AuraTheme.styleBody(sv, 12.2f, theme.textSub());
        meta.addView(sv, topLp(2));
        LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f);
        mlp.leftMargin = dp(12);
        header.addView(meta, mlp);
        modalContent.addView(header);

        String[] labels = {
                "Play Now", "Play Next", "Share .aura File",
                "Export to Downloads/AURA", "Copy BLAKE3-256", "Delete from Library"
        };
        AuraIcons.Kind[] icons = {
                AuraIcons.Kind.PLAY, AuraIcons.Kind.PLAY_NEXT, AuraIcons.Kind.SHARE,
                AuraIcons.Kind.DOWNLOAD, AuraIcons.Kind.COPY, AuraIcons.Kind.TRASH
        };
        for (int i = 0; i < labels.length; i++) {
            final int idx = i;
            boolean danger = (i == 5);
            int fg = danger ? AuraTheme.ACCENT_CORAL : theme.text();
            LinearLayout r = new LinearLayout(this);
            r.setOrientation(LinearLayout.HORIZONTAL);
            r.setGravity(Gravity.CENTER_VERTICAL);
            r.setPadding(dp(16), dp(13), dp(16), dp(13));
            float topR = (i == 0) ? dp(20) : dp(7);
            float botR = (i == labels.length - 1) ? dp(20) : dp(7);
            r.setBackground(AuraWidgets.roundCorners(theme.bg(), topR, topR, botR, botR, 0, 0));
            r.addView(AuraIcons.view(this, icons[i], danger ? AuraTheme.ACCENT_CORAL : theme.primary(), 19),
                    new LinearLayout.LayoutParams(dp(20), dp(20)));
            TextView lbl = new TextView(this);
            lbl.setText(labels[i]);
            AuraTheme.styleHeading(lbl, 14.5f, fg);
            LinearLayout.LayoutParams llp = new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f);
            llp.leftMargin = dp(13);
            r.addView(lbl, llp);
            r.setOnClickListener(v -> {
                dismissModalSheet();
                if (idx == 0) playLocalFile(e.filePath, true);
                else if (idx == 1) {
                    if (bound && service != null) service.playNextInQueue(e.filePath);
                    toast("Queued next: " + title);
                } else if (idx == 2) shareAuraFile(e.filePath);
                else if (idx == 3) exportFile(e.filePath, new File(e.filePath).getName());
                else if (idx == 4) copyText("AURA BLAKE3-256", e.blake3);
                else if (idx == 5) confirmDeleteTrack(e, title);
            });
            modalContent.addView(r, topLp(i == 0 ? 14 : 3.5f));
        }
        presentModalSheet(theme.surface());
    }

    private void confirmDeleteTrack(AuraLibrary.TrackEntry e, String title) {
        new AlertDialog.Builder(this,
                theme.dark ? android.R.style.Theme_DeviceDefault_Dialog_Alert : android.R.style.Theme_DeviceDefault_Light_Dialog_Alert)
                .setTitle("Delete Track?")
                .setMessage("Remove \"" + title + "\" and delete its app-local .aura file? (Copies exported to Downloads/AURA are kept.)")
                .setPositiveButton("Delete", (d, w) -> {
                    if (nowPath.equals(e.filePath) && bound && service != null) {
                        service.stopPlayback();
                    }
                    library.remove(e.filePath, true);
                    syncServiceQueue();
                    renderTab();
                    toast("Deleted " + title);
                })
                .setNegativeButton("Cancel", null)
                .show();
    }

    private void shareAuraFile(String filePath) {
        if (filePath == null || filePath.isEmpty()) return;
        File f = new File(filePath);
        if (!f.exists()) { toast("File not found."); return; }
        try {
            Uri uri = AuraFileProvider.uriForAuraFile(f);
            Intent send = new Intent(Intent.ACTION_SEND);
            send.setType("application/octet-stream");
            send.putExtra(Intent.EXTRA_STREAM, uri);
            send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            startActivity(Intent.createChooser(send, "Share .aura file"));
        } catch (Throwable t) {
            toast("Share failed: " + t.getMessage());
        }
    }

    // =========================================================================
    // INTENTS, FILE PICKERS, CONVERSION & PLAYBACK
    // =========================================================================

    private void openFilePicker(int reqCode, boolean multi) {
        Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        i.addCategory(Intent.CATEGORY_OPENABLE);
        i.setType("*/*");
        if (multi) i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        try { startActivityForResult(i, reqCode); }
        catch (Throwable t) { toast("No file picker available: " + t.getMessage()); }
    }

    private void openFolderPicker(int reqCode) {
        Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
        i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        try { startActivityForResult(i, reqCode); }
        catch (Throwable t) { toast("No folder picker available: " + t.getMessage()); }
    }

    private void launchSaveAs(String srcPath, String defaultName) {
        pendingSaveAsPath = srcPath;
        Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT);
        i.addCategory(Intent.CATEGORY_OPENABLE);
        i.setType("application/octet-stream");
        i.putExtra(Intent.EXTRA_TITLE, defaultName.endsWith(".aura") ? defaultName : defaultName + ".aura");
        try { startActivityForResult(i, REQ_SAVE_AS); }
        catch (Throwable t) { toast("Save dialog error: " + t.getMessage()); }
    }

    private void handleIncomingIntent(Intent intent) {
        if (intent == null || intent.getAction() == null) return;
        String act = intent.getAction();
        if (Intent.ACTION_VIEW.equals(act) && intent.getData() != null) {
            routeIncomingUri(intent.getData());
        } else if (Intent.ACTION_SEND.equals(act)) {
            Uri uri = getStreamUriCompat(intent);
            if (uri != null) routeIncomingUri(uri);
        } else if (Intent.ACTION_SEND_MULTIPLE.equals(act)) {
            ArrayList<Uri> uris = getStreamUriListCompat(intent);
            if (uris != null && !uris.isEmpty()) {
                activeTab = TAB_CONVERT;
                renderTab();
                startBatchConvert(uris);
            }
        }
    }

    @SuppressWarnings("deprecation")
    private Uri getStreamUriCompat(Intent intent) {
        if (Build.VERSION.SDK_INT >= 33) return intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri.class);
        return intent.getParcelableExtra(Intent.EXTRA_STREAM);
    }

    @SuppressWarnings("deprecation")
    private ArrayList<Uri> getStreamUriListCompat(Intent intent) {
        if (Build.VERSION.SDK_INT >= 33) return intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri.class);
        return intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
    }

    private void routeIncomingUri(Uri uri) {
        String name = library.getDisplayName(uri);
        new Thread(() -> {
            boolean isAura = name.toLowerCase(Locale.US).endsWith(".aura") || library.isAuraUri(uri);
            runOnUiThread(() -> {
                if (isAura) importAndPlayUri(uri);
                else {
                    List<Uri> list = new ArrayList<>();
                    list.add(uri);
                    activeTab = TAB_CONVERT;
                    renderTab();
                    startBatchConvert(list);
                }
            });
        }, "aura-route-uri").start();
    }

    @Override
    protected void onActivityResult(int reqCode, int resCode, Intent data) {
        super.onActivityResult(reqCode, resCode, data);
        if (resCode != RESULT_OK || data == null) return;

        if (reqCode == REQ_PICK_CONVERT) {
            List<Uri> uris = new ArrayList<>();
            if (data.getClipData() != null) {
                ClipData cd = data.getClipData();
                for (int i = 0; i < cd.getItemCount(); i++) uris.add(cd.getItemAt(i).getUri());
            } else if (data.getData() != null) uris.add(data.getData());
            if (uris.size() == 1 && library.getDisplayName(uris.get(0)).toLowerCase(Locale.US).endsWith(".aura")) {
                importAndPlayUri(uris.get(0));
            } else if (!uris.isEmpty()) {
                startBatchConvert(uris);
            }
        } else if (reqCode == REQ_SCAN_CONVERT_DIR && data.getData() != null) {
            final Uri tree = data.getData();
            toast("Scanning folder…");
            new Thread(() -> {
                List<Uri> found = library.scanFolder(tree, LOSSLESS_EXTS, 200);
                runOnUiThread(() -> {
                    if (found.isEmpty()) toast("No lossless audio files found in that folder.");
                    else { toast("Found " + found.size() + " file(s). Converting…"); startBatchConvert(found); }
                });
            }, "aura-scan-lossless").start();
        } else if (reqCode == REQ_SCAN_AURA_DIR && data.getData() != null) {
            final Uri tree = data.getData();
            toast("Scanning folder for .aura tracks…");
            new Thread(() -> {
                List<Uri> found = library.scanFolder(tree, AURA_EXTS, 200);
                int added = 0, dupes = 0;
                String firstPath = "";
                for (Uri u : found) {
                    try {
                        String nm = library.getDisplayName(u);
                        File dst = library.uniqueAuraFile(nm);
                        library.copyUriToFile(u, dst);
                        JSONObject info = new JSONObject(AuraNative.inspectFile(dst.getAbsolutePath()));
                        if (info.optBoolean("ok", false)) {
                            String h = info.optString("blake3", "");
                            AuraLibrary.TrackEntry existing = library.findByBlake3(h);
                            if (existing != null) {
                                dst.delete();
                                dupes++;
                                if (firstPath.isEmpty()) firstPath = existing.filePath;
                            } else {
                                addTrackToLibrary(dst, nm, info);
                                if (firstPath.isEmpty()) firstPath = dst.getAbsolutePath();
                                added++;
                            }
                        } else dst.delete();
                    } catch (Throwable ignored) {}
                }
                final int count = added, skipped = dupes;
                final String playFirst = firstPath;
                runOnUiThread(() -> {
                    syncServiceQueue();
                    renderTab();
                    if (count == 0 && skipped == 0) {
                        toast("No valid .aura files found (use Convert for FLAC/WAV).");
                    } else {
                        String msg = "Added " + count + " track(s)" + (skipped > 0 ? " (" + skipped + " already in library)" : "");
                        toast(msg);
                        if (nowInfo == null && !playFirst.isEmpty()) playLocalFile(playFirst, false);
                    }
                });
            }, "aura-scan-aura").start();
        } else if (reqCode == REQ_SAVE_AS && data.getData() != null && !pendingSaveAsPath.isEmpty()) {
            final String src = pendingSaveAsPath; pendingSaveAsPath = "";
            final Uri dst = data.getData();
            new Thread(() -> {
                try {
                    library.copyFileToUri(new File(src), dst);
                    runOnUiThread(() -> toast("Saved .aura copy."));
                } catch (Throwable t) {
                    runOnUiThread(() -> toast("Save failed: " + t.getMessage()));
                }
            }).start();
        } else if (reqCode == REQ_PICK_PLAY && data.getData() != null) {
            routeIncomingUri(data.getData()); // auto-plays .aura OR converts lossless files!
        } else if (reqCode == REQ_PICK_VERIFY && data.getData() != null) {
            runVerifyUri(data.getData(), false);
        } else if (reqCode == REQ_PICK_REPAIR && data.getData() != null) {
            runVerifyUri(data.getData(), true);
        }
    }

    private void addTrackToLibrary(File file, String displayName, JSONObject info) {
        AuraLibrary.TrackEntry te = new AuraLibrary.TrackEntry();
        te.id = UUID.randomUUID().toString();
        String t = info.optString("title", "");
        te.title = t.isEmpty() ? AuraLibrary.sanitizeBaseName(displayName) : t;
        te.artist = info.optString("artist", "");
        te.album = info.optString("album", "");
        te.filePath = file.getAbsolutePath();
        te.sourceFormat = info.optString("sourceFormat", info.optString("format", "AURA"));
        te.sampleRate = info.optInt("sampleRate", 0);
        te.bitsPerSample = info.optInt("bitsPerSample", 0);
        te.channels = info.optInt("channels", 2);
        te.duration = info.optDouble("duration", 0.0);
        te.fileSize = info.optLong("outputBytes", file.length());
        te.rawBytes = info.optLong("rawBytes", 0);
        te.isDsd = info.optBoolean("isDsd", false);
        te.fecStripes = info.optInt("fecStripes", 0);
        te.blake3 = info.optString("blake3", "");
        te.addedAt = System.currentTimeMillis();
        library.upsert(te);
        syncServiceQueue();
    }

    private void startBatchConvert(List<Uri> uris) {
        if (converting) { toast("Conversion already running."); return; }
        final String ovTitle = (uris.size() == 1) ? draftTitle.trim() : "";
        final String ovArtist = draftArtist.trim();
        final int lvl = presetCode, pk = parityK, pp = parityP;
        final boolean doAuto = autoSaveDownloads;
        cancelConvert.set(false);
        converting = true;
        convertProgress = 0.06f;
        convertStatus = "Queued " + uris.size() + " file(s)…";
        renderTab();

        new Thread(() -> {
            int okCount = 0;
            int processed = 0;
            for (int i = 0; i < uris.size(); i++) {
                if (cancelConvert.get()) break;
                processed++;
                Uri uri = uris.get(i);
                String name = library.getDisplayName(uri);
                String mime = library.getMimeType(uri);
                final int idx = i + 1, total = uris.size();
                final float pFrac = Math.max(0.08f, (float) i / Math.max(1, total) + 0.4f / Math.max(1, total));
                long t0 = System.currentTimeMillis();
                runOnUiThread(() -> {
                    convertProgress = pFrac;
                    convertStatus = idx + " / " + total + " · Encoding " + name + "…";
                    if (convertStatusView != null) convertStatusView.setText(convertStatus);
                    if (convertProgressView != null) convertProgressView.setState(pFrac, theme.surface3(), theme.primary());
                });

                File staged = new File(library.getStagingDir(), "in_" + UUID.randomUUID());
                File outAura = library.uniqueAuraFile(name);
                JSONObject res;
                long copied = 0;
                try {
                    library.copyUriToFile(uri, staged);
                    copied = staged.length();
                    res = new JSONObject(AuraNative.convertFile(
                            staged.getAbsolutePath(), outAura.getAbsolutePath(), lvl, pk, pp, ovTitle, ovArtist));
                    res.put("fileName", name);
                    res.put("outputPath", outAura.getAbsolutePath());
                    res.put("diag", AuraLibrary.fmtBytes(copied) + " · " + mime);
                    if (res.optBoolean("ok", false)) {
                        okCount++;
                        if (!ovTitle.isEmpty()) res.put("title", ovTitle);
                        if (!ovArtist.isEmpty()) res.put("artist", ovArtist);
                        addTrackToLibrary(outAura, name, res);
                        if (doAuto) {
                            try { res.put("savedTo", "Saved to " + library.exportToDownloads(outAura, outAura.getName())); }
                            catch (Throwable se) { res.put("savedTo", "Downloads export failed: " + se.getMessage()); }
                        }
                    } else if (outAura.exists()) outAura.delete();
                } catch (Throwable t) {
                    if (outAura.exists()) outAura.delete();
                    res = new JSONObject();
                    try {
                        res.put("ok", false).put("fileName", name)
                                .put("diag", AuraLibrary.fmtBytes(copied) + " · " + mime)
                                .put("error", t.getClass().getSimpleName() + ": " + t.getMessage());
                    } catch (Exception ignored) {}
                } finally {
                    if (staged.exists()) staged.delete();
                }

                long elapsed = Math.max(1L, (System.currentTimeMillis() - t0) / 1000L);
                final JSONObject fr = res;
                final float df = (float) idx / Math.max(1, total);
                runOnUiThread(() -> {
                    convertProgress = df;
                    convertResults.add(0, fr);
                    convertStatus = idx + " / " + total + " · Finished " + name + " (" + elapsed + "s)";
                    renderTab();
                });
            }
            final int doneOk = okCount;
            final int doneTotal = processed;
            final boolean cancelled = cancelConvert.get();
            runOnUiThread(() -> {
                converting = false;
                convertProgress = 1f;
                convertStatus = (cancelled ? "Cancelled · " : "Completed · ")
                        + doneOk + " converted, " + (doneTotal - doneOk) + " skipped";
                renderTab();
            });
        }, "aura-convert").start();
    }

    private void importAndPlayUri(Uri uri) {
        String name = library.getDisplayName(uri);
        toast("Opening " + name + "…");
        new Thread(() -> {
            try {
                File dst = library.uniqueAuraFile(name);
                library.copyUriToFile(uri, dst);
                JSONObject info = new JSONObject(AuraNative.inspectFile(dst.getAbsolutePath()));
                if (!info.optBoolean("ok", false)) {
                    dst.delete();
                    runOnUiThread(() -> toast("Invalid .aura file: " + info.optString("error", "bad file")));
                    return;
                }
                String h = info.optString("blake3", "");
                AuraLibrary.TrackEntry existing = library.findByBlake3(h);
                final String targetPath;
                if (existing != null) {
                    dst.delete();
                    targetPath = existing.filePath;
                } else {
                    addTrackToLibrary(dst, name, info);
                    targetPath = dst.getAbsolutePath();
                }
                runOnUiThread(() -> playLocalFile(targetPath, true));
            } catch (Throwable e) {
                runOnUiThread(() -> toast("Error opening file: " + e.getMessage()));
            }
        }, "aura-import-play").start();
    }

    private void playLocalFile(String path, boolean openSheet) {
        requestNotifPermissionIfNeeded();
        try { startService(new Intent(this, MediaPlaybackService.class)); } catch (Exception ignored) {}
        if (openSheet) {
            if (nowInfo != null && path.equals(nowPath)) {
                nowPlayingSheet.show();
            } else {
                pendingOpenSheetOnTrack = true;
            }
        }
        if (bound && service != null) {
            syncServiceQueue();
            service.openAndPlay(path);
        } else {
            pendingPlayPath = path;
        }
    }

    // =========================================================================
    // AUTO-UPDATER
    // =========================================================================

    private void setUpdateBanner(String msg) {
        updateBannerText = msg == null ? "" : msg;
        if (updateBanner == null) return;
        updateBanner.setText(updateBannerText);
        updateBanner.setVisibility(updateBannerText.isEmpty() ? View.GONE : View.VISIBLE);
    }

    private void checkUpdates(boolean userInitiated) {
        if (checkingUpdate || downloadingUpdate) return;
        checkingUpdate = true;
        prefs.edit().putLong("last_update_check", System.currentTimeMillis()).apply();
        AuraUpdater.checkForUpdate(this, (info, err) -> runOnUiThread(() -> {
            checkingUpdate = false;
            if (err != null) {
                if (userInitiated) toast("Update check failed: " + err);
                return;
            }
            availableUpdate = info;
            if (info.isNewer) {
                setUpdateBanner("Update v" + info.version + " available · Tap to install");
                renderTab();
                if (userInitiated) showUpdateDialog(info);
            } else if (userInitiated) {
                toast("You're up to date (v" + AuraUpdater.getCurrentVersion(this) + ").");
            }
        }));
    }

    private void showUpdateDialog(AuraUpdater.UpdateInfo info) {
        String msg = "Installed: v" + AuraUpdater.getCurrentVersion(this)
                + "\nLatest: v" + info.version + " (" + AuraLibrary.fmtBytes(info.sizeBytes) + ")"
                + (info.notes == null || info.notes.isEmpty() ? "" : "\n\n" + info.notes)
                + "\n\nSHA-256 verified before launching Android's installer.";
        new AlertDialog.Builder(this,
                theme.dark ? android.R.style.Theme_DeviceDefault_Dialog_Alert : android.R.style.Theme_DeviceDefault_Light_Dialog_Alert)
                .setTitle("AURA Update Available")
                .setMessage(msg)
                .setPositiveButton("Install Update", (d, w) -> startUpdateDownload(info))
                .setNeutralButton("Release Notes", (d, w) -> {
                    try { startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(info.releaseUrl))); } catch (Exception ignored) {}
                })
                .setNegativeButton("Later", null)
                .show();
    }

    private void startUpdateDownload(AuraUpdater.UpdateInfo info) {
        if (downloadingUpdate) return;
        downloadingUpdate = true;
        setUpdateBanner("Downloading v" + info.version + "…");
        AuraUpdater.downloadAndVerify(this, info, new AuraUpdater.DownloadCallback() {
            @Override public void onProgress(long d, long t, String stage) {
                runOnUiThread(() -> {
                    String pct = t > 0 ? (" " + Math.min(100, (int) (d * 100 / t)) + "%") : "";
                    setUpdateBanner(stage + pct);
                });
            }
            @Override public void onReady(File apk, String sha) {
                runOnUiThread(() -> {
                    downloadingUpdate = false;
                    setUpdateBanner("Verified — opening installer…");
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !getPackageManager().canRequestPackageInstalls()) {
                        pendingInstallApk = apk;
                        toast("Allow installs from AURA to finish updating.");
                    }
                    try { AuraUpdater.launchInstaller(MainActivity.this, apk); }
                    catch (Throwable t) { setUpdateBanner("Installer error: " + t.getMessage()); }
                });
            }
            @Override public void onError(String message) {
                runOnUiThread(() -> {
                    downloadingUpdate = false;
                    setUpdateBanner("");
                    toast(message);
                });
            }
        });
    }

    private void runVerifyUri(Uri uri, boolean doRepair) {
        String name = library.getDisplayName(uri);
        verifyBusyMsg = (doRepair ? "Repairing " : "Verifying ") + name + "…";
        renderTab();
        new Thread(() -> {
            File staged = new File(library.getStagingDir(), "vf_" + UUID.randomUUID());
            try {
                library.copyUriToFile(uri, staged);
                if (doRepair) {
                    File healed = library.uniqueAuraFile(AuraLibrary.sanitizeBaseName(name) + "_healed");
                    JSONObject obj = new JSONObject(AuraNative.repairFile(staged.getAbsolutePath(), healed.getAbsolutePath()));
                    if (obj.optBoolean("ok", false)) {
                        repairedFilePath = healed.getAbsolutePath();
                        JSONObject insp = new JSONObject(AuraNative.inspectFile(repairedFilePath));
                        if (insp.optBoolean("ok", false)) addTrackToLibrary(healed, AuraLibrary.sanitizeBaseName(name) + " (Healed)", insp);
                    } else if (healed.exists()) healed.delete();
                    repairResult = obj;
                } else {
                    verifyResult = new JSONObject(AuraNative.verifyFile(staged.getAbsolutePath()));
                }
            } catch (Exception e) {
                try {
                    JSONObject err = new JSONObject().put("ok", false).put("error", e.getMessage());
                    if (doRepair) repairResult = err; else verifyResult = err;
                } catch (Exception ignored) {}
            } finally {
                if (staged.exists()) staged.delete();
            }
            runOnUiThread(() -> { verifyBusyMsg = ""; renderTab(); });
        }, "aura-verify").start();
    }

    private void exportFile(String path, String name) {
        new Thread(() -> {
            try {
                String dest = library.exportToDownloads(new File(path), name);
                runOnUiThread(() -> toast("Saved to " + dest));
            } catch (Exception e) {
                runOnUiThread(() -> toast("Export failed: " + e.getMessage()));
            }
        }).start();
    }

    private void requestNotifPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, REQ_NOTIF);
        }
    }

    // =========================================================================
    // GYRO HEAD TRACKING
    // =========================================================================

    private void toggleGyro() {
        if (rotSensor == null) { toast("No gyroscope sensor detected."); return; }
        gyroEnabled = !gyroEnabled;
        if (gyroEnabled) {
            gyroNeedZero = true;
            sensorManager.registerListener(this, rotSensor, SensorManager.SENSOR_DELAY_GAME);
        } else {
            sensorManager.unregisterListener(this);
        }
        nowPlayingSheet.setSpatialState(spatialFx, gyroEnabled);
    }

    @Override public void onSensorChanged(SensorEvent event) {
        if (!gyroEnabled) return;
        float[] rot = new float[9], ori = new float[3];
        SensorManager.getRotationMatrixFromVector(rot, event.values);
        SensorManager.getOrientation(rot, ori);
        float yaw = (float) Math.toDegrees(ori[0]), pitch = (float) Math.toDegrees(ori[1]);
        if (gyroNeedZero) { zeroYaw = yaw; zeroPitch = pitch; gyroNeedZero = false; }
        float dy = wrap180(yaw - zeroYaw);
        float dpv = Math.max(-75f, Math.min(75f, pitch - zeroPitch));
        long now = System.currentTimeMillis();
        if (now - lastGyroPush > 33) {
            lastGyroPush = now;
            nowPlayingSheet.setHeadAngles(dy, dpv);
            if (bound && service != null) service.setHead(dy, dpv, 0f);
        }
    }

    @Override public void onAccuracyChanged(Sensor sensor, int accuracy) {}

    private static float wrap180(float d) {
        while (d > 180f) d -= 360f;
        while (d < -180f) d += 360f;
        return d;
    }

    // =========================================================================
    // SERVICE LISTENER
    // =========================================================================

    @Override
    public void onTrackChanged(JSONObject info, String filePath, Bitmap art, String outputMode, boolean isSpatialMaster) {
        this.nowInfo = info;
        this.nowPath = filePath;
        this.nowArt = art;
        this.nowScheme = AuraTheme.deriveTonal(art, filePath);
        if (art != null) AuraTheme.putCachedThumb(filePath, art);
        this.nowOutputMode = outputMode;
        this.nowIsSpatialMaster = isSpatialMaster;
        if (bound && service != null) {
            this.spatialFx = service.isSpatialFx();
            this.drcProfile = service.getProfile();
            this.nowSrcSr = service.getSrcSampleRate();
            this.nowOutSr = service.getOutSampleRate();
        }
        nowPlayingSheet.setTrack(info, filePath, art, outputMode, isSpatialMaster, spatialFx, gyroEnabled);
        nowPlayingSheet.setQueueModes(shuffleEnabled, repeatMode);
        if (pendingOpenSheetOnTrack) {
            pendingOpenSheetOnTrack = false;
            hideKeyboard();
            nowPlayingSheet.show();
        }
        updateMiniPlayer();
        if (activeTab == TAB_LIBRARY) populateLibraryResults();
    }

    @Override
    public void onPlaybackState(boolean playing, long posFrame, long totalFrames,
                                int srcSr, int outSr, int underruns, float peakL, float peakR) {
        boolean changed = (this.nowPlaying != playing);
        this.nowPlaying = playing;
        this.nowPos = posFrame;
        this.nowTotal = totalFrames;
        this.nowSrcSr = srcSr;
        this.nowOutSr = outSr;
        this.nowUnderruns = underruns;

        nowPlayingSheet.setPlaybackState(playing, posFrame, totalFrames, srcSr, nowOutputMode, underruns, peakL, peakR);
        float frac = totalFrames > 0 ? Math.max(0f, Math.min(1f, (float) posFrame / totalFrames)) : 0f;
        miniWavy.setProgress(frac);
        if (changed) {
            miniWavy.setPlaying(playing);
            miniPlayBtn.setBackground(AuraWidgets.roundRect(
                    theme.dark ? nowScheme.accentPastel : theme.primary(), dp(playing ? 21 : 14), 0, 0));
            miniPlayIcon.setImageDrawable(AuraIcons.make(
                    this, playing ? AuraIcons.Kind.PAUSE : AuraIcons.Kind.PLAY,
                    theme.dark ? nowScheme.onAccent : Color.WHITE, 20));
            if (activeEqView != null) activeEqView.setState(theme.primary(), playing);
            restartEqLoop();
        }
    }

    @Override
    public void onStopped() {
        this.nowInfo = null;
        this.nowPath = "";
        this.nowArt = null;
        this.nowPlaying = false;
        this.nowPos = 0;
        this.nowTotal = 0;
        this.pendingOpenSheetOnTrack = false;
        if (nowPlayingSheet != null && nowPlayingSheet.isOpen()) {
            nowPlayingSheet.forceHideImmediate();
        }
        updateMiniPlayer();
        if (activeTab == TAB_LIBRARY) populateLibraryResults();
    }

    @Override public void onError(String message) {
        pendingOpenSheetOnTrack = false;
        toast(message);
    }

    // =========================================================================
    // EXPRESSIVE UI HELPERS
    // =========================================================================

    private LinearLayout groupCard(boolean isTop, boolean isBottom) {
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.VERTICAL);
        l.setPadding(dp(18), dp(16), dp(18), dp(16));
        float tr = isTop ? dp(24) : dp(8);
        float br = isBottom ? dp(24) : dp(8);
        l.setBackground(AuraWidgets.roundCorners(theme.surface(), tr, tr, br, br, 0, 0));
        return l;
    }

    private LinearLayout pillButton(AuraIcons.Kind icon, String label, int bg, int fg) {
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.HORIZONTAL);
        l.setGravity(Gravity.CENTER);
        l.setPadding(dp(12), dp(8), dp(12), dp(8));
        l.setBackground(AuraWidgets.roundRect(bg, dp(24), 0, 0));
        l.addView(AuraIcons.view(this, icon, fg, 16), new LinearLayout.LayoutParams(dp(16), dp(16)));
        TextView tv = new TextView(this);
        tv.setText(label);
        tv.setSingleLine(true);
        AuraTheme.styleHeading(tv, 12.6f, fg);
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(LayoutParamsWrap(), LayoutParamsWrap());
        tlp.leftMargin = dp(6);
        l.addView(tv, tlp);
        AuraWidgets.attachScalePress(l, 0.95f);
        return l;
    }

    private interface SegSelect { void onSelect(int idx); }

    private LinearLayout connectedChoiceRow(String[] labels, int selected, SegSelect onSel) {
        return tintedChoiceRow(labels, selected, theme.surface2(), theme.primary(), theme.onPrimary(), theme.text(), onSel);
    }

    private LinearLayout tintedChoiceRow(String[] labels, int selected, int restBg, int selBg, int selFg, int restFg, SegSelect onSel) {
        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        for (int i = 0; i < labels.length; i++) {
            final int idx = i;
            boolean sel = (i == selected);
            TextView tv = new TextView(this);
            tv.setText(labels[i]);
            tv.setSingleLine(true);
            tv.setEllipsize(TextUtils.TruncateAt.END);
            tv.setGravity(Gravity.CENTER);
            AuraTheme.styleHeading(tv, labels.length >= 4 ? 11f : 12.2f, sel ? selFg : restFg);
            tv.setPadding(dp(6), dp(10), dp(6), dp(10));
            float leftR = (i == 0) ? dp(20) : dp(6);
            float rightR = (i == labels.length - 1) ? dp(20) : dp(6);
            tv.setBackground(AuraWidgets.roundCorners(sel ? selBg : restBg,
                    sel ? dp(20) : leftR, sel ? dp(20) : rightR,
                    sel ? dp(20) : rightR, sel ? dp(20) : leftR, 0, 0));
            AuraWidgets.attachScalePress(tv, 0.94f);
            tv.setOnClickListener(v -> onSel.onSelect(idx));
            bar.addView(tv, new LinearLayout.LayoutParams(0, LayoutParamsWrap(), 1f));
            if (i < labels.length - 1) bar.addView(new View(this), new LinearLayout.LayoutParams(dp(3), dp(1)));
        }
        return bar;
    }

    private EditText makeCleanInput(String hint) {
        EditText et = new EditText(this);
        et.setHint(hint);
        et.setHintTextColor(theme.textMute());
        et.setTextColor(theme.text());
        et.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
        et.setInputType(InputType.TYPE_CLASS_TEXT);
        et.setPadding(dp(14), dp(12), dp(14), dp(12));
        et.setBackground(AuraWidgets.roundRect(theme.surface2(), dp(14), 0, 0));
        return et;
    }

    private LinearLayout.LayoutParams topLp(float dpTop) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LayoutParamsWrap());
        lp.topMargin = dp(dpTop);
        return lp;
    }

    private static int LayoutParamsWrap() { return LinearLayout.LayoutParams.WRAP_CONTENT; }
    private static String safe(String s) { return s == null ? "" : s; }

    private void copyText(String label, String text) {
        if (text == null || text.isEmpty()) return;
        ClipboardManager cm = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        if (cm != null) {
            cm.setPrimaryClip(ClipData.newPlainText(label, text));
            toast("Copied " + label);
        }
    }

    private void toast(String msg) { Toast.makeText(this, msg, Toast.LENGTH_SHORT).show(); }
    private int dp(float v) { return AuraTheme.dp(this, v); }

    private static String shortRate(int sr) {
        if (sr <= 0) return "?";
        if (sr % 1000 == 0) return (sr / 1000) + "k";
        return String.format(Locale.US, "%.1fk", sr / 1000.0);
    }

    private static String shortHash(String h) {
        if (h == null || h.length() <= 20) return h == null ? "" : h;
        return h.substring(0, 12) + "…" + h.substring(h.length() - 8);
    }
}
