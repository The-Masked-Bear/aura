package com.themaskedbear.aura;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.Path;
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
 * architectural grid root, hard-bordered shadow boxes with tactile press feedback,
 * Vinyl/Cover Art view, dual-channel segmented VU meter, PEAK waveform scrubber,
 * striped progress bar, and 3D head-tracking radar.
 */
public final class BrutalViews {
    public static final int YELLOW   = 0xFFFFDE59;
    public static final int PINK     = 0xFFFF90E8;
    public static final int CYAN     = 0xFF8CFFFB;
    public static final int LIME     = 0xFFB2FF9E;
    public static final int CORAL    = 0xFFFF5A5F;
    public static final int BLACK    = 0xFF0A0A0A;
    public static final int WHITE    = 0xFFFFFFFF;
    public static final int PAPER    = 0xFFF4F4F0;
    public static final int DARKBG   = 0xFF0D0D11;
    public static final int DARKCARD = 0xFF16161D;
    public static final int DARKGRID = 0xFF1D1D26;

    private BrutalViews() {}

    public static int dp(Context ctx, float v) {
        return Math.round(v * ctx.getResources().getDisplayMetrics().density);
    }

    /** Crisp tactile press-down animation matching physical neobrutalist button shadows. */
    public static void attachPressFeedback(View v, float shiftPx) {
        v.setOnTouchListener((view, e) -> {
            int act = e.getActionMasked();
            if (!view.isEnabled()) return false;
            if (act == MotionEvent.ACTION_DOWN) {
                view.animate().translationX(shiftPx).translationY(shiftPx).setDuration(45).start();
            } else if (act == MotionEvent.ACTION_UP || act == MotionEvent.ACTION_CANCEL) {
                view.animate().translationX(0f).translationY(0f).setDuration(90).start();
            }
            return false;
        });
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
        private final Paint dotPaint = new Paint();
        private final int step;

        public GridRoot(Context ctx, boolean dark) {
            super(ctx);
            setOrientation(VERTICAL);
            setWillNotDraw(false);
            this.step = dp(ctx, 26);
            setDark(dark);
        }

        public void setDark(boolean dark) {
            setBackgroundColor(dark ? DARKBG : PAPER);
            gridPaint.setColor(dark ? DARKGRID : 0xFFE2E2DB);
            gridPaint.setStrokeWidth(Math.max(1f, getResources().getDisplayMetrics().density * 0.75f));
            dotPaint.setColor(dark ? 0xFF2B2B38 : 0xFFCFCFC6);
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
            // Subtle drafting cross dots at intersections
            float r = Math.max(1.2f, getResources().getDisplayMetrics().density * 0.9f);
            for (int x = step; x < w; x += step * 2) {
                for (int y = step; y < h; y += step * 2) {
                    canvas.drawRect(x - r, y - r, x + r, y + r, dotPaint);
                }
            }
        }
    }

    /** Embedded album art frame with crisp geometric vinyl fallback when no ARTW chunk is present. */
    public static final class VinylArtView extends View {
        private Bitmap art;
        private boolean isDsd = false;
        private boolean dark = false;
        private float angleDeg = 0f;
        private boolean spinning = false;
        private final Paint bg = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint stroke = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint shadow = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG);
        private final RectF box = new RectF();
        private final Rect srcR = new Rect();
        private final Path clip = new Path();

        public VinylArtView(Context ctx) {
            super(ctx);
            stroke.setStyle(Paint.Style.STROKE);
            stroke.setStrokeWidth(dp(ctx, 2.5f));
            shadow.setColor(BLACK);
        }

        public void setData(Bitmap bmp, boolean isDsd, boolean dark) {
            this.art = bmp;
            this.isDsd = isDsd;
            this.dark = dark;
            invalidate();
        }

        public void setSpinning(boolean playing) {
            this.spinning = playing;
            if (playing && art == null) invalidate();
        }

        public void tickSpin(float deltaDeg) {
            if (spinning && art == null) {
                angleDeg = (angleDeg + deltaDeg) % 360f;
                invalidate();
            }
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth();
            int h = getHeight();
            if (w <= 0 || h <= 0) return;

            float sh = dp(getContext(), 4);
            float st = dp(getContext(), 2.5f);
            float rad = dp(getContext(), 6);
            shadow.setColor(dark ? 0xFF000000 : BLACK);
            stroke.setColor(dark ? PAPER : BLACK);

            box.set(sh, sh, w, h);
            c.drawRoundRect(box, rad, rad, shadow);
            box.set(st / 2f, st / 2f, w - sh - st / 2f, h - sh - st / 2f);

            clip.reset();
            clip.addRoundRect(box, rad, rad, Path.Direction.CW);
            c.save();
            c.clipPath(clip);

            if (art != null && !art.isRecycled()) {
                // Center-crop embedded artwork cleanly
                int bw = art.getWidth();
                int bh = art.getHeight();
                float targetRatio = box.width() / Math.max(1f, box.height());
                float bmpRatio = (float) bw / Math.max(1, bh);
                if (bmpRatio > targetRatio) {
                    int cropW = Math.round(bh * targetRatio);
                    int x0 = (bw - cropW) / 2;
                    srcR.set(x0, 0, x0 + cropW, bh);
                } else {
                    int cropH = Math.round(bw / targetRatio);
                    int y0 = (bh - cropH) / 2;
                    srcR.set(0, y0, bw, y0 + cropH);
                }
                c.drawBitmap(art, srcR, box, paint);
            } else {
                // Crisp geometric vinyl record fallback
                bg.setColor(isDsd ? 0xFF281327 : 0xFF14181F);
                c.drawRect(box, bg);
                float cx = box.centerX();
                float cy = box.centerY();
                float r = Math.min(box.width(), box.height()) * 0.43f;

                c.save();
                c.rotate(angleDeg, cx, cy);
                paint.setStyle(Paint.Style.FILL);
                paint.setColor(0xFF0B0B0E);
                c.drawCircle(cx, cy, r, paint);
                paint.setStyle(Paint.Style.STROKE);
                paint.setStrokeWidth(dp(getContext(), 1.2f));
                paint.setColor(0xFF262630);
                c.drawCircle(cx, cy, r * 0.88f, paint);
                c.drawCircle(cx, cy, r * 0.74f, paint);
                c.drawCircle(cx, cy, r * 0.60f, paint);
                // Specular wedge highlight so spin is visible
                paint.setStyle(Paint.Style.FILL);
                paint.setColor(isDsd ? 0x33FF90E8 : 0x338CFFFB);
                RectF arcBox = new RectF(cx - r * 0.92f, cy - r * 0.92f, cx + r * 0.92f, cy + r * 0.92f);
                c.drawArc(arcBox, -35f, 45f, true, paint);
                c.drawArc(arcBox, 145f, 45f, true, paint);
                // Center label
                paint.setColor(isDsd ? PINK : YELLOW);
                c.drawCircle(cx, cy, r * 0.36f, paint);
                paint.setStyle(Paint.Style.STROKE);
                paint.setStrokeWidth(dp(getContext(), 2));
                paint.setColor(BLACK);
                c.drawCircle(cx, cy, r * 0.36f, paint);
                // Label notch dot
                paint.setStyle(Paint.Style.FILL);
                paint.setColor(BLACK);
                c.drawCircle(cx, cy - r * 0.22f, Math.max(2f, r * 0.055f), paint);
                // Spindle hole
                paint.setColor(dark ? DARKCARD : WHITE);
                c.drawCircle(cx, cy, r * 0.09f, paint);
                c.restore();
            }
            c.restore();
            c.drawRoundRect(box, rad, rad, stroke);
        }
    }

    /** Dual-channel segmented studio LED peak meter (L / R) with peak hold. */
    public static final class StereoMeterView extends View {
        private float peakL = 0f;
        private float peakR = 0f;
        private float holdL = 0f;
        private float holdR = 0f;
        private boolean dark = false;
        private final Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint text = new Paint(Paint.ANTI_ALIAS_FLAG);

        public StereoMeterView(Context ctx) {
            super(ctx);
            text.setTypeface(Typeface.MONOSPACE);
            text.setTextSize(dp(ctx, 9));
            text.setFakeBoldText(true);
        }

        public void setDark(boolean dark) { this.dark = dark; invalidate(); }

        public void setLevels(float l, float r) {
            this.peakL = Math.max(0f, Math.min(1f, l));
            this.peakR = Math.max(0f, Math.min(1f, r));
            holdL = Math.max(this.peakL, holdL * 0.94f);
            holdR = Math.max(this.peakR, holdR * 0.94f);
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth();
            int h = getHeight();
            if (w <= 0 || h <= 0) return;

            int segs = 28;
            float lblW = dp(getContext(), 14);
            float barW = w - lblW - dp(getContext(), 4);
            float gap = dp(getContext(), 2);
            float segW = Math.max(2f, (barW - gap * (segs - 1)) / segs);
            float rowH = (h - dp(getContext(), 5)) / 2f;

            drawRow(c, "L", 0, rowH, lblW, segs, segW, gap, peakL, holdL);
            drawRow(c, "R", rowH + dp(getContext(), 5), rowH, lblW, segs, segW, gap, peakR, holdR);
        }

        private void drawRow(Canvas c, String lbl, float top, float rowH, float lblW,
                             int segs, float segW, float gap, float val, float hold) {
            text.setColor(dark ? 0xFFA1A1AA : 0xFF44444A);
            c.drawText(lbl, 0, top + rowH * 0.82f, text);
            // Convert linear peak -> perceptual dB meter scale (-48 dB .. 0 dB)
            float dbNorm = val > 0.002f ? (float) Math.max(0.0, Math.min(1.0, (20.0 * Math.log10(val) + 48.0) / 48.0)) : 0f;
            float holdNorm = hold > 0.002f ? (float) Math.max(0.0, Math.min(1.0, (20.0 * Math.log10(hold) + 48.0) / 48.0)) : 0f;
            int lit = Math.round(dbNorm * segs);
            int holdIdx = holdNorm > 0.02f ? Math.min(segs - 1, Math.round(holdNorm * (segs - 1))) : -1;

            for (int i = 0; i < segs; i++) {
                float x = lblW + i * (segW + gap);
                boolean active = i < lit || i == holdIdx;
                if (active) {
                    if (i >= segs - 3) p.setColor(CORAL);
                    else if (i >= segs - 8) p.setColor(YELLOW);
                    else p.setColor(LIME);
                } else {
                    p.setColor(dark ? 0xFF23232D : 0xFFDCDCD4);
                }
                c.drawRoundRect(x, top, x + segW, top + rowH, 2f, 2f, p);
            }
        }
    }

    /** Crisp striped horizontal progress bar for batch conversions and update downloads. */
    public static final class BrutalProgressView extends View {
        private float frac = 0f;
        private int fillColor = YELLOW;
        private boolean dark = false;
        private final Paint bg = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint border = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF r = new RectF();

        public BrutalProgressView(Context ctx) {
            super(ctx);
            border.setStyle(Paint.Style.STROKE);
            border.setStrokeWidth(dp(ctx, 2));
        }

        public void setState(float fraction, int color, boolean dark) {
            this.frac = Math.max(0f, Math.min(1f, fraction));
            this.fillColor = color;
            this.dark = dark;
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth();
            int h = getHeight();
            if (w <= 0 || h <= 0) return;
            float pad = dp(getContext(), 1.5f);
            r.set(pad, pad, w - pad, h - pad);
            bg.setColor(dark ? 0xFF121218 : WHITE);
            c.drawRoundRect(r, dp(getContext(), 3), dp(getContext(), 3), bg);
            if (frac > 0f) {
                fill.setColor(fillColor);
                float fw = Math.max(dp(getContext(), 4), (w - pad * 2) * frac);
                r.set(pad, pad, pad + fw, h - pad);
                c.drawRoundRect(r, dp(getContext(), 3), dp(getContext(), 3), fill);
            }
            r.set(pad, pad, w - pad, h - pad);
            border.setColor(dark ? PAPER : BLACK);
            c.drawRoundRect(r, dp(getContext(), 3), dp(getContext(), 3), border);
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
        private boolean dragging = false;
        private OnSeekListener listener;

        private final Paint bg = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint barPlayed = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint barRest = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint border = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint head = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint chap = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint axis = new Paint();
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
            axis.setColor(0x28FFFFFF);
            axis.setStrokeWidth(1f);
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
            if (dragging) return;
            this.progress = Math.max(0f, Math.min(1f, frac));
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            int w = getWidth();
            int h = getHeight();
            if (w <= 0 || h <= 0) return;

            bg.setColor(0xFF0E0E13);
            border.setColor(dark ? PAPER : BLACK);
            float pad = dp(getContext(), 2);
            box.set(pad, pad, w - pad, h - pad);
            c.drawRoundRect(box, dp(getContext(), 5), dp(getContext(), 5), bg);

            float midY = h / 2f;
            float startX = dp(getContext(), 8);
            float innerW = w - dp(getContext(), 16);
            c.drawLine(startX, midY, startX + innerW, midY, axis);

            int n = peaks.length;
            float slot = innerW / n;
            float barW = Math.max(2f, slot * 0.64f);
            float maxBarH = h * 0.78f;

            barPlayed.setColor(isDsd ? PINK : YELLOW);
            barRest.setColor(isDsd ? 0xFF4A2E44 : 0xFF334C50);

            for (int i = 0; i < n; i++) {
                float frac = (float) i / n;
                float bh = Math.max(dp(getContext(), 4), peaks[i] * maxBarH);
                float x = startX + i * slot;
                Paint p = frac <= progress ? barPlayed : barRest;
                c.drawRoundRect(x, midY - bh / 2f, x + barW, midY + bh / 2f, 2f, 2f, p);
            }

            for (float cf : chapterFracs) {
                float cx = startX + Math.max(0f, Math.min(1f, cf)) * innerW;
                c.drawLine(cx, pad + 4, cx, h - pad - 4, chap);
                c.drawCircle(cx, pad + dp(getContext(), 6), dp(getContext(), 3), chap);
            }

            float px = startX + progress * innerW;
            c.drawLine(px, pad, px, h - pad, head);
            c.drawCircle(px, pad + dp(getContext(), 3), dp(getContext(), 4.5f), head);
            c.drawRoundRect(box, dp(getContext(), 5), dp(getContext(), 5), border);
        }

        @Override
        public boolean onTouchEvent(MotionEvent e) {
            int action = e.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_MOVE
                    || action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
                if (getParent() != null) getParent().requestDisallowInterceptTouchEvent(true);
                dragging = (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_MOVE);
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
            text.setTextSize(dp(ctx, 10.5f));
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
            float cy = h / 2f - dp(getContext(), 4);
            float r = Math.min(w, h) * 0.40f;

            bg.setColor(0xFF0E0E14);
            c.drawCircle(cx, cy, r + dp(getContext(), 6), bg);

            ring.setColor(CYAN);
            c.drawCircle(cx, cy, r, ring);
            ring.setColor(0xFF2D494E);
            c.drawCircle(cx, cy, r * 0.64f, ring);
            c.drawCircle(cx, cy, r * 0.30f, ring);
            c.drawLine(cx - r, cy, cx + r, cy, ring);
            c.drawLine(cx, cy - r, cx, cy + r, ring);

            text.setColor(YELLOW);
            c.drawText("F", cx, cy - r + dp(getContext(), 12), text);
            text.setColor(0xFF9999A6);
            c.drawText("B", cx, cy + r - dp(getContext(), 5), text);
            c.drawText("L", cx - r + dp(getContext(), 9), cy + dp(getContext(), 4), text);
            c.drawText("R", cx + r - dp(getContext(), 9), cy + dp(getContext(), 4), text);

            double rad = Math.toRadians(yawDeg);
            float elevScale = 1f - Math.min(0.65f, Math.abs(pitchDeg) / 110f);
            float tx = cx + (float) Math.sin(rad) * r * elevScale;
            float ty = cy - (float) Math.cos(rad) * r * elevScale;

            beam.setColor(PINK);
            c.drawLine(cx, cy, tx, ty, beam);

            dot.setColor(YELLOW);
            c.drawCircle(cx, cy, dp(getContext(), 7), dot);
            c.drawCircle(cx, cy, dp(getContext(), 7), dotStroke);

            dot.setColor(PINK);
            c.drawCircle(tx, ty, dp(getContext(), 9.5f), dot);
            c.drawCircle(tx, ty, dp(getContext(), 9.5f), dotStroke);

            ring.setColor(dark ? PAPER : BLACK);
            ring.setStrokeWidth(dp(getContext(), 2.8f));
            c.drawCircle(cx, cy, r + dp(getContext(), 6), ring);
            ring.setStrokeWidth(dp(getContext(), 1.5f));

            text.setColor(dark ? PAPER : BLACK);
            text.setTextSize(dp(getContext(), 10));
            c.drawText(String.format("YAW %+.0f°  ·  PITCH %+.0f°  (2× TAP RESET)", yawDeg, pitchDeg), cx, h - dp(getContext(), 3), text);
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
                float dy = e.getY() - (getHeight() / 2f - dp(getContext(), 4));
                float maxR = Math.min(getWidth(), getHeight()) * 0.40f;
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
