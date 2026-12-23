package com.themaskedbear.aura;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.RectF;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.view.MotionEvent;
import android.view.View;
import android.widget.LinearLayout;

/**
 * Custom neobrutalist Canvas widgets matching The-Masked-Bear design system:
 * grid-paper background, hard borders, offset shadows, PEAK waveform scrubber, and 3D head-tracking radar.
 */
public final class BrutalViews {
    public static final int YELLOW = 0xFFFFDE59;
    public static final int PINK   = 0xFFFF90E8;
    public static final int CYAN   = 0xFF8CFFFB;
    public static final int LIME   = 0xFFB2FF9E;
    public static final int CORAL  = 0xFFFF5A5F;
    public static final int BLACK  = 0xFF0A0A0A;
    public static final int WHITE  = 0xFFFFFFFF;
    public static final int PAPER  = 0xFFF4F4F0;
    public static final int DARKBG = 0xFF0F0F11;
    public static final int DARKCARD = 0xFF18181B;

    private BrutalViews() {}

    public static int dp(Context ctx, float v) {
        return Math.round(v * ctx.getResources().getDisplayMetrics().density);
    }

    /** Crisp thick-bordered box with solid offset shadow (zero blur). */
    public static final class BrutalBox extends Drawable {
        private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint stroke = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint shadow = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final float strokePx;
        private final float shadowPx;
        private final float radiusPx;
        private final RectF rect = new RectF();

        public BrutalBox(int bgColor, int borderColor, int shadowColor, float strokePx, float shadowPx, float radiusPx) {
            fill.setColor(bgColor);
            fill.setStyle(Paint.Style.FILL);
            stroke.setColor(borderColor);
            stroke.setStyle(Paint.Style.STROKE);
            stroke.setStrokeWidth(strokePx);
            shadow.setColor(shadowColor);
            shadow.setStyle(Paint.Style.FILL);
            this.strokePx = strokePx;
            this.shadowPx = shadowPx;
            this.radiusPx = radiusPx;
        }

        @Override
        public void draw(Canvas canvas) {
            Rect b = getBounds();
            float half = strokePx / 2f;
            if (shadowPx > 0) {
                rect.set(b.left + shadowPx, b.top + shadowPx, b.right, b.bottom);
                canvas.drawRoundRect(rect, radiusPx, radiusPx, shadow);
            }
            rect.set(b.left + half, b.top + half, b.right - shadowPx - half, b.bottom - shadowPx - half);
            canvas.drawRoundRect(rect, radiusPx, radiusPx, fill);
            if (strokePx > 0) {
                canvas.drawRoundRect(rect, radiusPx, radiusPx, stroke);
            }
        }

        @Override public void setAlpha(int alpha) { fill.setAlpha(alpha); }
        @Override public void setColorFilter(ColorFilter cf) { fill.setColorFilter(cf); }
        @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }

    /** Root container drawing the signature architectural graph-paper grid. */
    public static final class GridRoot extends LinearLayout {
        private final Paint gridPaint = new Paint();
        private boolean dark;
        private final int step;

        public GridRoot(Context ctx, boolean dark) {
            super(ctx);
            setOrientation(VERTICAL);
            setWillNotDraw(false);
            this.step = dp(ctx, 26);
            setDark(dark);
        }

        public void setDark(boolean dark) {
            this.dark = dark;
            setBackgroundColor(dark ? DARKBG : PAPER);
            gridPaint.setColor(dark ? 0xFF1F1F26 : 0xFFE0E0DA);
            gridPaint.setStrokeWidth(Math.max(1f, getResources().getDisplayMetrics().density * 0.8f));
            invalidate();
        }

        @Override
        protected void onDraw(Canvas canvas) {
            super.onDraw(canvas);
            int w = getWidth();
            int h = getHeight();
            for (int x = 0; x < w; x += step) {
                canvas.drawLine(x, 0, x, h, gridPaint);
            }
            for (int y = 0; y < h; y += step) {
                canvas.drawLine(0, y, w, y, gridPaint);
            }
        }
    }

    /** Interactive PEAK waveform scrubber with drag-to-seek and chapter ticks. */
    public static final class WaveformView extends View {
        public interface OnSeekListener {
            void onSeek(float fraction);
        }

        private float[] peaks = new float[96];
        private float[] chapterFracs = new float[0];
        private float progress = 0f;
        private boolean dark = false;
        private boolean isDsd = false;
        private OnSeekListener listener;

        private final Paint bg = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint barPlayed = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint barRest = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint border = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint head = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint chap = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF box = new RectF();

        public WaveformView(Context ctx) {
            super(ctx);
            for (int i = 0; i < peaks.length; i++) {
                peaks[i] = 0.2f + 0.3f * (float) Math.abs(Math.sin(i * 0.25));
            }
            border.setStyle(Paint.Style.STROKE);
            border.setStrokeWidth(dp(ctx, 2.5f));
            head.setColor(CORAL);
            head.setStrokeWidth(dp(ctx, 3));
            chap.setColor(LIME);
            chap.setStrokeWidth(dp(ctx, 2));
        }

        public void setOnSeekListener(OnSeekListener l) { this.listener = l; }

        public void setStyle(boolean dark, boolean isDsd) {
            this.dark = dark;
            this.isDsd = isDsd;
            invalidate();
        }

        public void setPeaks(float[] p) {
            if (p != null && p.length > 0) {
                this.peaks = p;
                invalidate();
            }
        }

        public void setChapters(float[] fracs) {
            this.chapterFracs = fracs != null ? fracs : new float[0];
            invalidate();
        }

        public void setProgress(float frac) {
            this.progress = Math.max(0f, Math.min(1f, frac));
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth();
            int h = getHeight();
            if (w <= 0 || h <= 0) return;

            bg.setColor(dark ? 0xFF121216 : 0xFF111114);
            border.setColor(dark ? PAPER : BLACK);
            float pad = dp(getContext(), 2);
            box.set(pad, pad, w - pad, h - pad);
            c.drawRoundRect(box, dp(getContext(), 4), dp(getContext(), 4), bg);

            int n = peaks.length;
            float innerW = w - dp(getContext(), 16);
            float startX = dp(getContext(), 8);
            float slot = innerW / n;
            float barW = Math.max(2f, slot * 0.65f);
            float midY = h / 2f;
            float maxBarH = h * 0.78f;

            barPlayed.setColor(isDsd ? PINK : YELLOW);
            barRest.setColor(isDsd ? 0xFF4A2E44 : 0xFF395C5C);

            for (int i = 0; i < n; i++) {
                float frac = (float) i / n;
                float bh = Math.max(dp(getContext(), 4), peaks[i] * maxBarH);
                float x = startX + i * slot;
                Paint p = frac <= progress ? barPlayed : barRest;
                c.drawRoundRect(x, midY - bh / 2f, x + barW, midY + bh / 2f, 2f, 2f, p);
            }

            // Chapter markers
            for (float cf : chapterFracs) {
                float cx = startX + Math.max(0f, Math.min(1f, cf)) * innerW;
                c.drawLine(cx, pad + 4, cx, h - pad - 4, chap);
            }

            // Playhead line
            float px = startX + progress * innerW;
            c.drawLine(px, pad, px, h - pad, head);
            c.drawRoundRect(box, dp(getContext(), 4), dp(getContext(), 4), border);
        }

        @Override
        public boolean onTouchEvent(MotionEvent e) {
            int action = e.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_MOVE || action == MotionEvent.ACTION_UP) {
                if (getParent() != null) getParent().requestDisallowInterceptTouchEvent(true);
                float frac = (e.getX() - dp(getContext(), 8)) / Math.max(1f, getWidth() - dp(getContext(), 16));
                frac = Math.max(0f, Math.min(1f, frac));
                progress = frac;
                invalidate();
                if (action == MotionEvent.ACTION_UP && listener != null) {
                    listener.onSeek(frac);
                }
                return true;
            }
            return super.onTouchEvent(e);
        }
    }

    /** Interactive 3D spatial head-tracking radar pad (touch or phone gyro driven). */
    public static final class RadarView extends View {
        public interface OnHeadChangeListener {
            void onHeadChange(float yawDeg, float pitchDeg);
        }

        private float yawDeg = 0f;
        private float pitchDeg = 0f;
        private boolean dark = false;
        private long lastTap = 0;
        private OnHeadChangeListener listener;

        private final Paint bg = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint ring = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint text = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint beam = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint dot = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint dotStroke = new Paint(Paint.ANTI_ALIAS_FLAG);

        public RadarView(Context ctx) {
            super(ctx);
            ring.setStyle(Paint.Style.STROKE);
            ring.setStrokeWidth(dp(ctx, 1.5f));
            text.setTextSize(dp(ctx, 11));
            text.setTypeface(Typeface.MONOSPACE);
            text.setTextAlign(Paint.Align.CENTER);
            beam.setStrokeWidth(dp(ctx, 3));
            dot.setColor(PINK);
            dotStroke.setColor(BLACK);
            dotStroke.setStyle(Paint.Style.STROKE);
            dotStroke.setStrokeWidth(dp(ctx, 2.5f));
        }

        public void setOnHeadChangeListener(OnHeadChangeListener l) { this.listener = l; }
        public void setDark(boolean dark) { this.dark = dark; invalidate(); }

        public void setAngles(float yaw, float pitch) {
            this.yawDeg = Math.max(-180f, Math.min(180f, yaw));
            this.pitchDeg = Math.max(-90f, Math.min(90f, pitch));
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth();
            int h = getHeight();
            float cx = w / 2f;
            float cy = h / 2f;
            float r = Math.min(w, h) * 0.42f;

            bg.setColor(dark ? 0xFF121218 : 0xFF101014);
            c.drawCircle(cx, cy, r + dp(getContext(), 6), bg);

            ring.setColor(CYAN);
            c.drawCircle(cx, cy, r, ring);
            ring.setColor(0xFF395C5C);
            c.drawCircle(cx, cy, r * 0.62f, ring);
            c.drawCircle(cx, cy, r * 0.28f, ring);
            c.drawLine(cx - r, cy, cx + r, cy, ring);
            c.drawLine(cx, cy - r, cx, cy + r, ring);

            text.setColor(YELLOW);
            c.drawText("F", cx, cy - r + dp(getContext(), 13), text);
            text.setColor(0xFF999999);
            c.drawText("B", cx, cy + r - dp(getContext(), 5), text);
            c.drawText("L", cx - r + dp(getContext(), 9), cy + dp(getContext(), 4), text);
            c.drawText("R", cx + r - dp(getContext(), 9), cy + dp(getContext(), 4), text);

            // Listener look direction projected on radar
            double rad = Math.toRadians(yawDeg);
            float elevScale = 1f - Math.min(0.65f, Math.abs(pitchDeg) / 110f);
            float tx = cx + (float) Math.sin(rad) * r * elevScale;
            float ty = cy - (float) Math.cos(rad) * r * elevScale;

            beam.setColor(PINK);
            c.drawLine(cx, cy, tx, ty, beam);

            // Center listener head
            dot.setColor(YELLOW);
            c.drawCircle(cx, cy, dp(getContext(), 7), dot);
            c.drawCircle(cx, cy, dp(getContext(), 7), dotStroke);

            // Gaze handle
            dot.setColor(PINK);
            c.drawCircle(tx, ty, dp(getContext(), 10), dot);
            c.drawCircle(tx, ty, dp(getContext(), 10), dotStroke);

            // Outer brutal ring
            ring.setColor(dark ? PAPER : BLACK);
            ring.setStrokeWidth(dp(getContext(), 3));
            c.drawCircle(cx, cy, r + dp(getContext(), 6), ring);
            ring.setStrokeWidth(dp(getContext(), 1.5f));

            // Readout
            text.setColor(WHITE);
            text.setTextSize(dp(getContext(), 10));
            c.drawText(String.format("YAW %+.0f°  PITCH %+.0f°", yawDeg, pitchDeg), cx, h - dp(getContext(), 4), text);
            text.setTextSize(dp(getContext(), 11));
        }

        @Override
        public boolean onTouchEvent(MotionEvent e) {
            int action = e.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN) {
                long now = System.currentTimeMillis();
                if (now - lastTap < 300) {
                    yawDeg = 0f;
                    pitchDeg = 0f;
                    invalidate();
                    if (listener != null) listener.onHeadChange(0f, 0f);
                    lastTap = 0;
                    return true;
                }
                lastTap = now;
            }
            if (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_MOVE) {
                if (getParent() != null) getParent().requestDisallowInterceptTouchEvent(true);
                float dx = e.getX() - getWidth() / 2f;
                float dy = e.getY() - getHeight() / 2f;
                float maxR = Math.min(getWidth(), getHeight()) * 0.42f;
                yawDeg = (float) Math.toDegrees(Math.atan2(dx, -dy));
                float dist = (float) Math.hypot(dx, dy);
                pitchDeg = Math.max(-75f, Math.min(75f, (1f - Math.min(1f, dist / maxR)) * 75f));
                invalidate();
                if (listener != null) listener.onHeadChange(yawDeg, pitchDeg);
                return true;
            }
            return super.onTouchEvent(e);
        }
    }
}
