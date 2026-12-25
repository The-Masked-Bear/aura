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
import android.graphics.Typeface;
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
import android.text.InputType;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.UUID;

/**
 * Flagship Apple-Music-inspired Android UI for AURA lossless audio:
 * - Deep OLED obsidian theme with dynamic album-art ambient blur
 * - Crisp procedural vector icons (zero emoji, zero boxy wireframe)
 * - Floating frosted bottom tab bar (Library · Convert · Verify)
 * - Floating frosted Mini-Player pill sliding open the full-screen NowPlayingSheet
 * - Interactive Signal Path & Output Engine modal (AUTO 32f / 16-BIT PCM / 48k SAFE)
 * - Asynchronous cover-art thumbnail extraction & animated active equalizer bars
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

    private static final String[] LOSSLESS_EXTS = {
            ".flac", ".wav", ".wave", ".rf64", ".aiff", ".aif", ".aifc", ".au", ".snd", ".dsf", ".dff"
    };
    private static final String[] AURA_EXTS = { ".aura" };

    private SharedPreferences prefs;
    private AuraLibrary library;
    private AuraTheme theme;
    private int activeTab = TAB_LIBRARY;

    // Convert state
    private int presetCode = 1;
    private int parityK = 0;
    private int parityP = 0;
    private boolean autoSaveDownloads = true;
    private final List<JSONObject> convertResults = new ArrayList<>();
    private String convertStatus = "";
    private float convertProgress = 0f;
    private boolean converting = false;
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
    private JSONObject nowInfo;
    private String nowPath = "";
    private Bitmap nowArt;
    private String nowOutputMode = "AUTO 32f";
    private int nowOutputPref = MediaPlaybackService.OUT_MODE_AUTO_32F;
    private boolean nowPlaying = false;
    private boolean nowIsSpatialMaster = false;
    private long nowPos = 0;
    private long nowTotal = 0;
    private int nowSrcSr = 48000;
    private int nowOutSr = 48000;
    private int nowUnderruns = 0;
    private boolean spatialFx = false;
    private String drcProfile = "reference";

    // Optional gyro head tracking
    private SensorManager sensorManager;
    private Sensor rotSensor;
    private boolean gyroEnabled = false;
    private boolean gyroNeedZero = false;
    private float zeroYaw = 0f;
    private float zeroPitch = 0f;
    private float curYaw = 0f;
    private float curPitch = 0f;
    private long lastGyroPush = 0;

    // Animations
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
    private LinearLayout mainColumn;
    private ScrollView mainScroll;
    private LinearLayout contentHost;
    private LinearLayout bottomDock;
    private LinearLayout miniPlayer;
    private AuraWidgets.ArtworkCardView miniArt;
    private TextView miniTitle;
    private TextView miniArtist;
    private ImageView miniPlayIcon;
    private AuraWidgets.SleekProgressView miniProgress;
    private LinearLayout bottomNav;
    private NowPlayingSheet nowPlayingSheet;
    private TextView convertStatusView;
    private AuraWidgets.SleekProgressView convertProgressView;
    private EditText titleInput;
    private EditText artistInput;
    private TextView updateBanner;
    private int insetTop = 0, insetBottom = 0;

    private final ServiceConnection conn = new ServiceConnection() {
        @Override public void onServiceConnected(ComponentName name, IBinder binder) {
            service = ((MediaPlaybackService.LocalBinder) binder).getService();
            bound = true;
            nowOutputPref = service.getOutputModePref();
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
        theme = new AuraTheme(prefs.getBoolean("dark_mode_v2", true));
        autoSaveDownloads = prefs.getBoolean("auto_save_downloads", true);
        nowOutputPref = prefs.getInt("output_mode", MediaPlaybackService.OUT_MODE_AUTO_32F);
        library = new AuraLibrary(this);

        sensorManager = (SensorManager) getSystemService(Context.SENSOR_SERVICE);
        if (sensorManager != null) {
            rotSensor = sensorManager.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR);
            if (rotSensor == null) rotSensor = sensorManager.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR);
        }

        buildShell();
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
        if (bound && service != null) service.setListener(this);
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

    @SuppressWarnings("deprecation")
    @Override public void onBackPressed() {
        if (nowPlayingSheet != null && nowPlayingSheet.isOpen()) {
            nowPlayingSheet.dismiss();
            return;
        }
        super.onBackPressed();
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

    // =========================================================================
    // SHELL, SYSTEM BARS, FLOATING MINI-PLAYER & BOTTOM NAV
    // =========================================================================

    private void applySystemBarStyle() {
        Window w = getWindow();
        if (w == null) return;
        w.setStatusBarColor(Color.TRANSPARENT);
        w.setNavigationBarColor(theme.dark ? 0xE608080D : 0xF0F4F4F8);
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
        bottomNav.setBackground(AuraWidgets.roundRect(theme.glassHi(), dp(26), theme.hairline(), 1));
    }

    private void buildShell() {
        rootFrame = new FrameLayout(this);
        rootFrame.setBackgroundColor(theme.bg());

        mainColumn = new LinearLayout(this);
        mainColumn.setOrientation(LinearLayout.VERTICAL);

        mainScroll = new ScrollView(this);
        mainScroll.setVerticalScrollBarEnabled(false);
        mainScroll.setClipToPadding(false);
        contentHost = new LinearLayout(this);
        contentHost.setOrientation(LinearLayout.VERTICAL);
        mainScroll.addView(contentHost);
        mainColumn.addView(mainScroll, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f));
        rootFrame.addView(mainColumn, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));

        // Floating bottom dock: Mini-Player Pill + Floating Tab Capsule
        bottomDock = new LinearLayout(this);
        bottomDock.setOrientation(LinearLayout.VERTICAL);
        bottomDock.setPadding(dp(14), 0, dp(14), dp(12));
        FrameLayout.LayoutParams dockLp = new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM);

        // Mini-Player Pill
        miniPlayer = new LinearLayout(this);
        miniPlayer.setOrientation(LinearLayout.VERTICAL);
        miniPlayer.setVisibility(View.GONE);
        miniPlayer.setElevation(dp(12));
        LinearLayout mpRow = new LinearLayout(this);
        mpRow.setOrientation(LinearLayout.HORIZONTAL);
        mpRow.setGravity(Gravity.CENTER_VERTICAL);
        mpRow.setPadding(dp(10), dp(8), dp(10), dp(8));

        miniArt = new AuraWidgets.ArtworkCardView(this, 8, false);
        mpRow.addView(miniArt, new LinearLayout.LayoutParams(dp(42), dp(42)));

        LinearLayout mpMeta = new LinearLayout(this);
        mpMeta.setOrientation(LinearLayout.VERTICAL);
        miniTitle = new TextView(this);
        AuraTheme.styleHeading(miniTitle, 14, theme.text());
        miniTitle.setMaxLines(1);
        miniTitle.setEllipsize(TextUtils.TruncateAt.END);
        mpMeta.addView(miniTitle);
        miniArtist = new TextView(this);
        AuraTheme.styleBody(miniArtist, 11.5f, theme.textSub());
        miniArtist.setMaxLines(1);
        miniArtist.setEllipsize(TextUtils.TruncateAt.END);
        mpMeta.addView(miniArtist);
        LinearLayout.LayoutParams mmlp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        mmlp.leftMargin = dp(11);
        mpRow.addView(mpMeta, mmlp);

        miniPlayIcon = AuraIcons.view(this, AuraIcons.Kind.PLAY, theme.text(), 22);
        miniPlayIcon.setPadding(dp(8), dp(8), dp(8), dp(8));
        AuraWidgets.attachScalePress(miniPlayIcon, 0.86f);
        miniPlayIcon.setOnClickListener(v -> {
            if (bound && service != null) service.togglePlayPause();
        });
        mpRow.addView(miniPlayIcon, new LinearLayout.LayoutParams(dp(40), dp(40)));

        ImageView miniNext = AuraIcons.view(this, AuraIcons.Kind.NEXT, theme.text(), 20);
        miniNext.setPadding(dp(8), dp(8), dp(8), dp(8));
        AuraWidgets.attachScalePress(miniNext, 0.86f);
        miniNext.setOnClickListener(v -> {
            if (bound && service != null) service.playNext();
        });
        mpRow.addView(miniNext, new LinearLayout.LayoutParams(dp(38), dp(38)));
        miniPlayer.addView(mpRow);

        miniProgress = new AuraWidgets.SleekProgressView(this);
        LinearLayout.LayoutParams mplp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, dp(2));
        mplp.leftMargin = dp(12);
        mplp.rightMargin = dp(12);
        miniPlayer.addView(miniProgress, mplp);

        AuraWidgets.attachScalePress(miniPlayer, 0.97f);
        miniPlayer.setOnClickListener(v -> {
            if (nowInfo != null && nowPlayingSheet != null) {
                nowPlayingSheet.show();
            }
        });
        LinearLayout.LayoutParams mpOuterLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        mpOuterLp.bottomMargin = dp(8);
        bottomDock.addView(miniPlayer, mpOuterLp);

        // Floating Bottom Navigation Capsule
        bottomNav = new LinearLayout(this);
        bottomNav.setOrientation(LinearLayout.HORIZONTAL);
        bottomNav.setGravity(Gravity.CENTER_VERTICAL);
        bottomNav.setPadding(dp(8), dp(6), dp(8), dp(6));
        bottomNav.setElevation(dp(10));
        bottomDock.addView(bottomNav, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, dp(60)));
        rootFrame.addView(bottomDock, dockLp);

        // Full-screen Apple Music Now Playing Sheet
        nowPlayingSheet = new NowPlayingSheet(this, new NowPlayingSheet.Callbacks() {
            @Override public void onDismiss() { updateMiniPlayer(); }
            @Override public void onTogglePlay() { if (bound && service != null) service.togglePlayPause(); }
            @Override public void onPrev() { if (bound && service != null) service.playPrev(); }
            @Override public void onNext() { if (bound && service != null) service.playNext(); }
            @Override public void onSeekFrame(long frame) { if (bound && service != null) service.seekFrame(frame); }
            @Override public void onOpenSignalPath() { showSignalPathDialog(); }
            @Override public void onToggleGyro() { toggleGyro(); }
            @Override public void onRecenterHead() {
                gyroNeedZero = true; curYaw = 0f; curPitch = 0f;
                nowPlayingSheet.setHeadAngles(0f, 0f);
                if (bound && service != null) service.setHead(0f, 0f, 0f);
            }
            @Override public void onHeadChange(float yaw, float pitch) {
                curYaw = yaw; curPitch = pitch;
                if (bound && service != null) service.setHead(yaw, pitch, 0f);
            }
            @Override public void onCopyHash(String hash) { copyText("AURA BLAKE3-256", hash); }
        });
        rootFrame.addView(nowPlayingSheet, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));

        // Insets listener for true edge-to-edge layout
        rootFrame.setOnApplyWindowInsetsListener((v, insets) -> {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                android.graphics.Insets sb = insets.getInsets(
                        WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                insetTop = sb.top;
                insetBottom = sb.bottom;
            } else {
                insetTop = insets.getSystemWindowInsetTop();
                insetBottom = insets.getSystemWindowInsetBottom();
            }
            bottomDock.setPadding(dp(14), 0, dp(14), insetBottom + dp(10));
            nowPlayingSheet.applyInsets(insetTop, insetBottom);
            updateContentPadding();
            return insets;
        });

        setContentView(rootFrame);
        rootFrame.requestApplyInsets();
    }

    private void updateContentPadding() {
        int extraBottom = (nowInfo != null ? dp(146) : dp(86)) + insetBottom;
        contentHost.setPadding(dp(20), insetTop + dp(12), dp(20), extraBottom);
    }

    private void updateBottomNav() {
        bottomNav.removeAllViews();
        bottomNav.setBackground(AuraWidgets.roundRect(theme.glassHi(), dp(26), theme.hairline(), 1));
        String[] labels = {"Library", "Convert", "Verify"};
        AuraIcons.Kind[] icons = {AuraIcons.Kind.LIBRARY, AuraIcons.Kind.CONVERT, AuraIcons.Kind.VERIFY};
        for (int i = 0; i < 3; i++) {
            final int idx = i;
            boolean sel = (activeTab == i);
            int col = sel ? theme.primary() : theme.textMute();
            LinearLayout item = new LinearLayout(this);
            item.setOrientation(LinearLayout.VERTICAL);
            item.setGravity(Gravity.CENTER);
            if (sel) {
                item.setBackground(AuraWidgets.roundRect(
                        AuraTheme.withAlpha(theme.primary(), theme.dark ? 30 : 20), dp(20), 0, 0));
            }
            item.addView(AuraIcons.view(this, icons[i], col, 21), new LinearLayout.LayoutParams(dp(22), dp(22)));
            TextView tv = new TextView(this);
            tv.setText(labels[i]);
            AuraTheme.styleHeading(tv, 10.2f, col);
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
            tlp.topMargin = dp(3);
            item.addView(tv, tlp);
            AuraWidgets.attachScalePress(item, 0.92f);
            item.setOnClickListener(v -> {
                if (activeTab == idx) return;
                activeTab = idx;
                renderTab();
            });
            bottomNav.addView(item, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f));
        }
    }

    private void updateMiniPlayer() {
        if (nowInfo == null) {
            miniPlayer.setVisibility(View.GONE);
            updateContentPadding();
            return;
        }
        miniPlayer.setVisibility(View.VISIBLE);
        miniPlayer.setBackground(AuraWidgets.roundRect(theme.glassHi(), dp(16), theme.hairline(), 1));
        int[] pal = AuraTheme.extractPalette(nowArt, nowPath);
        miniArt.setArtwork(nowArt, pal, nowInfo.optBoolean("isDsd", false));
        String t = nowInfo.optString("title", "");
        if (t.isEmpty()) t = new File(nowPath).getName();
        miniTitle.setText(t);
        miniTitle.setTextColor(theme.text());
        String artist = nowInfo.optString("artist", "");
        miniArtist.setText(artist.isEmpty() ? nowOutputMode : (artist + " · " + nowOutputMode));
        miniArtist.setTextColor(theme.textSub());
        miniPlayIcon.setImageDrawable(AuraIcons.make(
                this, nowPlaying ? AuraIcons.Kind.PAUSE : AuraIcons.Kind.PLAY, theme.text(), 21));
        float frac = nowTotal > 0 ? Math.max(0f, Math.min(1f, (float) nowPos / nowTotal)) : 0f;
        miniProgress.setState(frac, 0x18FFFFFF, theme.primary());
        updateContentPadding();
    }

    private void renderTab() {
        activeEqView = null;
        convertStatusView = null;
        convertProgressView = null;
        titleInput = null;
        artistInput = null;
        updateBanner = null;

        contentHost.removeAllViews();
        rootFrame.setBackgroundColor(theme.bg());
        updateBottomNav();
        updateMiniPlayer();

        if (activeTab == TAB_LIBRARY) buildLibraryTab();
        else if (activeTab == TAB_CONVERT) buildConvertTab();
        else buildVerifyTab();

        restartEqLoop();
    }

    // =========================================================================
    // HEADER BUILDER (Apple Music large editorial title + subtle icon circles)
    // =========================================================================

    private LinearLayout buildPageHeader(String title, String subtitle) {
        LinearLayout wrap = new LinearLayout(this);
        wrap.setOrientation(LinearLayout.VERTICAL);

        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);

        TextView t = new TextView(this);
        t.setText(title);
        AuraTheme.styleDisplay(t, 33, theme.text());
        row.addView(t, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));

        // Update icon button with emerald dot if newer version is available
        FrameLayout updWrap = new FrameLayout(this);
        updWrap.setBackground(AuraWidgets.circle(theme.surface(), theme.hairline(), 1));
        ImageView updIv = AuraIcons.view(this, AuraIcons.Kind.UPDATE,
                availableUpdate != null && availableUpdate.isNewer ? AuraTheme.ACCENT_EMERALD : theme.text(), 18);
        FrameLayout.LayoutParams uip = new FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER);
        updWrap.addView(updIv, uip);
        if (availableUpdate != null && availableUpdate.isNewer) {
            View dot = new View(this);
            dot.setBackground(AuraWidgets.circle(AuraTheme.ACCENT_EMERALD, theme.bg(), dp(1.5f)));
            FrameLayout.LayoutParams dlp = new FrameLayout.LayoutParams(dp(10), dp(10), Gravity.TOP | Gravity.END);
            dlp.topMargin = dp(4); dlp.rightMargin = dp(4);
            updWrap.addView(dot, dlp);
        }
        AuraWidgets.attachScalePress(updWrap, 0.90f);
        updWrap.setOnClickListener(v -> {
            if (availableUpdate != null && availableUpdate.isNewer) showUpdateDialog(availableUpdate);
            else checkUpdates(true);
        });
        row.addView(updWrap, new LinearLayout.LayoutParams(dp(38), dp(38)));

        // Theme toggle circle
        FrameLayout thWrap = new FrameLayout(this);
        thWrap.setBackground(AuraWidgets.circle(theme.surface(), theme.hairline(), 1));
        ImageView thIv = AuraIcons.view(this, theme.dark ? AuraIcons.Kind.SUN : AuraIcons.Kind.MOON, theme.text(), 18);
        thWrap.addView(thIv, new FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER));
        AuraWidgets.attachScalePress(thWrap, 0.90f);
        thWrap.setOnClickListener(v -> {
            theme.dark = !theme.dark;
            prefs.edit().putBoolean("dark_mode_v2", theme.dark).apply();
            applySystemBarStyle();
            renderTab();
        });
        LinearLayout.LayoutParams thlp = new LinearLayout.LayoutParams(dp(38), dp(38));
        thlp.leftMargin = dp(8);
        row.addView(thWrap, thlp);
        wrap.addView(row);

        if (subtitle != null && !subtitle.isEmpty()) {
            TextView st = new TextView(this);
            st.setText(subtitle);
            AuraTheme.styleBody(st, 13.5f, theme.textSub());
            wrap.addView(st, topLp(4));
        }

        // Inline subtle update banner when an update is ready or downloading
        updateBanner = new TextView(this);
        AuraTheme.styleHeading(updateBanner, 12.5f, Color.WHITE);
        updateBanner.setPadding(dp(14), dp(10), dp(14), dp(10));
        updateBanner.setGravity(Gravity.CENTER_VERTICAL);
        updateBanner.setBackground(AuraWidgets.roundRect(
                AuraTheme.withAlpha(AuraTheme.ACCENT_EMERALD, 45), dp(14),
                AuraTheme.withAlpha(AuraTheme.ACCENT_EMERALD, 110), 1));
        updateBanner.setVisibility(updateBannerText.isEmpty() ? View.GONE : View.VISIBLE);
        updateBanner.setText(updateBannerText);
        if (availableUpdate != null && availableUpdate.isNewer) {
            updateBanner.setOnClickListener(v -> showUpdateDialog(availableUpdate));
        }
        wrap.addView(updateBanner, topLp(12));
        return wrap;
    }

    // =========================================================================
    // TAB 0: LIBRARY (Home)
    // =========================================================================

    private void buildLibraryTab() {
        List<AuraLibrary.TrackEntry> items = library.load();
        String sub = items.isEmpty() ? "AURA Lossless · v" + AuraUpdater.getCurrentVersion(this)
                : (items.size() + (items.size() == 1 ? " lossless track" : " lossless tracks"));
        contentHost.addView(buildPageHeader("Library", sub));

        // Clean pill action bar
        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout openBtn = pillButton(AuraIcons.Kind.PLUS, "Open .aura", theme.primary(), Color.WHITE, false);
        openBtn.setOnClickListener(v -> openFilePicker(REQ_PICK_PLAY, false));
        actions.addView(openBtn, new LinearLayout.LayoutParams(0, dp(44), 1f));

        LinearLayout scanBtn = pillButton(AuraIcons.Kind.FOLDER, "Scan Folder", theme.surface(), theme.text(), true);
        scanBtn.setOnClickListener(v -> openFolderPicker(REQ_SCAN_AURA_DIR));
        LinearLayout.LayoutParams sclp = new LinearLayout.LayoutParams(0, dp(44), 1f);
        sclp.leftMargin = dp(10);
        actions.addView(scanBtn, sclp);
        contentHost.addView(actions, topLp(16));

        if (items.isEmpty()) {
            LinearLayout empty = new LinearLayout(this);
            empty.setOrientation(LinearLayout.VERTICAL);
            empty.setGravity(Gravity.CENTER_HORIZONTAL);
            empty.setPadding(dp(20), dp(48), dp(20), dp(24));

            AuraWidgets.ArtworkCardView hero = new AuraWidgets.ArtworkCardView(this, 20, true);
            hero.setArtwork(null, new int[]{0xFF6D28D9, 0xFFFA2D48}, false);
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP) hero.setElevation(dp(14));
            empty.addView(hero, new LinearLayout.LayoutParams(dp(136), dp(136)));

            TextView et = new TextView(this);
            et.setText("Studio-grade lossless");
            AuraTheme.styleDisplay(et, 20, theme.text());
            empty.addView(et, topLp(20));

            TextView es = new TextView(this);
            es.setText("Convert your FLAC or WAV library into bit-exact .aura files, or open any .aura track from your device.");
            AuraTheme.styleBody(es, 13.5f, theme.textSub());
            es.setGravity(Gravity.CENTER);
            es.setLineSpacing(dp(3), 1f);
            empty.addView(es, topLp(8));

            LinearLayout goConv = pillButton(AuraIcons.Kind.CONVERT, "Convert Music", theme.surface2(), theme.text(), true);
            goConv.setPadding(dp(22), dp(12), dp(22), dp(12));
            goConv.setOnClickListener(v -> { activeTab = TAB_CONVERT; renderTab(); });
            LinearLayout.LayoutParams glp = new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT, dp(44));
            glp.topMargin = dp(20);
            empty.addView(goConv, glp);
            contentHost.addView(empty);
            return;
        }

        // Section label
        TextView sec = new TextView(this);
        sec.setText("Recently Added");
        AuraTheme.styleDisplay(sec, 19, theme.text());
        contentHost.addView(sec, topLp(24));

        // Clean hairline-separated Apple Music list
        LinearLayout list = new LinearLayout(this);
        list.setOrientation(LinearLayout.VERTICAL);
        for (int i = 0; i < items.size(); i++) {
            AuraLibrary.TrackEntry e = items.get(i);
            list.addView(buildLibraryRow(e));
            if (i < items.size() - 1) {
                View div = new View(this);
                div.setBackgroundColor(theme.hairline());
                LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(
                        LinearLayout.LayoutParams.MATCH_PARENT, 1);
                dlp.leftMargin = dp(66);
                list.addView(div, dlp);
            }
        }
        contentHost.addView(list, topLp(10));
    }

    private View buildLibraryRow(AuraLibrary.TrackEntry e) {
        boolean active = nowPath.equals(e.filePath);
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(2), dp(10), dp(2), dp(10));
        row.setOnClickListener(v -> playLocalFile(e.filePath, true));
        AuraWidgets.attachScalePress(row, 0.98f);

        // Rounded artwork thumbnail (async extracted & cached)
        AuraWidgets.ArtworkCardView thumb = new AuraWidgets.ArtworkCardView(this, 9, false);
        Bitmap cached = AuraTheme.getCachedThumb(e.filePath);
        int[] pal = AuraTheme.extractPalette(cached, e.filePath);
        thumb.setArtwork(cached, pal, e.isDsd);
        if (cached == null && !e.isDsd) {
            final String path = e.filePath;
            new Thread(() -> {
                Bitmap b = AuraTheme.extractThumbSync(getApplicationContext(), path, 192);
                if (b != null) {
                    int[] bpal = AuraTheme.extractPalette(b, path);
                    runOnUiThread(() -> thumb.setArtwork(b, bpal, false));
                }
            }, "aura-thumb").start();
        }
        row.addView(thumb, new LinearLayout.LayoutParams(dp(54), dp(54)));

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
        title.setText(e.title.isEmpty() ? new File(e.filePath).getName() : e.title);
        AuraTheme.styleHeading(title, 15.5f, active ? theme.primary() : theme.text());
        title.setMaxLines(1);
        title.setEllipsize(TextUtils.TruncateAt.END);
        titleLine.addView(title, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        meta.addView(titleLine);

        String spec = e.isDsd ? "DSD1" : (e.bitsPerSample + "-bit / " + AuraLibrary.fmtRate(e.sampleRate));
        String artist = e.artist.isEmpty() ? spec : (e.artist + " · " + spec);
        TextView sub = new TextView(this);
        sub.setText(artist);
        AuraTheme.styleBody(sub, 12.5f, theme.textSub());
        sub.setMaxLines(1);
        sub.setEllipsize(TextUtils.TruncateAt.END);
        meta.addView(sub, topLp(2));

        LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        mlp.leftMargin = dp(12);
        mlp.rightMargin = dp(8);
        row.addView(meta, mlp);

        TextView dur = new TextView(this);
        dur.setText(AuraLibrary.fmtTime(e.duration));
        AuraTheme.styleTabular(dur, 11.5f, theme.textMute(), true);
        row.addView(dur);

        ImageView more = AuraIcons.view(this, AuraIcons.Kind.MORE, theme.textMute(), 20);
        more.setPadding(dp(8), dp(8), dp(4), dp(8));
        more.setOnClickListener(v -> showTrackMenu(e));
        row.addView(more, new LinearLayout.LayoutParams(dp(34), dp(36)));
        return row;
    }

    private void showTrackMenu(AuraLibrary.TrackEntry e) {
        String title = e.title.isEmpty() ? new File(e.filePath).getName() : e.title;
        String[] opts = {"Play Now", "Export to Downloads/AURA", "Copy BLAKE3-256", "Delete from Library"};
        new AlertDialog.Builder(this, theme.dark ? android.R.style.Theme_DeviceDefault_Dialog_Alert : android.R.style.Theme_DeviceDefault_Light_Dialog_Alert)
                .setTitle(title)
                .setItems(opts, (d, which) -> {
                    if (which == 0) playLocalFile(e.filePath, true);
                    else if (which == 1) exportFile(e.filePath, new File(e.filePath).getName());
                    else if (which == 2) copyText("AURA BLAKE3-256", e.blake3);
                    else if (which == 3) {
                        if (nowPath.equals(e.filePath) && bound && service != null) {
                            service.stopPlayback();
                            nowInfo = null; nowArt = null; nowPlaying = false;
                        }
                        library.remove(e.filePath, true);
                        syncServiceQueue();
                        renderTab();
                    }
                }).show();
    }

    // =========================================================================
    // TAB 1: CONVERT (Bit-Exact Studio Encoder)
    // =========================================================================

    private void buildConvertTab() {
        contentHost.addView(buildPageHeader("Convert", "Bit-exact lossless .aura encoder"));

        // Hero frosted encoder card
        LinearLayout hero = new LinearLayout(this);
        hero.setOrientation(LinearLayout.VERTICAL);
        hero.setPadding(dp(20), dp(20), dp(20), dp(20));
        hero.setBackground(AuraWidgets.glassGrad(
                theme.dark ? 0xFF1A1626 : 0xFFFFFFFF,
                theme.dark ? 0xFF111118 : 0xFFF2F2F8,
                dp(22), theme.hairline(), 1));

        LinearLayout heroTop = new LinearLayout(this);
        heroTop.setOrientation(LinearLayout.HORIZONTAL);
        heroTop.setGravity(Gravity.CENTER_VERTICAL);
        heroTop.addView(AuraIcons.view(this, AuraIcons.Kind.LOSSLESS, theme.primary(), 22));
        TextView ht = new TextView(this);
        ht.setText("Lossless Studio Import");
        AuraTheme.styleDisplay(ht, 18, theme.text());
        LinearLayout.LayoutParams htlp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        htlp.leftMargin = dp(10);
        heroTop.addView(ht, htlp);
        hero.addView(heroTop);

        TextView hd = new TextView(this);
        hd.setText("Streams FLAC & WAV under 4 MiB RAM with BLAKE3-256 verification. Lossy files (MP3, AAC, Opus, Vorbis) are strictly blocked.");
        AuraTheme.styleBody(hd, 13, theme.textSub());
        hd.setLineSpacing(dp(3), 1f);
        hero.addView(hd, topLp(8));

        HorizontalScrollView hs = new HorizontalScrollView(this);
        hs.setHorizontalScrollBarEnabled(false);
        LinearLayout chips = new LinearLayout(this);
        chips.setOrientation(LinearLayout.HORIZONTAL);
        String[] fmts = {"FLAC 8–32b", "WAV / RF64", "AIFF", "AU / SND", "DSF", "DFF"};
        for (String f : fmts) {
            TextView cp = new TextView(this);
            cp.setText(f);
            AuraTheme.styleTabular(cp, 10.5f, theme.textSub(), true);
            cp.setPadding(dp(10), dp(5), dp(10), dp(5));
            cp.setBackground(AuraWidgets.roundRect(
                    theme.dark ? 0x1AFFFFFF : 0x0F000000, dp(20), 0, 0));
            LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
            clp.rightMargin = dp(6);
            chips.addView(cp, clp);
        }
        hs.addView(chips);
        hero.addView(hs, topLp(12));

        LinearLayout ctaRow = new LinearLayout(this);
        ctaRow.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout pickBtn = pillButton(AuraIcons.Kind.PLUS,
                converting ? "Converting..." : "Choose Files",
                theme.primary(), Color.WHITE, false);
        pickBtn.setEnabled(!converting);
        pickBtn.setAlpha(converting ? 0.55f : 1f);
        pickBtn.setOnClickListener(v -> openFilePicker(REQ_PICK_CONVERT, true));
        ctaRow.addView(pickBtn, new LinearLayout.LayoutParams(0, dp(46), 1.2f));

        LinearLayout scanBtn = pillButton(AuraIcons.Kind.FOLDER, "Folder", theme.surface2(), theme.text(), true);
        scanBtn.setEnabled(!converting);
        scanBtn.setAlpha(converting ? 0.55f : 1f);
        scanBtn.setOnClickListener(v -> openFolderPicker(REQ_SCAN_CONVERT_DIR));
        LinearLayout.LayoutParams sclp = new LinearLayout.LayoutParams(0, dp(46), 0.9f);
        sclp.leftMargin = dp(10);
        ctaRow.addView(scanBtn, sclp);
        hero.addView(ctaRow, topLp(16));

        if (converting || !convertStatus.isEmpty()) {
            convertProgressView = new AuraWidgets.SleekProgressView(this);
            convertProgressView.setState(converting ? convertProgress : 1f,
                    theme.dark ? 0x22FFFFFF : 0x14000000,
                    converting ? theme.primary() : AuraTheme.ACCENT_EMERALD);
            LinearLayout.LayoutParams prlp = new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT, dp(5));
            prlp.topMargin = dp(14);
            hero.addView(convertProgressView, prlp);

            convertStatusView = new TextView(this);
            convertStatusView.setText(convertStatus);
            AuraTheme.styleTabular(convertStatusView, 11.5f, theme.textSub(), true);
            hero.addView(convertStatusView, topLp(6));
        }
        contentHost.addView(hero, topLp(18));

        // Grouped Settings Card (Apple Settings style)
        TextView sl = new TextView(this);
        sl.setText("Encoding Options");
        AuraTheme.styleDisplay(sl, 17, theme.text());
        contentHost.addView(sl, topLp(24));

        LinearLayout grp = new LinearLayout(this);
        grp.setOrientation(LinearLayout.VERTICAL);
        grp.setBackground(AuraWidgets.roundRect(theme.surface(), dp(18), theme.hairline(), 1));
        grp.setPadding(dp(16), dp(14), dp(16), dp(14));

        // Compression segmented control
        TextView pLbl = new TextView(this);
        pLbl.setText("Compression (all presets 100% bit-exact)");
        AuraTheme.styleHeading(pLbl, 13, theme.text());
        grp.addView(pLbl);
        grp.addView(segmentedRow(new String[]{"Fast", "Balanced", "Max"}, presetCode, idx -> {
            presetCode = idx; renderTab();
        }), topLp(8));

        grp.addView(divider(), vLp(14));

        // Reed-Solomon FEC segmented control
        TextView fLbl = new TextView(this);
        fLbl.setText("Reed-Solomon Self-Healing (FEC)");
        AuraTheme.styleHeading(fLbl, 13, theme.text());
        grp.addView(fLbl);
        int fecSel = (parityK == 16 && parityP == 2) ? 1 : ((parityK == 16 && parityP == 4) ? 2 : 0);
        grp.addView(segmentedRow(new String[]{"Off", "RS 16:2", "RS 16:4"}, fecSel, idx -> {
            int[][] map = {{0, 0}, {16, 2}, {16, 4}};
            parityK = map[idx][0]; parityP = map[idx][1];
            renderTab();
        }), topLp(8));

        grp.addView(divider(), vLp(14));

        // Auto-Save toggle row
        LinearLayout swRow = new LinearLayout(this);
        swRow.setOrientation(LinearLayout.HORIZONTAL);
        swRow.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout swTxt = new LinearLayout(this);
        swTxt.setOrientation(LinearLayout.VERTICAL);
        TextView swt = new TextView(this);
        swt.setText("Auto-save to Downloads/AURA");
        AuraTheme.styleHeading(swt, 13.5f, theme.text());
        swTxt.addView(swt);
        TextView sws = new TextView(this);
        sws.setText("Keep a public copy in your Downloads folder");
        AuraTheme.styleBody(sws, 11.5f, theme.textSub());
        swTxt.addView(sws);
        swRow.addView(swTxt, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        AuraWidgets.TogglePillView toggle = new AuraWidgets.TogglePillView(this, autoSaveDownloads);
        toggle.setChecked(autoSaveDownloads, AuraTheme.ACCENT_EMERALD, theme.dark ? 0x33FFFFFF : 0x22000000);
        swRow.setOnClickListener(v -> {
            autoSaveDownloads = !autoSaveDownloads;
            prefs.edit().putBoolean("auto_save_downloads", autoSaveDownloads).apply();
            toggle.setChecked(autoSaveDownloads, AuraTheme.ACCENT_EMERALD, theme.dark ? 0x33FFFFFF : 0x22000000);
        });
        swRow.addView(toggle, new LinearLayout.LayoutParams(dp(48), dp(28)));
        grp.addView(swRow);

        grp.addView(divider(), vLp(14));

        TextView tLbl = new TextView(this);
        tLbl.setText("Optional Tags (blank keeps FLAC metadata)");
        AuraTheme.styleHeading(tLbl, 13, theme.text());
        grp.addView(tLbl);
        titleInput = makeCleanInput("Title");
        grp.addView(titleInput, topLp(8));
        artistInput = makeCleanInput("Artist");
        grp.addView(artistInput, topLp(8));
        contentHost.addView(grp, topLp(10));

        if (!convertResults.isEmpty()) {
            TextView rl = new TextView(this);
            rl.setText("Results");
            AuraTheme.styleDisplay(rl, 17, theme.text());
            contentHost.addView(rl, topLp(24));
            for (JSONObject r : convertResults) {
                contentHost.addView(buildConvertResultCard(r), topLp(10));
            }
        }
    }

    private View buildConvertResultCard(JSONObject r) {
        boolean ok = r.optBoolean("ok", false);
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(16), dp(14), dp(16), dp(14));
        card.setBackground(AuraWidgets.roundRect(theme.surface(), dp(16),
                ok ? AuraTheme.withAlpha(AuraTheme.ACCENT_EMERALD, 60) : AuraTheme.withAlpha(AuraTheme.ACCENT_CORAL, 85), 1));

        LinearLayout top = new LinearLayout(this);
        top.setOrientation(LinearLayout.HORIZONTAL);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.addView(AuraIcons.view(this, ok ? AuraIcons.Kind.CHECK : AuraIcons.Kind.CLOSE,
                ok ? AuraTheme.ACCENT_EMERALD : AuraTheme.ACCENT_CORAL, 17));
        TextView name = new TextView(this);
        name.setText(r.optString("fileName", "file"));
        AuraTheme.styleHeading(name, 14.5f, theme.text());
        name.setMaxLines(1); name.setEllipsize(TextUtils.TruncateAt.END);
        LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        nlp.leftMargin = dp(8);
        top.addView(name, nlp);
        TextView tag = new TextView(this);
        tag.setText(ok ? (r.optBoolean("isDsd", false) ? "DSD1" : "BIT-EXACT") : "REJECTED");
        AuraTheme.styleTabular(tag, 9.5f, ok ? AuraTheme.ACCENT_EMERALD : AuraTheme.ACCENT_CORAL, true);
        top.addView(tag);
        card.addView(top);

        if (!ok) {
            TextView err = new TextView(this);
            String diag = r.optString("diag", "");
            err.setText(r.optString("error", "Conversion failed.") + (diag.isEmpty() ? "" : "\n" + diag));
            AuraTheme.styleBody(err, 12, AuraTheme.ACCENT_CORAL);
            card.addView(err, topLp(6));
            return card;
        }

        String outPath = r.optString("outputPath", "");
        String saved = r.optString("savedTo", "");
        String stats = r.optString("sourceFormat", "")
                + " · " + AuraLibrary.fmtTime(r.optDouble("duration", 0.0))
                + "\n" + AuraLibrary.fmtBytes(r.optLong("inputBytes", 0))
                + " → " + AuraLibrary.fmtBytes(r.optLong("outputBytes", 0))
                + String.format(Locale.US, " (%.1f%% of raw PCM)", r.optDouble("ratioPct", 100.0))
                + (saved.isEmpty() ? "" : "\n" + saved);
        TextView stv = new TextView(this);
        stv.setText(stats);
        AuraTheme.styleTabular(stv, 11.5f, theme.textSub(), false);
        stv.setLineSpacing(dp(2.5f), 1f);
        card.addView(stv, topLp(6));

        String hash = r.optString("blake3", "");
        if (!hash.isEmpty()) {
            TextView hv = new TextView(this);
            hv.setText("BLAKE3: " + shortHash(hash));
            AuraTheme.styleTabular(hv, 10.5f, theme.textMute(), false);
            hv.setOnClickListener(v -> copyText("AURA BLAKE3-256", hash));
            card.addView(hv, topLp(4));
        }

        LinearLayout acts = new LinearLayout(this);
        acts.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout pb = pillButton(AuraIcons.Kind.PLAY, "Play", theme.primary(), Color.WHITE, false);
        pb.setOnClickListener(v -> playLocalFile(outPath, true));
        acts.addView(pb, new LinearLayout.LayoutParams(0, dp(38), 1f));

        LinearLayout sb = pillButton(AuraIcons.Kind.DOWNLOAD, "Save", theme.surface2(), theme.text(), true);
        sb.setOnClickListener(v -> exportFile(outPath, new File(outPath).getName()));
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(0, dp(38), 1f);
        slp.leftMargin = dp(8);
        acts.addView(sb, slp);

        LinearLayout ab = pillButton(AuraIcons.Kind.FOLDER, "Save As", theme.surface2(), theme.text(), true);
        ab.setOnClickListener(v -> launchSaveAs(outPath, new File(outPath).getName()));
        LinearLayout.LayoutParams alp = new LinearLayout.LayoutParams(0, dp(38), 1f);
        alp.leftMargin = dp(8);
        acts.addView(ab, alp);
        card.addView(acts, topLp(12));
        return card;
    }

    // =========================================================================
    // TAB 2: VERIFY & SELF-HEAL
    // =========================================================================

    private void buildVerifyTab() {
        contentHost.addView(buildPageHeader("Integrity", "BLAKE3-256 & Reed-Solomon archive tools"));

        LinearLayout grp = new LinearLayout(this);
        grp.setOrientation(LinearLayout.VERTICAL);
        grp.setBackground(AuraWidgets.roundRect(theme.surface(), dp(18), theme.hairline(), 1));
        grp.setPadding(dp(16), dp(6), dp(16), dp(6));

        grp.addView(actionRow(AuraIcons.Kind.SHIELD, AuraTheme.ACCENT_EMERALD,
                "Verify .aura Integrity",
                "Streaming audit checking every sample against BLAKE3-256",
                () -> openFilePicker(REQ_PICK_VERIFY, false)));
        grp.addView(divider(), vLp(0));
        grp.addView(actionRow(AuraIcons.Kind.HEAL, AuraTheme.ACCENT_SKY,
                "Repair Damaged File",
                "Reconstructs bit-rotted frames using embedded FPAR parity",
                () -> openFilePicker(REQ_PICK_REPAIR, false)));
        contentHost.addView(grp, topLp(20));

        if (!verifyBusyMsg.isEmpty()) {
            LinearLayout b = new LinearLayout(this);
            b.setOrientation(LinearLayout.VERTICAL);
            b.setPadding(dp(16), dp(14), dp(16), dp(14));
            b.setBackground(AuraWidgets.roundRect(theme.surface(), dp(16), theme.hairline(), 1));
            TextView tv = new TextView(this);
            tv.setText(verifyBusyMsg);
            AuraTheme.styleHeading(tv, 13.5f, theme.text());
            b.addView(tv);
            AuraWidgets.SleekProgressView pg = new AuraWidgets.SleekProgressView(this);
            pg.setState(0.55f, 0x22FFFFFF, AuraTheme.ACCENT_SKY);
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(4));
            lp.topMargin = dp(10);
            b.addView(pg, lp);
            contentHost.addView(b, topLp(16));
        }

        if (verifyResult != null) contentHost.addView(buildVerifyReport("Integrity Report", verifyResult, ""), topLp(16));
        if (repairResult != null) contentHost.addView(buildVerifyReport("Repair Report", repairResult, repairedFilePath), topLp(16));
    }

    private View actionRow(AuraIcons.Kind icon, int tint, String title, String sub, Runnable onClick) {
        LinearLayout r = new LinearLayout(this);
        r.setOrientation(LinearLayout.HORIZONTAL);
        r.setGravity(Gravity.CENTER_VERTICAL);
        r.setPadding(0, dp(14), 0, dp(14));
        AuraWidgets.attachScalePress(r, 0.98f);
        r.setOnClickListener(v -> onClick.run());

        FrameLayout ic = new FrameLayout(this);
        ic.setBackground(AuraWidgets.roundRect(AuraTheme.withAlpha(tint, 34), dp(11), 0, 0));
        ic.addView(AuraIcons.view(this, icon, tint, 20), new FrameLayout.LayoutParams(dp(22), dp(22), Gravity.CENTER));
        r.addView(ic, new LinearLayout.LayoutParams(dp(42), dp(42)));

        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        TextView tv = new TextView(this); tv.setText(title);
        AuraTheme.styleHeading(tv, 15, theme.text());
        col.addView(tv);
        TextView sv = new TextView(this); sv.setText(sub);
        AuraTheme.styleBody(sv, 12, theme.textSub());
        col.addView(sv, topLp(2));
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        clp.leftMargin = dp(14);
        r.addView(col, clp);
        return r;
    }

    private View buildVerifyReport(String heading, JSONObject r, String path) {
        boolean ok = r.optBoolean("ok", false);
        int col = ok ? AuraTheme.ACCENT_EMERALD : AuraTheme.ACCENT_CORAL;
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(16), dp(16), dp(16), dp(16));
        card.setBackground(AuraWidgets.roundRect(theme.surface(), dp(18), AuraTheme.withAlpha(col, 80), 1));

        LinearLayout top = new LinearLayout(this);
        top.setOrientation(LinearLayout.HORIZONTAL);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.addView(AuraIcons.view(this, ok ? AuraIcons.Kind.CHECK : AuraIcons.Kind.CLOSE, col, 18));
        TextView h = new TextView(this);
        h.setText(heading + (ok ? " · Verified" : " · Failed"));
        AuraTheme.styleHeading(h, 15, col);
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        hlp.leftMargin = dp(8);
        top.addView(h, hlp);
        card.addView(top);

        if (!ok) {
            TextView er = new TextView(this); er.setText(r.optString("error", "Verification failed."));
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
        TextView tv = new TextView(this); tv.setText(sb.toString());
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
            LinearLayout pb = pillButton(AuraIcons.Kind.PLAY, "Play Healed", theme.primary(), Color.WHITE, false);
            pb.setOnClickListener(v -> playLocalFile(path, true));
            acts.addView(pb, new LinearLayout.LayoutParams(0, dp(40), 1f));
            LinearLayout eb = pillButton(AuraIcons.Kind.DOWNLOAD, "Save", theme.surface2(), theme.text(), true);
            eb.setOnClickListener(v -> exportFile(path, new File(path).getName()));
            LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(0, dp(40), 1f);
            elp.leftMargin = dp(8);
            acts.addView(eb, elp);
            card.addView(acts, topLp(12));
        }
        return card;
    }

    // =========================================================================
    // SIGNAL PATH & OUTPUT ENGINE MODAL (Apple Lossless diagnostic sheet)
    // =========================================================================

    private void showSignalPathDialog() {
        if (nowInfo == null) return;
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setPadding(dp(20), dp(16), dp(20), dp(12));

        String diag = "Source: " + AuraLibrary.fmtRate(nowSrcSr)
                + " / " + nowInfo.optInt("bitsPerSample", 0) + "-bit · "
                + nowInfo.optInt("channels", 2) + " ch\n"
                + "Output: " + nowOutputMode + "\n"
                + "Buffer underruns: " + nowUnderruns
                + (nowInfo.optString("blake3", "").isEmpty() ? "" : "\nBLAKE3: " + shortHash(nowInfo.optString("blake3")));
        TextView dv = new TextView(this);
        dv.setText(diag);
        AuraTheme.styleTabular(dv, 12, theme.textSub(), false);
        dv.setLineSpacing(dp(3), 1f);
        dv.setPadding(dp(12), dp(10), dp(12), dp(10));
        dv.setBackground(AuraWidgets.roundRect(theme.surface2(), dp(12), theme.hairline(), 1));
        body.addView(dv);

        final AlertDialog[] holder = new AlertDialog[1];

        TextView outLbl = new TextView(this);
        outLbl.setText("Audio Output Engine");
        AuraTheme.styleHeading(outLbl, 13, theme.text());
        body.addView(outLbl, topLp(14));
        body.addView(segmentedRow(new String[]{"Auto 32f", "16-bit", "48k Safe"}, nowOutputPref, idx -> {
            nowOutputPref = idx;
            prefs.edit().putInt("output_mode", idx).apply();
            if (bound && service != null) service.setOutputModePref(idx);
            if (holder[0] != null) holder[0].dismiss();
        }), topLp(6));

        TextView fxLbl = new TextView(this);
        fxLbl.setText("Signal Processing");
        AuraTheme.styleHeading(fxLbl, 13, theme.text());
        body.addView(fxLbl, topLp(14));
        body.addView(segmentedRow(new String[]{"Direct", "Spatial FX"}, spatialFx ? 1 : 0, idx -> {
            spatialFx = (idx == 1);
            if (bound && service != null) service.setSpatialOptions(spatialFx, drcProfile, 1.0f);
            if (holder[0] != null) holder[0].dismiss();
        }), topLp(6));

        TextView drcLbl = new TextView(this);
        drcLbl.setText("Dynamic Range (DRC)");
        AuraTheme.styleHeading(drcLbl, 13, theme.text());
        body.addView(drcLbl, topLp(14));
        int drcIdx = "cinema".equals(drcProfile) ? 1 : ("night".equals(drcProfile) ? 2 : 0);
        body.addView(segmentedRow(new String[]{"Reference", "Cinema", "Night"}, drcIdx, idx -> {
            String[] names = {"reference", "cinema", "night"};
            drcProfile = names[idx];
            if (bound && service != null) service.setSpatialOptions(spatialFx, drcProfile, 1.0f);
            if (holder[0] != null) holder[0].dismiss();
        }), topLp(6));

        AlertDialog dlg = new AlertDialog.Builder(this,
                theme.dark ? android.R.style.Theme_DeviceDefault_Dialog_Alert : android.R.style.Theme_DeviceDefault_Light_Dialog_Alert)
                .setTitle("Signal Path")
                .setView(body)
                .setPositiveButton("Done", null)
                .setNeutralButton("Stop", (d, w) -> {
                    if (bound && service != null) {
                        service.stopPlayback();
                        nowInfo = null; nowArt = null; nowPlaying = false;
                        if (nowPlayingSheet.isOpen()) nowPlayingSheet.dismiss();
                        renderTab();
                    }
                })
                .setNegativeButton("Copy Hash", (d, w) -> copyText("AURA BLAKE3-256", nowInfo.optString("blake3", "")))
                .create();
        holder[0] = dlg;
        dlg.show();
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
            if (!uris.isEmpty()) startBatchConvert(uris);
        } else if (reqCode == REQ_SCAN_CONVERT_DIR && data.getData() != null) {
            final Uri tree = data.getData();
            toast("Scanning folder...");
            new Thread(() -> {
                List<Uri> found = library.scanFolder(tree, LOSSLESS_EXTS, 200);
                runOnUiThread(() -> {
                    if (found.isEmpty()) toast("No lossless audio files found in that folder.");
                    else { toast("Found " + found.size() + " file(s). Converting..."); startBatchConvert(found); }
                });
            }, "aura-scan-lossless").start();
        } else if (reqCode == REQ_SCAN_AURA_DIR && data.getData() != null) {
            final Uri tree = data.getData();
            toast("Scanning folder for .aura tracks...");
            new Thread(() -> {
                List<Uri> found = library.scanFolder(tree, AURA_EXTS, 200);
                int added = 0;
                String firstPath = "";
                for (Uri u : found) {
                    try {
                        String nm = library.getDisplayName(u);
                        File dst = library.uniqueAuraFile(nm);
                        library.copyUriToFile(u, dst);
                        JSONObject info = new JSONObject(AuraNative.inspectFile(dst.getAbsolutePath()));
                        if (info.optBoolean("ok", false)) {
                            addTrackToLibrary(dst, nm, info);
                            if (firstPath.isEmpty()) firstPath = dst.getAbsolutePath();
                            added++;
                        } else dst.delete();
                    } catch (Throwable ignored) {}
                }
                final int count = added;
                final String playFirst = firstPath;
                runOnUiThread(() -> {
                    syncServiceQueue();
                    renderTab();
                    if (count == 0) toast("No valid .aura files found.");
                    else {
                        toast("Added " + count + " track(s) to Library.");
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
            importAndPlayUri(data.getData());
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
        final String ovTitle = (uris.size() == 1 && titleInput != null) ? titleInput.getText().toString().trim() : "";
        final String ovArtist = (artistInput != null) ? artistInput.getText().toString().trim() : "";
        final int lvl = presetCode, pk = parityK, pp = parityP;
        final boolean doAuto = autoSaveDownloads;
        converting = true;
        convertProgress = 0.06f;
        convertStatus = "Queued " + uris.size() + " file(s)…";
        renderTab();

        new Thread(() -> {
            int okCount = 0;
            for (int i = 0; i < uris.size(); i++) {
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
                    if (convertProgressView != null) convertProgressView.setState(pFrac, 0x22FFFFFF, theme.primary());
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
            runOnUiThread(() -> {
                converting = false;
                convertProgress = 1f;
                convertStatus = "Completed · " + doneOk + " converted, " + (uris.size() - doneOk) + " skipped";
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
                addTrackToLibrary(dst, name, info);
                runOnUiThread(() -> playLocalFile(dst.getAbsolutePath(), true));
            } catch (Throwable e) {
                runOnUiThread(() -> toast("Error opening file: " + e.getMessage()));
            }
        }, "aura-import-play").start();
    }

    private void playLocalFile(String path, boolean openSheet) {
        requestNotifPermissionIfNeeded();
        try { startService(new Intent(this, MediaPlaybackService.class)); } catch (Exception ignored) {}
        if (bound && service != null) {
            syncServiceQueue();
            service.openAndPlay(path);
        } else {
            pendingPlayPath = path;
        }
        if (openSheet && nowPlayingSheet != null) nowPlayingSheet.show();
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
        nowPlayingSheet.setGyroEnabled(gyroEnabled);
    }

    @Override public void onSensorChanged(SensorEvent event) {
        if (!gyroEnabled) return;
        float[] rot = new float[9], ori = new float[3];
        SensorManager.getRotationMatrixFromVector(rot, event.values);
        SensorManager.getOrientation(rot, ori);
        float yaw = (float) Math.toDegrees(ori[0]), pitch = (float) Math.toDegrees(ori[1]);
        if (gyroNeedZero) { zeroYaw = yaw; zeroPitch = pitch; gyroNeedZero = false; }
        float dy = wrap180(yaw - zeroYaw);
        float dp = Math.max(-75f, Math.min(75f, pitch - zeroPitch));
        curYaw = dy; curPitch = dp;
        long now = System.currentTimeMillis();
        if (now - lastGyroPush > 33) {
            lastGyroPush = now;
            nowPlayingSheet.setHeadAngles(dy, dp);
            if (bound && service != null) service.setHead(dy, dp, 0f);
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
        if (art != null) AuraTheme.putCachedThumb(filePath, art);
        this.nowOutputMode = outputMode;
        this.nowIsSpatialMaster = isSpatialMaster;
        if (bound && service != null) {
            this.spatialFx = service.isSpatialFx();
            this.drcProfile = service.getProfile();
            this.nowSrcSr = service.getSrcSampleRate();
            this.nowOutSr = service.getOutSampleRate();
        }
        nowPlayingSheet.setTrack(info, filePath, art, outputMode, isSpatialMaster, gyroEnabled);
        updateMiniPlayer();
        if (activeTab == TAB_LIBRARY) renderTab();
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
        miniProgress.setState(frac, 0x18FFFFFF, theme.primary());
        if (changed) {
            miniPlayIcon.setImageDrawable(AuraIcons.make(
                    this, playing ? AuraIcons.Kind.PAUSE : AuraIcons.Kind.PLAY, theme.text(), 21));
            if (activeEqView != null) activeEqView.setState(theme.primary(), playing);
            restartEqLoop();
        }
    }

    @Override public void onError(String message) { toast(message); }

    // =========================================================================
    // UI COMPONENT HELPERS
    // =========================================================================

    private LinearLayout pillButton(AuraIcons.Kind icon, String label, int bg, int fg, boolean bordered) {
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.HORIZONTAL);
        l.setGravity(Gravity.CENTER);
        l.setPadding(dp(14), dp(8), dp(14), dp(8));
        l.setBackground(AuraWidgets.roundRect(bg, dp(24), bordered ? theme.hairline() : 0, bordered ? 1 : 0));
        l.addView(AuraIcons.view(this, icon, fg, 16), new LinearLayout.LayoutParams(dp(16), dp(16)));
        TextView tv = new TextView(this);
        tv.setText(label);
        AuraTheme.styleHeading(tv, 13, fg);
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        tlp.leftMargin = dp(7);
        l.addView(tv, tlp);
        AuraWidgets.attachScalePress(l, 0.95f);
        return l;
    }

    private interface SegSelect { void onSelect(int idx); }

    private LinearLayout segmentedRow(String[] labels, int selected, SegSelect onSel) {
        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setPadding(dp(3), dp(3), dp(3), dp(3));
        bar.setBackground(AuraWidgets.roundRect(theme.dark ? 0xFF0D0D13 : 0xFFE8E8EE, dp(11), 0, 0));
        for (int i = 0; i < labels.length; i++) {
            final int idx = i;
            boolean sel = (i == selected);
            TextView tv = new TextView(this);
            tv.setText(labels[i]);
            tv.setGravity(Gravity.CENTER);
            AuraTheme.styleHeading(tv, 12, sel ? theme.text() : theme.textSub());
            tv.setPadding(dp(8), dp(8), dp(8), dp(8));
            if (sel) {
                tv.setBackground(AuraWidgets.roundRect(theme.dark ? 0xFF282834 : Color.WHITE, dp(9), theme.hairline(), 1));
            }
            tv.setOnClickListener(v -> onSel.onSelect(idx));
            bar.addView(tv, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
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
        et.setPadding(dp(12), dp(11), dp(12), dp(11));
        et.setBackground(AuraWidgets.roundRect(theme.dark ? 0xFF0D0D13 : 0xFFF2F2F7, dp(10), theme.hairline(), 1));
        return et;
    }

    private View divider() {
        View v = new View(this);
        v.setBackgroundColor(theme.hairline());
        return v;
    }

    private LinearLayout.LayoutParams vLp(float marginDp) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 1);
        lp.topMargin = dp(marginDp);
        lp.bottomMargin = dp(marginDp);
        return lp;
    }

    private LinearLayout.LayoutParams topLp(float dpTop) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        lp.topMargin = dp(dpTop);
        return lp;
    }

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

    private static String shortHash(String h) {
        if (h == null || h.length() <= 20) return h == null ? "" : h;
        return h.substring(0, 12) + "…" + h.substring(h.length() - 8);
    }
}
