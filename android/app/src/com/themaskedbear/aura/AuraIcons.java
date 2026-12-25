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
import android.widget.ImageView;

/**
 * Crisp 24x24 Material-Symbols-inspired vector icon library (rounded caps, zero emoji).
 */
public final class AuraIcons {
    public enum Kind {
        PLAY, PAUSE, PREV, NEXT, STOP,
        LIBRARY, CONVERT, VERIFY, PLUS, FOLDER, DOWNLOAD,
        TRASH, MORE, MORE_VERT, CHEVRON_DOWN, CHEVRON_RIGHT,
        LYRICS, SPATIAL, SLIDERS, METER, UPDATE, SUN, MOON,
        CLOSE, CHECK, LOSSLESS, WAVE, SHIELD, HEAL, COPY,
        SEARCH, SORT, FILTER, GRID, LIST, QUEUE,
        VOLUME_LOW, VOLUME_HIGH, DEVICE, INFO, ARROW_BACK,
        SHUFFLE, REPEAT, REPEAT_ONE, SHARE, TIMER, PLAY_NEXT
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
            stroke.setStrokeWidth(1.9f);

            switch (kind) {
                case PLAY:
                    p.moveTo(7f, 4.8f);
                    p.lineTo(19f, 12f);
                    p.lineTo(7f, 19.2f);
                    p.close();
                    c.drawPath(p, fill);
                    stroke.setStrokeWidth(1.2f);
                    c.drawPath(p, stroke);
                    break;
                case PAUSE:
                    rf.set(6.4f, 5f, 10.4f, 19f);
                    c.drawRoundRect(rf, 1.5f, 1.5f, fill);
                    rf.set(13.6f, 5f, 17.6f, 19f);
                    c.drawRoundRect(rf, 1.5f, 1.5f, fill);
                    break;
                case PREV:
                    // Bar + left triangle (Material style)
                    rf.set(5.4f, 5.8f, 7.6f, 18.2f);
                    c.drawRoundRect(rf, 1f, 1f, fill);
                    p.moveTo(9.2f, 12f); p.lineTo(18.6f, 5.8f); p.lineTo(18.6f, 18.2f); p.close();
                    c.drawPath(p, fill);
                    break;
                case NEXT:
                    p.moveTo(14.8f, 12f); p.lineTo(5.4f, 5.8f); p.lineTo(5.4f, 18.2f); p.close();
                    c.drawPath(p, fill);
                    rf.set(16.4f, 5.8f, 18.6f, 18.2f);
                    c.drawRoundRect(rf, 1f, 1f, fill);
                    break;
                case STOP:
                    rf.set(6f, 6f, 18f, 18f);
                    c.drawRoundRect(rf, 2.5f, 2.5f, fill);
                    break;
                case LIBRARY:
                    rf.set(4.5f, 5.5f, 17.5f, 18.5f);
                    c.drawRoundRect(rf, 2.5f, 2.5f, stroke);
                    c.drawLine(8f, 3.2f, 19f, 3.2f, stroke);
                    c.drawLine(20.5f, 6f, 20.5f, 16.5f, stroke);
                    c.drawCircle(9.4f, 14.3f, 1.6f, fill);
                    c.drawLine(10.9f, 14.3f, 10.9f, 9f, stroke);
                    c.drawLine(10.9f, 9f, 14f, 8.2f, stroke);
                    break;
                case CONVERT:
                    p.moveTo(4f, 8.5f); p.lineTo(19f, 8.5f);
                    p.moveTo(15.5f, 5f); p.lineTo(19.5f, 8.5f); p.lineTo(15.5f, 12f);
                    p.moveTo(20f, 15.5f); p.lineTo(5f, 15.5f);
                    p.moveTo(8.5f, 12f); p.lineTo(4.5f, 15.5f); p.lineTo(8.5f, 19f);
                    c.drawPath(p, stroke);
                    break;
                case VERIFY:
                case SHIELD:
                    p.moveTo(12f, 2.8f); p.lineTo(19.5f, 6f); p.lineTo(19.5f, 11.8f);
                    p.cubicTo(19.5f, 16.5f, 16.1f, 19.8f, 12f, 21.3f);
                    p.cubicTo(7.9f, 19.8f, 4.5f, 16.5f, 4.5f, 11.8f);
                    p.lineTo(4.5f, 6f); p.close();
                    c.drawPath(p, stroke);
                    p.reset();
                    p.moveTo(8.6f, 12.1f); p.lineTo(10.9f, 14.5f); p.lineTo(15.6f, 9.6f);
                    c.drawPath(p, stroke);
                    break;
                case HEAL:
                    c.drawCircle(12f, 12f, 8.8f, stroke);
                    c.drawLine(12f, 7.6f, 12f, 16.4f, stroke);
                    c.drawLine(7.6f, 12f, 16.4f, 12f, stroke);
                    break;
                case PLUS:
                    c.drawLine(12f, 5f, 12f, 19f, stroke);
                    c.drawLine(5f, 12f, 19f, 12f, stroke);
                    break;
                case FOLDER:
                    p.moveTo(3.5f, 7f); p.lineTo(3.5f, 17.8f);
                    p.lineTo(20.5f, 17.8f); p.lineTo(20.5f, 8.6f);
                    p.lineTo(12f, 8.6f); p.lineTo(10f, 6f); p.lineTo(3.5f, 6f); p.close();
                    c.drawPath(p, stroke);
                    break;
                case DOWNLOAD:
                    c.drawLine(12f, 4f, 12f, 14.5f, stroke);
                    p.moveTo(7.5f, 10.5f); p.lineTo(12f, 15f); p.lineTo(16.5f, 10.5f);
                    p.moveTo(4.5f, 19f); p.lineTo(19.5f, 19f);
                    c.drawPath(p, stroke);
                    break;
                case TRASH:
                    c.drawLine(5f, 6.5f, 19f, 6.5f, stroke);
                    p.moveTo(9f, 6.5f); p.lineTo(9.8f, 4f); p.lineTo(14.2f, 4f); p.lineTo(15f, 6.5f);
                    p.moveTo(7f, 6.5f); p.lineTo(7.8f, 19.5f); p.lineTo(16.2f, 19.5f); p.lineTo(17f, 6.5f);
                    c.drawPath(p, stroke);
                    break;
                case MORE:
                    c.drawCircle(6f, 12f, 1.6f, fill);
                    c.drawCircle(12f, 12f, 1.6f, fill);
                    c.drawCircle(18f, 12f, 1.6f, fill);
                    break;
                case MORE_VERT:
                    c.drawCircle(12f, 6f, 1.6f, fill);
                    c.drawCircle(12f, 12f, 1.6f, fill);
                    c.drawCircle(12f, 18f, 1.6f, fill);
                    break;
                case CHEVRON_DOWN:
                    stroke.setStrokeWidth(2.2f);
                    p.moveTo(6f, 9.2f); p.lineTo(12f, 15.2f); p.lineTo(18f, 9.2f);
                    c.drawPath(p, stroke);
                    break;
                case CHEVRON_RIGHT:
                    stroke.setStrokeWidth(2.0f);
                    p.moveTo(9.5f, 6f); p.lineTo(15.5f, 12f); p.lineTo(9.5f, 18f);
                    c.drawPath(p, stroke);
                    break;
                case ARROW_BACK:
                    stroke.setStrokeWidth(2.1f);
                    c.drawLine(19f, 12f, 5.5f, 12f, stroke);
                    p.moveTo(11.5f, 6f); p.lineTo(5.2f, 12f); p.lineTo(11.5f, 18f);
                    c.drawPath(p, stroke);
                    break;
                case CLOSE:
                    stroke.setStrokeWidth(2.1f);
                    c.drawLine(6.5f, 6.5f, 17.5f, 17.5f, stroke);
                    c.drawLine(17.5f, 6.5f, 6.5f, 17.5f, stroke);
                    break;
                case CHECK:
                    stroke.setStrokeWidth(2.4f);
                    p.moveTo(5f, 12.5f); p.lineTo(9.6f, 17.2f); p.lineTo(19f, 7f);
                    c.drawPath(p, stroke);
                    break;
                case LYRICS:
                    rf.set(3.5f, 4.5f, 19.5f, 16.5f);
                    c.drawRoundRect(rf, 2.8f, 2.8f, stroke);
                    p.moveTo(7.5f, 16.5f); p.lineTo(7f, 20.5f); p.lineTo(11.2f, 16.5f);
                    c.drawPath(p, stroke);
                    c.drawLine(7f, 8.8f, 15.8f, 8.8f, stroke);
                    c.drawLine(7f, 12.2f, 12.2f, 12.2f, stroke);
                    break;
                case QUEUE:
                    c.drawLine(4f, 6.5f, 17.5f, 6.5f, stroke);
                    c.drawLine(4f, 11.5f, 14.5f, 11.5f, stroke);
                    c.drawLine(4f, 16.5f, 12f, 16.5f, stroke);
                    c.drawLine(16.8f, 11f, 16.8f, 17.5f, stroke);
                    c.drawLine(16.8f, 11f, 20.2f, 10f, stroke);
                    c.drawCircle(15.2f, 17.8f, 1.8f, fill);
                    break;
                case SPATIAL:
                    rf.set(4.5f, 4.5f, 19.5f, 19.5f);
                    c.drawArc(rf, 180f, 180f, false, stroke);
                    rf.set(4f, 12f, 8.2f, 19f);
                    c.drawRoundRect(rf, 1.8f, 1.8f, fill);
                    rf.set(15.8f, 12f, 20f, 19f);
                    c.drawRoundRect(rf, 1.8f, 1.8f, fill);
                    break;
                case SLIDERS:
                    c.drawLine(4f, 7f, 20f, 7f, stroke);
                    c.drawLine(4f, 12f, 20f, 12f, stroke);
                    c.drawLine(4f, 17f, 20f, 17f, stroke);
                    c.drawCircle(9f, 7f, 2.1f, fill);
                    c.drawCircle(15.5f, 12f, 2.1f, fill);
                    c.drawCircle(11f, 17f, 2.1f, fill);
                    break;
                case DEVICE:
                    rf.set(6f, 3.5f, 18f, 20.5f);
                    c.drawRoundRect(rf, 2.2f, 2.2f, stroke);
                    c.drawCircle(12f, 14.5f, 3.2f, stroke);
                    c.drawCircle(12f, 14.5f, 1.1f, fill);
                    c.drawCircle(12f, 7.6f, 1.2f, fill);
                    break;
                case METER:
                case WAVE:
                    stroke.setStrokeWidth(2.1f);
                    c.drawLine(5f, 13.5f, 5f, 10.5f, stroke);
                    c.drawLine(9.5f, 17.5f, 9.5f, 6.5f, stroke);
                    c.drawLine(14f, 20f, 14f, 4f, stroke);
                    c.drawLine(18.5f, 15.5f, 18.5f, 8.5f, stroke);
                    break;
                case LOSSLESS:
                    stroke.setStrokeWidth(1.8f);
                    c.drawLine(4f, 10.5f, 4f, 13.5f, stroke);
                    c.drawLine(8f, 7f, 8f, 17f, stroke);
                    c.drawLine(12f, 4.5f, 12f, 19.5f, stroke);
                    c.drawLine(16f, 7.5f, 16f, 16.5f, stroke);
                    c.drawLine(20f, 10f, 20f, 14f, stroke);
                    break;
                case UPDATE:
                    rf.set(4.5f, 4.5f, 19.5f, 19.5f);
                    c.drawArc(rf, -40f, 290f, false, stroke);
                    p.moveTo(15.5f, 4.2f); p.lineTo(19.2f, 7.2f); p.lineTo(15.8f, 9.4f);
                    c.drawPath(p, stroke);
                    break;
                case SUN:
                    c.drawCircle(12f, 12f, 4.2f, stroke);
                    for (int i = 0; i < 8; i++) {
                        double a = i * Math.PI / 4.0;
                        c.drawLine(
                                12f + (float) Math.cos(a) * 6.8f, 12f + (float) Math.sin(a) * 6.8f,
                                12f + (float) Math.cos(a) * 9.3f, 12f + (float) Math.sin(a) * 9.3f,
                                stroke);
                    }
                    break;
                case MOON: {
                    Path outer = new Path(), cut = new Path();
                    outer.addCircle(12f, 12.2f, 7.6f, Path.Direction.CW);
                    cut.addCircle(15.6f, 9.2f, 6.4f, Path.Direction.CW);
                    outer.op(cut, Path.Op.DIFFERENCE);
                    c.drawPath(outer, fill);
                    break;
                }
                case SEARCH:
                    c.drawCircle(10.8f, 10.8f, 6.2f, stroke);
                    c.drawLine(15.4f, 15.4f, 19.8f, 19.8f, stroke);
                    break;
                case SORT:
                    c.drawLine(4.5f, 7f, 19.5f, 7f, stroke);
                    c.drawLine(4.5f, 12f, 15f, 12f, stroke);
                    c.drawLine(4.5f, 17f, 10.5f, 17f, stroke);
                    break;
                case FILTER:
                    c.drawLine(4.5f, 6.5f, 19.5f, 6.5f, stroke);
                    c.drawLine(7f, 12f, 17f, 12f, stroke);
                    c.drawLine(10f, 17.5f, 14f, 17.5f, stroke);
                    break;
                case GRID:
                    rf.set(4.5f, 4.5f, 10.6f, 10.6f); c.drawRoundRect(rf, 1.8f, 1.8f, stroke);
                    rf.set(13.4f, 4.5f, 19.5f, 10.6f); c.drawRoundRect(rf, 1.8f, 1.8f, stroke);
                    rf.set(4.5f, 13.4f, 10.6f, 19.5f); c.drawRoundRect(rf, 1.8f, 1.8f, stroke);
                    rf.set(13.4f, 13.4f, 19.5f, 19.5f); c.drawRoundRect(rf, 1.8f, 1.8f, stroke);
                    break;
                case LIST:
                    c.drawLine(8.5f, 7f, 19.5f, 7f, stroke);
                    c.drawLine(8.5f, 12f, 19.5f, 12f, stroke);
                    c.drawLine(8.5f, 17f, 19.5f, 17f, stroke);
                    c.drawCircle(5f, 7f, 1.2f, fill);
                    c.drawCircle(5f, 12f, 1.2f, fill);
                    c.drawCircle(5f, 17f, 1.2f, fill);
                    break;
                case VOLUME_LOW:
                    p.moveTo(6.5f, 9.8f); p.lineTo(9.8f, 9.8f); p.lineTo(13.8f, 6.5f);
                    p.lineTo(13.8f, 17.5f); p.lineTo(9.8f, 14.2f); p.lineTo(6.5f, 14.2f); p.close();
                    c.drawPath(p, fill);
                    c.drawArc(new RectF(13f, 9f, 17.5f, 15f), -45f, 90f, false, stroke);
                    break;
                case VOLUME_HIGH:
                    p.moveTo(4.2f, 9.8f); p.lineTo(7.4f, 9.8f); p.lineTo(11.4f, 6.5f);
                    p.lineTo(11.4f, 17.5f); p.lineTo(7.4f, 14.2f); p.lineTo(4.2f, 14.2f); p.close();
                    c.drawPath(p, fill);
                    c.drawArc(new RectF(10.8f, 8.8f, 15.6f, 15.2f), -45f, 90f, false, stroke);
                    c.drawArc(new RectF(10.8f, 6f, 19.2f, 18f), -45f, 90f, false, stroke);
                    break;
                case INFO:
                    c.drawCircle(12f, 12f, 8.8f, stroke);
                    c.drawLine(12f, 11f, 12f, 16.5f, stroke);
                    c.drawCircle(12f, 7.8f, 1.1f, fill);
                    break;
                case COPY:
                    rf.set(8.5f, 8.5f, 19f, 19f);
                    c.drawRoundRect(rf, 2f, 2f, stroke);
                    p.moveTo(6f, 15.5f); p.lineTo(5f, 15.5f); p.lineTo(5f, 5f); p.lineTo(15.5f, 5f); p.lineTo(15.5f, 6f);
                    c.drawPath(p, stroke);
                    break;
                case SHUFFLE:
                    p.moveTo(4f, 7f); p.lineTo(8.5f, 7f); p.lineTo(15.5f, 17f); p.lineTo(20f, 17f);
                    p.moveTo(17.2f, 14.4f); p.lineTo(20f, 17f); p.lineTo(17.2f, 19.6f);
                    p.moveTo(4f, 17f); p.lineTo(8.5f, 17f); p.lineTo(10.8f, 13.7f);
                    p.moveTo(13.2f, 10.3f); p.lineTo(15.5f, 7f); p.lineTo(20f, 7f);
                    p.moveTo(17.2f, 4.4f); p.lineTo(20f, 7f); p.lineTo(17.2f, 9.6f);
                    c.drawPath(p, stroke);
                    break;
                case REPEAT:
                    p.moveTo(17f, 4.5f); p.lineTo(19.8f, 7.2f); p.lineTo(17f, 10f);
                    p.moveTo(4.5f, 12f); p.lineTo(4.5f, 9.2f);
                    p.quadTo(4.5f, 7.2f, 6.8f, 7.2f); p.lineTo(19.5f, 7.2f);
                    p.moveTo(7f, 19.5f); p.lineTo(4.2f, 16.8f); p.lineTo(7f, 14f);
                    p.moveTo(19.5f, 12f); p.lineTo(19.5f, 14.8f);
                    p.quadTo(19.5f, 16.8f, 17.2f, 16.8f); p.lineTo(4.5f, 16.8f);
                    c.drawPath(p, stroke);
                    break;
                case REPEAT_ONE:
                    p.moveTo(17f, 4.5f); p.lineTo(19.8f, 7.2f); p.lineTo(17f, 10f);
                    p.moveTo(4.5f, 12f); p.lineTo(4.5f, 9.2f);
                    p.quadTo(4.5f, 7.2f, 6.8f, 7.2f); p.lineTo(19.5f, 7.2f);
                    p.moveTo(7f, 19.5f); p.lineTo(4.2f, 16.8f); p.lineTo(7f, 14f);
                    p.moveTo(19.5f, 12f); p.lineTo(19.5f, 14.8f);
                    p.quadTo(19.5f, 16.8f, 17.2f, 16.8f); p.lineTo(4.5f, 16.8f);
                    c.drawPath(p, stroke);
                    stroke.setStrokeWidth(1.8f);
                    c.drawLine(12.2f, 9.8f, 12.2f, 14.6f, stroke);
                    c.drawLine(10.8f, 10.6f, 12.2f, 9.8f, stroke);
                    break;
                case SHARE:
                    c.drawCircle(17.5f, 5.8f, 2.3f, stroke);
                    c.drawCircle(6.5f, 12f, 2.3f, stroke);
                    c.drawCircle(17.5f, 18.2f, 2.3f, stroke);
                    c.drawLine(8.6f, 10.9f, 15.4f, 6.9f, stroke);
                    c.drawLine(8.6f, 13.1f, 15.4f, 17.1f, stroke);
                    break;
                case TIMER:
                    c.drawLine(9.5f, 3.5f, 14.5f, 3.5f, stroke);
                    c.drawCircle(12f, 13f, 7.4f, stroke);
                    c.drawLine(12f, 13f, 12f, 8.8f, stroke);
                    c.drawLine(12f, 13f, 15.2f, 14.6f, stroke);
                    break;
                case PLAY_NEXT:
                    c.drawLine(4f, 7f, 16f, 7f, stroke);
                    c.drawLine(4f, 12f, 13f, 12f, stroke);
                    c.drawLine(4f, 17f, 13f, 17f, stroke);
                    p.moveTo(15.6f, 12.2f); p.lineTo(20.6f, 15.2f); p.lineTo(15.6f, 18.2f); p.close();
                    c.drawPath(p, fill);
                    break;
            }
            c.restore();
        }
    }
}
