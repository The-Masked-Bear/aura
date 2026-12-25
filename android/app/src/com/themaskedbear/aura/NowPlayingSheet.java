package com.themaskedbear.aura;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.BitmapDrawable;
import android.os.Build;
import android.text.TextUtils;
import android.util.TypedValue;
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
import java.util.Locale;

/**
 * Full-screen Apple-Music-caliber Now Playing overlay with:
 * - Edge-to-edge blurred album-art ambient wallpaper
 * - Swipe-down drag handle dismissal
 * - Dynamic artwork scale breathing (0.89 paused -> 1.00 playing)
 * - Switchable Hero: Artwork / Karaoke Synced Lyrics / 3D Spatial Radar
 * - Minimal expanding scrubber OR borderless waveform scrubber
 * - Optional hairline L/R peak meter
 * - Interactive Lossless Signal Path badge opening the Audio Engine dialog
 */
public final class NowPlayingSheet extends FrameLayout {
    public interface Callbacks {
        void onDismiss();
        void onTogglePlay();
        void onPrev();
        void onNext();
        void onSeekFrame(long frame);
        void onOpenSignalPath();
        void onToggleGyro();
        void onRecenterHead();
        void onHeadChange(float yaw, float pitch);
        void onCopyHash(String hash);
    }

    private static final int HERO_ART = 0;
    private static final int HERO_LYRICS = 1;
    private static final int HERO_SPATIAL = 2;

    private final Callbacks cb;
    private final ImageView backdropView;
    private final LinearLayout contentCol;
    private final FrameLayout heroSlot;
    private final AuraWidgets.ArtworkCardView artCard;
    private final ScrollView lyricsScroll;
    private final LinearLayout lyricsBox;
    private final LinearLayout spatialBox;
    private final AuraWidgets.SpatialPadView spatialPad;
    private final TextView gyroBtn;

    private final TextView titleTv;
    private final TextView artistTv;
    private final TextView losslessPillText;
    private final LinearLayout losslessPill;
    private final AuraWidgets.SleekMeterView meterView;
    private final AuraWidgets.AppleScrubberView scrubber;
    private final AuraWidgets.SleekWaveformView waveform;
    private final TextView elapsedTv;
    private final TextView remainTv;
    private final ImageView playPauseIcon;
    private final View actLyrics, actSpatial, actWave, actMeter, actOutput;

    private int heroMode = HERO_ART;
    private boolean showWaveform = false;
    private boolean showMeter = false;
    private boolean isOpen = false;
    private boolean isPlaying = false;
    private boolean gyroOn = false;
    private long totalFrames = 0;
    private int srcSr = 48000;
    private String lastBgKey = "";
    private final List<TextView> lyricLineViews = new ArrayList<>();
    private final List<Long> lyricLineFrames = new ArrayList<>();
    private int activeLyricIdx = -1;
    private float dragStartY = 0f;
    private boolean draggingSheet = false;

    public NowPlayingSheet(Context ctx, Callbacks cb) {
        super(ctx);
        this.cb = cb;
        setVisibility(View.GONE);
        setClickable(true);
        setBackgroundColor(0xFF08080D);

        // Edge-to-edge ambient blurred wallpaper
        backdropView = new ImageView(ctx);
        backdropView.setScaleType(ImageView.ScaleType.CENTER_CROP);
        addView(backdropView, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));

        // Vertical foreground content stack
        contentCol = new LinearLayout(ctx);
        contentCol.setOrientation(LinearLayout.VERTICAL);
        contentCol.setPadding(dp(24), dp(12), dp(24), dp(20));
        addView(contentCol, new LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));

        // 1. Top drag handle + dismiss row
        LinearLayout topBar = new LinearLayout(ctx);
        topBar.setOrientation(LinearLayout.VERTICAL);
        topBar.setGravity(Gravity.CENTER_HORIZONTAL);
        topBar.setPadding(0, dp(2), 0, dp(6));

        View handle = new View(ctx);
        handle.setBackground(AuraWidgets.roundRect(0x55FFFFFF, dp(3), 0, 0));
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(dp(38), dp(4.5f));
        hlp.bottomMargin = dp(10);
        topBar.addView(handle, hlp);

        LinearLayout headerRow = new LinearLayout(ctx);
        headerRow.setOrientation(LinearLayout.HORIZONTAL);
        headerRow.setGravity(Gravity.CENTER_VERTICAL);

        ImageView downBtn = AuraIcons.view(ctx, AuraIcons.Kind.CHEVRON_DOWN, 0xD8FFFFFF, 26);
        downBtn.setPadding(dp(4), dp(4), dp(4), dp(4));
        AuraWidgets.attachScalePress(downBtn, 0.88f);
        downBtn.setOnClickListener(v -> dismiss());
        headerRow.addView(downBtn, new LinearLayout.LayoutParams(dp(38), dp(38)));

        TextView headLbl = new TextView(ctx);
        headLbl.setText("NOW PLAYING");
        AuraTheme.styleHeading(headLbl, 10.5f, 0x8AFFFFFF);
        headLbl.setLetterSpacing(0.14f);
        headLbl.setGravity(Gravity.CENTER);
        headerRow.addView(headLbl, new LinearLayout.LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f));

        ImageView moreBtn = AuraIcons.view(ctx, AuraIcons.Kind.MORE, 0xD8FFFFFF, 24);
        moreBtn.setPadding(dp(6), dp(6), dp(6), dp(6));
        moreBtn.setBackground(AuraWidgets.circle(0x1EFFFFFF, 0, 0));
        AuraWidgets.attachScalePress(moreBtn, 0.90f);
        moreBtn.setOnClickListener(v -> cb.onOpenSignalPath());
        headerRow.addView(moreBtn, new LinearLayout.LayoutParams(dp(36), dp(36)));
        topBar.addView(headerRow, new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT));
        contentCol.addView(topBar);

        // Swipe-down gesture on top handle area
        topBar.setOnTouchListener((v, e) -> {
            int a = e.getActionMasked();
            if (a == MotionEvent.ACTION_DOWN) {
                dragStartY = e.getRawY();
                draggingSheet = true;
                return true;
            } else if (a == MotionEvent.ACTION_MOVE && draggingSheet) {
                float dy = Math.max(0f, e.getRawY() - dragStartY);
                setTranslationY(dy);
                return true;
            } else if ((a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_CANCEL) && draggingSheet) {
                draggingSheet = false;
                if (getTranslationY() > dp(110)) {
                    dismiss();
                } else {
                    animate().translationY(0f).setDuration(220).setInterpolator(new OvershootInterpolator(0.8f)).start();
                }
                return true;
            }
            return false;
        });

        // 2. Central Hero Area (Artwork / Synced Lyrics / Spatial Radar)
        heroSlot = new FrameLayout(ctx);
        LinearLayout.LayoutParams heroLp = new LinearLayout.LayoutParams(
                LayoutParams.MATCH_PARENT, 0, 1f);
        heroLp.topMargin = dp(8);
        heroLp.bottomMargin = dp(12);
        contentCol.addView(heroSlot, heroLp);

        int sw = ctx.getResources().getDisplayMetrics().widthPixels;
        int sh = ctx.getResources().getDisplayMetrics().heightPixels;
        int artSize = Math.max(dp(200), Math.min(sw - dp(56), Math.round(sh * 0.37f)));

        artCard = new AuraWidgets.ArtworkCardView(ctx, 18, true);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP) {
            artCard.setElevation(dp(20));
        }
        FrameLayout.LayoutParams alp = new FrameLayout.LayoutParams(artSize, artSize);
        alp.gravity = Gravity.CENTER;
        heroSlot.addView(artCard, alp);

        // Karaoke lyrics view
        lyricsScroll = new ScrollView(ctx);
        lyricsScroll.setVerticalScrollBarEnabled(false);
        lyricsScroll.setVisibility(View.GONE);
        lyricsBox = new LinearLayout(ctx);
        lyricsBox.setOrientation(LinearLayout.VERTICAL);
        lyricsBox.setPadding(dp(4), dp(36), dp(4), dp(64));
        lyricsScroll.addView(lyricsBox);
        heroSlot.addView(lyricsScroll, new FrameLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));

        // 3D Spatial Radar view
        spatialBox = new LinearLayout(ctx);
        spatialBox.setOrientation(LinearLayout.VERTICAL);
        spatialBox.setGravity(Gravity.CENTER);
        spatialBox.setVisibility(View.GONE);
        spatialPad = new AuraWidgets.SpatialPadView(ctx);
        spatialPad.setOnHeadChangeListener(cb::onHeadChange);
        int padSz = Math.min(artSize, dp(250));
        spatialBox.addView(spatialPad, new LinearLayout.LayoutParams(padSz, padSz));

        LinearLayout spBtns = new LinearLayout(ctx);
        spBtns.setOrientation(LinearLayout.HORIZONTAL);
        spBtns.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams sblp = new LinearLayout.LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT);
        sblp.topMargin = dp(14);
        gyroBtn = makeGhostPill(ctx, "Gyro Off");
        gyroBtn.setOnClickListener(v -> cb.onToggleGyro());
        spBtns.addView(gyroBtn);
        TextView recBtn = makeGhostPill(ctx, "Re-center");
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT);
        rlp.leftMargin = dp(10);
        recBtn.setOnClickListener(v -> cb.onRecenterHead());
        spBtns.addView(recBtn, rlp);
        spatialBox.addView(spBtns, sblp);
        heroSlot.addView(spatialBox, new FrameLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT));

        // 3. Track Title, Artist & Interactive Lossless Pill
        LinearLayout metaRow = new LinearLayout(ctx);
        metaRow.setOrientation(LinearLayout.HORIZONTAL);
        metaRow.setGravity(Gravity.CENTER_VERTICAL);

        LinearLayout titleCol = new LinearLayout(ctx);
        titleCol.setOrientation(LinearLayout.VERTICAL);
        titleTv = new TextView(ctx);
        AuraTheme.styleDisplay(titleTv, 21.5f, Color.WHITE);
        titleTv.setMaxLines(1);
        titleTv.setEllipsize(TextUtils.TruncateAt.END);
        titleCol.addView(titleTv);

        artistTv = new TextView(ctx);
        AuraTheme.styleBody(artistTv, 15.5f, 0xB3FFFFFF);
        artistTv.setMaxLines(1);
        artistTv.setEllipsize(TextUtils.TruncateAt.END);
        LinearLayout.LayoutParams arlp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT);
        arlp.topMargin = dp(2);
        titleCol.addView(artistTv, arlp);
        metaRow.addView(titleCol, new LinearLayout.LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f));

        contentCol.addView(metaRow);

        // Lossless badge pill centered like Apple Music
        LinearLayout badgeWrap = new LinearLayout(ctx);
        badgeWrap.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams bwlp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT);
        bwlp.topMargin = dp(12);

        losslessPill = new LinearLayout(ctx);
        losslessPill.setOrientation(LinearLayout.HORIZONTAL);
        losslessPill.setGravity(Gravity.CENTER_VERTICAL);
        losslessPill.setPadding(dp(10), dp(5), dp(11), dp(5));
        losslessPill.setBackground(AuraWidgets.roundRect(0x20FFFFFF, dp(20), 0x28FFFFFF, 1));
        AuraWidgets.attachScalePress(losslessPill, 0.94f);
        losslessPill.setOnClickListener(v -> cb.onOpenSignalPath());
        losslessPill.addView(AuraIcons.view(ctx, AuraIcons.Kind.LOSSLESS, 0xF0FFFFFF, 14));
        losslessPillText = new TextView(ctx);
        AuraTheme.styleTabular(losslessPillText, 10.5f, 0xF0FFFFFF, true);
        LinearLayout.LayoutParams ltlp = new LinearLayout.LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT);
        ltlp.leftMargin = dp(6);
        losslessPill.addView(losslessPillText, ltlp);
        badgeWrap.addView(losslessPill);
        contentCol.addView(badgeWrap, bwlp);

        // Optional hairline L/R meter
        meterView = new AuraWidgets.SleekMeterView(ctx);
        meterView.setVisibility(View.GONE);
        LinearLayout.LayoutParams ml = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(10));
        ml.topMargin = dp(12);
        contentCol.addView(meterView, ml);

        // 4. Scrubber OR sleek waveform
        scrubber = new AuraWidgets.AppleScrubberView(ctx);
        scrubber.setOnSeekListener(new AuraWidgets.AppleScrubberView.OnSeekListener() {
            @Override public void onScrubPreview(float frac) { updateTimeLabels(Math.round(frac * totalFrames)); }
            @Override public void onSeekCommit(float frac) { cb.onSeekFrame(Math.round(frac * totalFrames)); }
        });
        LinearLayout.LayoutParams sclp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(30));
        sclp.topMargin = dp(14);
        contentCol.addView(scrubber, sclp);

        waveform = new AuraWidgets.SleekWaveformView(ctx);
        waveform.setVisibility(View.GONE);
        waveform.setOnSeekListener(frac -> cb.onSeekFrame(Math.round(frac * totalFrames)));
        LinearLayout.LayoutParams wflp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(42));
        wflp.topMargin = dp(10);
        contentCol.addView(waveform, wflp);

        LinearLayout timeRow = new LinearLayout(ctx);
        timeRow.setOrientation(LinearLayout.HORIZONTAL);
        elapsedTv = new TextView(ctx);
        AuraTheme.styleTabular(elapsedTv, 11.5f, 0x99FFFFFF, true);
        elapsedTv.setText("0:00");
        timeRow.addView(elapsedTv, new LinearLayout.LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f));
        remainTv = new TextView(ctx);
        AuraTheme.styleTabular(remainTv, 11.5f, 0x99FFFFFF, true);
        remainTv.setGravity(Gravity.END);
        remainTv.setText("-0:00");
        timeRow.addView(remainTv, new LinearLayout.LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f));
        contentCol.addView(timeRow);

        // 5. Iconic centered Apple Music transport buttons
        LinearLayout tr = new LinearLayout(ctx);
        tr.setOrientation(LinearLayout.HORIZONTAL);
        tr.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams trlp = new LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT);
        trlp.topMargin = dp(18);
        trlp.bottomMargin = dp(20);

        ImageView prevBtn = AuraIcons.view(ctx, AuraIcons.Kind.PREV, Color.WHITE, 34);
        prevBtn.setPadding(dp(12), dp(12), dp(12), dp(12));
        AuraWidgets.attachScalePress(prevBtn, 0.86f);
        prevBtn.setOnClickListener(v -> cb.onPrev());
        tr.addView(prevBtn, new LinearLayout.LayoutParams(dp(64), dp(64)));

        playPauseIcon = AuraIcons.view(ctx, AuraIcons.Kind.PLAY, Color.WHITE, 46);
        playPauseIcon.setPadding(dp(12), dp(12), dp(12), dp(12));
        AuraWidgets.attachScalePress(playPauseIcon, 0.86f);
        playPauseIcon.setOnClickListener(v -> cb.onTogglePlay());
        LinearLayout.LayoutParams pplp = new LinearLayout.LayoutParams(dp(78), dp(78));
        pplp.leftMargin = dp(26);
        pplp.rightMargin = dp(26);
        tr.addView(playPauseIcon, pplp);

        ImageView nextBtn = AuraIcons.view(ctx, AuraIcons.Kind.NEXT, Color.WHITE, 34);
        nextBtn.setPadding(dp(12), dp(12), dp(12), dp(12));
        AuraWidgets.attachScalePress(nextBtn, 0.86f);
        nextBtn.setOnClickListener(v -> cb.onNext());
        tr.addView(nextBtn, new LinearLayout.LayoutParams(dp(64), dp(64)));
        contentCol.addView(tr, trlp);

        // 6. Clean Bottom Utility Bar (Lyrics | Spatial | Wave | Meter | Signal Path)
        LinearLayout util = new LinearLayout(ctx);
        util.setOrientation(LinearLayout.HORIZONTAL);
        util.setGravity(Gravity.CENTER);

        actLyrics = makeUtilBtn(ctx, AuraIcons.Kind.LYRICS, () -> setHeroMode(heroMode == HERO_LYRICS ? HERO_ART : HERO_LYRICS));
        actSpatial = makeUtilBtn(ctx, AuraIcons.Kind.SPATIAL, () -> setHeroMode(heroMode == HERO_SPATIAL ? HERO_ART : HERO_SPATIAL));
        actWave = makeUtilBtn(ctx, AuraIcons.Kind.WAVE, () -> {
            showWaveform = !showWaveform;
            scrubber.setVisibility(showWaveform ? View.GONE : View.VISIBLE);
            waveform.setVisibility(showWaveform ? View.VISIBLE : View.GONE);
            refreshUtilStates();
        });
        actMeter = makeUtilBtn(ctx, AuraIcons.Kind.METER, () -> {
            showMeter = !showMeter;
            meterView.setVisibility(showMeter ? View.VISIBLE : View.GONE);
            refreshUtilStates();
        });
        actOutput = makeUtilBtn(ctx, AuraIcons.Kind.SLIDERS, cb::onOpenSignalPath);

        View[] utils = {actLyrics, actSpatial, actWave, actMeter, actOutput};
        for (int i = 0; i < utils.length; i++) {
            LinearLayout.LayoutParams ulp = new LinearLayout.LayoutParams(0, dp(44), 1f);
            util.addView(utils[i], ulp);
        }
        contentCol.addView(util);
        refreshUtilStates();
    }

    public void applyInsets(int topPx, int botPx) {
        contentCol.setPadding(dp(24), topPx + dp(10), dp(24), botPx + dp(16));
    }

    public boolean isOpen() { return isOpen; }

    public void show() {
        if (isOpen) return;
        isOpen = true;
        setVisibility(View.VISIBLE);
        setTranslationY(getHeight() > 0 ? getHeight() : AuraTheme.dp(getContext(), 700));
        setAlpha(0f);
        animate().translationY(0f).alpha(1f).setDuration(320).setInterpolator(new DecelerateInterpolator(2.0f)).start();
    }

    public void dismiss() {
        if (!isOpen) return;
        isOpen = false;
        animate().translationY(getHeight() > 0 ? getHeight() : AuraTheme.dp(getContext(), 700))
                .alpha(0f).setDuration(240).setInterpolator(new DecelerateInterpolator(1.6f))
                .withEndAction(() -> {
                    setVisibility(View.GONE);
                    setTranslationY(0f);
                    setAlpha(1f);
                    cb.onDismiss();
                }).start();
    }

    public void setTrack(JSONObject info, String filePath, Bitmap art, String outputMode, boolean spatialMaster, boolean gyroEnabled) {
        if (info == null) return;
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

        String badge = isDsd
                ? ("DSD1 · " + AuraLibrary.fmtRate(sr))
                : (outputMode.replace(" · ", "  ·  "));
        losslessPillText.setText(badge);

        int[] pal = AuraTheme.extractPalette(art, filePath);
        artCard.setArtwork(art, pal, isDsd);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            artCard.setOutlineSpotShadowColor(AuraTheme.withAlpha(pal[0], 170));
            artCard.setOutlineAmbientShadowColor(AuraTheme.withAlpha(pal[1], 140));
        }

        String bgKey = filePath + "|" + (art != null ? art.hashCode() : 0);
        if (!bgKey.equals(lastBgKey)) {
            lastBgKey = bgKey;
            Bitmap wall = AuraTheme.makeAmbientWallpaper(art, pal, true);
            backdropView.setImageDrawable(new BitmapDrawable(getResources(), wall));
        }

        waveform.setPeaks(MediaPlaybackService.parsePeaks(info));
        waveform.setColors(Color.WHITE, 0x3DFFFFFF);
        buildLyrics(info);
        gyroBtn.setText(gyroEnabled ? "Gyro On" : "Gyro Off");
        gyroBtn.setBackground(AuraWidgets.roundRect(gyroEnabled ? 0x55FFFFFF : 0x20FFFFFF, dp(20), 0x30FFFFFF, 1));
        if (spatialMaster && heroMode == HERO_ART) {
            // Leave artwork visible by default; user can tap Spatial icon anytime
        }
    }

    public void setGyroEnabled(boolean enabled) {
        this.gyroOn = enabled;
        gyroBtn.setText(enabled ? "Gyro On" : "Gyro Off");
        gyroBtn.setBackground(AuraWidgets.roundRect(enabled ? 0x55FFFFFF : 0x20FFFFFF, dp(20), 0x30FFFFFF, 1));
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
            playPauseIcon.setImageDrawable(AuraIcons.make(
                    getContext(), playing ? AuraIcons.Kind.PAUSE : AuraIcons.Kind.PLAY, Color.WHITE, 46));
            float targetScale = playing ? 1.0f : 0.89f;
            artCard.animate().scaleX(targetScale).scaleY(targetScale).setDuration(300)
                    .setInterpolator(new OvershootInterpolator(playing ? 1.1f : 0.4f)).start();
        }
        float frac = totalFrames > 0 ? Math.max(0f, Math.min(1f, (float) posFrame / totalFrames)) : 0f;
        scrubber.setProgress(frac);
        waveform.setProgress(frac);
        updateTimeLabels(posFrame);
        if (showMeter) meterView.setLevels(playing ? peakL : 0f, playing ? peakR : 0f);
        if (underruns > 0) {
            losslessPillText.setText(outputMode + "  ·  " + underruns + " drop");
            losslessPill.setBackground(AuraWidgets.roundRect(0x44FF5E6C, dp(20), 0x88FF5E6C, 1));
        } else {
            losslessPillText.setText(outputMode);
            losslessPill.setBackground(AuraWidgets.roundRect(0x20FFFFFF, dp(20), 0x28FFFFFF, 1));
        }
        updateActiveLyric(posFrame);
    }

    private void updateTimeLabels(long posFrame) {
        if (srcSr <= 0) return;
        double el = (double) posFrame / srcSr;
        double rem = Math.max(0.0, (double) (totalFrames - posFrame) / srcSr);
        elapsedTv.setText(AuraLibrary.fmtTime(el));
        remainTv.setText("-" + AuraLibrary.fmtTime(rem));
    }

    private void setHeroMode(int mode) {
        this.heroMode = mode;
        artCard.setVisibility(mode == HERO_ART ? View.VISIBLE : View.GONE);
        lyricsScroll.setVisibility(mode == HERO_LYRICS ? View.VISIBLE : View.GONE);
        spatialBox.setVisibility(mode == HERO_SPATIAL ? View.VISIBLE : View.GONE);
        refreshUtilStates();
    }

    private void refreshUtilStates() {
        tintUtil(actLyrics, heroMode == HERO_LYRICS);
        tintUtil(actSpatial, heroMode == HERO_SPATIAL);
        tintUtil(actWave, showWaveform);
        tintUtil(actMeter, showMeter);
        tintUtil(actOutput, false);
    }

    private void tintUtil(View wrap, boolean active) {
        wrap.setBackground(active ? AuraWidgets.roundRect(0x36FFFFFF, dp(14), 0, 0) : null);
        if (wrap instanceof FrameLayout && ((FrameLayout) wrap).getChildCount() > 0) {
            View child = ((FrameLayout) wrap).getChildAt(0);
            if (child instanceof ImageView && ((ImageView) child).getDrawable() instanceof AuraIcons.IconDrawable) {
                ((AuraIcons.IconDrawable) ((ImageView) child).getDrawable()).setTintColor(active ? Color.WHITE : 0x99FFFFFF);
            }
        }
    }

    private void buildLyrics(JSONObject info) {
        lyricsBox.removeAllViews();
        lyricLineViews.clear();
        lyricLineFrames.clear();
        activeLyricIdx = -1;

        JSONArray lyr = info.optJSONArray("lyrics");
        if (lyr == null || lyr.length() == 0) {
            TextView empty = new TextView(getContext());
            AuraTheme.styleDisplay(empty, 20, 0x80FFFFFF);
            empty.setText("No synced lyrics embedded in this .aura file.");
            empty.setGravity(Gravity.CENTER);
            empty.setPadding(dp(16), dp(64), dp(16), dp(16));
            lyricsBox.addView(empty);
            return;
        }
        for (int i = 0; i < lyr.length(); i++) {
            JSONObject obj = lyr.optJSONObject(i);
            if (obj == null) continue;
            final long frame = obj.optLong("frame", 0);
            TextView tv = new TextView(getContext());
            AuraTheme.styleDisplay(tv, 22, 0x62FFFFFF);
            tv.setText(obj.optString("text", ""));
            tv.setLineSpacing(dp(4), 1.0f);
            tv.setPadding(dp(4), dp(10), dp(4), dp(10));
            tv.setOnClickListener(v -> cb.onSeekFrame(frame));
            lyricsBox.addView(tv);
            lyricLineViews.add(tv);
            lyricLineFrames.add(frame);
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
        for (int i = 0; i < lyricLineViews.size(); i++) {
            TextView tv = lyricLineViews.get(i);
            boolean active = (i == idx);
            tv.setTextColor(active ? Color.WHITE : 0x5EFFFFFF);
            tv.animate().scaleX(active ? 1.0f : 0.97f).scaleY(active ? 1.0f : 0.97f).setDuration(180).start();
        }
        if (heroMode == HERO_LYRICS) {
            final View target = lyricLineViews.get(idx);
            lyricsScroll.post(() -> {
                int y = Math.max(0, target.getTop() - lyricsScroll.getHeight() / 3);
                lyricsScroll.smoothScrollTo(0, y);
            });
        }
    }

    private View makeUtilBtn(Context ctx, AuraIcons.Kind kind, Runnable action) {
        FrameLayout f = new FrameLayout(ctx);
        ImageView iv = AuraIcons.view(ctx, kind, 0xA8FFFFFF, 21);
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(dp(22), dp(22));
        lp.gravity = Gravity.CENTER;
        f.addView(iv, lp);
        AuraWidgets.attachScalePress(f, 0.88f);
        f.setOnClickListener(v -> action.run());
        return f;
    }

    private TextView makeGhostPill(Context ctx, String label) {
        TextView tv = new TextView(ctx);
        AuraTheme.styleHeading(tv, 12.5f, Color.WHITE);
        tv.setText(label);
        tv.setPadding(dp(16), dp(8), dp(16), dp(8));
        tv.setBackground(AuraWidgets.roundRect(0x20FFFFFF, dp(20), 0x30FFFFFF, 1));
        AuraWidgets.attachScalePress(tv, 0.94f);
        return tv;
    }

    private int dp(float v) { return AuraTheme.dp(getContext(), v); }
}
