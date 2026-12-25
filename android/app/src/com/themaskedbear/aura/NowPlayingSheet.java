package com.themaskedbear.aura;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Shader;
import android.graphics.drawable.BitmapDrawable;
import android.media.AudioManager;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.animation.DecelerateInterpolator;
import android.view.animation.OvershootInterpolator;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.List;

/**
 * Full-screen Material 3 Expressive Now Playing sheet:
 * - Full-bleed vertical album art (responsive on rotation/split-screen) melting into art-tinted deepBg
 * - High-contrast explicit-stop linear scrim (keeps text readable even on white album covers)
 * - Overlaid top bar (chevron-down | Now Playing | Queue | overflow) with working swipe-down
 * - Left-aligned title, artist, and live 1-line synced lyric preview
 * - Animated wavy progress scrubber with vertical pill thumb & end dot
 * - Wide single-line timestamps (H:MM:SS safe) flanking centered tappable quality pill
 * - 3-pill horizontal transport group (tonal Prev | morphing pastel Play/Pause | tonal Next)
 * - Live AudioManager.STREAM_MUSIC ExpressiveSliderView volume row
 * - 5-chip bottom bar: Shuffle | Lyrics | connected (Spatial | Meter) | Repeat | Output/Device
 * - Full-screen blurred Lyrics & Spatial radar modes
 */
public final class NowPlayingSheet extends FrameLayout {
    public interface Callbacks {
        void onDismiss();
        void onTogglePlay();
        void onPrev();
        void onNext();
        void onSeekFrame(long frame);
        void onToggleShuffle();
        void onCycleRepeat();
        void onOpenQueue();
        void onOpenSignalPath();
        void onToggleSpatialFx();
        void onToggleGyro();
        void onRecenterHead();
        void onHeadChange(float yaw, float pitch);
    }

    private static final int MODE_PLAYER = 0;
    private static final int MODE_LYRICS = 1;
    private static final int MODE_SPATIAL = 2;

    /** Explicit multi-stop scrim so bright album covers never wash out white header/title text. */
    private static final class ScrimView extends View {
        private final Paint paint = new Paint();
        private int deepColor = 0xFF10130F;

        ScrimView(Context ctx) { super(ctx); }

        void setDeepColor(int color) {
            this.deepColor = color;
            updateShader(getHeight());
            invalidate();
        }

        private void updateShader(int h) {
            if (h <= 0) return;
            paint.setShader(new LinearGradient(
                    0f, 0f, 0f, h,
                    new int[]{
                            0x80000000,
                            0x14000000,
                            0x38000000,
                            AuraTheme.withAlpha(deepColor, 224),
                            deepColor,
                            deepColor
                    },
                    new float[]{0f, 0.17f, 0.39f, 0.56f, 0.70f, 1f},
                    Shader.TileMode.CLAMP));
        }

        @Override protected void onSizeChanged(int w, int h, int oldw, int oldh) {
            super.onSizeChanged(w, h, oldw, oldh);
            updateShader(h);
        }

        @Override protected void onDraw(Canvas c) {
            c.drawRect(0, 0, getWidth(), getHeight(), paint);
        }
    }

    private final Callbacks cb;
    private final AudioManager audioManager;

    private final FrameLayout heroLayer;
    private final AuraWidgets.ArtworkView fullArtView;
    private final ScrimView scrimView;
    private final FrameLayout blurredLayer;
    private final ImageView blurredBackdrop;

    private final LinearLayout topBarWrap;
    private final TextView topTitleTv;
    private final LinearLayout playerControlsWrap;
    private final ScrollView lyricsScroll;
    private final LinearLayout lyricsBox;
    private final LinearLayout spatialOverlay;
    private final AuraWidgets.SpatialPadView spatialPad;
    private final TextView spatialFxPill;
    private final TextView gyroBtn;
    private final TextView recenterBtn;

    private final TextView titleTv;
    private final TextView artistTv;
    private final LinearLayout lyricPreviewRow;
    private final TextView lyricPreviewTv;
    private final AuraWidgets.SleekMeterView meterView;
    private final AuraWidgets.WavyProgressView wavyScrubber;
    private final TextView elapsedTv;
    private final TextView totalTv;
    private final LinearLayout qualityPill;
    private final ImageView qualityIcon;
    private final TextView qualityTv;

    private final FrameLayout prevPill;
    private final ImageView prevIcon;
    private final FrameLayout playPill;
    private final ImageView playIcon;
    private final FrameLayout nextPill;
    private final ImageView nextIcon;

    private final ImageView volLowIcon;
    private final ImageView volHighIcon;
    private final AuraWidgets.ExpressiveSliderView volSlider;

    private final FrameLayout chipShuffle;
    private final ImageView chipShuffleIv;
    private final FrameLayout chipLyrics;
    private final ImageView chipLyricsIv;
    private final FrameLayout chipSpatial;
    private final ImageView chipSpatialIv;
    private final FrameLayout chipMeter;
    private final ImageView chipMeterIv;
    private final FrameLayout chipRepeat;
    private final ImageView chipRepeatIv;
    private final FrameLayout chipDevice;
    private final ImageView chipDeviceIv;

    private AuraTheme.TonalScheme scheme = AuraTheme.deriveTonal(null, "aura");
    private int viewMode = MODE_PLAYER;
    private boolean showMeter = false;
    private boolean isOpen = false;
    private boolean isPlaying = false;
    private boolean shuffleOn = false;
    private int repeatMode = MediaPlaybackService.REPEAT_OFF;
    private boolean spatialMaster = false;
    private boolean spatialFx = false;
    private boolean gyroOn = false;
    private long totalFrames = 0;
    private int srcSr = 48000;
    private int lastUnderruns = -1;
    private String baseQualityLabel = "LOSSLESS";
    private String lastBlurKey = "";
    private long lastElapsedSec = -1;
    private long lastTotalSec = -1;
    private final List<TextView> lyricLineViews = new ArrayList<>();
    private final List<Long> lyricLineFrames = new ArrayList<>();
    private final List<String> lyricLineTexts = new ArrayList<>();
    private int activeLyricIdx = -1;
    private float dragStartY = 0f;
    private boolean draggingSheet = false;

    public NowPlayingSheet(Context ctx, Callbacks cb) {
        super(ctx);
        this.cb = cb;
        this.audioManager = (AudioManager) ctx.getSystemService(Context.AUDIO_SERVICE);
        setVisibility(View.GONE);
        setClickable(true);
        setBackgroundColor(scheme.deepBg);

        int sh = ctx.getResources().getDisplayMetrics().heightPixels;
        int artH = Math.round(sh * 0.60f);

        // Layer 1: Full-bleed vertical album art + multi-stop high-contrast scrim
        heroLayer = new FrameLayout(ctx);
        fullArtView = new AuraWidgets.ArtworkView(ctx, 0f, 384, false);
        heroLayer.addView(fullArtView, new LayoutParams(LayoutParams.MATCH_PARENT, artH, Gravity.TOP));
        scrimView = new ScrimView(ctx);
        heroLayer.addView(scrimView, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));
        addView(heroLayer, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));

        // Layer 2: Heavily blurred full-screen backdrop for Lyrics / Spatial view
        blurredLayer = new FrameLayout(ctx);
        blurredLayer.setVisibility(View.GONE);
        blurredBackdrop = new ImageView(ctx);
        blurredBackdrop.setScaleType(ImageView.ScaleType.CENTER_CROP);
        blurredLayer.addView(blurredBackdrop, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));
        addView(blurredLayer, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));

        // Layer 3: Full-screen Lyrics ScrollView
        lyricsScroll = new ScrollView(ctx);
        lyricsScroll.setVerticalScrollBarEnabled(false);
        lyricsScroll.setVisibility(View.GONE);
        lyricsScroll.setClipToPadding(false);
        lyricsBox = new LinearLayout(ctx);
        lyricsBox.setOrientation(LinearLayout.VERTICAL);
        lyricsScroll.addView(lyricsBox);
        addView(lyricsScroll, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));

        // Layer 4: Spatial 3D radar overlay
        spatialOverlay = new LinearLayout(ctx);
        spatialOverlay.setOrientation(LinearLayout.VERTICAL);
        spatialOverlay.setGravity(Gravity.CENTER);
        spatialOverlay.setVisibility(View.GONE);
        spatialOverlay.setPadding(dp(24), dp(80), dp(24), dp(120));

        int padSz = Math.min(ctx.getResources().getDisplayMetrics().widthPixels - dp(72), dp(268));
        spatialPad = new AuraWidgets.SpatialPadView(ctx);
        spatialPad.setOnHeadChangeListener(cb::onHeadChange);
        spatialOverlay.addView(spatialPad, new LinearLayout.LayoutParams(padSz, padSz));

        TextView spHint = new TextView(ctx);
        spHint.setText("Drag to orbit listener focus · Double-tap to center");
        AuraTheme.styleBody(spHint, 12.5f, 0xC8FFFFFF);
        spHint.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams shlp = new LinearLayout.LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT);
        shlp.topMargin = dp(16);
        spatialOverlay.addView(spHint, shlp);

        LinearLayout spBtns = new LinearLayout(ctx);
        spBtns.setOrientation(LinearLayout.HORIZONTAL);
        spBtns.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams sblp = new LinearLayout.LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT);
        sblp.topMargin = dp(14);

        spatialFxPill = makeGhostPill(ctx, "Spatial FX Off");
        spatialFxPill.setOnClickListener(v -> cb.onToggleSpatialFx());
        spBtns.addView(spatialFxPill);

        gyroBtn = makeGhostPill(ctx, "Gyro Off");
        LinearLayout.LayoutParams glp = new LinearLayout.LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT);
        glp.leftMargin = dp(8);
        gyroBtn.setOnClickListener(v -> cb.onToggleGyro());
        spBtns.addView(gyroBtn, glp);

        recenterBtn = makeGhostPill(ctx, "Re-center");
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT);
        rlp.leftMargin = dp(8);
        recenterBtn.setOnClickListener(v -> cb.onRecenterHead());
        spBtns.addView(recenterBtn, rlp);

        spatialOverlay.addView(spBtns, sblp);
        addView(spatialOverlay, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));

        // Layer 5: Foreground controls pinned bottom
        playerControlsWrap = new LinearLayout(ctx);
        playerControlsWrap.setOrientation(LinearLayout.VERTICAL);
        playerControlsWrap.setGravity(Gravity.BOTTOM);
        playerControlsWrap.setPadding(dp(22), dp(8), dp(22), dp(18));

        titleTv = new TextView(ctx);
        AuraTheme.styleDisplay(titleTv, 25.5f, Color.WHITE);
        titleTv.setMaxLines(1);
        titleTv.setEllipsize(TextUtils.TruncateAt.END);
        playerControlsWrap.addView(titleTv);

        artistTv = new TextView(ctx);
        AuraTheme.styleBody(artistTv, 15.2f, 0xCCFFFFFF);
        artistTv.setMaxLines(1);
        artistTv.setEllipsize(TextUtils.TruncateAt.END);
        LinearLayout.LayoutParams arlp = new LinearLayout.LayoutParams(
                LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT);
        arlp.topMargin = dp(3);
        playerControlsWrap.addView(artistTv, arlp);

        // Live 1-line synced lyric preview
        lyricPreviewRow = new LinearLayout(ctx);
        lyricPreviewRow.setOrientation(LinearLayout.HORIZONTAL);
        lyricPreviewRow.setGravity(Gravity.CENTER_VERTICAL);
        lyricPreviewRow.setVisibility(View.GONE);
        lyricPreviewRow.setPadding(0, dp(8), 0, dp(2));
        AuraWidgets.attachScalePress(lyricPreviewRow, 0.98f);
        lyricPreviewRow.setOnClickListener(v -> setViewMode(MODE_LYRICS));

        lyricPreviewTv = new TextView(ctx);
        AuraTheme.styleHeading(lyricPreviewTv, 13.5f, 0xD8FFFFFF);
        lyricPreviewTv.setMaxLines(1);
        lyricPreviewTv.setEllipsize(TextUtils.TruncateAt.END);
        lyricPreviewRow.addView(lyricPreviewTv, new LinearLayout.LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f));
        ImageView pvChev = AuraIcons.view(ctx, AuraIcons.Kind.CHEVRON_RIGHT, 0xAAFFFFFF, 16);
        LinearLayout.LayoutParams pclp = new LinearLayout.LayoutParams(dp(16), dp(16));
        pclp.leftMargin = dp(6);
        lyricPreviewRow.addView(pvChev, pclp);
        playerControlsWrap.addView(lyricPreviewRow, new LinearLayout.LayoutParams(
                LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT));

        // Optional live L/R studio meter strip
        meterView = new AuraWidgets.SleekMeterView(ctx);
        meterView.setVisibility(View.GONE);
        LinearLayout.LayoutParams ml = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(10));
        ml.topMargin = dp(12);
        playerControlsWrap.addView(meterView, ml);

        // Animated wavy progress scrubber
        wavyScrubber = new AuraWidgets.WavyProgressView(ctx, true);
        wavyScrubber.setOnSeekListener(new AuraWidgets.WavyProgressView.OnSeekListener() {
            @Override public void onScrubPreview(float frac) {
                elapsedTv.setText(AuraLibrary.fmtTime(srcSr > 0 ? (double) Math.round(frac * totalFrames) / srcSr : 0.0));
            }
            @Override public void onSeekCommit(float frac) {
                cb.onSeekFrame(Math.round(frac * totalFrames));
            }
        });
        LinearLayout.LayoutParams wslp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(34));
        wslp.topMargin = dp(14);
        playerControlsWrap.addView(wavyScrubber, wslp);

        // Wide single-line timestamps (safe for H:MM:SS) flanking centered tappable quality pill
        LinearLayout infoRow = new LinearLayout(ctx);
        infoRow.setOrientation(LinearLayout.HORIZONTAL);
        infoRow.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams irlp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT);
        irlp.topMargin = dp(2);

        elapsedTv = new TextView(ctx);
        AuraTheme.styleTabular(elapsedTv, 11.2f, 0xD2FFFFFF, true);
        elapsedTv.setSingleLine(true);
        elapsedTv.setText("0:00");
        infoRow.addView(elapsedTv, new LinearLayout.LayoutParams(dp(58), LayoutParams.WRAP_CONTENT));

        LinearLayout centerPillWrap = new LinearLayout(ctx);
        centerPillWrap.setGravity(Gravity.CENTER);
        qualityPill = new LinearLayout(ctx);
        qualityPill.setOrientation(LinearLayout.HORIZONTAL);
        qualityPill.setGravity(Gravity.CENTER_VERTICAL);
        qualityPill.setPadding(dp(11), dp(5), dp(12), dp(5));
        AuraWidgets.attachScalePress(qualityPill, 0.94f);
        qualityPill.setOnClickListener(v -> cb.onOpenSignalPath());
        qualityIcon = AuraIcons.view(ctx, AuraIcons.Kind.WAVE, 0xE6FFFFFF, 13);
        qualityPill.addView(qualityIcon, new LinearLayout.LayoutParams(dp(14), dp(14)));
        qualityTv = new TextView(ctx);
        AuraTheme.styleTabular(qualityTv, 10.2f, 0xF0FFFFFF, true);
        qualityTv.setMaxLines(1);
        qualityTv.setEllipsize(TextUtils.TruncateAt.END);
        LinearLayout.LayoutParams qtlp = new LinearLayout.LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT);
        qtlp.leftMargin = dp(6);
        qualityPill.addView(qualityTv, qtlp);
        centerPillWrap.addView(qualityPill);
        infoRow.addView(centerPillWrap, new LinearLayout.LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f));

        totalTv = new TextView(ctx);
        AuraTheme.styleTabular(totalTv, 11.2f, 0xD2FFFFFF, true);
        totalTv.setSingleLine(true);
        totalTv.setGravity(Gravity.END);
        totalTv.setText("0:00");
        infoRow.addView(totalTv, new LinearLayout.LayoutParams(dp(58), LayoutParams.WRAP_CONTENT));
        playerControlsWrap.addView(infoRow, irlp);

        // 3-pill horizontal transport group
        LinearLayout tr = new LinearLayout(ctx);
        tr.setOrientation(LinearLayout.HORIZONTAL);
        tr.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams trlp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(68));
        trlp.topMargin = dp(16);

        prevPill = new FrameLayout(ctx);
        prevIcon = AuraIcons.view(ctx, AuraIcons.Kind.PREV, Color.WHITE, 26);
        prevPill.addView(prevIcon, new FrameLayout.LayoutParams(dp(28), dp(28), Gravity.CENTER));
        AuraWidgets.attachScalePress(prevPill, 0.93f);
        prevPill.setOnClickListener(v -> cb.onPrev());
        tr.addView(prevPill, new LinearLayout.LayoutParams(0, dp(68), 0.95f));

        playPill = new FrameLayout(ctx);
        playIcon = AuraIcons.view(ctx, AuraIcons.Kind.PLAY, 0xFF1A1014, 30);
        playPill.addView(playIcon, new FrameLayout.LayoutParams(dp(32), dp(32), Gravity.CENTER));
        AuraWidgets.attachScalePress(playPill, 0.94f);
        playPill.setOnClickListener(v -> cb.onTogglePlay());
        LinearLayout.LayoutParams pplp = new LinearLayout.LayoutParams(0, dp(68), 1.55f);
        pplp.leftMargin = dp(12);
        pplp.rightMargin = dp(12);
        tr.addView(playPill, pplp);

        nextPill = new FrameLayout(ctx);
        nextIcon = AuraIcons.view(ctx, AuraIcons.Kind.NEXT, Color.WHITE, 26);
        nextPill.addView(nextIcon, new FrameLayout.LayoutParams(dp(28), dp(28), Gravity.CENTER));
        AuraWidgets.attachScalePress(nextPill, 0.93f);
        nextPill.setOnClickListener(v -> cb.onNext());
        tr.addView(nextPill, new LinearLayout.LayoutParams(0, dp(68), 0.95f));
        playerControlsWrap.addView(tr, trlp);

        // Live media volume slider row (AudioManager.STREAM_MUSIC)
        LinearLayout volRow = new LinearLayout(ctx);
        volRow.setOrientation(LinearLayout.HORIZONTAL);
        volRow.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams vrlp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(32));
        vrlp.topMargin = dp(16);

        volLowIcon = AuraIcons.view(ctx, AuraIcons.Kind.VOLUME_LOW, 0xCCFFFFFF, 19);
        volRow.addView(volLowIcon, new LinearLayout.LayoutParams(dp(22), dp(22)));

        volSlider = new AuraWidgets.ExpressiveSliderView(ctx);
        volSlider.setOnValueChangeListener((frac, fromUser) -> {
            if (fromUser && audioManager != null) {
                int max = audioManager.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
                int target = Math.round(frac * max);
                try {
                    audioManager.setStreamVolume(AudioManager.STREAM_MUSIC, target, 0);
                } catch (SecurityException ignored) {}
            }
        });
        LinearLayout.LayoutParams vslp = new LinearLayout.LayoutParams(0, dp(30), 1f);
        vslp.leftMargin = dp(8);
        vslp.rightMargin = dp(8);
        volRow.addView(volSlider, vslp);

        volHighIcon = AuraIcons.view(ctx, AuraIcons.Kind.VOLUME_HIGH, 0xCCFFFFFF, 19);
        volRow.addView(volHighIcon, new LinearLayout.LayoutParams(dp(22), dp(22)));
        playerControlsWrap.addView(volRow, vrlp);

        // Bottom expressive action chips: Shuffle | Lyrics | [Spatial | Meter] | Repeat | Device
        LinearLayout chips = new LinearLayout(ctx);
        chips.setOrientation(LinearLayout.HORIZONTAL);
        chips.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams chlp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(46));
        chlp.topMargin = dp(16);

        chipShuffle = new FrameLayout(ctx);
        chipShuffleIv = AuraIcons.view(ctx, AuraIcons.Kind.SHUFFLE, Color.WHITE, 19);
        chipShuffle.addView(chipShuffleIv, new FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER));
        AuraWidgets.attachScalePress(chipShuffle, 0.90f);
        chipShuffle.setOnClickListener(v -> cb.onToggleShuffle());
        chips.addView(chipShuffle, new LinearLayout.LayoutParams(0, dp(46), 1f));
        chips.addView(new View(ctx), new LinearLayout.LayoutParams(dp(6), dp(1)));

        chipLyrics = new FrameLayout(ctx);
        chipLyricsIv = AuraIcons.view(ctx, AuraIcons.Kind.LYRICS, Color.WHITE, 19);
        chipLyrics.addView(chipLyricsIv, new FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER));
        AuraWidgets.attachScalePress(chipLyrics, 0.90f);
        chipLyrics.setOnClickListener(v -> setViewMode(viewMode == MODE_LYRICS ? MODE_PLAYER : MODE_LYRICS));
        chips.addView(chipLyrics, new LinearLayout.LayoutParams(0, dp(46), 1f));
        chips.addView(new View(ctx), new LinearLayout.LayoutParams(dp(8), dp(1)));

        // Connected pill pair (Spatial | Meter)
        LinearLayout midPair = new LinearLayout(ctx);
        midPair.setOrientation(LinearLayout.HORIZONTAL);
        chipSpatial = new FrameLayout(ctx);
        chipSpatialIv = AuraIcons.view(ctx, AuraIcons.Kind.SPATIAL, Color.WHITE, 19);
        chipSpatial.addView(chipSpatialIv, new FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER));
        AuraWidgets.attachScalePress(chipSpatial, 0.90f);
        chipSpatial.setOnClickListener(v -> setViewMode(viewMode == MODE_SPATIAL ? MODE_PLAYER : MODE_SPATIAL));
        midPair.addView(chipSpatial, new LinearLayout.LayoutParams(0, dp(46), 1f));
        midPair.addView(new View(ctx), new LinearLayout.LayoutParams(dp(2.5f), dp(1)));

        chipMeter = new FrameLayout(ctx);
        chipMeterIv = AuraIcons.view(ctx, AuraIcons.Kind.METER, Color.WHITE, 19);
        chipMeter.addView(chipMeterIv, new FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER));
        AuraWidgets.attachScalePress(chipMeter, 0.90f);
        chipMeter.setOnClickListener(v -> {
            showMeter = !showMeter;
            meterView.setVisibility(showMeter ? View.VISIBLE : View.GONE);
            refreshChipStyles();
        });
        midPair.addView(chipMeter, new LinearLayout.LayoutParams(0, dp(46), 1f));
        chips.addView(midPair, new LinearLayout.LayoutParams(0, dp(46), 1.9f));
        chips.addView(new View(ctx), new LinearLayout.LayoutParams(dp(8), dp(1)));

        chipRepeat = new FrameLayout(ctx);
        chipRepeatIv = AuraIcons.view(ctx, AuraIcons.Kind.REPEAT, Color.WHITE, 19);
        chipRepeat.addView(chipRepeatIv, new FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER));
        AuraWidgets.attachScalePress(chipRepeat, 0.90f);
        chipRepeat.setOnClickListener(v -> cb.onCycleRepeat());
        chips.addView(chipRepeat, new LinearLayout.LayoutParams(0, dp(46), 1f));
        chips.addView(new View(ctx), new LinearLayout.LayoutParams(dp(6), dp(1)));

        chipDevice = new FrameLayout(ctx);
        chipDeviceIv = AuraIcons.view(ctx, AuraIcons.Kind.DEVICE, Color.WHITE, 19);
        chipDevice.addView(chipDeviceIv, new FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER));
        AuraWidgets.attachScalePress(chipDevice, 0.90f);
        chipDevice.setOnClickListener(v -> cb.onOpenSignalPath());
        chips.addView(chipDevice, new LinearLayout.LayoutParams(0, dp(46), 1f));

        playerControlsWrap.addView(chips, chlp);
        addView(playerControlsWrap, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT, Gravity.BOTTOM));

        // Layer 6: Overlaid top bar
        topBarWrap = new LinearLayout(ctx);
        topBarWrap.setOrientation(LinearLayout.HORIZONTAL);
        topBarWrap.setGravity(Gravity.CENTER_VERTICAL);
        topBarWrap.setPadding(dp(12), dp(12), dp(12), dp(10));

        FrameLayout downWrap = new FrameLayout(ctx);
        ImageView downIv = AuraIcons.view(ctx, AuraIcons.Kind.CHEVRON_DOWN, 0xF5FFFFFF, 26);
        downWrap.addView(downIv, new FrameLayout.LayoutParams(dp(26), dp(26), Gravity.CENTER));
        AuraWidgets.attachScalePress(downWrap, 0.88f);
        downWrap.setOnClickListener(v -> {
            if (viewMode != MODE_PLAYER) setViewMode(MODE_PLAYER);
            else dismiss();
        });
        topBarWrap.addView(downWrap, new LinearLayout.LayoutParams(dp(42), dp(42)));

        topTitleTv = new TextView(ctx);
        topTitleTv.setText("Now Playing");
        AuraTheme.styleHeading(topTitleTv, 15.5f, 0xF5FFFFFF);
        topTitleTv.setGravity(Gravity.CENTER);
        topBarWrap.addView(topTitleTv, new LinearLayout.LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f));

        FrameLayout queueWrap = new FrameLayout(ctx);
        ImageView queueIv = AuraIcons.view(ctx, AuraIcons.Kind.QUEUE, 0xF5FFFFFF, 22);
        queueWrap.addView(queueIv, new FrameLayout.LayoutParams(dp(22), dp(22), Gravity.CENTER));
        AuraWidgets.attachScalePress(queueWrap, 0.88f);
        queueWrap.setOnClickListener(v -> cb.onOpenQueue());
        topBarWrap.addView(queueWrap, new LinearLayout.LayoutParams(dp(40), dp(42)));

        FrameLayout moreWrap = new FrameLayout(ctx);
        ImageView moreIv = AuraIcons.view(ctx, AuraIcons.Kind.MORE_VERT, 0xF5FFFFFF, 21);
        moreWrap.addView(moreIv, new FrameLayout.LayoutParams(dp(21), dp(21), Gravity.CENTER));
        AuraWidgets.attachScalePress(moreWrap, 0.88f);
        moreWrap.setOnClickListener(v -> cb.onOpenSignalPath());
        topBarWrap.addView(moreWrap, new LinearLayout.LayoutParams(dp(38), dp(42)));

        addView(topBarWrap, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT, Gravity.TOP));

        // Swipe-down gesture on top header
        topBarWrap.setOnTouchListener((v, e) -> {
            int a = e.getActionMasked();
            if (a == MotionEvent.ACTION_DOWN) {
                dragStartY = e.getRawY();
                draggingSheet = true;
                return true;
            } else if (a == MotionEvent.ACTION_MOVE && draggingSheet) {
                float dy = Math.max(0f, e.getRawY() - dragStartY);
                if (dy > dp(8)) {
                    setTranslationY(dy);
                    return true;
                }
            } else if ((a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_CANCEL) && draggingSheet) {
                draggingSheet = false;
                if (getTranslationY() > dp(110)) {
                    dismiss();
                    return true;
                } else if (getTranslationY() > 0f) {
                    animate().translationY(0f).setDuration(210).setInterpolator(new OvershootInterpolator(0.8f)).start();
                    return true;
                }
            }
            return false;
        });

        applyScheme();
        syncSystemVolume();
    }

    @Override
    protected void onSizeChanged(int w, int h, int oldw, int oldh) {
        super.onSizeChanged(w, h, oldw, oldh);
        if (h > 0 && fullArtView != null && fullArtView.getLayoutParams() != null) {
            int targetArtH = Math.round(h * 0.60f);
            if (fullArtView.getLayoutParams().height != targetArtH) {
                fullArtView.getLayoutParams().height = targetArtH;
                fullArtView.requestLayout();
            }
        }
    }

    public void applyInsets(int topPx, int botPx) {
        topBarWrap.setPadding(dp(12), topPx + dp(6), dp(12), dp(8));
        playerControlsWrap.setPadding(dp(22), dp(8), dp(22), botPx + dp(16));
        lyricsBox.setPadding(dp(24), topPx + dp(78), dp(24), botPx + dp(110));
        spatialOverlay.setPadding(dp(24), topPx + dp(72), dp(24), botPx + dp(110));
    }

    public void syncSystemVolume() {
        if (audioManager == null) return;
        int max = Math.max(1, audioManager.getStreamMaxVolume(AudioManager.STREAM_MUSIC));
        int cur = audioManager.getStreamVolume(AudioManager.STREAM_MUSIC);
        volSlider.setValue((float) cur / max);
    }

    public boolean isOpen() { return isOpen; }

    public void show() {
        animate().cancel();
        if (isOpen) {
            setVisibility(View.VISIBLE);
            setTranslationY(0f);
            setAlpha(1f);
            syncSystemVolume();
            return;
        }
        isOpen = true;
        syncSystemVolume();
        setVisibility(View.VISIBLE);
        int startY = getHeight() > 0 ? getHeight() : getResources().getDisplayMetrics().heightPixels;
        setTranslationY(startY);
        setAlpha(0f);
        animate().translationY(0f).alpha(1f).setDuration(290).setInterpolator(new DecelerateInterpolator(2.0f)).start();
        wavyScrubber.setPlaying(isPlaying);
    }

    public void dismiss() {
        if (!isOpen) return;
        isOpen = false;
        animate().cancel();
        int endY = getHeight() > 0 ? getHeight() : getResources().getDisplayMetrics().heightPixels;
        animate().translationY(endY)
                .alpha(0f).setDuration(210).setInterpolator(new DecelerateInterpolator(1.6f))
                .withEndAction(() -> {
                    if (isOpen) return; // guard against rapid re-open!
                    setVisibility(View.GONE);
                    setTranslationY(0f);
                    setAlpha(1f);
                    viewMode = MODE_PLAYER;
                    applyViewModeVisibility();
                    cb.onDismiss();
                }).start();
    }

    public void forceHideImmediate() {
        isOpen = false;
        animate().cancel();
        setVisibility(View.GONE);
        setTranslationY(0f);
        setAlpha(1f);
        viewMode = MODE_PLAYER;
        applyViewModeVisibility();
    }

    public boolean handleBack() {
        if (!isOpen) return false;
        if (viewMode != MODE_PLAYER) {
            setViewMode(MODE_PLAYER);
            return true;
        }
        dismiss();
        return true;
    }

    public void setQueueModes(boolean shuffle, int repeat) {
        this.shuffleOn = shuffle;
        this.repeatMode = repeat;
        chipRepeatIv.setImageDrawable(AuraIcons.make(
                getContext(),
                repeat == MediaPlaybackService.REPEAT_ONE ? AuraIcons.Kind.REPEAT_ONE : AuraIcons.Kind.REPEAT,
                Color.WHITE, 19));
        refreshChipStyles();
    }

    public void setTrack(JSONObject info, String filePath, Bitmap art, String outputMode,
                         boolean isSpatialMaster, boolean spatialFxOn, boolean gyroEnabled) {
        if (info == null) return;
        this.spatialMaster = isSpatialMaster;
        this.spatialFx = spatialFxOn;
        this.gyroOn = gyroEnabled;
        this.lastUnderruns = -1;
        this.lastElapsedSec = -1;
        this.lastTotalSec = -1;
        boolean isDsd = info.optBoolean("isDsd", false);
        int sr = info.optInt("sampleRate", 48000);
        int bps = info.optInt("bitsPerSample", 0);
        this.srcSr = sr;
        this.totalFrames = info.optLong("totalFrames", 0);

        String title = info.optString("title", "");
        if (title.isEmpty()) title = new File(filePath).getName();
        String artist = info.optString("artist", "Unknown Artist");
        String album = info.optString("album", "");
        titleTv.setText(title);
        artistTv.setText(album.isEmpty() ? artist : (artist + " · " + album));
        totalTv.setText(AuraLibrary.fmtTime(sr > 0 ? (double) totalFrames / sr : info.optDouble("duration", 0.0)));

        String fmtLabel = info.optString("sourceFormat", isDsd ? "DSD1" : "AURA");
        if (fmtLabel.length() > 10) fmtLabel = isDsd ? "DSD1" : "AURA";
        this.baseQualityLabel = isDsd
                ? ("DSD1 · " + AuraLibrary.fmtRate(sr))
                : (fmtLabel + " · " + (bps > 0 ? (bps + "-bit · ") : "") + AuraLibrary.fmtRate(sr));
        qualityTv.setText(this.baseQualityLabel);

        this.scheme = AuraTheme.deriveTonal(art, filePath);
        fullArtView.setArtwork(art, scheme);

        String blurKey = filePath + "|" + (art != null ? art.hashCode() : 0);
        if (!blurKey.equals(lastBlurKey)) {
            lastBlurKey = blurKey;
            Bitmap blurred = AuraTheme.makeBlurredBackdrop(art, scheme);
            blurredBackdrop.setImageDrawable(new BitmapDrawable(getResources(), blurred));
        }

        applyScheme();
        buildLyrics(info);
        updateSpatialPills();
    }

    public void setSpatialState(boolean fxOn, boolean gyroEnabled) {
        this.spatialFx = fxOn;
        this.gyroOn = gyroEnabled;
        updateSpatialPills();
    }

    public void setHeadAngles(float yaw, float pitch) {
        spatialPad.setAngles(yaw, pitch);
    }

    public void setPlaybackState(boolean playing, long posFrame, long totalFrames, int srcSr,
                                 String outputMode, int underruns, float peakL, float peakR) {
        this.totalFrames = totalFrames;
        if (srcSr > 0) this.srcSr = srcSr;

        if (this.isPlaying != playing) {
            this.isPlaying = playing;
            wavyScrubber.setPlaying(playing);
            playIcon.setImageDrawable(AuraIcons.make(
                    getContext(), playing ? AuraIcons.Kind.PAUSE : AuraIcons.Kind.PLAY, scheme.onAccent, 30));
            playPill.setBackground(AuraWidgets.roundRect(scheme.accentPastel, dp(playing ? 34 : 20), 0, 0));
        }

        float frac = totalFrames > 0 ? Math.max(0f, Math.min(1f, (float) posFrame / totalFrames)) : 0f;
        wavyScrubber.setProgress(frac);
        if (srcSr > 0) {
            long elSec = posFrame / srcSr;
            long totSec = totalFrames / srcSr;
            if (elSec != lastElapsedSec) {
                lastElapsedSec = elSec;
                elapsedTv.setText(AuraLibrary.fmtTime((double) posFrame / srcSr));
            }
            if (totSec != lastTotalSec) {
                lastTotalSec = totSec;
                totalTv.setText(AuraLibrary.fmtTime((double) totalFrames / srcSr));
            }
        }
        if (showMeter) {
            meterView.setLevels(playing ? peakL : 0f, playing ? peakR : 0f);
        }
        // Only recreate drawable when underrun status actually changes (eliminates 15 Hz GC churn!)
        if (underruns != lastUnderruns) {
            lastUnderruns = underruns;
            if (underruns > 0) {
                qualityTv.setText(baseQualityLabel + " · " + underruns + " drop");
                qualityPill.setBackground(AuraWidgets.roundRect(0x55EF6C66, dp(20), 0x99EF6C66, 1));
            } else {
                qualityTv.setText(baseQualityLabel);
                qualityPill.setBackground(AuraWidgets.roundRect(AuraTheme.withAlpha(Color.WHITE, 26), dp(20), 0, 0));
            }
        }
        updateActiveLyric(posFrame);
    }

    private void applyScheme() {
        setBackgroundColor(scheme.deepBg);
        scrimView.setDeepColor(scheme.deepBg);

        wavyScrubber.setColors(scheme.accentPastel, AuraTheme.withAlpha(Color.WHITE, 64));
        volSlider.setColors(scheme.accentPastel, AuraTheme.withAlpha(Color.WHITE, 56));
        meterView.setAccent(scheme.accentPastel);
        spatialPad.setAccent(scheme.accentPastel);

        qualityPill.setBackground(AuraWidgets.roundRect(AuraTheme.withAlpha(Color.WHITE, 26), dp(20), 0, 0));
        prevPill.setBackground(AuraWidgets.roundRect(scheme.tonalButton, dp(24), 0, 0));
        nextPill.setBackground(AuraWidgets.roundRect(scheme.tonalButton, dp(24), 0, 0));
        playPill.setBackground(AuraWidgets.roundRect(scheme.accentPastel, dp(isPlaying ? 34 : 20), 0, 0));

        tintIcon(prevIcon, scheme.onTonalButton);
        tintIcon(nextIcon, scheme.onTonalButton);
        tintIcon(playIcon, scheme.onAccent);
        tintIcon(volLowIcon, AuraTheme.withAlpha(Color.WHITE, 195));
        tintIcon(volHighIcon, AuraTheme.withAlpha(Color.WHITE, 195));
        tintIcon(qualityIcon, AuraTheme.withAlpha(Color.WHITE, 238));

        refreshChipStyles();
    }

    private void setViewMode(int mode) {
        this.viewMode = mode;
        applyViewModeVisibility();
    }

    private void applyViewModeVisibility() {
        boolean isPlayer = (viewMode == MODE_PLAYER);
        heroLayer.setVisibility(isPlayer ? View.VISIBLE : View.GONE);
        playerControlsWrap.setVisibility(isPlayer ? View.VISIBLE : View.GONE);
        blurredLayer.setVisibility(isPlayer ? View.GONE : View.VISIBLE);
        lyricsScroll.setVisibility(viewMode == MODE_LYRICS ? View.VISIBLE : View.GONE);
        spatialOverlay.setVisibility(viewMode == MODE_SPATIAL ? View.VISIBLE : View.GONE);
        topTitleTv.setText(viewMode == MODE_LYRICS ? "Lyrics"
                : (viewMode == MODE_SPATIAL ? "Spatial Field" : "Now Playing"));
        refreshChipStyles();
    }

    private void refreshChipStyles() {
        chipShuffle.setBackground(AuraWidgets.roundRect(
                shuffleOn ? scheme.accentPastel : scheme.tonalButton, dp(16), 0, 0));
        tintIcon(chipShuffleIv, shuffleOn ? scheme.onAccent : scheme.onTonalButton);

        chipLyrics.setBackground(AuraWidgets.roundRect(
                viewMode == MODE_LYRICS ? scheme.accentPastel : scheme.tonalButton, dp(16), 0, 0));
        tintIcon(chipLyricsIv, viewMode == MODE_LYRICS ? scheme.onAccent : scheme.onTonalButton);

        boolean repActive = repeatMode != MediaPlaybackService.REPEAT_OFF;
        chipRepeat.setBackground(AuraWidgets.roundRect(
                repActive ? scheme.accentPastel : scheme.tonalButton, dp(16), 0, 0));
        tintIcon(chipRepeatIv, repActive ? scheme.onAccent : scheme.onTonalButton);

        chipDevice.setBackground(AuraWidgets.roundRect(scheme.tonalButton, dp(16), 0, 0));
        tintIcon(chipDeviceIv, scheme.onTonalButton);

        boolean spActive = (viewMode == MODE_SPATIAL) || spatialFx;
        chipSpatial.setBackground(AuraWidgets.roundCorners(
                spActive ? scheme.accentPastel : scheme.tonalButton,
                dp(23), dp(5), dp(5), dp(23), 0, 0));
        tintIcon(chipSpatialIv, spActive ? scheme.onAccent : scheme.onTonalButton);

        chipMeter.setBackground(AuraWidgets.roundCorners(
                showMeter ? scheme.accentPastel : scheme.tonalButton,
                dp(5), dp(23), dp(23), dp(5), 0, 0));
        tintIcon(chipMeterIv, showMeter ? scheme.onAccent : scheme.onTonalButton);
    }

    private void updateSpatialPills() {
        spatialFxPill.setText(spatialFx ? "Spatial FX On" : (spatialMaster ? "Spatial Master" : "Direct (Off)"));
        spatialFxPill.setTextColor(spatialFx ? scheme.onAccent : Color.WHITE);
        spatialFxPill.setBackground(AuraWidgets.roundRect(
                spatialFx ? scheme.accentPastel : AuraTheme.withAlpha(Color.WHITE, 34), dp(20), 0, 0));

        gyroBtn.setText(gyroOn ? "Gyro On" : "Gyro Off");
        gyroBtn.setTextColor(gyroOn ? scheme.onAccent : Color.WHITE);
        gyroBtn.setBackground(AuraWidgets.roundRect(
                gyroOn ? scheme.accentPastel : AuraTheme.withAlpha(Color.WHITE, 34), dp(20), 0, 0));

        recenterBtn.setTextColor(Color.WHITE);
        recenterBtn.setBackground(AuraWidgets.roundRect(AuraTheme.withAlpha(Color.WHITE, 34), dp(20), 0, 0));
        refreshChipStyles();
    }

    private void buildLyrics(JSONObject info) {
        lyricsBox.removeAllViews();
        lyricLineViews.clear();
        lyricLineFrames.clear();
        lyricLineTexts.clear();
        activeLyricIdx = -1;

        JSONArray lyr = info.optJSONArray("lyrics");
        if (lyr == null || lyr.length() == 0) {
            lyricPreviewRow.setVisibility(View.GONE);
            TextView empty = new TextView(getContext());
            AuraTheme.styleDisplay(empty, 21, 0xA8FFFFFF);
            empty.setText("No synced lyrics embedded\nin this .aura file.");
            empty.setLineSpacing(dp(4), 1.0f);
            empty.setPadding(dp(4), dp(72), dp(4), dp(16));
            lyricsBox.addView(empty);
            return;
        }
        for (int i = 0; i < lyr.length(); i++) {
            JSONObject obj = lyr.optJSONObject(i);
            if (obj == null) continue;
            final long frame = obj.optLong("frame", 0);
            String txt = obj.optString("text", "");
            if (txt.isEmpty()) continue;
            TextView tv = new TextView(getContext());
            AuraTheme.styleDisplay(tv, 22.5f, 0x78FFFFFF);
            tv.setText(txt);
            tv.setLineSpacing(dp(4), 1.0f);
            tv.setPadding(0, dp(12), dp(8), dp(12));
            tv.setOnClickListener(v -> cb.onSeekFrame(frame));
            lyricsBox.addView(tv);
            lyricLineViews.add(tv);
            lyricLineFrames.add(frame);
            lyricLineTexts.add(txt);
        }
        if (!lyricLineTexts.isEmpty()) {
            lyricPreviewRow.setVisibility(View.VISIBLE);
            lyricPreviewTv.setText(lyricLineTexts.get(0));
        } else {
            lyricPreviewRow.setVisibility(View.GONE);
        }
    }

    private void updateActiveLyric(long posFrame) {
        if (lyricLineViews.isEmpty()) return;
        int idx = 0;
        for (int i = 0; i < lyricLineFrames.size(); i++) {
            if (lyricLineFrames.get(i) <= posFrame) idx = i;
            else break;
        }
        if (idx == activeLyricIdx) return;
        activeLyricIdx = idx;
        lyricPreviewTv.setText(lyricLineTexts.get(idx));
        for (int i = 0; i < lyricLineViews.size(); i++) {
            TextView tv = lyricLineViews.get(i);
            boolean active = (i == idx);
            tv.setTextColor(active ? Color.WHITE : 0x78FFFFFF);
            tv.animate().scaleX(active ? 1.0f : 0.96f).scaleY(active ? 1.0f : 0.96f)
                    .setDuration(180).start();
        }
        if (viewMode == MODE_LYRICS) {
            final View target = lyricLineViews.get(idx);
            lyricsScroll.post(() -> {
                int y = Math.max(0, target.getTop() - lyricsScroll.getHeight() / 3);
                lyricsScroll.smoothScrollTo(0, y);
            });
        }
    }

    private void tintIcon(ImageView iv, int color) {
        if (iv != null && iv.getDrawable() instanceof AuraIcons.IconDrawable) {
            ((AuraIcons.IconDrawable) iv.getDrawable()).setTintColor(color);
        }
    }

    private TextView makeGhostPill(Context ctx, String label) {
        TextView tv = new TextView(ctx);
        AuraTheme.styleHeading(tv, 12.5f, Color.WHITE);
        tv.setText(label);
        tv.setPadding(dp(14), dp(8), dp(14), dp(8));
        tv.setBackground(AuraWidgets.roundRect(AuraTheme.withAlpha(Color.WHITE, 34), dp(20), 0, 0));
        AuraWidgets.attachScalePress(tv, 0.94f);
        return tv;
    }

    private int dp(float v) { return AuraTheme.dp(getContext(), v); }
}
