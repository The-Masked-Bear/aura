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
import android.graphics.Typeface;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.IBinder;
import android.text.InputType;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.widget.Button;
import android.widget.EditText;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.List;
import java.util.UUID;

/**
 * Single-activity neobrutalist Android app for AURA lossless conversion,
 * local 32-bit float playback (with 3D spatial head-tracking & DSD1 preview),
 * BLAKE3 / Reed-Solomon verification & self-healing, and built-in GitHub Releases auto-update.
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

    private static final String[] LOSSLESS_EXTS = {
            ".flac", ".wav", ".wave", ".rf64", ".aiff", ".aif", ".aifc", ".au", ".snd", ".dsf", ".dff"
    };
    private static final String[] AURA_EXTS = { ".aura" };

    private SharedPreferences prefs;
    private AuraLibrary library;
    private boolean darkMode = false;
    private int activeTab = 0; // 0=CONVERT, 1=PLAYER, 2=VERIFY

    // Convert settings
    private int presetCode = 1; // 0=Fast, 1=Default, 2=Max
    private int parityK = 0;
    private int parityP = 0;
    private boolean autoSaveDownloads = true;
    private final List<JSONObject> convertResults = new ArrayList<>();
    private String convertStatus = "";
    private boolean converting = false;

    // Save-As pending source
    private String pendingSaveAsPath = "";

    // Auto-updater state
    private AuraUpdater.UpdateInfo availableUpdate;
    private File pendingInstallApk;
    private String updateBannerText = "";
    private boolean checkingUpdate = false;
    private boolean downloadingUpdate = false;

    // Verify/Heal state
    private JSONObject verifyResult;
    private JSONObject repairResult;
    private String verifyFilePath = "";
    private String repairedFilePath = "";
    private String verifyBusyMsg = "";

    // Player & service state
    private MediaPlaybackService service;
    private boolean bound = false;
    private String pendingPlayPath = "";
    private JSONObject nowInfo;
    private String nowPath = "";
    private String nowOutputMode = "32-bit Float AudioTrack";
    private boolean nowPlaying = false;
    private long nowPos = 0;
    private long nowTotal = 0;
    private int nowOutSr = 48000;
    private boolean binaural = true;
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

    // Dynamic views updated in-place
    private BrutalViews.GridRoot rootLayout;
    private LinearLayout contentHost;
    private LinearLayout tabBar;
    private TextView themeBtn;
    private TextView updateBtn;
    private TextView updateBannerView;
    private BrutalViews.WaveformView waveformView;
    private BrutalViews.RadarView radarView;
    private TextView timeLabel;
    private TextView lyricBanner;
    private Button playPauseBtn;
    private EditText titleInput;
    private EditText artistInput;
    private TextView convertStatusView;

    private final ServiceConnection conn = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName name, IBinder binder) {
            service = ((MediaPlaybackService.LocalBinder) binder).getService();
            bound = true;
            service.setListener(MainActivity.this);
            binaural = service.isBinaural();
            drcProfile = service.getProfile();
            if (!pendingPlayPath.isEmpty()) {
                String p = pendingPlayPath;
                pendingPlayPath = "";
                try {
                    startService(new Intent(MainActivity.this, MediaPlaybackService.class));
                } catch (Exception ignored) {}
                service.openAndPlay(p);
            }
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            service = null;
            bound = false;
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        prefs = getSharedPreferences("aura_prefs", MODE_PRIVATE);
        darkMode = prefs.getBoolean("dark_mode", false);
        autoSaveDownloads = prefs.getBoolean("auto_save_downloads", true);
        library = new AuraLibrary(this);

        sensorManager = (SensorManager) getSystemService(Context.SENSOR_SERVICE);
        if (sensorManager != null) {
            rotSensor = sensorManager.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR);
            if (rotSensor == null) {
                rotSensor = sensorManager.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR);
            }
        }

        buildShell();
        renderTab();

        Intent svcIntent = new Intent(this, MediaPlaybackService.class);
        bindService(svcIntent, conn, Context.BIND_AUTO_CREATE);

        handleIncomingIntent(getIntent());

        // Silent background update check at most once every 6 hours
        long lastCheck = prefs.getLong("last_update_check", 0L);
        if (System.currentTimeMillis() - lastCheck > 6L * 60L * 60L * 1000L) {
            checkUpdates(false);
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handleIncomingIntent(intent);
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (gyroEnabled && rotSensor != null) {
            sensorManager.registerListener(this, rotSensor, SensorManager.SENSOR_DELAY_GAME);
        }
        if (bound && service != null) {
            service.setListener(this);
        }
        if (pendingInstallApk != null && pendingInstallApk.exists()
                && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                && getPackageManager().canRequestPackageInstalls()) {
            File apk = pendingInstallApk;
            pendingInstallApk = null;
            AuraUpdater.launchInstaller(this, apk);
        }
    }

    @Override
    protected void onPause() {
        super.onPause();
        if (sensorManager != null) {
            sensorManager.unregisterListener(this);
        }
    }

    @Override
    protected void onDestroy() {
        if (bound) {
            if (service != null) service.setListener(null);
            unbindService(conn);
            bound = false;
        }
        super.onDestroy();
    }

    // =========================================================================
    // UI SHELL & THEME
    // =========================================================================

    private int fg() { return darkMode ? BrutalViews.PAPER : BrutalViews.BLACK; }
    private int cardBg() { return darkMode ? BrutalViews.DARKCARD : BrutalViews.WHITE; }
    private int borderCol() { return darkMode ? BrutalViews.PAPER : BrutalViews.BLACK; }
    private int shadowCol() { return darkMode ? 0xFF000000 : BrutalViews.BLACK; }
    private int mutedFg() { return darkMode ? 0xFFA1A1AA : 0xFF4A4A4F; }

    private void buildShell() {
        rootLayout = new BrutalViews.GridRoot(this, darkMode);
        rootLayout.setOnApplyWindowInsetsListener((v, insets) -> {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                android.graphics.Insets sb = insets.getInsets(WindowInsets.Type.systemBars());
                v.setPadding(sb.left, sb.top, sb.right, sb.bottom);
            } else {
                v.setPadding(
                        insets.getSystemWindowInsetLeft(),
                        insets.getSystemWindowInsetTop(),
                        insets.getSystemWindowInsetRight(),
                        insets.getSystemWindowInsetBottom());
            }
            return insets;
        });

        // Header bar
        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setGravity(Gravity.CENTER_VERTICAL);
        header.setPadding(dp(14), dp(12), dp(14), dp(6));

        TextView brand = pill("AURA", BrutalViews.YELLOW, BrutalViews.BLACK, 17, true);
        brand.setPadding(dp(10), dp(5), dp(10), dp(5));
        header.addView(brand);

        TextView ver = pill("v" + AuraUpdater.getCurrentVersion(this), BrutalViews.CYAN, BrutalViews.BLACK, 10.5f, true);
        LinearLayout.LayoutParams vlp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        vlp.leftMargin = dp(6);
        header.addView(ver, vlp);

        View spacer = new View(this);
        header.addView(spacer, new LinearLayout.LayoutParams(0, 1, 1f));

        updateBtn = pill("UPDATE", cardBg(), fg(), 10, true);
        updateBtn.setOnClickListener(v -> {
            if (availableUpdate != null && availableUpdate.isNewer) {
                showUpdateDialog(availableUpdate);
            } else {
                checkUpdates(true);
            }
        });
        LinearLayout.LayoutParams ulp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        ulp.rightMargin = dp(6);
        header.addView(updateBtn, ulp);

        themeBtn = pill(darkMode ? "LIGHT" : "DARK", cardBg(), fg(), 10, true);
        themeBtn.setOnClickListener(v -> {
            darkMode = !darkMode;
            prefs.edit().putBoolean("dark_mode", darkMode).apply();
            rootLayout.setDark(darkMode);
            themeBtn.setText(darkMode ? "LIGHT" : "DARK");
            styleBox(themeBtn, cardBg(), dp(2), dp(2));
            themeBtn.setTextColor(fg());
            refreshUpdateButton();
            updateTabBar();
            renderTab();
        });
        header.addView(themeBtn);
        rootLayout.addView(header);

        updateBannerView = new TextView(this);
        updateBannerView.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
        updateBannerView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11);
        updateBannerView.setTextColor(BrutalViews.BLACK);
        updateBannerView.setPadding(dp(12), dp(7), dp(12), dp(7));
        updateBannerView.setGravity(Gravity.CENTER);
        updateBannerView.setVisibility(View.GONE);
        LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        blp.leftMargin = dp(14);
        blp.rightMargin = dp(14);
        blp.bottomMargin = dp(6);
        rootLayout.addView(updateBannerView, blp);

        // 3-tab brutalist navigation bar
        tabBar = new LinearLayout(this);
        tabBar.setOrientation(LinearLayout.HORIZONTAL);
        tabBar.setPadding(dp(14), dp(2), dp(14), dp(8));
        rootLayout.addView(tabBar);
        updateTabBar();

        // Scrollable tab content host
        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        contentHost = new LinearLayout(this);
        contentHost.setOrientation(LinearLayout.VERTICAL);
        contentHost.setPadding(dp(14), dp(4), dp(14), dp(24));
        scroll.addView(contentHost);
        rootLayout.addView(scroll, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f));

        setContentView(rootLayout);
        rootLayout.requestApplyInsets();
    }

    private void updateTabBar() {
        tabBar.removeAllViews();
        String[] labels = {"CONVERT", "PLAYER", "VERIFY"};
        int[] activeColors = {BrutalViews.YELLOW, BrutalViews.CYAN, BrutalViews.LIME};
        for (int i = 0; i < 3; i++) {
            final int idx = i;
            TextView tv = new TextView(this);
            tv.setText(labels[i]);
            tv.setGravity(Gravity.CENTER);
            tv.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
            tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
            boolean sel = activeTab == i;
            tv.setTextColor(sel ? BrutalViews.BLACK : fg());
            styleBox(tv, sel ? activeColors[i] : cardBg(), dp(2.5f), sel ? dp(3) : dp(1.5f));
            tv.setPadding(dp(6), dp(10), dp(6), dp(10));
            tv.setOnClickListener(v -> {
                activeTab = idx;
                updateTabBar();
                renderTab();
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
            if (i > 0) lp.leftMargin = dp(8);
            tabBar.addView(tv, lp);
        }
    }

    private void renderTab() {
        waveformView = null;
        radarView = null;
        timeLabel = null;
        lyricBanner = null;
        playPauseBtn = null;
        titleInput = null;
        artistInput = null;
        convertStatusView = null;

        contentHost.removeAllViews();
        if (activeTab == 0) buildConvertTab();
        else if (activeTab == 1) buildPlayerTab();
        else buildVerifyTab();
    }

    // =========================================================================
    // TAB 0: LOSSLESS CONVERTER
    // =========================================================================

    private void buildConvertTab() {
        // Supported/rejected summary card
        LinearLayout infoCard = makeCard(BrutalViews.WHITE, false);
        if (darkMode) styleBox(infoCard, cardBg(), dp(2.5f), dp(4));
        infoCard.addView(sectionTitle("BIT-EXACT LOSSLESS CONVERTER"));
        TextView desc = bodyText(
                "Converts lossless & uncompressed masters into .aura with BLAKE3-256 verification. Lossy files are strictly rejected by magic bytes.",
                mutedFg(), 12.5f);
        infoCard.addView(desc);

        HorizontalScrollView chipScroll = new HorizontalScrollView(this);
        chipScroll.setHorizontalScrollBarEnabled(false);
        LinearLayout chipRow = rowWrap(dp(6));
        String[] ok = {"WAV / RF64", "FLAC 8–32b", "AIFF / AIFC", "AU / SND", "DSF", "DFF"};
        for (String s : ok) {
            chipRow.addView(pill(s, BrutalViews.LIME, BrutalViews.BLACK, 10, true), chipLp());
        }
        chipScroll.addView(chipRow);
        infoCard.addView(chipScroll, topLp(8));

        TextView note = bodyText(
                "Rejected: MP3, AAC, Opus, Vorbis, WMA, AC-3, WebM, AMR.\nNot bundled in v0.2.2 yet: ALAC (.m4a), WavPack (.wv), APE, Ogg-FLAC.",
                mutedFg(), 10.5f);
        infoCard.addView(note, topLp(8));
        contentHost.addView(infoCard, cardLp());

        // Settings card
        LinearLayout cfg = makeCard(cardBg(), true);
        cfg.addView(sectionTitle("COMPRESSION PRESET"));
        LinearLayout pRow = new LinearLayout(this);
        pRow.setOrientation(LinearLayout.HORIZONTAL);
        String[] presets = {"FAST", "DEFAULT", "MAX"};
        for (int i = 0; i < 3; i++) {
            final int code = i;
            TextView c = chipButton(presets[i], presetCode == code, BrutalViews.YELLOW);
            c.setOnClickListener(v -> { presetCode = code; renderTab(); });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
            if (i > 0) lp.leftMargin = dp(8);
            pRow.addView(c, lp);
        }
        cfg.addView(pRow, topLp(6));

        TextView fecLbl = sectionTitle("REED-SOLOMON SELF-HEALING (FEC)");
        cfg.addView(fecLbl, topLp(14));
        LinearLayout fRow = new LinearLayout(this);
        fRow.setOrientation(LinearLayout.HORIZONTAL);
        int[][] fecs = {{0, 0}, {16, 2}, {16, 4}};
        String[] flabels = {"OFF", "RS(16:2)", "RS(16:4)"};
        for (int i = 0; i < 3; i++) {
            final int k = fecs[i][0], p = fecs[i][1];
            TextView c = chipButton(flabels[i], parityK == k && parityP == p, BrutalViews.PINK);
            c.setOnClickListener(v -> { parityK = k; parityP = p; renderTab(); });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
            if (i > 0) lp.leftMargin = dp(8);
            fRow.addView(c, lp);
        }
        cfg.addView(fRow, topLp(6));

        TextView metaLbl = sectionTitle("OPTIONAL TAG OVERRIDE (BLANK = KEEP FLAC TAGS)");
        cfg.addView(metaLbl, topLp(14));
        titleInput = makeInput("Title (optional)");
        cfg.addView(titleInput, topLp(6));
        artistInput = makeInput("Artist (optional)");
        cfg.addView(artistInput, topLp(6));

        TextView autoSaveChip = chipButton(
                autoSaveDownloads ? "AUTO-SAVE TO DOWNLOADS/AURA: ON" : "AUTO-SAVE TO DOWNLOADS/AURA: OFF",
                autoSaveDownloads, BrutalViews.LIME);
        autoSaveChip.setOnClickListener(v -> {
            autoSaveDownloads = !autoSaveDownloads;
            prefs.edit().putBoolean("auto_save_downloads", autoSaveDownloads).apply();
            renderTab();
        });
        cfg.addView(autoSaveChip, topLp(10));

        LinearLayout pickRow = new LinearLayout(this);
        pickRow.setOrientation(LinearLayout.HORIZONTAL);
        Button pickBtn = makeButton(
                converting ? "CONVERTING..." : "+ PICK FILES",
                BrutalViews.YELLOW, BrutalViews.BLACK, 12.5f);
        pickBtn.setEnabled(!converting);
        pickBtn.setOnClickListener(v -> openFilePicker(REQ_PICK_CONVERT, true));
        pickRow.addView(pickBtn, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1.3f));

        Button scanBtn = makeButton("SCAN FOLDER", BrutalViews.CYAN, BrutalViews.BLACK, 11.5f);
        scanBtn.setEnabled(!converting);
        scanBtn.setOnClickListener(v -> openFolderPicker(REQ_SCAN_CONVERT_DIR));
        LinearLayout.LayoutParams sclp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        sclp.leftMargin = dp(8);
        pickRow.addView(scanBtn, sclp);
        cfg.addView(pickRow, topLp(12));

        if (!convertStatus.isEmpty()) {
            convertStatusView = bodyText(convertStatus, fg(), 12);
            convertStatusView.setTypeface(Typeface.MONOSPACE);
            cfg.addView(convertStatusView, topLp(10));
        }
        contentHost.addView(cfg, cardLp());

        // Results list
        for (JSONObject r : convertResults) {
            contentHost.addView(buildConvertResultCard(r), cardLp());
        }
    }

    private View buildConvertResultCard(JSONObject r) {
        boolean ok = r.optBoolean("ok", false);
        LinearLayout card = makeCard(cardBg(), true);
        String fname = r.optString("fileName", "file");

        LinearLayout top = new LinearLayout(this);
        top.setOrientation(LinearLayout.HORIZONTAL);
        top.setGravity(Gravity.CENTER_VERTICAL);
        TextView badge = pill(
                ok ? (r.optBoolean("isDsd", false) ? "DSD1 OK" : "VERIFIED") : "REJECTED",
                ok ? (r.optBoolean("isDsd", false) ? BrutalViews.PINK : BrutalViews.LIME) : BrutalViews.CORAL,
                BrutalViews.BLACK, 10, true);
        top.addView(badge);
        TextView nameTv = bodyText(fname, fg(), 13);
        nameTv.setTypeface(Typeface.DEFAULT_BOLD);
        LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        nlp.leftMargin = dp(8);
        top.addView(nameTv, nlp);
        card.addView(top);

        if (!ok) {
            String diag = r.optString("diag", "");
            String msg = r.optString("error", "Conversion failed.") + (diag.isEmpty() ? "" : "\n[" + diag + "]");
            card.addView(bodyText(msg, BrutalViews.CORAL, 12), topLp(8));
            return card;
        }

        String srcFmt = r.optString("sourceFormat", "");
        long inB = r.optLong("inputBytes", 0);
        long outB = r.optLong("outputBytes", 0);
        double ratio = r.optDouble("ratioPct", 100.0);
        int fec = r.optInt("fecStripes", 0);
        String hash = r.optString("blake3", "");
        String outPath = r.optString("outputPath", "");
        String savedDest = r.optString("savedTo", "");

        String stats = srcFmt
                + "\nSize: " + AuraLibrary.fmtBytes(inB) + " → " + AuraLibrary.fmtBytes(outB)
                + String.format(" (%.1f%% of raw PCM)", ratio)
                + (fec > 0 ? "  ·  FEC: " + fec + " stripes" : "")
                + (savedDest.isEmpty() ? "" : "\nSaved: " + savedDest);
        TextView stv = bodyText(stats, fg(), 11.5f);
        stv.setTypeface(Typeface.MONOSPACE);
        card.addView(stv, topLp(8));

        if (!hash.isEmpty()) {
            TextView htv = bodyText("BLAKE3: " + shortHash(hash) + " (tap to copy)", mutedFg(), 10.5f);
            htv.setTypeface(Typeface.MONOSPACE);
            htv.setOnClickListener(v -> copyText("AURA BLAKE3-256", hash));
            card.addView(htv, topLp(6));
        }

        LinearLayout acts = new LinearLayout(this);
        acts.setOrientation(LinearLayout.HORIZONTAL);
        Button playB = makeButton("PLAY", BrutalViews.CYAN, BrutalViews.BLACK, 11.5f);
        playB.setOnClickListener(v -> playLocalFile(outPath));
        acts.addView(playB, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 0.9f));

        Button saveB = makeButton("DOWNLOADS", BrutalViews.YELLOW, BrutalViews.BLACK, 10.5f);
        saveB.setOnClickListener(v -> exportFile(outPath, new File(outPath).getName()));
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1.1f);
        slp.leftMargin = dp(6);
        acts.addView(saveB, slp);

        Button saveAsB = makeButton("SAVE AS", cardBg(), fg(), 10.5f);
        saveAsB.setOnClickListener(v -> launchSaveAs(outPath, new File(outPath).getName()));
        LinearLayout.LayoutParams alp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 0.95f);
        alp.leftMargin = dp(6);
        acts.addView(saveAsB, alp);
        card.addView(acts, topLp(10));
        return card;
    }

    // =========================================================================
    // TAB 1: LOCAL .AURA PLAYER & 3D SPATIAL ENGINE
    // =========================================================================

    private void buildPlayerTab() {
        // Now Playing Card
        LinearLayout np = makeCard(cardBg(), true);
        if (nowInfo == null) {
            np.addView(sectionTitle("LOCAL .AURA PLAYER"));
            np.addView(bodyText(
                    "Open any .aura file from your phone or pick a converted track below. Plays PCM & 3D spatial/HOA/stems via 32-bit float AudioTrack, and 1-bit DSD1 via PCM preview.",
                    mutedFg(), 12), topLp(4));
            LinearLayout openRow = new LinearLayout(this);
            openRow.setOrientation(LinearLayout.HORIZONTAL);
            Button openBtn = makeButton("OPEN .AURA FILE", BrutalViews.CYAN, BrutalViews.BLACK, 12);
            openBtn.setOnClickListener(v -> openFilePicker(REQ_PICK_PLAY, false));
            openRow.addView(openBtn, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1.3f));

            Button scanAuraBtn = makeButton("SCAN FOLDER", BrutalViews.YELLOW, BrutalViews.BLACK, 11.5f);
            scanAuraBtn.setOnClickListener(v -> openFolderPicker(REQ_SCAN_AURA_DIR));
            LinearLayout.LayoutParams salp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
            salp.leftMargin = dp(8);
            openRow.addView(scanAuraBtn, salp);
            np.addView(openRow, topLp(12));
        } else {
            boolean isDsd = nowInfo.optBoolean("isDsd", false);
            String title = nowInfo.optString("title", "");
            if (title.isEmpty()) title = new File(nowPath).getName();
            String artist = nowInfo.optString("artist", "AURA Lossless");
            int sr = nowInfo.optInt("sampleRate", nowOutSr);
            int bps = nowInfo.optInt("bitsPerSample", 0);
            int ch = nowInfo.optInt("channels", 2);

            HorizontalScrollView badgeScroll = new HorizontalScrollView(this);
            badgeScroll.setHorizontalScrollBarEnabled(false);
            LinearLayout badges = rowWrap(dp(6));
            badges.addView(pill(isDsd ? "1-BIT DSD1" : (bps + "-BIT PCM"),
                    isDsd ? BrutalViews.PINK : BrutalViews.CYAN, BrutalViews.BLACK, 10, true), chipLp());
            badges.addView(pill(AuraLibrary.fmtRate(sr) + " · " + ch + "ch",
                    BrutalViews.YELLOW, BrutalViews.BLACK, 10, true), chipLp());
            badges.addView(pill(nowOutputMode, BrutalViews.LIME, BrutalViews.BLACK, 9.5f, true), chipLp());
            badgeScroll.addView(badges);
            np.addView(badgeScroll);

            TextView ttv = bodyText(title, fg(), 18);
            ttv.setTypeface(Typeface.DEFAULT_BOLD);
            np.addView(ttv, topLp(10));
            np.addView(bodyText(artist, mutedFg(), 12.5f), topLp(2));

            // Waveform scrubber
            waveformView = new BrutalViews.WaveformView(this);
            waveformView.setStyle(darkMode, isDsd);
            waveformView.setPeaks(MediaPlaybackService.parsePeaks(nowInfo));
            waveformView.setChapters(extractChapterFracs(nowInfo));
            waveformView.setProgress(nowTotal > 0 ? (float) nowPos / nowTotal : 0f);
            waveformView.setOnSeekListener(frac -> {
                if (bound && service != null && nowTotal > 0) {
                    service.seekFrame(Math.round(frac * nowTotal));
                }
            });
            LinearLayout.LayoutParams wlp = new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT, dp(72));
            wlp.topMargin = dp(12);
            np.addView(waveformView, wlp);

            timeLabel = bodyText(fmtTimeRange(nowPos, nowTotal, nowOutSr), fg(), 11.5f);
            timeLabel.setTypeface(Typeface.MONOSPACE);
            timeLabel.setGravity(Gravity.CENTER_HORIZONTAL);
            np.addView(timeLabel, topLp(6));

            // Synced lyric line
            lyricBanner = bodyText("", BrutalViews.BLACK, 12);
            lyricBanner.setGravity(Gravity.CENTER);
            lyricBanner.setPadding(dp(10), dp(6), dp(10), dp(6));
            styleBox(lyricBanner, BrutalViews.YELLOW, dp(2), dp(2));
            updateLyricBanner();
            if (nowInfo.optJSONArray("lyrics") != null && nowInfo.optJSONArray("lyrics").length() > 0) {
                np.addView(lyricBanner, topLp(8));
            }

            // Transport controls
            LinearLayout tr = new LinearLayout(this);
            tr.setOrientation(LinearLayout.HORIZONTAL);
            Button rew = makeButton("-10s", cardBg(), fg(), 12);
            rew.setOnClickListener(v -> seekDelta(-10));
            tr.addView(rew, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 0.8f));

            playPauseBtn = makeButton(nowPlaying ? "PAUSE" : "PLAY", BrutalViews.YELLOW, BrutalViews.BLACK, 13);
            playPauseBtn.setOnClickListener(v -> {
                if (bound && service != null) service.togglePlayPause();
            });
            LinearLayout.LayoutParams plp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1.4f);
            plp.leftMargin = dp(8);
            tr.addView(playPauseBtn, plp);

            Button fwd = makeButton("+10s", cardBg(), fg(), 12);
            fwd.setOnClickListener(v -> seekDelta(10));
            LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 0.8f);
            flp.leftMargin = dp(8);
            tr.addView(fwd, flp);

            Button stopB = makeButton("STOP", BrutalViews.CORAL, BrutalViews.BLACK, 12);
            stopB.setOnClickListener(v -> {
                if (bound && service != null) {
                    service.stopPlayback();
                    nowInfo = null;
                    renderTab();
                }
            });
            LinearLayout.LayoutParams stlp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 0.85f);
            stlp.leftMargin = dp(8);
            tr.addView(stopB, stlp);
            np.addView(tr, topLp(12));

            // Chapters row
            JSONArray chaps = nowInfo.optJSONArray("chapters");
            if (chaps != null && chaps.length() > 0) {
                np.addView(sectionTitle("CHAPTERS"), topLp(12));
                HorizontalScrollView hsv = new HorizontalScrollView(this);
                LinearLayout cr = new LinearLayout(this);
                for (int i = 0; i < chaps.length(); i++) {
                    JSONObject c = chaps.optJSONObject(i);
                    if (c == null) continue;
                    final long cf = c.optLong("frame", 0);
                    TextView cp = pill(c.optString("title", "Ch " + (i + 1)), BrutalViews.CYAN, BrutalViews.BLACK, 10.5f, true);
                    cp.setOnClickListener(v -> { if (bound && service != null) service.seekFrame(cf); });
                    LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
                            LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
                    clp.rightMargin = dp(6);
                    cr.addView(cp, clp);
                }
                hsv.addView(cr);
                np.addView(hsv, topLp(6));
            }

            // Container / BLAKE3 info row
            String hash = nowInfo.optString("blake3", "");
            int chunks = nowInfo.optInt("chunks", 0);
            int fec = nowInfo.optInt("fecStripes", 0);
            int objs = nowInfo.optInt("objects", 0);
            int stems = nowInfo.optInt("stems", 0);
            TextView infoLine = bodyText(
                    "Chunks: " + chunks + " · FEC: " + fec + " · Objects: " + objs + " · Stems: " + stems
                            + (hash.isEmpty() ? "" : "\nBLAKE3: " + shortHash(hash) + " (tap to copy)"),
                    mutedFg(), 10.5f);
            infoLine.setTypeface(Typeface.MONOSPACE);
            if (!hash.isEmpty()) infoLine.setOnClickListener(v -> copyText("AURA BLAKE3-256", hash));
            np.addView(infoLine, topLp(12));

            Button pickAnother = makeButton("OPEN ANOTHER .AURA FILE", cardBg(), fg(), 11.5f);
            pickAnother.setOnClickListener(v -> openFilePicker(REQ_PICK_PLAY, false));
            np.addView(pickAnother, topLp(10));
        }
        contentHost.addView(np, cardLp());

        // 3D Spatial & Engine card (shown when PCM or always accessible)
        LinearLayout sp = makeCard(cardBg(), true);
        sp.addView(sectionTitle("3D SPATIAL & HEAD TRACKING"));
        radarView = new BrutalViews.RadarView(this);
        radarView.setDark(darkMode);
        radarView.setAngles(curYaw, curPitch);
        radarView.setOnHeadChangeListener((yaw, pitch) -> {
            curYaw = yaw;
            curPitch = pitch;
            if (bound && service != null) service.setHead(yaw, pitch, 0f);
        });
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, dp(196));
        rlp.topMargin = dp(8);
        sp.addView(radarView, rlp);

        LinearLayout gyroRow = new LinearLayout(this);
        gyroRow.setOrientation(LinearLayout.HORIZONTAL);
        TextView gyroChip = chipButton(
                gyroEnabled ? "PHONE GYRO: ON" : "PHONE GYRO: OFF",
                gyroEnabled, BrutalViews.PINK);
        gyroChip.setOnClickListener(v -> toggleGyro());
        gyroRow.addView(gyroChip, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1.3f));

        Button recenter = makeButton("RE-CENTER", cardBg(), fg(), 11);
        recenter.setOnClickListener(v -> {
            gyroNeedZero = true;
            curYaw = 0f;
            curPitch = 0f;
            if (radarView != null) radarView.setAngles(0f, 0f);
            if (bound && service != null) service.setHead(0f, 0f, 0f);
        });
        LinearLayout.LayoutParams rclp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 0.9f);
        rclp.leftMargin = dp(8);
        gyroRow.addView(recenter, rclp);
        sp.addView(gyroRow, topLp(10));

        LinearLayout optRow = new LinearLayout(this);
        optRow.setOrientation(LinearLayout.HORIZONTAL);
        TextView binChip = chipButton(
                binaural ? "FFT-HRIR BINAURAL: ON" : "STEREO DOWNMIX",
                binaural, BrutalViews.CYAN);
        binChip.setOnClickListener(v -> {
            binaural = !binaural;
            if (bound && service != null) service.setSpatialOptions(binaural, drcProfile, 1.0f);
            renderTab();
        });
        optRow.addView(binChip, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        sp.addView(optRow, topLp(10));

        sp.addView(sectionTitle("DRC PROFILE"), topLp(12));
        LinearLayout drcRow = new LinearLayout(this);
        drcRow.setOrientation(LinearLayout.HORIZONTAL);
        String[] profs = {"reference", "cinema", "night"};
        for (int i = 0; i < profs.length; i++) {
            final String p = profs[i];
            TextView pc = chipButton(p.toUpperCase(), p.equals(drcProfile), BrutalViews.YELLOW);
            pc.setOnClickListener(v -> {
                drcProfile = p;
                if (bound && service != null) service.setSpatialOptions(binaural, drcProfile, 1.0f);
                renderTab();
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
            if (i > 0) lp.leftMargin = dp(8);
            drcRow.addView(pc, lp);
        }
        sp.addView(drcRow, topLp(6));
        contentHost.addView(sp, cardLp());

        // Local library card
        List<AuraLibrary.TrackEntry> items = library.load();
        LinearLayout libCard = makeCard(cardBg(), true);
        LinearLayout libHead = new LinearLayout(this);
        libHead.setOrientation(LinearLayout.HORIZONTAL);
        libHead.setGravity(Gravity.CENTER_VERTICAL);
        libHead.addView(sectionTitle("LOCAL LIBRARY (" + items.size() + ")"),
                new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
        TextView scanLib = pill("+ SCAN", BrutalViews.YELLOW, BrutalViews.BLACK, 10, true);
        scanLib.setOnClickListener(v -> openFolderPicker(REQ_SCAN_AURA_DIR));
        libHead.addView(scanLib);
        libCard.addView(libHead);
        if (items.isEmpty()) {
            libCard.addView(bodyText("No tracks yet. Convert a lossless file or open an .aura file to build your library.", mutedFg(), 12), topLp(6));
        } else {
            for (AuraLibrary.TrackEntry e : items) {
                libCard.addView(buildLibraryRow(e), topLp(8));
            }
        }
        contentHost.addView(libCard, cardLp());
    }

    private View buildLibraryRow(AuraLibrary.TrackEntry e) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.VERTICAL);
        row.setPadding(dp(10), dp(8), dp(10), dp(8));
        boolean active = nowPath.equals(e.filePath);
        styleBox(row, active ? (darkMode ? 0xFF282818 : 0xFFFFF8CC) : cardBg(), dp(2), dp(2));

        LinearLayout top = new LinearLayout(this);
        top.setOrientation(LinearLayout.HORIZONTAL);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.addView(pill(e.isDsd ? "DSD1" : (e.bitsPerSample + "b"),
                e.isDsd ? BrutalViews.PINK : BrutalViews.CYAN, BrutalViews.BLACK, 9.5f, true));
        TextView title = bodyText(e.title.isEmpty() ? new File(e.filePath).getName() : e.title, fg(), 13);
        title.setTypeface(Typeface.DEFAULT_BOLD);
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        tlp.leftMargin = dp(8);
        top.addView(title, tlp);
        row.addView(top);

        String sub = AuraLibrary.fmtRate(e.sampleRate) + " · " + e.channels + "ch · "
                + AuraLibrary.fmtTime(e.duration) + " · " + AuraLibrary.fmtBytes(e.fileSize);
        row.addView(bodyText(sub, mutedFg(), 10.5f), topLp(3));

        LinearLayout btns = new LinearLayout(this);
        btns.setOrientation(LinearLayout.HORIZONTAL);
        Button playB = makeButton("PLAY", BrutalViews.YELLOW, BrutalViews.BLACK, 10.5f);
        playB.setOnClickListener(v -> playLocalFile(e.filePath));
        btns.addView(playB, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));

        Button expB = makeButton("EXPORT", BrutalViews.CYAN, BrutalViews.BLACK, 10.5f);
        expB.setOnClickListener(v -> exportFile(e.filePath, new File(e.filePath).getName()));
        LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        elp.leftMargin = dp(6);
        btns.addView(expB, elp);

        Button delB = makeButton("DEL", BrutalViews.CORAL, BrutalViews.BLACK, 10.5f);
        delB.setOnClickListener(v -> {
            if (nowPath.equals(e.filePath) && bound && service != null) {
                service.stopPlayback();
                nowInfo = null;
            }
            library.remove(e.filePath, true);
            renderTab();
        });
        LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 0.7f);
        dlp.leftMargin = dp(6);
        btns.addView(delB, dlp);
        row.addView(btns, topLp(6));
        return row;
    }

    // =========================================================================
    // TAB 2: VERIFY & REED-SOLOMON SELF-HEAL
    // =========================================================================

    private void buildVerifyTab() {
        LinearLayout vCard = makeCard(cardBg(), true);
        vCard.addView(sectionTitle("CRYPTOGRAPHIC INTEGRITY CHECK"));
        vCard.addView(bodyText(
                "Runs full streaming chunk verification and compares the canonical BLAKE3-256 master hash against every sample in the .aura file.",
                mutedFg(), 12), topLp(4));
        Button vBtn = makeButton("VERIFY .AURA FILE", BrutalViews.LIME, BrutalViews.BLACK, 13);
        vBtn.setOnClickListener(v -> openFilePicker(REQ_PICK_VERIFY, false));
        vCard.addView(vBtn, topLp(12));
        contentHost.addView(vCard, cardLp());

        LinearLayout hCard = makeCard(cardBg(), true);
        hCard.addView(sectionTitle("REED-SOLOMON SELF-HEALING"));
        hCard.addView(bodyText(
                "Reconstructs damaged or bit-rotted AFRM audio frames using embedded FPAR Reed-Solomon parity chunks, re-signs the END! digest, and re-verifies BLAKE3-256.",
                mutedFg(), 12), topLp(4));
        Button rBtn = makeButton("REPAIR CORRUPTED .AURA", BrutalViews.PINK, BrutalViews.BLACK, 13);
        rBtn.setOnClickListener(v -> openFilePicker(REQ_PICK_REPAIR, false));
        hCard.addView(rBtn, topLp(12));
        contentHost.addView(hCard, cardLp());

        if (!verifyBusyMsg.isEmpty()) {
            LinearLayout bCard = makeCard(BrutalViews.YELLOW, false);
            bCard.addView(bodyText(verifyBusyMsg, BrutalViews.BLACK, 12.5f));
            contentHost.addView(bCard, cardLp());
        }

        if (verifyResult != null) {
            contentHost.addView(buildVerifyReportCard("VERIFY RESULT", verifyResult, verifyFilePath), cardLp());
        }
        if (repairResult != null) {
            contentHost.addView(buildVerifyReportCard("REPAIR RESULT", repairResult, repairedFilePath), cardLp());
        }
    }

    private View buildVerifyReportCard(String heading, JSONObject r, String path) {
        boolean ok = r.optBoolean("ok", false);
        LinearLayout card = makeCard(cardBg(), true);
        LinearLayout top = new LinearLayout(this);
        top.setOrientation(LinearLayout.HORIZONTAL);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.addView(pill(ok ? "PASS" : "FAILED", ok ? BrutalViews.LIME : BrutalViews.CORAL, BrutalViews.BLACK, 10, true));
        TextView h = sectionTitle(heading);
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        hlp.leftMargin = dp(8);
        top.addView(h, hlp);
        card.addView(top);

        if (!ok) {
            card.addView(bodyText(r.optString("error", "Verification failed."), BrutalViews.CORAL, 12), topLp(8));
            return card;
        }
        StringBuilder sb = new StringBuilder();
        if (r.has("repairedFrames")) {
            sb.append("Repaired frames: ").append(r.optInt("repairedFrames")).append("\n");
            sb.append("Stripes checked: ").append(r.optInt("stripesChecked")).append("\n");
            sb.append("Footer re-signed: ").append(r.optBoolean("footerReSigned")).append("\n");
            sb.append("Master BLAKE3 valid: ").append(r.optBoolean("verified")).append("\n");
        } else {
            sb.append("Type: ").append(r.optBoolean("isDsd", false) ? "1-bit DSD1 lossless" : "PCM / Spatial lossless").append("\n");
            sb.append("Chunks: ").append(r.optInt("chunks")).append(" · Frames/bits: ").append(r.optLong("frames")).append("\n");
            sb.append("FEC stripes: ").append(r.optInt("fecStripes")).append("\n");
        }
        String hash = r.optString("blake3", "");
        TextView tv = bodyText(sb.toString().trim(), fg(), 11.5f);
        tv.setTypeface(Typeface.MONOSPACE);
        card.addView(tv, topLp(8));

        if (!hash.isEmpty()) {
            TextView hv = bodyText("BLAKE3: " + shortHash(hash) + " (tap to copy)", mutedFg(), 10.5f);
            hv.setTypeface(Typeface.MONOSPACE);
            hv.setOnClickListener(v -> copyText("AURA BLAKE3-256", hash));
            card.addView(hv, topLp(6));
        }

        if (r.has("repairedFrames") && !path.isEmpty() && new File(path).exists()) {
            LinearLayout acts = new LinearLayout(this);
            acts.setOrientation(LinearLayout.HORIZONTAL);
            Button pb = makeButton("PLAY HEALED", BrutalViews.CYAN, BrutalViews.BLACK, 11);
            pb.setOnClickListener(v -> playLocalFile(path));
            acts.addView(pb, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f));
            Button eb = makeButton("SAVE TO DOWNLOADS", BrutalViews.YELLOW, BrutalViews.BLACK, 11);
            eb.setOnClickListener(v -> exportFile(path, new File(path).getName()));
            LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1.2f);
            elp.leftMargin = dp(8);
            acts.addView(eb, elp);
            card.addView(acts, topLp(10));
        }
        return card;
    }

    // =========================================================================
    // INTENTS, FILE PICKERS, CONVERSION & PLAYBACK ACTIONS
    // =========================================================================

    private void openFilePicker(int reqCode, boolean multi) {
        Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        i.addCategory(Intent.CATEGORY_OPENABLE);
        i.setType("*/*");
        if (multi) i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        try {
            startActivityForResult(i, reqCode);
        } catch (Throwable t) {
            toast("No file picker available: " + t.getMessage());
        }
    }

    private void openFolderPicker(int reqCode) {
        Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
        i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        try {
            startActivityForResult(i, reqCode);
        } catch (Throwable t) {
            toast("No folder picker available: " + t.getMessage());
        }
    }

    private void launchSaveAs(String srcPath, String defaultName) {
        pendingSaveAsPath = srcPath;
        Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT);
        i.addCategory(Intent.CATEGORY_OPENABLE);
        i.setType("application/octet-stream");
        i.putExtra(Intent.EXTRA_TITLE, defaultName.endsWith(".aura") ? defaultName : defaultName + ".aura");
        try {
            startActivityForResult(i, REQ_SAVE_AS);
        } catch (Throwable t) {
            toast("Save dialog error: " + t.getMessage());
        }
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
                activeTab = 0;
                updateTabBar();
                startBatchConvert(uris);
            }
        }
    }

    @SuppressWarnings("deprecation")
    private Uri getStreamUriCompat(Intent intent) {
        if (Build.VERSION.SDK_INT >= 33) {
            return intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri.class);
        }
        return intent.getParcelableExtra(Intent.EXTRA_STREAM);
    }

    @SuppressWarnings("deprecation")
    private ArrayList<Uri> getStreamUriListCompat(Intent intent) {
        if (Build.VERSION.SDK_INT >= 33) {
            return intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri.class);
        }
        return intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
    }

    /** Probe magic bytes first so extensionless content:// URIs open directly in the Player. */
    private void routeIncomingUri(Uri uri) {
        String name = library.getDisplayName(uri);
        new Thread(() -> {
            boolean isAura = name.toLowerCase().endsWith(".aura") || library.isAuraUri(uri);
            runOnUiThread(() -> {
                if (isAura) {
                    importAndPlayUri(uri);
                } else {
                    List<Uri> list = new ArrayList<>();
                    list.add(uri);
                    activeTab = 0;
                    updateTabBar();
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
            } else if (data.getData() != null) {
                uris.add(data.getData());
            }
            if (!uris.isEmpty()) startBatchConvert(uris);
        } else if (reqCode == REQ_SCAN_CONVERT_DIR && data.getData() != null) {
            final Uri tree = data.getData();
            toast("Scanning folder for lossless audio...");
            new Thread(() -> {
                List<Uri> found = library.scanFolder(tree, LOSSLESS_EXTS, 200);
                runOnUiThread(() -> {
                    if (found.isEmpty()) {
                        toast("No WAV/FLAC/AIFF/AU/DSF/DFF files found in that folder.");
                    } else {
                        toast("Found " + found.size() + " lossless file(s). Converting...");
                        startBatchConvert(found);
                    }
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
                        } else {
                            dst.delete();
                        }
                    } catch (Throwable ignored) {}
                }
                final int count = added;
                final String playFirst = firstPath;
                runOnUiThread(() -> {
                    renderTab();
                    if (count == 0) {
                        toast("No valid .aura files found in that folder.");
                    } else {
                        toast("Imported " + count + " .aura track(s).");
                        if (nowInfo == null && !playFirst.isEmpty()) playLocalFile(playFirst);
                    }
                });
            }, "aura-scan-aura").start();
        } else if (reqCode == REQ_SAVE_AS && data.getData() != null && !pendingSaveAsPath.isEmpty()) {
            final String src = pendingSaveAsPath;
            pendingSaveAsPath = "";
            final Uri dst = data.getData();
            new Thread(() -> {
                try {
                    library.copyFileToUri(new File(src), dst);
                    runOnUiThread(() -> toast("Saved .aura copy cleanly!"));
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
    }

    private void startBatchConvert(List<Uri> uris) {
        if (converting) {
            toast("Conversion already running.");
            return;
        }
        final String overrideTitle = (uris.size() == 1 && titleInput != null) ? titleInput.getText().toString().trim() : "";
        final String overrideArtist = (artistInput != null) ? artistInput.getText().toString().trim() : "";
        final int lvl = presetCode;
        final int pk = parityK;
        final int pp = parityP;
        final boolean doAutoSave = autoSaveDownloads;
        converting = true;
        convertStatus = "Queued " + uris.size() + " file(s)...";
        renderTab();

        new Thread(() -> {
            int okCount = 0;
            for (int i = 0; i < uris.size(); i++) {
                Uri uri = uris.get(i);
                String displayName = library.getDisplayName(uri);
                String mime = library.getMimeType(uri);
                final int idx = i + 1;
                final int total = uris.size();
                runOnUiThread(() -> {
                    convertStatus = "[" + idx + "/" + total + "] Converting " + displayName + "...";
                    if (convertStatusView != null) convertStatusView.setText(convertStatus);
                });

                File staged = new File(library.getStagingDir(), "in_" + UUID.randomUUID().toString());
                File outAura = library.uniqueAuraFile(displayName);
                JSONObject res;
                long copiedBytes = 0;
                try {
                    library.copyUriToFile(uri, staged);
                    copiedBytes = staged.length();
                    String raw = AuraNative.convertFile(
                            staged.getAbsolutePath(),
                            outAura.getAbsolutePath(),
                            lvl, pk, pp,
                            overrideTitle, overrideArtist);
                    res = new JSONObject(raw);
                    res.put("fileName", displayName);
                    res.put("outputPath", outAura.getAbsolutePath());
                    res.put("diag", AuraLibrary.fmtBytes(copiedBytes) + " · " + mime);
                    if (res.optBoolean("ok", false)) {
                        okCount++;
                        if (!overrideTitle.isEmpty()) res.put("title", overrideTitle);
                        if (!overrideArtist.isEmpty()) res.put("artist", overrideArtist);
                        addTrackToLibrary(outAura, displayName, res);
                        if (doAutoSave) {
                            try {
                                String saved = library.exportToDownloads(outAura, outAura.getName());
                                res.put("savedTo", saved);
                            } catch (Throwable se) {
                                res.put("savedTo", "App library (Downloads export failed: " + se.getMessage() + ")");
                            }
                        }
                    } else {
                        if (outAura.exists()) outAura.delete();
                    }
                } catch (Throwable t) {
                    if (outAura.exists()) outAura.delete();
                    res = new JSONObject();
                    try {
                        res.put("ok", false);
                        res.put("fileName", displayName);
                        res.put("diag", AuraLibrary.fmtBytes(copiedBytes) + " · " + mime);
                        res.put("error", t.getClass().getSimpleName() + ": "
                                + (t.getMessage() != null ? t.getMessage() : "unknown error"));
                    } catch (Exception ignored) {}
                } finally {
                    if (staged.exists()) staged.delete();
                }

                final JSONObject finalRes = res;
                runOnUiThread(() -> {
                    convertResults.add(0, finalRes);
                    renderTab();
                });
            }
            final int doneOk = okCount;
            runOnUiThread(() -> {
                converting = false;
                convertStatus = "Done: " + doneOk + " converted, " + (uris.size() - doneOk) + " rejected/failed.";
                renderTab();
            });
        }, "aura-convert").start();
    }

    private void importAndPlayUri(Uri uri) {
        String name = library.getDisplayName(uri);
        toast("Loading " + name + "...");
        new Thread(() -> {
            try {
                File dst = library.uniqueAuraFile(name);
                library.copyUriToFile(uri, dst);
                String raw = AuraNative.inspectFile(dst.getAbsolutePath());
                JSONObject info = new JSONObject(raw);
                if (!info.optBoolean("ok", false)) {
                    dst.delete();
                    runOnUiThread(() -> toast("Invalid .aura file: " + info.optString("error", "bad file")));
                    return;
                }
                addTrackToLibrary(dst, name, info);
                runOnUiThread(() -> playLocalFile(dst.getAbsolutePath()));
            } catch (Throwable e) {
                runOnUiThread(() -> toast("Error opening file: " + e.getMessage()));
            }
        }, "aura-import-play").start();
    }

    private void playLocalFile(String path) {
        requestNotifPermissionIfNeeded();
        activeTab = 1;
        updateTabBar();
        try {
            startService(new Intent(this, MediaPlaybackService.class));
        } catch (Exception ignored) {}
        if (bound && service != null) {
            service.openAndPlay(path);
        } else {
            // Cold-start from "Open with": queue path and auto-play the instant onServiceConnected fires!
            pendingPlayPath = path;
            toast("Starting AURA audio engine...");
        }
    }

    // =========================================================================
    // AUTO-UPDATER (GitHub Releases + SHA-256 verification)
    // =========================================================================

    private void refreshUpdateButton() {
        if (updateBtn == null) return;
        if (availableUpdate != null && availableUpdate.isNewer) {
            updateBtn.setText("UPDATE v" + availableUpdate.version);
            updateBtn.setTextColor(BrutalViews.BLACK);
            styleBox(updateBtn, BrutalViews.LIME, dp(2), dp(2));
        } else if (checkingUpdate) {
            updateBtn.setText("CHECKING...");
            updateBtn.setTextColor(fg());
            styleBox(updateBtn, cardBg(), dp(2), dp(2));
        } else {
            updateBtn.setText("UPDATE");
            updateBtn.setTextColor(fg());
            styleBox(updateBtn, cardBg(), dp(2), dp(2));
        }
    }

    private void setUpdateBanner(String msg, int bg) {
        updateBannerText = msg;
        if (updateBannerView == null) return;
        if (msg == null || msg.isEmpty()) {
            updateBannerView.setVisibility(View.GONE);
        } else {
            updateBannerView.setText(msg);
            updateBannerView.setTextColor(BrutalViews.BLACK);
            styleBox(updateBannerView, bg, dp(2), dp(2));
            updateBannerView.setVisibility(View.VISIBLE);
        }
    }

    private void checkUpdates(boolean userInitiated) {
        if (checkingUpdate || downloadingUpdate) return;
        checkingUpdate = true;
        refreshUpdateButton();
        prefs.edit().putLong("last_update_check", System.currentTimeMillis()).apply();
        AuraUpdater.checkForUpdate(this, (info, err) -> runOnUiThread(() -> {
            checkingUpdate = false;
            if (err != null) {
                refreshUpdateButton();
                if (userInitiated) toast("Update check failed: " + err);
                return;
            }
            availableUpdate = info;
            refreshUpdateButton();
            if (info.isNewer) {
                setUpdateBanner("NEW UPDATE v" + info.version + " AVAILABLE — TAP UPDATE", BrutalViews.LIME);
                updateBannerView.setOnClickListener(v -> showUpdateDialog(info));
                if (userInitiated) showUpdateDialog(info);
            } else if (userInitiated) {
                toast("You're on the latest version (v" + AuraUpdater.getCurrentVersion(this) + ").");
            }
        }));
    }

    private void showUpdateDialog(AuraUpdater.UpdateInfo info) {
        String msg = "Installed: v" + AuraUpdater.getCurrentVersion(this)
                + "\nLatest: v" + info.version + " (" + AuraLibrary.fmtBytes(info.sizeBytes) + ")"
                + (info.notes == null || info.notes.isEmpty() ? "" : "\n\n" + info.notes)
                + "\n\nVerified via SHA-256 before launching Android's installer.";
        new AlertDialog.Builder(this)
                .setTitle("AURA Update Available")
                .setMessage(msg)
                .setPositiveButton("Download & Install", (d, w) -> startUpdateDownload(info))
                .setNeutralButton("Open Release", (d, w) -> {
                    try {
                        startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(info.releaseUrl)));
                    } catch (Exception ignored) {}
                })
                .setNegativeButton("Later", null)
                .show();
    }

    private void startUpdateDownload(AuraUpdater.UpdateInfo info) {
        if (downloadingUpdate) return;
        downloadingUpdate = true;
        setUpdateBanner("Preparing update v" + info.version + "...", BrutalViews.YELLOW);
        AuraUpdater.downloadAndVerify(this, info, new AuraUpdater.DownloadCallback() {
            @Override
            public void onProgress(long downloaded, long total, String stage) {
                runOnUiThread(() -> {
                    String pct = total > 0 ? (" " + Math.min(100, (int) (downloaded * 100 / total)) + "%") : "";
                    setUpdateBanner(stage + pct + " (" + AuraLibrary.fmtBytes(downloaded) + ")", BrutalViews.YELLOW);
                });
            }

            @Override
            public void onReady(File apkFile, String sha256Hex) {
                runOnUiThread(() -> {
                    downloadingUpdate = false;
                    setUpdateBanner("SHA-256 OK — Opening installer...", BrutalViews.LIME);
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                            && !getPackageManager().canRequestPackageInstalls()) {
                        pendingInstallApk = apkFile;
                        toast("Enable 'Allow from this source' for AURA to finish updating.");
                    }
                    try {
                        AuraUpdater.launchInstaller(MainActivity.this, apkFile);
                    } catch (Throwable t) {
                        setUpdateBanner("Installer error: " + t.getMessage(), BrutalViews.CORAL);
                    }
                });
            }

            @Override
            public void onError(String message) {
                runOnUiThread(() -> {
                    downloadingUpdate = false;
                    setUpdateBanner(message, BrutalViews.CORAL);
                    toast(message);
                });
            }
        });
    }

    private void runVerifyUri(Uri uri, boolean doRepair) {
        String name = library.getDisplayName(uri);
        verifyBusyMsg = (doRepair ? "Repairing " : "Verifying ") + name + "...";
        renderTab();
        new Thread(() -> {
            File staged = new File(library.getStagingDir(), "vf_" + UUID.randomUUID().toString());
            try {
                library.copyUriToFile(uri, staged);
                if (doRepair) {
                    File healed = library.uniqueAuraFile(AuraLibrary.sanitizeBaseName(name) + "_healed");
                    String raw = AuraNative.repairFile(staged.getAbsolutePath(), healed.getAbsolutePath());
                    JSONObject obj = new JSONObject(raw);
                    if (obj.optBoolean("ok", false)) {
                        repairedFilePath = healed.getAbsolutePath();
                        String inspRaw = AuraNative.inspectFile(repairedFilePath);
                        JSONObject insp = new JSONObject(inspRaw);
                        if (insp.optBoolean("ok", false)) {
                            AuraLibrary.TrackEntry te = new AuraLibrary.TrackEntry();
                            te.id = UUID.randomUUID().toString();
                            te.title = AuraLibrary.sanitizeBaseName(name) + " (Healed)";
                            te.artist = insp.optString("artist", "");
                            te.filePath = repairedFilePath;
                            te.sourceFormat = insp.optString("format", "AURA");
                            te.sampleRate = insp.optInt("sampleRate", 0);
                            te.bitsPerSample = insp.optInt("bitsPerSample", 0);
                            te.channels = insp.optInt("channels", 2);
                            te.duration = insp.optDouble("duration", 0.0);
                            te.fileSize = healed.length();
                            te.isDsd = insp.optBoolean("isDsd", false);
                            te.fecStripes = insp.optInt("fecStripes", 0);
                            te.blake3 = insp.optString("blake3", "");
                            te.addedAt = System.currentTimeMillis();
                            library.upsert(te);
                        }
                    } else if (healed.exists()) {
                        healed.delete();
                    }
                    repairResult = obj;
                } else {
                    String raw = AuraNative.verifyFile(staged.getAbsolutePath());
                    verifyResult = new JSONObject(raw);
                    verifyFilePath = staged.getAbsolutePath();
                }
            } catch (Exception e) {
                try {
                    JSONObject err = new JSONObject().put("ok", false).put("error", e.getMessage());
                    if (doRepair) repairResult = err; else verifyResult = err;
                } catch (Exception ignored) {}
            } finally {
                if (staged.exists()) staged.delete();
            }
            runOnUiThread(() -> {
                verifyBusyMsg = "";
                renderTab();
            });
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

    private void seekDelta(int secs) {
        if (bound && service != null && nowOutSr > 0) {
            service.seekFrame(nowPos + (long) secs * nowOutSr);
        }
    }

    private void requestNotifPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= 33) {
            if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, REQ_NOTIF);
            }
        }
    }

    // =========================================================================
    // GYROSCOPE HEAD TRACKING
    // =========================================================================

    private void toggleGyro() {
        if (rotSensor == null) {
            toast("No gyroscope / rotation sensor detected on this device.");
            return;
        }
        gyroEnabled = !gyroEnabled;
        if (gyroEnabled) {
            gyroNeedZero = true;
            sensorManager.registerListener(this, rotSensor, SensorManager.SENSOR_DELAY_GAME);
        } else {
            sensorManager.unregisterListener(this);
        }
        renderTab();
    }

    @Override
    public void onSensorChanged(SensorEvent event) {
        if (!gyroEnabled) return;
        float[] rot = new float[9];
        float[] ori = new float[3];
        SensorManager.getRotationMatrixFromVector(rot, event.values);
        SensorManager.getOrientation(rot, ori);
        float yaw = (float) Math.toDegrees(ori[0]);
        float pitch = (float) Math.toDegrees(ori[1]);
        if (gyroNeedZero) {
            zeroYaw = yaw;
            zeroPitch = pitch;
            gyroNeedZero = false;
        }
        float dy = wrap180(yaw - zeroYaw);
        float dp = Math.max(-75f, Math.min(75f, pitch - zeroPitch));
        curYaw = dy;
        curPitch = dp;
        long now = System.currentTimeMillis();
        if (now - lastGyroPush > 33) {
            lastGyroPush = now;
            if (radarView != null) radarView.setAngles(dy, dp);
            if (bound && service != null) service.setHead(dy, dp, 0f);
        }
    }

    @Override public void onAccuracyChanged(Sensor sensor, int accuracy) {}

    private static float wrap180(float deg) {
        while (deg > 180f) deg -= 360f;
        while (deg < -180f) deg += 360f;
        return deg;
    }

    // =========================================================================
    // SERVICE LISTENER CALLBACKS
    // =========================================================================

    @Override
    public void onTrackChanged(JSONObject info, String filePath, String outputMode) {
        this.nowInfo = info;
        this.nowPath = filePath;
        this.nowOutputMode = outputMode;
        if (activeTab == 1) renderTab();
    }

    @Override
    public void onPlaybackState(boolean playing, long posFrame, long totalFrames, int outSr) {
        this.nowPlaying = playing;
        this.nowPos = posFrame;
        this.nowTotal = totalFrames;
        this.nowOutSr = outSr;
        if (playPauseBtn != null) playPauseBtn.setText(playing ? "PAUSE" : "PLAY");
        if (waveformView != null && totalFrames > 0) {
            waveformView.setProgress((float) posFrame / totalFrames);
        }
        if (timeLabel != null) timeLabel.setText(fmtTimeRange(posFrame, totalFrames, outSr));
        updateLyricBanner();
    }

    @Override
    public void onError(String message) {
        toast(message);
    }

    private void updateLyricBanner() {
        if (lyricBanner == null || nowInfo == null) return;
        JSONArray lyr = nowInfo.optJSONArray("lyrics");
        if (lyr == null || lyr.length() == 0) return;
        String active = "";
        for (int i = 0; i < lyr.length(); i++) {
            JSONObject l = lyr.optJSONObject(i);
            if (l != null && l.optLong("frame", 0) <= nowPos) {
                active = l.optString("text", "");
            }
        }
        lyricBanner.setText(active.isEmpty() ? "♪ ..." : "♪ " + active);
    }

    // =========================================================================
    // BRUTALIST COMPONENT HELPERS
    // =========================================================================

    private int dp(float v) { return BrutalViews.dp(this, v); }

    private void styleBox(View v, int bg, float stroke, float shadow) {
        v.setBackground(new BrutalViews.BrutalBox(bg, borderCol(), shadowCol(), stroke, shadow, dp(4)));
    }

    private LinearLayout makeCard(int bg, boolean useThemeCard) {
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.VERTICAL);
        l.setPadding(dp(14), dp(14), dp(14), dp(16));
        styleBox(l, useThemeCard ? cardBg() : bg, dp(2.5f), dp(4));
        return l;
    }

    private LinearLayout.LayoutParams cardLp() {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        lp.bottomMargin = dp(12);
        return lp;
    }

    private LinearLayout.LayoutParams topLp(float dpTop) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        lp.topMargin = dp(dpTop);
        return lp;
    }

    private LinearLayout.LayoutParams chipLp() {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        lp.rightMargin = dp(6);
        lp.bottomMargin = dp(4);
        return lp;
    }

    private LinearLayout rowWrap(int gap) {
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.HORIZONTAL);
        return l;
    }

    private TextView sectionTitle(String s) {
        TextView tv = new TextView(this);
        tv.setText(s);
        tv.setTextColor(fg());
        tv.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f);
        return tv;
    }

    private TextView bodyText(String s, int color, float sp) {
        TextView tv = new TextView(this);
        tv.setText(s);
        tv.setTextColor(color);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        tv.setLineSpacing(dp(2), 1.0f);
        return tv;
    }

    private TextView pill(String text, int bg, int fgColor, float sp, boolean bold) {
        TextView tv = new TextView(this);
        tv.setText(text);
        tv.setTextColor(fgColor);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        tv.setTypeface(Typeface.MONOSPACE, bold ? Typeface.BOLD : Typeface.NORMAL);
        tv.setPadding(dp(8), dp(4), dp(8), dp(4));
        styleBox(tv, bg, dp(2), dp(2));
        return tv;
    }

    private TextView chipButton(String text, boolean selected, int activeColor) {
        TextView tv = new TextView(this);
        tv.setText(text);
        tv.setGravity(Gravity.CENTER);
        tv.setTextColor(selected ? BrutalViews.BLACK : fg());
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11);
        tv.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
        tv.setPadding(dp(8), dp(10), dp(8), dp(10));
        styleBox(tv, selected ? activeColor : cardBg(), dp(2), selected ? dp(3) : dp(1));
        return tv;
    }

    private Button makeButton(String label, int bg, int fgColor, float sp) {
        Button b = new Button(this);
        b.setText(label);
        b.setAllCaps(true);
        b.setTextColor(fgColor);
        b.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        b.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
        b.setPadding(dp(10), dp(10), dp(10), dp(12));
        b.setMinHeight(dp(44));
        b.setStateListAnimator(null);
        styleBox(b, bg, dp(2.5f), dp(3.5f));
        return b;
    }

    private EditText makeInput(String hint) {
        EditText et = new EditText(this);
        et.setHint(hint);
        et.setHintTextColor(mutedFg());
        et.setTextColor(fg());
        et.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
        et.setInputType(InputType.TYPE_CLASS_TEXT);
        et.setPadding(dp(10), dp(10), dp(10), dp(12));
        styleBox(et, darkMode ? 0xFF101014 : BrutalViews.PAPER, dp(2), dp(2));
        return et;
    }

    private void copyText(String label, String text) {
        ClipboardManager cm = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        if (cm != null) {
            cm.setPrimaryClip(ClipData.newPlainText(label, text));
            toast("Copied " + label);
        }
    }

    private void toast(String msg) {
        Toast.makeText(this, msg, Toast.LENGTH_SHORT).show();
    }

    private static String shortHash(String h) {
        if (h.length() <= 20) return h;
        return h.substring(0, 12) + "…" + h.substring(h.length() - 8);
    }

    private static String fmtTimeRange(long pos, long tot, int sr) {
        if (sr <= 0) return "0:00 / 0:00";
        return AuraLibrary.fmtTime((double) pos / sr) + " / " + AuraLibrary.fmtTime((double) tot / sr);
    }

    private static float[] extractChapterFracs(JSONObject info) {
        JSONArray chaps = info.optJSONArray("chapters");
        long tot = info.optLong("totalFrames", 0);
        if (chaps == null || chaps.length() == 0 || tot <= 0) return new float[0];
        float[] out = new float[chaps.length()];
        for (int i = 0; i < chaps.length(); i++) {
            JSONObject c = chaps.optJSONObject(i);
            if (c != null) out[i] = (float) c.optLong("frame", 0) / tot;
        }
        return out;
    }
}
