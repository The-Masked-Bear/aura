package com.themaskedbear.aura;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.RectF;
import android.graphics.drawable.Drawable;
import android.view.Gravity;
import android.widget.ImageView;

/**
 * Crisp 24×24 procedural vector icon library (zero emoji, zero bitmap pixelation).
 */
public final class AuraIcons {
    public enum Kind {
        PLAY, PAUSE, PREV, NEXT, REW10, FWD10, STOP,
        LIBRARY, CONVERT, VERIFY, PLUS, FOLDER, DOWNLOAD,
        TRASH, MORE, CHEVRON_DOWN, LYRICS, SPATIAL, SLIDERS,
        METER, UPDATE, SUN, MOON, CLOSE, CHECK, DISC,
        LOSSLESS, WAVE, SHIELD, HEAL, COPY, HEADPHONES, EQ
    }

    private AuraIcons() {}

    public static Drawable make(Context ctx, Kind kind, int color, float sizeDp) {
        return new IconDrawable(kind, color, AuraTheme.dp(ctx, sizeDp));
    }

    public static ImageView view(Context ctx, Kind kind, int color, float sizeDp) {
        ImageView iv = new ImageView(ctx);
        iv.setImageDrawable(make(ctx, kind, color, sizeDp));
        iv.setScaleType(ImageView.ScaleType.CENTER_INSIDE);
        return iv;
    }

    public static final class IconDrawable extends Drawable {
        private final Kind kind;
        private final int sizePx;
        private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint stroke = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path p = new Path();
        private final RectF rf = new RectF();

        public IconDrawable(Kind kind, int color, int sizePx) {
            this.kind = kind;
            this.sizePx = sizePx;
            fill.setColor(color);
            fill.setStyle(Paint.Style.FILL);
            stroke.setColor(color);
            stroke.setStyle(Paint.Style.STROKE);
            stroke.setStrokeCap(Paint.Cap.ROUND);
            stroke.setStrokeJoin(Paint.Join.ROUND);
            stroke.setStrokeWidth(1.9f);
        }

        public void setTintColor(int color) {
            fill.setColor(color);
            stroke.setColor(color);
            invalidateSelf();
        }

        @Override public int getIntrinsicWidth() { return sizePx; }
        @Override public int getIntrinsicHeight() { return sizePx; }
        @Override public void setAlpha(int alpha) { fill.setAlpha(alpha); stroke.setAlpha(alpha); }
        @Override public void setColorFilter(ColorFilter cf) { fill.setColorFilter(cf); stroke.setColorFilter(cf); }
        @SuppressWarnings("deprecation")
        @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }

        @Override
        public void draw(Canvas c) {
            Rect b = getBounds();
            if (b.isEmpty()) return;
            float s = Math.min(b.width(), b.height()) / 24f;
            float ox = b.left + (b.width() - 24f * s) / 2f;
            float oy = b.top + (b.height() - 24f * s) / 2f;
            c.save();
            c.translate(ox, oy);
            c.scale(s, s);
            p.reset();

            switch (kind) {
                case PLAY:
                    p.moveTo(6.8f, 4.4f);
                    p.lineTo(19.6f, 12f);
                    p.lineTo(6.8f, 19.6f);
                    p.close();
                    stroke.setStrokeWidth(1.6f);
                    c.drawPath(p, fill);
                    c.drawPath(p, stroke);
                    break;
                case PAUSE:
                    rf.set(6f, 4.5f, 10.2f, 19.5f);
                    c.drawRoundRect(rf, 1.3f, 1.3f, fill);
                    rf.set(13.8f, 4.5f, 18f, 19.5f);
                    c.drawRoundRect(rf, 1.3f, 1.3f, fill);
                    break;
                case PREV:
                    // Double left triangles like Apple Music
                    p.moveTo(11.6f, 12f);
                    p.lineTo(20.6f, 6.2f);
                    p.lineTo(20.6f, 17.8f);
                    p.close();
                    p.moveTo(3.4f, 12f);
                    p.lineTo(12.2f, 6.2f);
                    p.lineTo(12.2f, 17.8f);
                    p.close();
                    c.drawPath(p, fill);
                    break;
                case NEXT:
                    p.moveTo(12.4f, 12f);
                    p.lineTo(3.4f, 6.2f);
                    p.lineTo(3.4f, 17.8f);
                    p.close();
                    p.moveTo(20.6f, 12f);
                    p.lineTo(11.8f, 6.2f);
                    p.lineTo(11.8f, 17.8f);
                    p.close();
                    c.drawPath(p, fill);
                    break;
                case STOP:
                    rf.set(5.5f, 5.5f, 18.5f, 18.5f);
                    c.drawRoundRect(rf, 2.2f, 2.2f, fill);
                    break;
                case REW10:
                    stroke.setStrokeWidth(1.85f);
                    rf.set(4.5f, 4.8f, 19.5f, 19.8f);
                    c.drawArc(rf, -55f, 285f, false, stroke);
                    p.moveTo(9.5f, 3.2f); p.lineTo(6.0f, 6.1f); p.lineTo(9.5f, 8.2f);
                    c.drawPath(p, stroke);
                    break;
                case FWD10:
                    stroke.setStrokeWidth(1.85f);
                    rf.set(4.5f, 4.8f, 19.5f, 19.8f);
                    c.drawArc(rf, -125f, -285f, false, stroke);
                    p.moveTo(14.5f, 3.2f); p.lineTo(18.0f, 6.1f); p.lineTo(14.5f, 8.2f);
                    c.drawPath(p, stroke);
                    break;
                case LIBRARY:
                    stroke.setStrokeWidth(1.8f);
                    rf.set(3.5f, 6.5f, 17.5f, 20.5f);
                    c.drawRoundRect(rf, 2.5f, 2.5f, stroke);
                    p.moveTo(7f, 4f); p.lineTo(19f, 4f);
                    p.moveTo(20f, 5f); p.lineTo(20f, 17f);
                    c.drawLine(7f, 3.6f, 18.2f, 3.6f, stroke);
                    c.drawLine(20.4f, 6f, 20.4f, 17.5f, stroke);
                    c.drawCircle(9.3f, 15.8f, 1.7f, fill);
                    c.drawLine(10.8f, 15.8f, 10.8f, 10.2f, stroke);
                    c.drawLine(10.8f, 10.2f, 13.8f, 9.4f, stroke);
                    break;
                case CONVERT:
                    stroke.setStrokeWidth(1.9f);
                    p.moveTo(4f, 8.5f); p.lineTo(19f, 8.5f);
                    p.moveTo(15.5f, 5f); p.lineTo(19.5f, 8.5f); p.lineTo(15.5f, 12f);
                    p.moveTo(20f, 15.5f); p.lineTo(5f, 15.5f);
                    p.moveTo(8.5f, 12f); p.lineTo(4.5f, 15.5f); p.lineTo(8.5f, 19f);
                    c.drawPath(p, stroke);
                    break;
                case VERIFY:
                case SHIELD:
                    stroke.setStrokeWidth(1.85f);
                    p.moveTo(12f, 2.8f);
                    p.lineTo(19.5f, 6f);
                    p.lineTo(19.5f, 11.8f);
                    p.cubicTo(19.5f, 16.5f, 16.1f, 19.8f, 12f, 21.4f);
                    p.cubicTo(7.9f, 19.8f, 4.5f, 16.5f, 4.5f, 11.8f);
                    p.lineTo(4.5f, 6f);
                    p.close();
                    c.drawPath(p, stroke);
                    p.reset();
                    p.moveTo(8.5f, 12.1f); p.lineTo(10.9f, 14.5f); p.lineTo(15.7f, 9.6f);
                    c.drawPath(p, stroke);
                    break;
                case HEAL:
                    stroke.setStrokeWidth(1.85f);
                    c.drawLine(12f, 4.5f, 12f, 19.5f, stroke);
                    c.drawLine(4.5f, 12f, 19.5f, 12f, stroke);
                    c.drawCircle(12f, 12f, 9f, stroke);
                    break;
                case PLUS:
                    stroke.setStrokeWidth(2.1f);
                    c.drawLine(12f, 5f, 12f, 19f, stroke);
                    c.drawLine(5f, 12f, 19f, 12f, stroke);
                    break;
                case FOLDER:
                    stroke.setStrokeWidth(1.85f);
                    p.moveTo(3.5f, 7.5f);
                    p.lineTo(3.5f, 17.5f);
                    p.lineTo(20.5f, 17.5f);
                    p.lineTo(20.5f, 8.5f);
                    p.lineTo(11.8f, 8.5f);
                    p.lineTo(9.8f, 6f);
                    p.lineTo(3.5f, 6f);
                    p.close();
                    c.drawPath(p, stroke);
                    break;
                case DOWNLOAD:
                    stroke.setStrokeWidth(1.9f);
                    c.drawLine(12f, 4f, 12f, 14.8f, stroke);
                    p.moveTo(7.5f, 10.6f); p.lineTo(12f, 15.1f); p.lineTo(16.5f, 10.6f);
                    p.moveTo(4.5f, 19f); p.lineTo(19.5f, 19f);
                    c.drawPath(p, stroke);
                    break;
                case TRASH:
                    stroke.setStrokeWidth(1.8f);
                    c.drawLine(5f, 6.5f, 19f, 6.5f, stroke);
                    p.moveTo(9f, 6.5f); p.lineTo(9.8f, 4f); p.lineTo(14.2f, 4f); p.lineTo(15f, 6.5f);
                    p.moveTo(7f, 6.5f); p.lineTo(7.8f, 19.5f); p.lineTo(16.2f, 19.5f); p.lineTo(17f, 6.5f);
                    c.drawPath(p, stroke);
                    break;
                case MORE:
                    c.drawCircle(6f, 12f, 1.7f, fill);
                    c.drawCircle(12f, 12f, 1.7f, fill);
                    c.drawCircle(18f, 12f, 1.7f, fill);
                    break;
                case CHEVRON_DOWN:
                    stroke.setStrokeWidth(2.4f);
                    p.moveTo(5.5f, 9f); p.lineTo(12f, 15.5f); p.lineTo(18.5f, 9f);
                    c.drawPath(p, stroke);
                    break;
                case CLOSE:
                    stroke.setStrokeWidth(2.1f);
                    c.drawLine(6.5f, 6.5f, 17.5f, 17.5f, stroke);
                    c.drawLine(17.5f, 6.5f, 6.5f, 17.5f, stroke);
                    break;
                case CHECK:
                    stroke.setStrokeWidth(2.2f);
                    p.moveTo(5f, 12.5f); p.lineTo(9.5f, 17f); p.lineTo(19f, 7f);
                    c.drawPath(p, stroke);
                    break;
                case LYRICS:
                    stroke.setStrokeWidth(1.85f);
                    rf.set(4f, 4.5f, 20f, 16.5f);
                    c.drawRoundRect(rf, 3f, 3f, stroke);
                    p.moveTo(8f, 16.5f); p.lineTo(7.5f, 20.5f); p.lineTo(11.8f, 16.5f);
                    c.drawPath(p, stroke);
                    c.drawLine(7.5f, 8.8f, 16.5f, 8.8f, stroke);
                    c.drawLine(7.5f, 12.4f, 13.5f, 12.4f, stroke);
                    break;
                case SPATIAL:
                case HEADPHONES:
                    stroke.setStrokeWidth(1.85f);
                    rf.set(4.5f, 4.5f, 19.5f, 19.5f);
                    c.drawArc(rf, 180f, 180f, false, stroke);
                    rf.set(4f, 12f, 8.2f, 19f);
                    c.drawRoundRect(rf, 1.8f, 1.8f, fill);
                    rf.set(15.8f, 12f, 20f, 19f);
                    c.drawRoundRect(rf, 1.8f, 1.8f, fill);
                    break;
                case SLIDERS:
                    stroke.setStrokeWidth(1.85f);
                    c.drawLine(4f, 7f, 20f, 7f, stroke);
                    c.drawLine(4f, 12f, 20f, 12f, stroke);
                    c.drawLine(4f, 17f, 20f, 17f, stroke);
                    c.drawCircle(9f, 7f, 2.2f, fill);
                    c.drawCircle(15.5f, 12f, 2.2f, fill);
                    c.drawCircle(11f, 17f, 2.2f, fill);
                    break;
                case METER:
                case WAVE:
                case EQ:
                    stroke.setStrokeWidth(2.1f);
                    c.drawLine(5f, 13f, 5f, 11f, stroke);
                    c.drawLine(9.5f, 17.5f, 9.5f, 6.5f, stroke);
                    c.drawLine(14f, 20f, 14f, 4f, stroke);
                    c.drawLine(18.5f, 15.5f, 18.5f, 8.5f, stroke);
                    break;
                case LOSSLESS:
                    stroke.setStrokeWidth(1.7f);
                    c.drawLine(3f, 12f, 3f, 12f, stroke);
                    c.drawLine(6.5f, 9.5f, 6.5f, 14.5f, stroke);
                    c.drawLine(10f, 6f, 10f, 18f, stroke);
                    c.drawLine(13.5f, 8f, 13.5f, 16f, stroke);
                    c.drawLine(17f, 5f, 17f, 19f, stroke);
                    c.drawLine(20.5f, 10f, 20.5f, 14f, stroke);
                    break;
                case UPDATE:
                    stroke.setStrokeWidth(1.85f);
                    rf.set(4.5f, 4.5f, 19.5f, 19.5f);
                    c.drawArc(rf, -40f, 290f, false, stroke);
                    p.moveTo(15.5f, 4.2f); p.lineTo(19.2f, 7.2f); p.lineTo(15.8f, 9.4f);
                    c.drawPath(p, stroke);
                    break;
                case SUN:
                    stroke.setStrokeWidth(1.8f);
                    c.drawCircle(12f, 12f, 4.2f, stroke);
                    for (int i = 0; i < 8; i++) {
                        double a = i * Math.PI / 4.0;
                        c.drawLine(
                                12f + (float) Math.cos(a) * 6.8f, 12f + (float) Math.sin(a) * 6.8f,
                                12f + (float) Math.cos(a) * 9.4f, 12f + (float) Math.sin(a) * 9.4f,
                                stroke);
                    }
                    break;
                case MOON: {
                    Path outer = new Path();
                    Path cut = new Path();
                    outer.addCircle(12f, 12.2f, 7.6f, Path.Direction.CW);
                    cut.addCircle(15.6f, 9.2f, 6.4f, Path.Direction.CW);
                    outer.op(cut, Path.Op.DIFFERENCE);
                    c.drawPath(outer, fill);
                    break;
                }
                case DISC:
                    stroke.setStrokeWidth(1.8f);
                    c.drawCircle(12f, 12f, 8.8f, stroke);
                    c.drawCircle(12f, 12f, 2.8f, stroke);
                    c.drawArc(new RectF(6.8f, 6.8f, 17.2f, 17.2f), -65f, 55f, false, stroke);
                    break;
                case COPY:
                    stroke.setStrokeWidth(1.8f);
                    rf.set(8.5f, 8.5f, 19f, 19f);
                    c.drawRoundRect(rf, 2f, 2f, stroke);
                    p.moveTo(6f, 15.5f); p.lineTo(5f, 15.5f);
                    p.lineTo(5f, 5f); p.lineTo(15.5f, 5f); p.lineTo(15.5f, 6f);
                    c.drawPath(p, stroke);
                    break;
            }
            c.restore();
        }
    }
}
