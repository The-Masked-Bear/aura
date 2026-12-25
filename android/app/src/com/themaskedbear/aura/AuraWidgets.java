package com.themaskedbear.aura;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RadialGradient;
import android.graphics.Rect;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.drawable.GradientDrawable;
import android.view.MotionEvent;
import android.view.View;
import android.view.animation.OvershootInterpolator;

/**
 * Refined glassmorphic & Apple-Music-inspired custom Canvas widgets for AURA Android.
 */
public final class AuraWidgets {
    private static final OvershootInterpolator SPRING = new OvershootInterpolator(1.2f);

    private AuraWidgets() {}

    public static GradientDrawable roundRect(int fill, float radiusPx, int strokeColor, int strokePx) {
        GradientDrawable d = new GradientDrawable();
        d.setShape(GradientDrawable.RECTANGLE);
        d.setCornerRadius(radiusPx);
        d.setColor(fill);
        if (strokePx > 0) d.setStroke(strokePx, strokeColor);
        return d;
    }

    public static GradientDrawable glassGrad(int topColor, int botColor, float radiusPx, int strokeColor, int strokePx) {
        GradientDrawable d = new GradientDrawable(
                GradientDrawable.Orientation.TOP_BOTTOM, new int[]{topColor, botColor});
        d.setCornerRadius(radiusPx);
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

    /** Silky spring scale feedback on tap (0.95 -> 1.00). */
    public static void attachScalePress(View v, float pressedScale) {
        v.setOnTouchListener((view, e) -> {
            if (!view.isEnabled()) return false;
            int a = e.getActionMasked();
            if (a == MotionEvent.ACTION_DOWN) {
                view.animate().scaleX(pressedScale).scaleY(pressedScale).setDuration(80).setInterpolator(null).start();
            } else if (a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_CANCEL) {
                view.animate().scaleX(1f).scaleY(1f).setDuration(170).setInterpolator(SPRING).start();
            }
            return false;
        });
    }

    /** Smooth rounded cover artwork card with luminous fallback sleeve and subtle glossy rim. */
    public static final class ArtworkCardView extends View {
        private Bitmap art;
        private int[] palette = {0xFF5B4BDB, 0xFF1F8A9C};
        private float radiusPx;
        private boolean heroMode;
        private boolean isDsd;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
        private final Paint rim = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path clip = new Path();
        private final RectF box = new RectF();
        private final Rect srcR = new Rect();

        public ArtworkCardView(Context ctx, float radiusDp, boolean heroMode) {
            super(ctx);
            this.radiusPx = AuraTheme.dp(ctx, radiusDp);
            this.heroMode = heroMode;
            rim.setStyle(Paint.Style.STROKE);
            rim.setColor(0x24FFFFFF);
            rim.setStrokeWidth(Math.max(1f, ctx.getResources().getDisplayMetrics().density * 0.8f));
        }

        public void setArtwork(Bitmap bmp, int[] pal, boolean isDsd) {
            this.art = bmp;
            if (pal != null && pal.length >= 2) this.palette = pal;
            this.isDsd = isDsd;
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;
            box.set(0, 0, w, h);
            clip.reset();
            clip.addRoundRect(box, radiusPx, radiusPx, Path.Direction.CW);
            c.save();
            c.clipPath(clip);

            if (art != null && !art.isRecycled()) {
                int bw = art.getWidth(), bh = art.getHeight();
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
                c.drawBitmap(art, srcR, box, paint);
            } else {
                // Luxurious glass prism sleeve matching the track's palette
                paint.setShader(new LinearGradient(0, 0, w, h,
                        AuraTheme.blend(palette[0], 0xFF0E0E16, 0.22f),
                        AuraTheme.blend(palette[1], 0xFF08080D, 0.36f),
                        Shader.TileMode.CLAMP));
                c.drawRect(box, paint);
                paint.setShader(new RadialGradient(w * 0.28f, h * 0.22f, Math.max(w, h) * 0.85f,
                        AuraTheme.withAlpha(0xFFFFFFFF, heroMode ? 48 : 38), Color.TRANSPARENT,
                        Shader.TileMode.CLAMP));
                c.drawRect(box, paint);
                paint.setShader(null);

                float cx = w / 2f, cy = h / 2f;
                float r = Math.min(w, h) * (heroMode ? 0.33f : 0.32f);
                Paint ring = new Paint(Paint.ANTI_ALIAS_FLAG);
                ring.setStyle(Paint.Style.STROKE);
                ring.setStrokeWidth(heroMode ? Math.max(2f, w * 0.008f) : 1.5f);
                ring.setColor(0x38FFFFFF);
                c.drawCircle(cx, cy, r, ring);
                ring.setColor(0x22FFFFFF);
                c.drawCircle(cx, cy, r * 0.70f, ring);

                // Minimalist crisp waveform / prism mark at center
                Paint bars = new Paint(Paint.ANTI_ALIAS_FLAG);
                bars.setStrokeCap(Paint.Cap.ROUND);
                bars.setColor(0xF0FFFFFF);
                float bw = Math.max(2f, Math.min(w, h) * (heroMode ? 0.024f : 0.055f));
                bars.setStrokeWidth(bw);
                float[] heights = isDsd ? new float[]{0.3f, 0.65f, 0.9f, 0.65f, 0.3f}
                        : new float[]{0.28f, 0.56f, 0.88f, 0.48f, 0.72f};
                float spacing = r * 0.34f;
                float startX = cx - spacing * 2f;
                for (int i = 0; i < 5; i++) {
                    float bh = r * heights[i] * 0.72f;
                    float x = startX + i * spacing;
                    c.drawLine(x, cy - bh / 2f, x, cy + bh / 2f, bars);
                }
            }
            c.restore();

            float inset = rim.getStrokeWidth() / 2f;
            box.set(inset, inset, w - inset, h - inset);
            c.drawRoundRect(box, radiusPx, radiusPx, rim);
        }
    }

    /** Apple-Music-style minimal translucent scrubber that expands smoothly while dragging. */
    public static final class AppleScrubberView extends View {
        public interface OnSeekListener {
            void onScrubPreview(float frac);
            void onSeekCommit(float frac);
        }

        private float progress = 0f;
        private boolean dragging = false;
        private int trackColor = 0x38FFFFFF;
        private int fillColor = 0xE6FFFFFF;
        private OnSeekListener listener;
        private final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF rf = new RectF();

        public AppleScrubberView(Context ctx) {
            super(ctx);
        }

        public void setColors(int trackColor, int fillColor) {
            this.trackColor = trackColor;
            this.fillColor = fillColor;
            invalidate();
        }

        public void setOnSeekListener(OnSeekListener l) { this.listener = l; }

        public void setProgress(float frac) {
            if (dragging) return;
            this.progress = Math.max(0f, Math.min(1f, frac));
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;
            float padX = AuraTheme.dp(getContext(), 6);
            float trackW = Math.max(1f, w - padX * 2);
            float barH = AuraTheme.dp(getContext(), dragging ? 9f : 4.5f);
            float cy = h / 2f;
            float rad = barH / 2f;

            p.setColor(trackColor);
            rf.set(padX, cy - barH / 2f, padX + trackW, cy + barH / 2f);
            c.drawRoundRect(rf, rad, rad, p);

            float fx = padX + trackW * progress;
            if (progress > 0f) {
                p.setColor(fillColor);
                rf.set(padX, cy - barH / 2f, Math.max(padX + barH, fx), cy + barH / 2f);
                c.drawRoundRect(rf, rad, rad, p);
            }

            if (dragging) {
                p.setColor(0x55FFFFFF);
                c.drawCircle(fx, cy, AuraTheme.dp(getContext(), 10), p);
                p.setColor(Color.WHITE);
                c.drawCircle(fx, cy, AuraTheme.dp(getContext(), 5.5f), p);
            }
        }

        @Override
        public boolean onTouchEvent(MotionEvent e) {
            int a = e.getActionMasked();
            float padX = AuraTheme.dp(getContext(), 6);
            float trackW = Math.max(1f, getWidth() - padX * 2);
            if (a == MotionEvent.ACTION_DOWN || a == MotionEvent.ACTION_MOVE
                    || a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_CANCEL) {
                if (getParent() != null) getParent().requestDisallowInterceptTouchEvent(true);
                dragging = (a == MotionEvent.ACTION_DOWN || a == MotionEvent.ACTION_MOVE);
                float frac = Math.max(0f, Math.min(1f, (e.getX() - padX) / trackW));
                progress = frac;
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

    /** Ultra-minimal borderless waveform scrubber for audiophile inspection inside Now Playing. */
    public static final class SleekWaveformView extends View {
        public interface OnSeekListener {
            void onSeek(float frac);
        }

        private float[] peaks = new float[80];
        private float progress = 0f;
        private boolean dragging = false;
        private int activeColor = Color.WHITE;
        private int restColor = 0x3DFFFFFF;
        private OnSeekListener listener;
        private final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF rf = new RectF();

        public SleekWaveformView(Context ctx) {
            super(ctx);
            for (int i = 0; i < peaks.length; i++) {
                peaks[i] = 0.2f + 0.5f * (float) Math.abs(Math.sin(i * 0.24));
            }
        }

        public void setOnSeekListener(OnSeekListener l) { this.listener = l; }
        public void setColors(int active, int rest) { this.activeColor = active; this.restColor = rest; invalidate(); }

        public void setPeaks(float[] arr) {
            if (arr != null && arr.length > 0) {
                this.peaks = arr;
                invalidate();
            }
        }

        public void setProgress(float frac) {
            if (dragging) return;
            this.progress = Math.max(0f, Math.min(1f, frac));
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;
            int n = Math.min(peaks.length, 96);
            float slot = (float) w / n;
            float bw = Math.max(2f, slot * 0.56f);
            float cy = h / 2f;
            float maxH = h * 0.88f;

            for (int i = 0; i < n; i++) {
                float frac = (float) i / n;
                int srcIdx = (i * peaks.length) / n;
                float bh = Math.max(AuraTheme.dp(getContext(), 3), peaks[srcIdx] * maxH);
                float x = i * slot + (slot - bw) / 2f;
                p.setColor(frac <= progress ? activeColor : restColor);
                rf.set(x, cy - bh / 2f, x + bw, cy + bh / 2f);
                c.drawRoundRect(rf, bw / 2f, bw / 2f, p);
            }
        }

        @Override
        public boolean onTouchEvent(MotionEvent e) {
            int a = e.getActionMasked();
            if (a == MotionEvent.ACTION_DOWN || a == MotionEvent.ACTION_MOVE
                    || a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_CANCEL) {
                if (getParent() != null) getParent().requestDisallowInterceptTouchEvent(true);
                dragging = (a == MotionEvent.ACTION_DOWN || a == MotionEvent.ACTION_MOVE);
                progress = Math.max(0f, Math.min(1f, e.getX() / Math.max(1f, getWidth())));
                invalidate();
                if (a == MotionEvent.ACTION_UP && listener != null) listener.onSeek(progress);
                return true;
            }
            return super.onTouchEvent(e);
        }
    }

    /** Ultra-thin dual-channel studio LED peak hairline meter (L / R). */
    public static final class SleekMeterView extends View {
        private float peakL = 0f, peakR = 0f, holdL = 0f, holdR = 0f;
        private final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF rf = new RectF();

        public SleekMeterView(Context ctx) { super(ctx); }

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
                        new int[]{0xFF34D399, 0xFF34D399, 0xFFFBBF24, 0xFFFF5E6C},
                        new float[]{0f, 0.72f, 0.88f, 1f}, Shader.TileMode.CLAMP));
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

    /** Crisp animated 3-bar equalizer indicator for the active row in Library. */
    public static final class EqBarsView extends View {
        private int color = AuraTheme.ACCENT_APPLE;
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

    /** Clean rounded horizontal progress bar with soft tint. */
    public static final class SleekProgressView extends View {
        private float frac = 0f;
        private int trackColor = 0x22FFFFFF;
        private int fillColor = AuraTheme.ACCENT_EMERALD;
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

    /** Crisp iOS-style pill toggle switch. */
    public static final class TogglePillView extends View {
        private boolean checked;
        private int onColor = AuraTheme.ACCENT_EMERALD;
        private int offColor = 0x33FFFFFF;
        private final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF rf = new RectF();

        public TogglePillView(Context ctx, boolean checked) {
            super(ctx);
            this.checked = checked;
        }

        public void setChecked(boolean checked, int onColor, int offColor) {
            this.checked = checked;
            this.onColor = onColor;
            this.offColor = offColor;
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;
            float r = h / 2f;
            p.setColor(checked ? onColor : offColor);
            rf.set(0, 0, w, h);
            c.drawRoundRect(rf, r, r, p);
            float pad = AuraTheme.dp(getContext(), 2.5f);
            float kr = r - pad;
            float cx = checked ? (w - r) : r;
            p.setColor(Color.WHITE);
            c.drawCircle(cx, r, kr, p);
        }
    }

    /** Refined translucent 3D spatial head-tracking radar pad. */
    public static final class SpatialPadView extends View {
        public interface OnHeadChangeListener {
            void onHeadChange(float yawDeg, float pitchDeg);
        }

        private float yawDeg = 0f, pitchDeg = 0f;
        private long lastTap = 0;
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

            bg.setColor(0x28FFFFFF);
            c.drawCircle(cx, cy, r, bg);
            line.setColor(0x38FFFFFF);
            c.drawCircle(cx, cy, r, line);
            line.setColor(0x1EFFFFFF);
            c.drawCircle(cx, cy, r * 0.65f, line);
            c.drawCircle(cx, cy, r * 0.32f, line);
            c.drawLine(cx - r, cy, cx + r, cy, line);
            c.drawLine(cx, cy - r, cx, cy + r, line);

            txt.setColor(0x99FFFFFF);
            c.drawText("F", cx, cy - r + AuraTheme.dp(getContext(), 12), txt);
            c.drawText("B", cx, cy + r - AuraTheme.dp(getContext(), 5), txt);
            c.drawText("L", cx - r + AuraTheme.dp(getContext(), 10), cy + AuraTheme.dp(getContext(), 3.5f), txt);
            c.drawText("R", cx + r - AuraTheme.dp(getContext(), 10), cy + AuraTheme.dp(getContext(), 3.5f), txt);

            double rad = Math.toRadians(yawDeg);
            float scale = 1f - Math.min(0.65f, Math.abs(pitchDeg) / 110f);
            float tx = cx + (float) Math.sin(rad) * r * scale;
            float ty = cy - (float) Math.cos(rad) * r * scale;

            line.setStrokeWidth(AuraTheme.dp(getContext(), 2.2f));
            line.setColor(AuraTheme.ACCENT_SKY);
            c.drawLine(cx, cy, tx, ty, line);
            line.setStrokeWidth(Math.max(1f, getResources().getDisplayMetrics().density));

            dot.setColor(0x99FFFFFF);
            c.drawCircle(cx, cy, AuraTheme.dp(getContext(), 4.5f), dot);
            dot.setColor(0x5538BDF8);
            c.drawCircle(tx, ty, AuraTheme.dp(getContext(), 13), dot);
            dot.setColor(Color.WHITE);
            c.drawCircle(tx, ty, AuraTheme.dp(getContext(), 6.5f), dot);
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
