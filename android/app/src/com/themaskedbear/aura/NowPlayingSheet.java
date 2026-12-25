package com.themaskedbear.aura;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.GradientDrawable;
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
 * Full-screen Mornye 5.4-inspired Material 3 Expressive Now Playing sheet:
 * - Full-bleed vertical album art filling upper ~56% edge-to-edge, melting into dynamic art-tinted deepBg
 * - Overlaid top bar (chevron-down | Now Playing | Queue | overflow)
 * - Left-aligned title, artist, and live 1-line synced lyric preview (tap to enter full Lyrics view)
 * - Signature animated squiggly WavyProgressView seekbar with vertical pill thumb & end dot
 * - Timestamps flanking a centered tappable quality pill (format · bits · kHz · path)
 * - Iconic 3-pill horizontal transport group (tonal Prev | morphing pastel Play/Pause | tonal Next)
 * - Live AudioManager.STREAM_MUSIC ExpressiveSliderView volume row
 * - Bottom 4 expressive chips: Lyrics | connected (Spatial FX | Meter) pair | Output/Device
 * - Full-screen heavily blurred Lyrics mode & Spatial radar mode
 */
public final class NowPlayingSheet extends FrameLayout {
    public interface Callbacks {
        void onDismiss();
        void onTogglePlay();
        void onPrev();
        void onNext();
        void onSeekFrame(long frame);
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

    private final Callbacks cb;
    private final AudioManager audioManager;

    // Layers for standard Now Playing
    private final FrameLayout heroLayer;
    private final AuraWidgets.ArtworkView fullArtView;
    private final View scrimView;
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

    private final FrameLayout chipLyrics;
    private final ImageView chipLyricsIv;
    private final FrameLayout chipSpatial;
    private final ImageView chipSpatialIv;
    private final FrameLayout chipMeter;
    private final ImageView chipMeterIv;
    private final FrameLayout chipDevice;
    private final ImageView chipDeviceIv;

    private AuraTheme.TonalScheme scheme = AuraTheme.deriveTonal(null, "aura");
    private int viewMode = MODE_PLAYER;
    private boolean showMeter = false;
    private boolean isOpen = false;
    private boolean isPlaying = false;
    private boolean spatialMaster = false;
    private boolean spatialFx = false;
    private boolean gyroOn = false;
    private long totalFrames = 0;
    private int srcSr = 48000;
    private String baseQualityLabel = "LOSSLESS";
    private String lastBlurKey = "";
    private final List<TextView> lyricLineViews = new ArrayList<>();
    private final List<Long> lyricLineFrames = new ArrayList<>();
    private final List<String> lyricLineTexts = new ArrayList<>();
    private int activeLyricIdx = -1;
    private float dragStartY = 0f;
    private boolean draggingSheet = false;
    private int insetTop = 0, insetBottom = 0;

    public NowPlayingSheet(Context ctx, Callbacks cb) {
        super(ctx);
        this.cb = cb;
        this.audioManager = (AudioManager) ctx.getSystemService(Context.AUDIO_SERVICE);
        setVisibility(View.GONE);
        setClickable(true);
        setBackgroundColor(scheme.deepBg);

        int sh = ctx.getResources().getDisplayMetrics().heightPixels;
        int artH = Math.round(sh * 0.60f);

        // Layer 1: Full-bleed vertical album art + smooth multi-stop melt into deepBg
        heroLayer = new FrameLayout(ctx);
        fullArtView = new AuraWidgets.ArtworkView(ctx, 0f, 384, false);
        heroLayer.addView(fullArtView, new LayoutParams(LayoutParams.MATCH_PARENT, artH, Gravity.TOP));
        scrimView = new View(ctx);
        heroLayer.addView(scrimView, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));
        addView(heroLayer, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));

        // Layer 2: Heavily blurred full-screen backdrop for Lyrics / Spatial view
        blurredLayer = new FrameLayout(ctx);
        blurredLayer.setVisibility(View.GONE);
        blurredBackdrop = new ImageView(ctx);
        blurredBackdrop.setScaleType(ImageView.ScaleType.CENTER_CROP);
        blurredLayer.addView(blurredBackdrop, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));
        addView(blurredLayer, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));

        // Layer 3: Full-screen Lyrics ScrollView (center-ish behind top & slim bottom bar)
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
        AuraTheme.styleBody(spHint, 12.5f, 0xB8FFFFFF);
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

        // Layer 5: Foreground controls pinned bottom (in Player mode)
        playerControlsWrap = new LinearLayout(ctx);
        playerControlsWrap.setOrientation(LinearLayout.VERTICAL);
        playerControlsWrap.setGravity(Gravity.BOTTOM);
        playerControlsWrap.setPadding(dp(24), dp(8), dp(24), dp(18));

        // Title & Artist left-aligned
        titleTv = new TextView(ctx);
        AuraTheme.styleDisplay(titleTv, 26f, Color.WHITE);
        titleTv.setMaxLines(1);
        titleTv.setEllipsize(TextUtils.TruncateAt.END);
        playerControlsWrap.addView(titleTv);

        artistTv = new TextView(ctx);
        AuraTheme.styleBody(artistTv, 15.5f, 0xC8FFFFFF);
        artistTv.setMaxLines(1);
        artistTv.setEllipsize(TextUtils.TruncateAt.END);
        LinearLayout.LayoutParams arlp = new LinearLayout.LayoutParams(
                LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT);
        arlp.topMargin = dp(3);
        playerControlsWrap.addView(artistTv, arlp);

        // Live 1-line synced lyric preview (Mornye signature line directly under artist)
        lyricPreviewRow = new LinearLayout(ctx);
        lyricPreviewRow.setOrientation(LinearLayout.HORIZONTAL);
        lyricPreviewRow.setGravity(Gravity.CENTER_VERTICAL);
        lyricPreviewRow.setVisibility(View.GONE);
        lyricPreviewRow.setPadding(0, dp(8), 0, dp(2));
        AuraWidgets.attachScalePress(lyricPreviewRow, 0.98f);
        lyricPreviewRow.setOnClickListener(v -> setViewMode(MODE_LYRICS));

        lyricPreviewTv = new TextView(ctx);
        AuraTheme.styleHeading(lyricPreviewTv, 13.5f, 0xC8FFFFFF);
        lyricPreviewTv.setMaxLines(1);
        lyricPreviewTv.setEllipsize(TextUtils.TruncateAt.END);
        lyricPreviewRow.addView(lyricPreviewTv, new LinearLayout.LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f));
        ImageView pvChev = AuraIcons.view(ctx, AuraIcons.Kind.CHEVRON_RIGHT, 0x99FFFFFF, 16);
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

        // Signature Squiggly Wavy Progress Scrubber
        wavyScrubber = new AuraWidgets.WavyProgressView(ctx, true);
        wavyScrubber.setOnSeekListener(new AuraWidgets.WavyProgressView.OnSeekListener() {
            @Override public void onScrubPreview(float frac) { elapsedTv.setText(AuraLibrary.fmtTime(srcSr > 0 ? (double) Math.round(frac * totalFrames) / srcSr : 0.0)); }
            @Override public void onSeekCommit(float frac) { cb.onSeekFrame(Math.round(frac * totalFrames)); }
        });
        LinearLayout.LayoutParams wslp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(34));
        wslp.topMargin = dp(14);
        playerControlsWrap.addView(wavyScrubber, wslp);

        // Timestamps flanking centered tappable quality pill
        LinearLayout infoRow = new LinearLayout(ctx);
        infoRow.setOrientation(LinearLayout.HORIZONTAL);
        infoRow.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams irlp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT);
        irlp.topMargin = dp(2);

        elapsedTv = new TextView(ctx);
        AuraTheme.styleTabular(elapsedTv, 11.5f, 0xCCFFFFFF, true);
        elapsedTv.setText("0:00");
        infoRow.addView(elapsedTv, new LinearLayout.LayoutParams(dp(46), LayoutParams.WRAP_CONTENT));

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
        AuraTheme.styleTabular(qualityTv, 10.5f, 0xEEFFFFFF, true);
        qualityTv.setMaxLines(1);
        qualityTv.setEllipsize(TextUtils.TruncateAt.END);
        LinearLayout.LayoutParams qtlp = new LinearLayout.LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT);
        qtlp.leftMargin = dp(6);
        qualityPill.addView(qualityTv, qtlp);
        centerPillWrap.addView(qualityPill);
        infoRow.addView(centerPillWrap, new LinearLayout.LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f));

        totalTv = new TextView(ctx);
        AuraTheme.styleTabular(totalTv, 11.5f, 0xCCFFFFFF, true);
        totalTv.setGravity(Gravity.END);
        totalTv.setText("0:00");
        infoRow.addView(totalTv, new LinearLayout.LayoutParams(dp(46), LayoutParams.WRAP_CONTENT));
        playerControlsWrap.addView(infoRow, irlp);

        // Iconic Mornye 3-pill horizontal transport group (NOT circles!)
        LinearLayout tr = new LinearLayout(ctx);
        tr.setOrientation(LinearLayout.HORIZONTAL);
        tr.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams trlp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(68));
        trlp.topMargin = dp(18);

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

        // Bottom 4 expressive action chips (Lyrics | [Spatial FX | Meter] | Output/Device)
        LinearLayout chips = new LinearLayout(ctx);
        chips.setOrientation(LinearLayout.HORIZONTAL);
        chips.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams chlp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(48));
        chlp.topMargin = dp(18);

        chipLyrics = new FrameLayout(ctx);
        chipLyricsIv = AuraIcons.view(ctx, AuraIcons.Kind.LYRICS, Color.WHITE, 20);
        chipLyrics.addView(chipLyricsIv, new FrameLayout.LayoutParams(dp(21), dp(21), Gravity.CENTER));
        AuraWidgets.attachScalePress(chipLyrics, 0.91f);
        chipLyrics.setOnClickListener(v -> setViewMode(viewMode == MODE_LYRICS ? MODE_PLAYER : MODE_LYRICS));
        chips.addView(chipLyrics, new LinearLayout.LayoutParams(dp(56), dp(48)));

        // Center connected pill pair (outer rounded, inner tight 2dp gap)
        LinearLayout midPair = new LinearLayout(ctx);
        midPair.setOrientation(LinearLayout.HORIZONTAL);
        midPair.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams pairWrapLp = new LinearLayout.LayoutParams(0, dp(48), 1f);
        pairWrapLp.leftMargin = dp(14);
        pairWrapLp.rightMargin = dp(14);

        chipSpatial = new FrameLayout(ctx);
        chipSpatialIv = AuraIcons.view(ctx, AuraIcons.Kind.SPATIAL, Color.WHITE, 20);
        chipSpatial.addView(chipSpatialIv, new FrameLayout.LayoutParams(dp(21), dp(21), Gravity.CENTER));
        AuraWidgets.attachScalePress(chipSpatial, 0.92f);
        chipSpatial.setOnClickListener(v -> setViewMode(viewMode == MODE_SPATIAL ? MODE_PLAYER : MODE_SPATIAL));
        midPair.addView(chipSpatial, new LinearLayout.LayoutParams(0, dp(48), 1f));

        View pairGap = new View(ctx);
        midPair.addView(pairGap, new LinearLayout.LayoutParams(dp(3), dp(1)));

        chipMeter = new FrameLayout(ctx);
        chipMeterIv = AuraIcons.view(ctx, AuraIcons.Kind.METER, Color.WHITE, 20);
        chipMeter.addView(chipMeterIv, new FrameLayout.LayoutParams(dp(21), dp(21), Gravity.CENTER));
        AuraWidgets.attachScalePress(chipMeter, 0.92f);
        chipMeter.setOnClickListener(v -> {
            showMeter = !showMeter;
            meterView.setVisibility(showMeter ? View.VISIBLE : View.GONE);
            refreshChipStyles();
        });
        midPair.addView(chipMeter, new LinearLayout.LayoutParams(0, dp(48), 1f));
        chips.addView(midPair, pairWrapLp);

        chipDevice = new FrameLayout(ctx);
        chipDeviceIv = AuraIcons.view(ctx, AuraIcons.Kind.DEVICE, Color.WHITE, 20);
        chipDevice.addView(chipDeviceIv, new FrameLayout.LayoutParams(dp(21), dp(21), Gravity.CENTER));
        AuraWidgets.attachScalePress(chipDevice, 0.91f);
        chipDevice.setOnClickListener(v -> cb.onOpenSignalPath());
        chips.addView(chipDevice, new LinearLayout.LayoutParams(dp(56), dp(48)));

        playerControlsWrap.addView(chips, chlp);
        addView(playerControlsWrap, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT, Gravity.BOTTOM));

        // Layer 6: Overlaid top bar (always accessible across Player / Lyrics / Spatial)
        topBarWrap = new LinearLayout(ctx);
        topBarWrap.setOrientation(LinearLayout.HORIZONTAL);
        topBarWrap.setGravity(Gravity.CENTER_VERTICAL);
        topBarWrap.setPadding(dp(14), dp(12), dp(14), dp(10));

        FrameLayout downWrap = new FrameLayout(ctx);
        ImageView downIv = AuraIcons.view(ctx, AuraIcons.Kind.CHEVRON_DOWN, 0xF0FFFFFF, 26);
        downWrap.addView(downIv, new FrameLayout.LayoutParams(dp(26), dp(26), Gravity.CENTER));
        AuraWidgets.attachScalePress(downWrap, 0.88f);
        downWrap.setOnClickListener(v -> {
            if (viewMode != MODE_PLAYER) setViewMode(MODE_PLAYER);
            else dismiss();
        });
        topBarWrap.addView(downWrap, new LinearLayout.LayoutParams(dp(42), dp(42)));

        topTitleTv = new TextView(ctx);
        topTitleTv.setText("Now Playing");
        AuraTheme.styleHeading(topTitleTv, 15.5f, 0xF2FFFFFF);
        topTitleTv.setGravity(Gravity.CENTER);
        topBarWrap.addView(topTitleTv, new LinearLayout.LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f));

        FrameLayout queueWrap = new FrameLayout(ctx);
        ImageView queueIv = AuraIcons.view(ctx, AuraIcons.Kind.QUEUE, 0xF0FFFFFF, 22);
        queueWrap.addView(queueIv, new FrameLayout.LayoutParams(dp(22), dp(22), Gravity.CENTER));
        AuraWidgets.attachScalePress(queueWrap, 0.88f);
        queueWrap.setOnClickListener(v -> cb.onOpenQueue());
        topBarWrap.addView(queueWrap, new LinearLayout.LayoutParams(dp(40), dp(42)));

        FrameLayout moreWrap = new FrameLayout(ctx);
        ImageView moreIv = AuraIcons.view(ctx, AuraIcons.Kind.MORE_VERT, 0xF0FFFFFF, 21);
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

    public void applyInsets(int topPx, int botPx) {
        this.insetTop = topPx;
        this.insetBottom = botPx;
        topBarWrap.setPadding(dp(12), topPx + dp(6), dp(12), dp(8));
        playerControlsWrap.setPadding(dp(24), dp(8), dp(24), botPx + dp(16));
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
        if (isOpen) return;
        isOpen = true;
        syncSystemVolume();
        setVisibility(View.VISIBLE);
        setTranslationY(getHeight() > 0 ? getHeight() : dp(720));
        setAlpha(0f);
        animate().translationY(0f).alpha(1f).setDuration(300).setInterpolator(new DecelerateInterpolator(2.0f)).start();
        wavyScrubber.setPlaying(isPlaying);
    }

    public void dismiss() {
        if (!isOpen) return;
        isOpen = false;
        animate().translationY(getHeight() > 0 ? getHeight() : dp(720))
                .alpha(0f).setDuration(220).setInterpolator(new DecelerateInterpolator(1.6f))
                .withEndAction(() -> {
                    setVisibility(View.GONE);
                    setTranslationY(0f);
                    setAlpha(1f);
                    viewMode = MODE_PLAYER;
                    applyViewModeVisibility();
                    cb.onDismiss();
                }).start();
    }

    /** Returns true if back press was consumed (e.g. leaving Lyrics/Spatial back to Player). */
    public boolean handleBack() {
        if (!isOpen) return false;
        if (viewMode != MODE_PLAYER) {
            setViewMode(MODE_PLAYER);
            return true;
        }
        dismiss();
        return true;
    }

    public void setTrack(JSONObject info, String filePath, Bitmap art, String outputMode,
                         boolean isSpatialMaster, boolean spatialFxOn, boolean gyroEnabled) {
        if (info == null) return;
        this.spatialMaster = isSpatialMaster;
        this.spatialFx = spatialFxOn;
        this.gyroOn = gyroEnabled;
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
            // Signature Mornye corner morph: pill (34dp) when playing, chunky squircle (20dp) when paused
            playPill.setBackground(AuraWidgets.roundRect(scheme.accentPastel, dp(playing ? 34 : 20), 0, 0));
        }

        float frac = totalFrames > 0 ? Math.max(0f, Math.min(1f, (float) posFrame / totalFrames)) : 0f;
        wavyScrubber.setProgress(frac);
        if (srcSr > 0) {
            elapsedTv.setText(AuraLibrary.fmtTime((double) posFrame / srcSr));
            totalTv.setText(AuraLibrary.fmtTime((double) totalFrames / srcSr));
        }
        if (showMeter) {
            meterView.setLevels(playing ? peakL : 0f, playing ? peakR : 0f);
        }
        if (underruns > 0) {
            qualityTv.setText(baseQualityLabel + " · " + underruns + " drop");
            qualityPill.setBackground(AuraWidgets.roundRect(0x55EF6C66, dp(20), 0x99EF6C66, 1));
        } else {
            qualityTv.setText(baseQualityLabel);
            qualityPill.setBackground(AuraWidgets.roundRect(AuraTheme.withAlpha(Color.WHITE, 26), dp(20), 0, 0));
        }
        updateActiveLyric(posFrame);
    }

    private void applyScheme() {
        setBackgroundColor(scheme.deepBg);

        // Multi-stop smooth fade from full-bleed art (top) into deepBg (bottom) + top dark veil for icons
        GradientDrawable scrim = new GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM,
                new int[]{
                        0x66000000,
                        0x0A000000,
                        0x28000000,
                        AuraTheme.withAlpha(scheme.deepBg, 195),
                        scheme.deepBg,
                        scheme.deepBg
                });
        scrimView.setBackground(scrim);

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
        tintIcon(volLowIcon, AuraTheme.withAlpha(Color.WHITE, 190));
        tintIcon(volHighIcon, AuraTheme.withAlpha(Color.WHITE, 190));
        tintIcon(qualityIcon, AuraTheme.withAlpha(Color.WHITE, 235));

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
        // Standalone rounded-square chips (Lyrics, Device)
        chipLyrics.setBackground(AuraWidgets.roundRect(
                viewMode == MODE_LYRICS ? scheme.accentPastel : scheme.tonalButton, dp(16), 0, 0));
        tintIcon(chipLyricsIv, viewMode == MODE_LYRICS ? scheme.onAccent : scheme.onTonalButton);

        chipDevice.setBackground(AuraWidgets.roundRect(scheme.tonalButton, dp(16), 0, 0));
        tintIcon(chipDeviceIv, scheme.onTonalButton);

        // Connected pill pair (Spatial | Meter)
        boolean spActive = (viewMode == MODE_SPATIAL) || spatialFx;
        chipSpatial.setBackground(AuraWidgets.roundCorners(
                spActive ? scheme.accentPastel : scheme.tonalButton,
                dp(24), dp(6), dp(6), dp(24), 0, 0));
        tintIcon(chipSpatialIv, spActive ? scheme.onAccent : scheme.onTonalButton);

        chipMeter.setBackground(AuraWidgets.roundCorners(
                showMeter ? scheme.accentPastel : scheme.tonalButton,
                dp(6), dp(24), dp(24), dp(6), 0, 0));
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
            AuraTheme.styleDisplay(empty, 21, 0x99FFFFFF);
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
            AuraTheme.styleDisplay(tv, 22.5f, 0x5EFFFFFF);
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
            tv.setTextColor(active ? Color.WHITE : 0x5AFFFFFF);
            tv.animate().alpha(active ? 1f : 0.72f).scaleX(active ? 1.0f : 0.96f).scaleY(active ? 1.0f : 0.96f)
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
