package com.themaskedbear.aura;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.RadialGradient;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.util.LruCache;
import android.util.TypedValue;
import android.widget.TextView;

import java.io.File;

/**
 * Design system tokens, typography, artwork dominant-color extraction,
 * and silky downsampled ambient mesh blur for AURA Android.
 */
public final class AuraTheme {
    // Signature dark OLED palette (Apple Music / Tidal flagship calm)
    public static final int DARK_BG        = 0xFF07070A;
    public static final int DARK_SURFACE   = 0xFF14141A;
    public static final int DARK_SURFACE2  = 0xFF1D1D26;
    public static final int DARK_GLASS     = 0xCC121218;
    public static final int DARK_GLASS_HI  = 0xE61A1A23;
    public static final int DARK_HAIRLINE  = 0x1AFFFFFF; // 10% white
    public static final int DARK_TEXT      = 0xFFFFFFFF;
    public static final int DARK_TEXT_SUB  = 0xA8FFFFFF; // 66% white
    public static final int DARK_TEXT_MUTE = 0x6EFFFFFF; // 43% white

    // Crisp alabaster light palette (optional toggle)
    public static final int LIGHT_BG        = 0xFFF7F7FA;
    public static final int LIGHT_SURFACE   = 0xFFFFFFFF;
    public static final int LIGHT_SURFACE2  = 0xFFEEEEF3;
    public static final int LIGHT_GLASS     = 0xE0F9F9FC;
    public static final int LIGHT_GLASS_HI  = 0xF2FFFFFF;
    public static final int LIGHT_HAIRLINE  = 0x14000000;
    public static final int LIGHT_TEXT      = 0xFF0D0D12;
    public static final int LIGHT_TEXT_SUB  = 0x990D0D12;
    public static final int LIGHT_TEXT_MUTE = 0x660D0D12;

    // Refined jewel semantic accents (never garish neon boxes)
    public static final int ACCENT_APPLE    = 0xFFFA2D48; // luminous crimson-rose
    public static final int ACCENT_EMERALD  = 0xFF34D399; // bit-exact verified
    public static final int ACCENT_AMBER    = 0xFFFBBF24; // warning / encoding
    public static final int ACCENT_SKY      = 0xFF38BDF8; // spatial / hi-res
    public static final int ACCENT_CORAL    = 0xFFFF5E6C; // error / delete

    private static final int[][] FALLBACK_PALETTES = {
            {0xFF5B4BDB, 0xFF1F8A9C}, // Indigo -> Teal
            {0xFFC02678, 0xFF4F46E5}, // Berry -> Violet
            {0xFF0F766E, 0xFF2563EB}, // Pine -> Sapphire
            {0xFF9333EA, 0xFFDB2777}, // Amethyst -> Rose
            {0xFF1D4ED8, 0xFF0EA5E9}, // Royal -> Cerulean
            {0xFFB45309, 0xFF9D174D}, // Amber -> Wine
    };

    private static final LruCache<String, Bitmap> THUMB_CACHE = new LruCache<>(64);
    private static final Typeface TF_DISPLAY = Typeface.create("sans-serif", Typeface.BOLD);
    private static final Typeface TF_MEDIUM = Typeface.create("sans-serif-medium", Typeface.NORMAL);
    private static final Typeface TF_REGULAR = Typeface.create("sans-serif", Typeface.NORMAL);
    private static final Typeface TF_MONO = Typeface.create("monospace", Typeface.NORMAL);

    public boolean dark = true;

    public AuraTheme(boolean dark) { this.dark = dark; }

    public int bg()        { return dark ? DARK_BG : LIGHT_BG; }
    public int surface()   { return dark ? DARK_SURFACE : LIGHT_SURFACE; }
    public int surface2()  { return dark ? DARK_SURFACE2 : LIGHT_SURFACE2; }
    public int glass()     { return dark ? DARK_GLASS : LIGHT_GLASS; }
    public int glassHi()   { return dark ? DARK_GLASS_HI : LIGHT_GLASS_HI; }
    public int hairline()  { return dark ? DARK_HAIRLINE : LIGHT_HAIRLINE; }
    public int text()      { return dark ? DARK_TEXT : LIGHT_TEXT; }
    public int textSub()   { return dark ? DARK_TEXT_SUB : LIGHT_TEXT_SUB; }
    public int textMute()  { return dark ? DARK_TEXT_MUTE : LIGHT_TEXT_MUTE; }
    public int primary()   { return dark ? ACCENT_APPLE : 0xFFE11D48; }

    public static int dp(Context ctx, float v) {
        return Math.round(v * ctx.getResources().getDisplayMetrics().density);
    }

    public static int withAlpha(int color, int alpha0to255) {
        return (Math.max(0, Math.min(255, alpha0to255)) << 24) | (color & 0x00FFFFFF);
    }

    public static int blend(int a, int b, float t) {
        t = Math.max(0f, Math.min(1f, t));
        int ia = Color.alpha(a), ir = Color.red(a), ig = Color.green(a), ib = Color.blue(a);
        int ja = Color.alpha(b), jr = Color.red(b), jg = Color.green(b), jb = Color.blue(b);
        return Color.argb(
                Math.round(ia + (ja - ia) * t),
                Math.round(ir + (jr - ir) * t),
                Math.round(ig + (jg - ig) * t),
                Math.round(ib + (jb - ib) * t));
    }

    public static TextView styleDisplay(TextView tv, float sp, int color) {
        tv.setTypeface(TF_DISPLAY);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        tv.setTextColor(color);
        tv.setLetterSpacing(-0.025f);
        tv.setIncludeFontPadding(false);
        return tv;
    }

    public static TextView styleHeading(TextView tv, float sp, int color) {
        tv.setTypeface(TF_MEDIUM);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        tv.setTextColor(color);
        tv.setLetterSpacing(-0.01f);
        return tv;
    }

    public static TextView styleBody(TextView tv, float sp, int color) {
        tv.setTypeface(TF_REGULAR);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        tv.setTextColor(color);
        return tv;
    }

    public static TextView styleTabular(TextView tv, float sp, int color, boolean bold) {
        tv.setTypeface(bold ? TF_MEDIUM : TF_MONO);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        tv.setTextColor(color);
        tv.setFontFeatureSettings("tnum");
        return tv;
    }

    /** Extract 2 harmonious colors [primary, secondary] from artwork or deterministic track hash. */
    public static int[] extractPalette(Bitmap art, String key) {
        if (art != null && !art.isRecycled()) {
            try {
                Bitmap tiny = Bitmap.createScaledBitmap(art, 20, 20, true);
                float[] hsv = new float[3];
                double r1 = 0, g1 = 0, b1 = 0, w1 = 0;
                double r2 = 0, g2 = 0, b2 = 0, w2 = 0;
                for (int y = 0; y < 20; y++) {
                    for (int x = 0; x < 20; x++) {
                        int px = tiny.getPixel(x, y);
                        Color.colorToHSV(px, hsv);
                        // Favor vivid, mid-brightness pixels
                        double sat = hsv[1];
                        double val = hsv[2];
                        double w = 0.15 + sat * sat * 2.2 * (1.0 - Math.abs(val - 0.58));
                        if (y < 11) {
                            r1 += Color.red(px) * w;
                            g1 += Color.green(px) * w;
                            b1 += Color.blue(px) * w;
                            w1 += w;
                        } else {
                            r2 += Color.red(px) * w;
                            g2 += Color.green(px) * w;
                            b2 += Color.blue(px) * w;
                            w2 += w;
                        }
                    }
                }
                if (tiny != art) tiny.recycle();
                int c1 = clampVivid(
                        w1 > 0 ? (int) (r1 / w1) : 90,
                        w1 > 0 ? (int) (g1 / w1) : 75,
                        w1 > 0 ? (int) (b1 / w1) : 210);
                int c2 = clampVivid(
                        w2 > 0 ? (int) (r2 / w2) : 35,
                        w2 > 0 ? (int) (g2 / w2) : 120,
                        w2 > 0 ? (int) (b2 / w2) : 165);
                return new int[]{c1, c2};
            } catch (Throwable ignored) {}
        }
        int idx = Math.abs((key == null ? "aura" : key).hashCode()) % FALLBACK_PALETTES.length;
        return new int[]{FALLBACK_PALETTES[idx][0], FALLBACK_PALETTES[idx][1]};
    }

    private static int clampVivid(int r, int g, int b) {
        float[] hsv = new float[3];
        Color.RGBToHSV(Math.max(0, Math.min(255, r)),
                Math.max(0, Math.min(255, g)),
                Math.max(0, Math.min(255, b)), hsv);
        hsv[1] = Math.max(0.28f, Math.min(0.78f, hsv[1] * 1.15f));
        hsv[2] = Math.max(0.32f, Math.min(0.72f, hsv[2]));
        return Color.HSVToColor(hsv);
    }

    /** Generate a silky low-res ambient mesh bitmap to draw edge-to-edge behind Now Playing. */
    public static Bitmap makeAmbientWallpaper(Bitmap art, int[] pal, boolean dark) {
        int w = 96, h = 160;
        Bitmap out = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        Canvas c = new Canvas(out);
        if (art != null && !art.isRecycled()) {
            // Downsample + heavily blur album art for real Apple-Music atmospheric wash
            Bitmap small = Bitmap.createScaledBitmap(art, 48, 80, true);
            Bitmap blurred = fastBoxBlur(small, 6, 3);
            if (small != art) small.recycle();
            Paint bp = new Paint(Paint.FILTER_BITMAP_FLAG);
            c.drawBitmap(blurred, null, new android.graphics.Rect(0, 0, w, h), bp);
            if (blurred != small) blurred.recycle();
            // Deep velvet scrim so text stays crystal sharp
            Paint scrim = new Paint();
            scrim.setShader(new LinearGradient(0, 0, 0, h,
                    new int[]{withAlpha(dark ? 0xFF0A0A10 : 0xFFF5F5FA, dark ? 145 : 190),
                            withAlpha(dark ? 0xFF08080D : 0xFFF2F2F8, dark ? 175 : 210),
                            withAlpha(dark ? 0xFF050508 : 0xFFEEEEF5, dark ? 238 : 235)},
                    new float[]{0f, 0.5f, 1f}, Shader.TileMode.CLAMP));
            c.drawRect(0, 0, w, h, scrim);
        } else {
            // Rich layered mesh aura gradient
            c.drawColor(dark ? 0xFF090910 : 0xFFF4F4FA);
            Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
            p.setShader(new RadialGradient(w * 0.25f, h * 0.22f, w * 0.95f,
                    withAlpha(pal[0], dark ? 135 : 70), Color.TRANSPARENT, Shader.TileMode.CLAMP));
            c.drawRect(0, 0, w, h, p);
            p.setShader(new RadialGradient(w * 0.85f, h * 0.52f, w * 0.92f,
                    withAlpha(pal[1], dark ? 115 : 58), Color.TRANSPARENT, Shader.TileMode.CLAMP));
            c.drawRect(0, 0, w, h, p);
            p.setShader(new LinearGradient(0, h * 0.55f, 0, h,
                    Color.TRANSPARENT, dark ? 0xEE06060A : 0xEEF4F4F8, Shader.TileMode.CLAMP));
            c.drawRect(0, 0, w, h, p);
        }
        return out;
    }

    /** Fast 3-pass separable box blur approximating a wide Gaussian (zero RenderScript deps). */
    private static Bitmap fastBoxBlur(Bitmap src, int radius, int passes) {
        int w = src.getWidth(), h = src.getHeight();
        int[] cur = new int[w * h];
        int[] tmp = new int[w * h];
        src.getPixels(cur, 0, w, 0, 0, w, h);
        for (int p = 0; p < passes; p++) {
            // Horizontal pass
            for (int y = 0; y < h; y++) {
                int row = y * w;
                for (int x = 0; x < w; x++) {
                    int rr = 0, gg = 0, bb = 0, cnt = 0;
                    int x0 = Math.max(0, x - radius);
                    int x1 = Math.min(w - 1, x + radius);
                    for (int k = x0; k <= x1; k++) {
                        int px = cur[row + k];
                        rr += (px >> 16) & 0xFF;
                        gg += (px >> 8) & 0xFF;
                        bb += px & 0xFF;
                        cnt++;
                    }
                    tmp[row + x] = 0xFF000000 | ((rr / cnt) << 16) | ((gg / cnt) << 8) | (bb / cnt);
                }
            }
            // Vertical pass
            for (int x = 0; x < w; x++) {
                for (int y = 0; y < h; y++) {
                    int rr = 0, gg = 0, bb = 0, cnt = 0;
                    int y0 = Math.max(0, y - radius);
                    int y1 = Math.min(h - 1, y + radius);
                    for (int k = y0; k <= y1; k++) {
                        int px = tmp[k * w + x];
                        rr += (px >> 16) & 0xFF;
                        gg += (px >> 8) & 0xFF;
                        bb += px & 0xFF;
                        cnt++;
                    }
                    cur[y * w + x] = 0xFF000000 | ((rr / cnt) << 16) | ((gg / cnt) << 8) | (bb / cnt);
                }
            }
        }
        Bitmap out = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        out.setPixels(cur, 0, w, 0, 0, w, h);
        return out;
    }

    /** Load cached artwork thumbnail for a library track (or null if absent). */
    public static Bitmap getCachedThumb(String auraPath) {
        return auraPath == null ? null : THUMB_CACHE.get(auraPath);
    }

    public static void putCachedThumb(String auraPath, Bitmap bmp) {
        if (auraPath != null && bmp != null && !bmp.isRecycled()) {
            THUMB_CACHE.put(auraPath, bmp);
        }
    }

    public static Bitmap extractThumbSync(Context ctx, String auraPath, int maxDim) {
        Bitmap hit = THUMB_CACHE.get(auraPath);
        if (hit != null && !hit.isRecycled()) return hit;
        try {
            File dir = new File(ctx.getCacheDir(), "art");
            if (!dir.exists()) dir.mkdirs();
            File dst = new File(dir, "th_" + Integer.toHexString(auraPath.hashCode()) + ".img");
            if (!dst.exists() || dst.length() == 0) {
                String mime = AuraNative.extractArtwork(auraPath, dst.getAbsolutePath());
                if (mime == null || mime.isEmpty() || !dst.exists() || dst.length() == 0) return null;
            }
            BitmapFactory.Options bo = new BitmapFactory.Options();
            bo.inJustDecodeBounds = true;
            BitmapFactory.decodeFile(dst.getAbsolutePath(), bo);
            if (bo.outWidth <= 0 || bo.outHeight <= 0) return null;
            int sample = 1;
            int md = Math.max(bo.outWidth, bo.outHeight);
            while (md / sample > maxDim) sample *= 2;
            BitmapFactory.Options oo = new BitmapFactory.Options();
            oo.inSampleSize = sample;
            oo.inPreferredConfig = Bitmap.Config.ARGB_8888;
            Bitmap bmp = BitmapFactory.decodeFile(dst.getAbsolutePath(), oo);
            if (bmp != null) THUMB_CACHE.put(auraPath, bmp);
            return bmp;
        } catch (Throwable ignored) {
            return null;
        }
    }
}
