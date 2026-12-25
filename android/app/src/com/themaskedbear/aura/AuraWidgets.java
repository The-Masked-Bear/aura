package com.themaskedbear.aura;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.Rect;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.drawable.GradientDrawable;
import android.util.LruCache;
import android.view.MotionEvent;
import android.view.View;
import android.view.animation.OvershootInterpolator;

/**
 * Material 3 Expressive custom Canvas widgets:
 * - Signature animated squiggly WavyProgressView (mini-player top edge & Now Playing seekbar)
 * - Straight ExpressiveSliderView with vertical pill thumb & end dot (live media volume)
 * - Chunky CheckToggleView switch (sage-mint track + dark checkmark knob)
 * - ArtworkView with full-bleed / rounded clipping & cached organic fallback art
 * - Connected corner helper for Expressive segmented button & grouped card stacks
 */
public final class AuraWidgets {
    private static final OvershootInterpolator SPRING = new OvershootInterpolator(1.15f);
    private static final LruCache<String, Bitmap> ORGANIC_CACHE = new LruCache<>(24);

    private AuraWidgets() {}

    public static GradientDrawable roundRect(int fill, float radiusPx, int strokeColor, int strokePx) {
        GradientDrawable d = new GradientDrawable();
        d.setShape(GradientDrawable.RECTANGLE);
        d.setCornerRadius(radiusPx);
        d.setColor(fill);
        if (strokePx > 0) d.setStroke(strokePx, strokeColor);
        return d;
    }

    /** Asymmetric rounded corners for M3 Expressive grouped cards & connected pill pairs. */
    public static GradientDrawable roundCorners(int fill, float tl, float tr, float br, float bl,
                                                int strokeColor, int strokePx) {
        GradientDrawable d = new GradientDrawable();
        d.setShape(GradientDrawable.RECTANGLE);
        d.setCornerRadii(new float[]{tl, tl, tr, tr, br, br, bl, bl});
        d.setColor(fill);
        if (strokePx > 0) d.setStroke(strokePx, strokeColor);
        return d;
    }

    public static GradientDrawable circle(int fill, int strokeColor, int strokePx) {
        GradientDrawable d = new GradientDrawable();
        d.setShape(GradientDrawable.OVAL);
        d.setColor(fill);
        if (strokePx > 0) d.setStroke(strokePx, strokeColor);
        return d;
    }

    /** Tactile spring press feedback on tap (0.94 -> 1.00). */
    public static void attachScalePress(View v, float pressedScale) {
        v.setOnTouchListener((view, e) -> {
            if (!view.isEnabled()) return false;
            int a = e.getActionMasked();
            if (a == MotionEvent.ACTION_DOWN) {
                view.animate().scaleX(pressedScale).scaleY(pressedScale).setDuration(75).setInterpolator(null).start();
            } else if (a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_CANCEL) {
                view.animate().scaleX(1f).scaleY(1f).setDuration(180).setInterpolator(SPRING).start();
            }
            return false;
        });
    }

    private static Bitmap getOrganicCover(AuraTheme.TonalScheme scheme, int sizePx) {
        int qSize = Math.max(128, Math.min(384, sizePx));
        String key = scheme.seedA + ":" + scheme.seedB + ":" + qSize;
        Bitmap cached = ORGANIC_CACHE.get(key);
        if (cached != null && !cached.isRecycled()) return cached;
        Bitmap created = AuraTheme.makeOrganicCover(scheme, qSize);
        ORGANIC_CACHE.put(key, created);
        return created;
    }

    /**
     * Rounded or full-bleed artwork view using organic scalloped abstract art
     * whenever a track has no embedded cover art.
     */
    public static final class ArtworkView extends View {
        private Bitmap art;
        private AuraTheme.TonalScheme scheme = AuraTheme.deriveTonal(null, "aura");
        private float radiusPx;
        private int fallbackSizePx;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
        private final Paint rim = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path clip = new Path();
        private final RectF box = new RectF();
        private final Rect srcR = new Rect();
        private boolean showRim;

        public ArtworkView(Context ctx, float radiusDp, int fallbackSizeDp, boolean showRim) {
            super(ctx);
            this.radiusPx = AuraTheme.dp(ctx, radiusDp);
            this.fallbackSizePx = AuraTheme.dp(ctx, fallbackSizeDp);
            this.showRim = showRim;
            rim.setStyle(Paint.Style.STROKE);
            rim.setColor(0x18FFFFFF);
            rim.setStrokeWidth(Math.max(1f, ctx.getResources().getDisplayMetrics().density * 0.7f));
        }

        public void setArtwork(Bitmap bmp, AuraTheme.TonalScheme scheme) {
            this.art = bmp;
            if (scheme != null) this.scheme = scheme;
            invalidate();
        }

        public void setCornerRadiusDp(float dp) {
            this.radiusPx = AuraTheme.dp(getContext(), dp);
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;

            box.set(0, 0, w, h);
            boolean clipRound = radiusPx > 0.5f;
            if (clipRound) {
                clip.reset();
                clip.addRoundRect(box, radiusPx, radiusPx, Path.Direction.CW);
                c.save();
                c.clipPath(clip);
            }

            Bitmap drawBmp = (art != null && !art.isRecycled()) ? art : getOrganicCover(scheme, fallbackSizePx);
            if (drawBmp != null && !drawBmp.isRecycled()) {
                int bw = drawBmp.getWidth(), bh = drawBmp.getHeight();
                float tr = (float) w / h;
                float br = (float) bw / Math.max(1, bh);
                if (br > tr) {
                    int cw = Math.round(bh * tr);
                    int x0 = (bw - cw) / 2;
                    srcR.set(x0, 0, x0 + cw, bh);
                } else {
                    int ch = Math.round(bw / tr);
                    int y0 = (bh - ch) / 2;
                    srcR.set(0, y0, bw, y0 + ch);
                }
                c.drawBitmap(drawBmp, srcR, box, paint);
            } else {
                c.drawColor(scheme.seedA);
            }

            if (clipRound) {
                c.restore();
                if (showRim) {
                    float inset = rim.getStrokeWidth() / 2f;
                    box.set(inset, inset, w - inset, h - inset);
                    c.drawRoundRect(box, radiusPx, radiusPx, rim);
                }
            }
        }
    }

    /**
     * Animated Material 3 Expressive wavy progress bar.
     * - miniMode: ultra-slim top-edge progress line on the docked mini-player (no thumb).
     * - scrubberMode: interactive drag-to-seek bar with vertical pill thumb & end dot.
     * Ripples smoothly while playing; flattens gently to a crisp line when paused.
     */
    public static final class WavyProgressView extends View {
        public interface OnSeekListener {
            void onScrubPreview(float frac);
            void onSeekCommit(float frac);
        }

        private final boolean interactive;
        private float progress = 0f;
        private boolean playing = false;
        private boolean dragging = false;
        private float waveAmpFactor = 0f;
        private float phase = 0f;
        private long lastFrameNs = 0L;
        private int activeColor = AuraTheme.DARK_PRIMARY;
        private int trackColor = 0x3DFFFFFF;
        private OnSeekListener listener;

        private final Paint activePaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint trackPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint thumbPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path wavePath = new Path();
        private final RectF rf = new RectF();

        private final Runnable ticker = new Runnable() {
            @Override public void run() {
                if (!isShown() || getWindowVisibility() != View.VISIBLE) {
                    lastFrameNs = 0L;
                    return;
                }
                long now = System.nanoTime();
                float dt = lastFrameNs == 0L ? 0.016f : Math.min(0.05f, (now - lastFrameNs) / 1_000_000_000f);
                lastFrameNs = now;

                float targetAmp = (playing && !dragging) ? 1f : 0f;
                waveAmpFactor += (targetAmp - waveAmpFactor) * Math.min(1f, dt * 8f);
                if (Math.abs(targetAmp - waveAmpFactor) < 0.01f) waveAmpFactor = targetAmp;
                if (waveAmpFactor > 0.01f) {
                    phase += dt * 4.2f;
                }
                invalidate();
                if (playing || waveAmpFactor > 0.01f) {
                    postOnAnimation(this);
                } else {
                    lastFrameNs = 0L;
                }
            }
        };

        public WavyProgressView(Context ctx, boolean interactive) {
            super(ctx);
            this.interactive = interactive;
            activePaint.setStyle(Paint.Style.STROKE);
            activePaint.setStrokeCap(Paint.Cap.ROUND);
            activePaint.setStrokeJoin(Paint.Join.ROUND);
            activePaint.setStrokeWidth(AuraTheme.dp(ctx, interactive ? 3.5f : 2.6f));

            trackPaint.setStyle(Paint.Style.STROKE);
            trackPaint.setStrokeCap(Paint.Cap.ROUND);
            trackPaint.setStrokeWidth(AuraTheme.dp(ctx, interactive ? 3.5f : 2.2f));
        }

        public void setOnSeekListener(OnSeekListener l) { this.listener = l; }

        public void setColors(int active, int track) {
            this.activeColor = active;
            this.trackColor = track;
            invalidate();
        }

        public void setProgress(float frac) {
            if (dragging) return;
            float clamped = Math.max(0f, Math.min(1f, frac));
            if (Math.abs(clamped - this.progress) < 0.0005f) return;
            this.progress = clamped;
            if (!playing && waveAmpFactor <= 0.01f) {
                invalidate();
            }
        }

        public void setPlaying(boolean playing) {
            if (this.playing == playing) return;
            this.playing = playing;
            if (isShown()) {
                removeCallbacks(ticker);
                lastFrameNs = 0L;
                postOnAnimation(ticker);
            }
        }

        @Override
        protected void onAttachedToWindow() {
            super.onAttachedToWindow();
            if (playing) {
                removeCallbacks(ticker);
                lastFrameNs = 0L;
                postOnAnimation(ticker);
            }
        }

        @Override
        protected void onDetachedFromWindow() {
            removeCallbacks(ticker);
            lastFrameNs = 0L;
            super.onDetachedFromWindow();
        }

        @Override
        protected void onVisibilityChanged(View changedView, int visibility) {
            super.onVisibilityChanged(changedView, visibility);
            if (visibility == View.VISIBLE && playing) {
                removeCallbacks(ticker);
                lastFrameNs = 0L;
                postOnAnimation(ticker);
            } else if (visibility != View.VISIBLE) {
                removeCallbacks(ticker);
                lastFrameNs = 0L;
            }
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;

            float padX = interactive ? AuraTheme.dp(getContext(), 6) : 0f;
            float usableW = Math.max(1f, w - padX * 2f);
            float cy = h / 2f;
            float thumbX = padX + usableW * progress;
            float thumbGap = interactive ? AuraTheme.dp(getContext(), 8) : 0f;

            // Unplayed flat track
            trackPaint.setColor(trackColor);
            float trackStart = interactive ? Math.min(padX + usableW, thumbX + thumbGap) : thumbX;
            float trackEnd = padX + usableW;
            if (trackEnd > trackStart + 1f) {
                c.drawLine(trackStart, cy, trackEnd, cy, trackPaint);
            }
            // Tiny M3 Expressive end dot
            if (interactive && progress < 0.985f) {
                thumbPaint.setColor(activeColor);
                c.drawCircle(trackEnd - AuraTheme.dp(getContext(), 1.5f), cy,
                        AuraTheme.dp(getContext(), 2.0f), thumbPaint);
            }

            // Played squiggly sine wave segment
            float waveEnd = interactive ? Math.max(padX, thumbX - thumbGap) : thumbX;
            if (waveEnd > padX + 0.5f) {
                activePaint.setColor(activeColor);
                float maxAmp = AuraTheme.dp(getContext(), interactive ? 3.8f : 1.75f);
                float amp = maxAmp * waveAmpFactor;
                float wavelength = AuraTheme.dp(getContext(), interactive ? 26f : 18f);
                float step = Math.max(2f, AuraTheme.dp(getContext(), 2.0f));
                if (amp < 0.15f) {
                    c.drawLine(padX, cy, waveEnd, cy, activePaint);
                } else {
                    wavePath.reset();
                    boolean first = true;
                    for (float x = padX; x <= waveEnd; x += step) {
                        float edgeFade = 1f;
                        if (waveEnd - x < 10f) edgeFade = Math.max(0f, (waveEnd - x) / 10f);
                        float y = cy + (float) Math.sin(((x - padX) / wavelength) * Math.PI * 2.0 - phase) * amp * edgeFade;
                        if (first) {
                            wavePath.moveTo(x, y);
                            first = false;
                        } else {
                            wavePath.lineTo(x, y);
                        }
                    }
                    wavePath.lineTo(waveEnd, cy);
                    c.drawPath(wavePath, activePaint);
                }
            }

            // Crisp M3 Expressive vertical pill thumb
            if (interactive) {
                float tw = AuraTheme.dp(getContext(), dragging ? 5.2f : 4.0f);
                float th = AuraTheme.dp(getContext(), dragging ? 26f : 21f);
                thumbPaint.setColor(activeColor);
                rf.set(thumbX - tw / 2f, cy - th / 2f, thumbX + tw / 2f, cy + th / 2f);
                c.drawRoundRect(rf, tw / 2f, tw / 2f, thumbPaint);
            }
        }

        @Override
        public boolean onTouchEvent(MotionEvent e) {
            if (!interactive) return false;
            int a = e.getActionMasked();
            float padX = AuraTheme.dp(getContext(), 6);
            float usableW = Math.max(1f, getWidth() - padX * 2f);
            if (a == MotionEvent.ACTION_DOWN || a == MotionEvent.ACTION_MOVE
                    || a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_CANCEL) {
                if (getParent() != null) getParent().requestDisallowInterceptTouchEvent(true);
                dragging = (a == MotionEvent.ACTION_DOWN || a == MotionEvent.ACTION_MOVE);
                float frac = Math.max(0f, Math.min(1f, (e.getX() - padX) / usableW));
                progress = frac;
                postOnAnimation(ticker);
                invalidate();
                if (listener != null) {
                    if (dragging) listener.onScrubPreview(frac);
                    else if (a == MotionEvent.ACTION_UP) listener.onSeekCommit(frac);
                }
                return true;
            }
            return super.onTouchEvent(e);
        }
    }

    /** Straight M3 Expressive slider with vertical pill thumb & end dot (for real media volume). */
    public static final class ExpressiveSliderView extends View {
        public interface OnValueChangeListener {
            void onChange(float frac, boolean fromUser);
        }

        private float value = 0.5f;
        private boolean dragging = false;
        private int activeColor = AuraTheme.DARK_PRIMARY;
        private int trackColor = 0x33FFFFFF;
        private OnValueChangeListener listener;
        private final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF rf = new RectF();

        public ExpressiveSliderView(Context ctx) { super(ctx); }

        public void setOnValueChangeListener(OnValueChangeListener l) { this.listener = l; }

        public void setColors(int active, int track) {
            this.activeColor = active;
            this.trackColor = track;
            invalidate();
        }

        public void setValue(float frac) {
            if (dragging) return;
            this.value = Math.max(0f, Math.min(1f, frac));
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;

            float padX = AuraTheme.dp(getContext(), 6);
            float usableW = Math.max(1f, w - padX * 2f);
            float cy = h / 2f;
            float barH = AuraTheme.dp(getContext(), 5.5f);
            float rad = barH / 2f;
            float thumbX = padX + usableW * value;
            float gap = AuraTheme.dp(getContext(), 6.5f);

            // Active left bar
            if (thumbX - gap > padX + 2f) {
                p.setColor(activeColor);
                rf.set(padX, cy - barH / 2f, thumbX - gap, cy + barH / 2f);
                c.drawRoundRect(rf, rad, rad, p);
            }

            // Inactive right bar
            if (thumbX + gap < padX + usableW - 2f) {
                p.setColor(trackColor);
                rf.set(thumbX + gap, cy - barH / 2f, padX + usableW, cy + barH / 2f);
                c.drawRoundRect(rf, rad, rad, p);
            }

            // End dot
            if (value < 0.985f) {
                p.setColor(activeColor);
                c.drawCircle(padX + usableW - AuraTheme.dp(getContext(), 2.2f), cy,
                        AuraTheme.dp(getContext(), 1.8f), p);
            }

            // Vertical pill thumb
            float tw = AuraTheme.dp(getContext(), dragging ? 5f : 4f);
            float th = AuraTheme.dp(getContext(), dragging ? 23f : 19f);
            p.setColor(activeColor);
            rf.set(thumbX - tw / 2f, cy - th / 2f, thumbX + tw / 2f, cy + th / 2f);
            c.drawRoundRect(rf, tw / 2f, tw / 2f, p);
        }

        @Override
        public boolean onTouchEvent(MotionEvent e) {
            int a = e.getActionMasked();
            float padX = AuraTheme.dp(getContext(), 6);
            float usableW = Math.max(1f, getWidth() - padX * 2f);
            if (a == MotionEvent.ACTION_DOWN || a == MotionEvent.ACTION_MOVE
                    || a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_CANCEL) {
                if (getParent() != null) getParent().requestDisallowInterceptTouchEvent(true);
                dragging = (a == MotionEvent.ACTION_DOWN || a == MotionEvent.ACTION_MOVE);
                value = Math.max(0f, Math.min(1f, (e.getX() - padX) / usableW));
                invalidate();
                if (listener != null) listener.onChange(value, true);
                return true;
            }
            return super.onTouchEvent(e);
        }
    }

    /** M3 Expressive switch (52x32dp with crisp checkmark inside knob when ON). */
    public static final class CheckToggleView extends View {
        private boolean checked;
        private boolean dark = true;
        private int primary = AuraTheme.DARK_PRIMARY;
        private int onPrimary = AuraTheme.DARK_ON_PRIM;
        private final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint stroke = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path checkPath = new Path();
        private final RectF rf = new RectF();

        public CheckToggleView(Context ctx, boolean checked) {
            super(ctx);
            this.checked = checked;
            stroke.setStyle(Paint.Style.STROKE);
            stroke.setStrokeCap(Paint.Cap.ROUND);
            stroke.setStrokeJoin(Paint.Join.ROUND);
        }

        public void setState(boolean checked, boolean dark, int primary, int onPrimary) {
            this.checked = checked;
            this.dark = dark;
            this.primary = primary;
            this.onPrimary = onPrimary;
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;
            float r = h / 2f;
            float sw = AuraTheme.dp(getContext(), 2f);

            if (checked) {
                p.setColor(primary);
                rf.set(0, 0, w, h);
                c.drawRoundRect(rf, r, r, p);

                float kr = r - AuraTheme.dp(getContext(), 3.8f);
                float cx = w - r;
                p.setColor(dark ? onPrimary : Color.WHITE);
                c.drawCircle(cx, r, kr, p);

                // Crisp checkmark inside knob
                stroke.setColor(dark ? primary : primary);
                stroke.setStrokeWidth(AuraTheme.dp(getContext(), 2.0f));
                checkPath.reset();
                float s = kr * 0.56f;
                checkPath.moveTo(cx - s * 0.85f, r + s * 0.05f);
                checkPath.lineTo(cx - s * 0.18f, r + s * 0.68f);
                checkPath.lineTo(cx + s * 0.88f, r - s * 0.58f);
                c.drawPath(checkPath, stroke);
            } else {
                p.setColor(dark ? 0xFF282D25 : 0xFFE2E7DC);
                rf.set(sw / 2f, sw / 2f, w - sw / 2f, h - sw / 2f);
                c.drawRoundRect(rf, r, r, p);

                stroke.setColor(dark ? AuraTheme.DARK_OUTLINE : AuraTheme.LIGHT_OUTLINE);
                stroke.setStrokeWidth(sw);
                c.drawRoundRect(rf, r, r, stroke);

                float kr = AuraTheme.dp(getContext(), 8.0f);
                p.setColor(dark ? 0xFF91998C : 0xFF6B7567);
                c.drawCircle(r, r, kr, p);
            }
        }
    }

    /** Ultra-thin dual-channel studio peak hairline meter (L / R). */
    public static final class SleekMeterView extends View {
        private float peakL = 0f, peakR = 0f, holdL = 0f, holdR = 0f;
        private int accent = AuraTheme.DARK_PRIMARY;
        private final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF rf = new RectF();

        public SleekMeterView(Context ctx) { super(ctx); }

        public void setAccent(int accent) { this.accent = accent; }

        public void setLevels(float l, float r) {
            this.peakL = Math.max(0f, Math.min(1f, l));
            this.peakR = Math.max(0f, Math.min(1f, r));
            holdL = Math.max(this.peakL, holdL * 0.94f);
            holdR = Math.max(this.peakR, holdR * 0.94f);
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;
            float gap = AuraTheme.dp(getContext(), 4);
            float rh = Math.max(2f, (h - gap) / 2f);
            drawChannel(c, 0f, w, rh, peakL, holdL);
            drawChannel(c, rh + gap, w, rh, peakR, holdR);
        }

        private void drawChannel(Canvas c, float top, int w, float rh, float v, float hold) {
            float rad = rh / 2f;
            p.setShader(null);
            p.setColor(0x22FFFFFF);
            rf.set(0, top, w, top + rh);
            c.drawRoundRect(rf, rad, rad, p);

            float norm = v > 0.002f ? (float) Math.max(0.0, Math.min(1.0, (20.0 * Math.log10(v) + 48.0) / 48.0)) : 0f;
            if (norm > 0.01f) {
                p.setShader(new LinearGradient(0, 0, w, 0,
                        new int[]{accent, accent, 0xFFFBBF24, 0xFFEF6C66},
                        new float[]{0f, 0.72f, 0.89f, 1f}, Shader.TileMode.CLAMP));
                rf.set(0, top, Math.max(rh, w * norm), top + rh);
                c.drawRoundRect(rf, rad, rad, p);
                p.setShader(null);
            }
            float hnorm = hold > 0.002f ? (float) Math.max(0.0, Math.min(1.0, (20.0 * Math.log10(hold) + 48.0) / 48.0)) : 0f;
            if (hnorm > 0.04f) {
                float hx = Math.min(w - rh, w * hnorm);
                p.setColor(0xE6FFFFFF);
                c.drawCircle(hx, top + rh / 2f, rad * 1.05f, p);
            }
        }
    }

    /** Crisp animated 3-bar equalizer indicator for the active track. */
    public static final class EqBarsView extends View {
        private int color = AuraTheme.DARK_PRIMARY;
        private boolean playing = false;
        private float phase = 0f;
        private final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF rf = new RectF();

        public EqBarsView(Context ctx) { super(ctx); }

        public void setState(int color, boolean playing) {
            this.color = color;
            this.playing = playing;
            invalidate();
        }

        public void tick() {
            if (!playing) return;
            phase += 0.22f;
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;
            p.setColor(color);
            float bw = Math.max(2f, w / 5.2f);
            float gap = (w - bw * 3) / 2f;
            float[] f = playing
                    ? new float[]{
                            0.35f + 0.55f * (float) Math.abs(Math.sin(phase)),
                            0.35f + 0.60f * (float) Math.abs(Math.sin(phase + 1.3f)),
                            0.30f + 0.55f * (float) Math.abs(Math.sin(phase + 2.5f))
                    }
                    : new float[]{0.35f, 0.55f, 0.4f};
            for (int i = 0; i < 3; i++) {
                float bh = Math.max(bw, h * f[i]);
                float x = i * (bw + gap);
                rf.set(x, h - bh, x + bw, h);
                c.drawRoundRect(rf, bw / 2f, bw / 2f, p);
            }
        }
    }

    /** Rounded horizontal progress bar for batch conversion & integrity checks. */
    public static final class SleekProgressView extends View {
        private float frac = 0f;
        private int trackColor = 0x22FFFFFF;
        private int fillColor = AuraTheme.DARK_PRIMARY;
        private final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF rf = new RectF();

        public SleekProgressView(Context ctx) { super(ctx); }

        public void setState(float fraction, int trackColor, int fillColor) {
            this.frac = Math.max(0f, Math.min(1f, fraction));
            this.trackColor = trackColor;
            this.fillColor = fillColor;
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;
            float r = h / 2f;
            p.setColor(trackColor);
            rf.set(0, 0, w, h);
            c.drawRoundRect(rf, r, r, p);
            if (frac > 0f) {
                p.setColor(fillColor);
                rf.set(0, 0, Math.max(h, w * frac), h);
                c.drawRoundRect(rf, r, r, p);
            }
        }
    }

    /** Refined translucent 3D spatial head-tracking radar pad tinted to the track's pastel palette. */
    public static final class SpatialPadView extends View {
        public interface OnHeadChangeListener {
            void onHeadChange(float yawDeg, float pitchDeg);
        }

        private float yawDeg = 0f, pitchDeg = 0f;
        private long lastTap = 0;
        private int accent = AuraTheme.DARK_PRIMARY;
        private OnHeadChangeListener listener;
        private final Paint bg = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint line = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint txt = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint dot = new Paint(Paint.ANTI_ALIAS_FLAG);

        public SpatialPadView(Context ctx) {
            super(ctx);
            line.setStyle(Paint.Style.STROKE);
            line.setStrokeWidth(Math.max(1f, ctx.getResources().getDisplayMetrics().density));
            txt.setTextSize(AuraTheme.dp(ctx, 10));
            txt.setTextAlign(Paint.Align.CENTER);
        }

        public void setOnHeadChangeListener(OnHeadChangeListener l) { this.listener = l; }
        public void setAccent(int accent) { this.accent = accent; invalidate(); }

        public void setAngles(float yaw, float pitch) {
            this.yawDeg = Math.max(-180f, Math.min(180f, yaw));
            this.pitchDeg = Math.max(-75f, Math.min(75f, pitch));
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            float cx = w / 2f, cy = h / 2f;
            float r = Math.min(w, h) * 0.42f;

            bg.setColor(0x28000000);
            c.drawCircle(cx, cy, r, bg);
            line.setColor(0x40FFFFFF);
            c.drawCircle(cx, cy, r, line);
            line.setColor(0x22FFFFFF);
            c.drawCircle(cx, cy, r * 0.65f, line);
            c.drawCircle(cx, cy, r * 0.32f, line);
            c.drawLine(cx - r, cy, cx + r, cy, line);
            c.drawLine(cx, cy - r, cx, cy + r, line);

            txt.setColor(0xAAFFFFFF);
            c.drawText("F", cx, cy - r + AuraTheme.dp(getContext(), 12), txt);
            c.drawText("B", cx, cy + r - AuraTheme.dp(getContext(), 5), txt);
            c.drawText("L", cx - r + AuraTheme.dp(getContext(), 10), cy + AuraTheme.dp(getContext(), 3.5f), txt);
            c.drawText("R", cx + r - AuraTheme.dp(getContext(), 10), cy + AuraTheme.dp(getContext(), 3.5f), txt);

            double rad = Math.toRadians(yawDeg);
            float scale = 1f - Math.min(0.65f, Math.abs(pitchDeg) / 110f);
            float tx = cx + (float) Math.sin(rad) * r * scale;
            float ty = cy - (float) Math.cos(rad) * r * scale;

            line.setStrokeWidth(AuraTheme.dp(getContext(), 2.4f));
            line.setColor(accent);
            c.drawLine(cx, cy, tx, ty, line);
            line.setStrokeWidth(Math.max(1f, getResources().getDisplayMetrics().density));

            dot.setColor(0xAAFFFFFF);
            c.drawCircle(cx, cy, AuraTheme.dp(getContext(), 4.5f), dot);
            dot.setColor(AuraTheme.withAlpha(accent, 90));
            c.drawCircle(tx, ty, AuraTheme.dp(getContext(), 14), dot);
            dot.setColor(accent);
            c.drawCircle(tx, ty, AuraTheme.dp(getContext(), 6.8f), dot);
        }

        @Override
        public boolean onTouchEvent(MotionEvent e) {
            int a = e.getActionMasked();
            if (a == MotionEvent.ACTION_DOWN) {
                long now = System.currentTimeMillis();
                if (now - lastTap < 300) {
                    yawDeg = 0f; pitchDeg = 0f;
                    invalidate();
                    if (listener != null) listener.onHeadChange(0f, 0f);
                    lastTap = 0;
                    return true;
                }
                lastTap = now;
            }
            if (a == MotionEvent.ACTION_DOWN || a == MotionEvent.ACTION_MOVE) {
                if (getParent() != null) getParent().requestDisallowInterceptTouchEvent(true);
                float dx = e.getX() - getWidth() / 2f;
                float dy = e.getY() - getHeight() / 2f;
                float maxR = Math.min(getWidth(), getHeight()) * 0.42f;
                yawDeg = (float) Math.toDegrees(Math.atan2(dx, -dy));
                pitchDeg = Math.max(-75f, Math.min(75f, (1f - Math.min(1f, (float) Math.hypot(dx, dy) / maxR)) * 75f));
                invalidate();
                if (listener != null) listener.onHeadChange(yawDeg, pitchDeg);
                return true;
            }
            return super.onTouchEvent(e);
        }
    }
}
