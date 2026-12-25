package com.themaskedbear.aura;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.RadialGradient;
import android.graphics.Rect;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.util.LruCache;
import android.util.TypedValue;
import android.widget.TextView;

import java.io.File;

/**
 * Material 3 Expressive design tokens:
 * - Warm sage-charcoal OLED dark surfaces (#10130F -> #1B1F19 -> #252A22) with sage-mint accent (#A4DCA2)
 * - Soft dynamic pastel tonal palette derived directly from each track's album artwork
 * - Optional crisp sage-cream light mode (#F7FBF2)
 */
public final class AuraTheme {
    // Global sage-charcoal dark palette
    public static final int DARK_BG        = 0xFF10130F;
    public static final int DARK_SURFACE   = 0xFF1A1E18;
    public static final int DARK_SURFACE2  = 0xFF242921;
    public static final int DARK_SURFACE3  = 0xFF2F352B;
    public static final int DARK_PRIMARY   = 0xFFA4DCA2; // soft sage mint
    public static final int DARK_ON_PRIM   = 0xFF0F2912;
    public static final int DARK_PRIM_CONT = 0xFF2C422B;
    public static final int DARK_TEXT      = 0xFFECEFE8;
    public static final int DARK_TEXT_SUB  = 0xFFA8B0A3;
    public static final int DARK_TEXT_MUTE = 0xFF747D6F;
    public static final int DARK_OUTLINE   = 0xFF3E463A;
    public static final int DARK_HAIRLINE  = 0x1FFFFFFF;

    // Optional soft sage-cream light palette
    public static final int LIGHT_BG        = 0xFFF6FAF1;
    public static final int LIGHT_SURFACE   = 0xFFECEFE6;
    public static final int LIGHT_SURFACE2  = 0xFFE2E7DC;
    public static final int LIGHT_SURFACE3  = 0xFFD6DDD0;
    public static final int LIGHT_PRIMARY   = 0xFF2B6B35;
    public static final int LIGHT_ON_PRIM   = 0xFFFFFFFF;
    public static final int LIGHT_PRIM_CONT = 0xFFBCECB7;
    public static final int LIGHT_TEXT      = 0xFF141A13;
    public static final int LIGHT_TEXT_SUB  = 0xFF4B5548;
    public static final int LIGHT_TEXT_MUTE = 0xFF707B6D;
    public static final int LIGHT_OUTLINE   = 0xFFAEB8AA;
    public static final int LIGHT_HAIRLINE  = 0x16000000;

    // Semantic colors
    public static final int ACCENT_EMERALD = 0xFFA4DCA2;
    public static final int ACCENT_SKY     = 0xFF9CD4FF;
    public static final int ACCENT_CORAL   = 0xFFFFB4AB;
    public static final int ACCENT_ERROR   = 0xFFEF6C66;

    // Curated fallback tonal pairs [primaryBlob, secondaryBlob] when a file has no embedded cover
    private static final int[][] FALLBACK_SEEDS = {
            {0xFFD93F7B, 0xFFF5A900}, // Berry & Amber
            {0xFF6B5BE6, 0xFFDF7AB8}, // Lavender & Blush
            {0xFF2C7A7B, 0xFF81B2FF}, // Pine & Sky
            {0xFFB55D3C, 0xFFEAB308}, // Terracotta & Gold
            {0xFF3E63DD, 0xFF38BDF8}, // Cobalt & Cyan
            {0xFF4F7A4D, 0xFFA4DCA2}, // Forest & Sage
    };

    /** Derived Material 3 Expressive tonal scheme for a track's Now Playing & Mini-Player. */
    public static final class TonalScheme {
        public final int accentPastel;   // bright pastel Play button / wavy line / active bar
        public final int onAccent;       // dark icon/text on accentPastel
        public final int tonalButton;    // soft dark Prev/Next/action chip fill
        public final int onTonalButton;  // light icon on tonalButton
        public final int deepBg;         // bottom background / docked mini-player tint
        public final int seedA;          // primary artwork hue
        public final int seedB;          // secondary artwork hue

        TonalScheme(int accentPastel, int onAccent, int tonalButton, int onTonalButton,
                    int deepBg, int seedA, int seedB) {
            this.accentPastel = accentPastel;
            this.onAccent = onAccent;
            this.tonalButton = tonalButton;
            this.onTonalButton = onTonalButton;
            this.deepBg = deepBg;
            this.seedA = seedA;
            this.seedB = seedB;
        }
    }

    private static final LruCache<String, Bitmap> THUMB_CACHE = new LruCache<>(72);
    private static final Typeface TF_DISPLAY = Typeface.create("sans-serif", Typeface.BOLD);
    private static final Typeface TF_MEDIUM = Typeface.create("sans-serif-medium", Typeface.NORMAL);
    private static final Typeface TF_REGULAR = Typeface.create("sans-serif", Typeface.NORMAL);
    private static final Typeface TF_MONO = Typeface.create("monospace", Typeface.NORMAL);

    public boolean dark = true;

    public AuraTheme(boolean dark) { this.dark = dark; }

    public int bg()         { return dark ? DARK_BG : LIGHT_BG; }
    public int surface()    { return dark ? DARK_SURFACE : LIGHT_SURFACE; }
    public int surface2()   { return dark ? DARK_SURFACE2 : LIGHT_SURFACE2; }
    public int surface3()   { return dark ? DARK_SURFACE3 : LIGHT_SURFACE3; }
    public int primary()    { return dark ? DARK_PRIMARY : LIGHT_PRIMARY; }
    public int onPrimary()  { return dark ? DARK_ON_PRIM : LIGHT_ON_PRIM; }
    public int primCont()   { return dark ? DARK_PRIM_CONT : LIGHT_PRIM_CONT; }
    public int text()       { return dark ? DARK_TEXT : LIGHT_TEXT; }
    public int textSub()    { return dark ? DARK_TEXT_SUB : LIGHT_TEXT_SUB; }
    public int textMute()   { return dark ? DARK_TEXT_MUTE : LIGHT_TEXT_MUTE; }
    public int outline()    { return dark ? DARK_OUTLINE : LIGHT_OUTLINE; }
    public int hairline()   { return dark ? DARK_HAIRLINE : LIGHT_HAIRLINE; }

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
        tv.setLetterSpacing(-0.02f);
        tv.setIncludeFontPadding(false);
        return tv;
    }

    public static TextView styleHeading(TextView tv, float sp, int color) {
        tv.setTypeface(TF_MEDIUM);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        tv.setTextColor(color);
        tv.setLetterSpacing(-0.005f);
        return tv;
    }

    public static TextView styleBody(TextView tv, float sp, int color) {
        tv.setTypeface(TF_REGULAR);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        tv.setTextColor(color);
        return tv;
    }

    public static TextView styleTabular(TextView tv, float sp, int color, boolean medium) {
        tv.setTypeface(medium ? TF_MEDIUM : TF_MONO);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        tv.setTextColor(color);
        tv.setFontFeatureSettings("tnum");
        return tv;
    }

    /** Extract harmonious M3 Expressive pastel tonal scheme from album art (or deterministic fallback). */
    public static TonalScheme deriveTonal(Bitmap art, String key) {
        int seedA, seedB;
        if (art != null && !art.isRecycled()) {
            int[] pair = extractSeeds(art);
            seedA = pair[0];
            seedB = pair[1];
        } else {
            int idx = Math.abs((key == null ? "aura" : key).hashCode()) % FALLBACK_SEEDS.length;
            seedA = FALLBACK_SEEDS[idx][0];
            seedB = FALLBACK_SEEDS[idx][1];
        }

        float[] hsv = new float[3];
        Color.colorToHSV(seedA, hsv);
        if (hsv[1] < 0.09f) {
            // Neutral monochrome/B&W cover: calm warm pearl & sage-charcoal rather than a false hue tint
            return new TonalScheme(0xFFE6ECE2, 0xFF141A13, 0xFF2B312A, 0xFFF2F5F0, 0xFF121511, 0xFF6B7369, 0xFF424A40);
        }
        float h = hsv[0];
        int pastel = Color.HSVToColor(new float[]{h, Math.max(0.24f, Math.min(0.42f, hsv[1] * 0.55f + 0.14f)), 0.99f});
        int onPastel = Color.HSVToColor(new float[]{h, Math.min(0.55f, hsv[1] * 0.7f + 0.1f), 0.18f});
        int tonalBtn = Color.HSVToColor(new float[]{h, Math.min(0.32f, hsv[1] * 0.45f + 0.12f), 0.28f});
        int onTonal = Color.HSVToColor(new float[]{h, 0.08f, 0.94f});
        int deep = Color.HSVToColor(new float[]{h, Math.min(0.42f, hsv[1] * 0.5f + 0.12f), 0.12f});
        return new TonalScheme(pastel, onPastel, tonalBtn, onTonal, deep, seedA, seedB);
    }

    private static int[] extractSeeds(Bitmap art) {
        try {
            Bitmap tiny = Bitmap.createScaledBitmap(art, 20, 20, true);
            float[] hsv = new float[3];
            double r1 = 0, g1 = 0, b1 = 0, w1 = 0;
            double r2 = 0, g2 = 0, b2 = 0, w2 = 0;
            for (int y = 0; y < 20; y++) {
                for (int x = 0; x < 20; x++) {
                    int px = tiny.getPixel(x, y);
                    Color.colorToHSV(px, hsv);
                    double w = 0.12 + hsv[1] * hsv[1] * 2.5 * (1.0 - Math.abs(hsv[2] - 0.55));
                    if (y < 12) {
                        r1 += Color.red(px) * w; g1 += Color.green(px) * w; b1 += Color.blue(px) * w; w1 += w;
                    } else {
                        r2 += Color.red(px) * w; g2 += Color.green(px) * w; b2 += Color.blue(px) * w; w2 += w;
                    }
                }
            }
            if (tiny != art) tiny.recycle();
            int a = Color.rgb(
                    w1 > 0 ? Math.min(255, (int) (r1 / w1)) : 180,
                    w1 > 0 ? Math.min(255, (int) (g1 / w1)) : 90,
                    w1 > 0 ? Math.min(255, (int) (b1 / w1)) : 130);
            int b = Color.rgb(
                    w2 > 0 ? Math.min(255, (int) (r2 / w2)) : 120,
                    w2 > 0 ? Math.min(255, (int) (g2 / w2)) : 140,
                    w2 > 0 ? Math.min(255, (int) (b2 / w2)) : 90);
            return new int[]{a, b};
        } catch (Throwable ignored) {
            return FALLBACK_SEEDS[0];
        }
    }

    /** Generate warm heavily blurred full-screen backdrop for Lyrics / Now Playing bottom. */
    public static Bitmap makeBlurredBackdrop(Bitmap art, TonalScheme scheme) {
        int w = 96, h = 160;
        Bitmap out = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        Canvas c = new Canvas(out);
        if (art != null && !art.isRecycled()) {
            Bitmap small = Bitmap.createScaledBitmap(art, 48, 80, true);
            Bitmap blurred = fastBoxBlur(small, 7, 3);
            if (small != art) small.recycle();
            Paint bp = new Paint(Paint.FILTER_BITMAP_FLAG);
            c.drawBitmap(blurred, null, new Rect(0, 0, w, h), bp);
            if (blurred != small) blurred.recycle();
            Paint scrim = new Paint();
            scrim.setShader(new LinearGradient(0, 0, 0, h,
                    new int[]{withAlpha(scheme.deepBg, 145), withAlpha(scheme.deepBg, 185), withAlpha(scheme.deepBg, 232)},
                    new float[]{0f, 0.52f, 1f}, Shader.TileMode.CLAMP));
            c.drawRect(0, 0, w, h, scrim);
        } else {
            c.drawColor(scheme.deepBg);
            Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
            p.setShader(new RadialGradient(w * 0.65f, h * 0.25f, w * 1.1f,
                    withAlpha(scheme.seedA, 155), Color.TRANSPARENT, Shader.TileMode.CLAMP));
            c.drawRect(0, 0, w, h, p);
            p.setShader(new RadialGradient(w * 0.2f, h * 0.62f, w * 0.95f,
                    withAlpha(scheme.seedB, 115), Color.TRANSPARENT, Shader.TileMode.CLAMP));
            c.drawRect(0, 0, w, h, p);
            Paint scrim = new Paint();
            scrim.setShader(new LinearGradient(0, 0, 0, h,
                    new int[]{0x44000000, 0x88000000, 0xCC000000},
                    new float[]{0f, 0.55f, 1f}, Shader.TileMode.CLAMP));
            c.drawRect(0, 0, w, h, scrim);
        }
        return out;
    }

    /** Generate organic abstract botanical/wave artwork when a track has no cover. */
    public static Bitmap makeOrganicCover(TonalScheme scheme, int size) {
        Bitmap bmp = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888);
        Canvas c = new Canvas(bmp);
        int softCanvas = blend(scheme.seedA, Color.WHITE, 0.78f);
        c.drawColor(softCanvas);

        Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
        // Large organic scalloped petal/wave silhouette
        android.graphics.Path petal = new android.graphics.Path();
        float cx = size * 0.62f, cy = size * 0.44f;
        float baseR = size * 0.44f;
        int lobes = 7;
        for (int i = 0; i <= 140; i++) {
            double ang = (Math.PI * 2.0 * i) / 140.0;
            double mod = 0.78 + 0.26 * Math.sin(ang * lobes + 0.4);
            float r = (float) (baseR * mod);
            float x = cx + (float) Math.cos(ang) * r;
            float y = cy + (float) Math.sin(ang) * r;
            if (i == 0) petal.moveTo(x, y);
            else petal.lineTo(x, y);
        }
        petal.close();
        p.setColor(scheme.seedA);
        c.drawPath(petal, p);

        // Warm secondary pebble shape
        p.setColor(scheme.seedB);
        c.save();
        c.rotate(-22f, size * 0.28f, size * 0.64f);
        c.drawOval(size * 0.04f, size * 0.38f, size * 0.50f, size * 0.90f, p);
        c.restore();

        // Subtle luminous accent highlight
        p.setColor(withAlpha(Color.WHITE, 55));
        c.drawCircle(size * 0.32f, size * 0.26f, size * 0.16f, p);
        return bmp;
    }

    private static Bitmap fastBoxBlur(Bitmap src, int radius, int passes) {
        int w = src.getWidth(), h = src.getHeight();
        int[] cur = new int[w * h];
        int[] tmp = new int[w * h];
        src.getPixels(cur, 0, w, 0, 0, w, h);
        for (int p = 0; p < passes; p++) {
            for (int y = 0; y < h; y++) {
                int row = y * w;
                for (int x = 0; x < w; x++) {
                    int rr = 0, gg = 0, bb = 0, cnt = 0;
                    int x0 = Math.max(0, x - radius), x1 = Math.min(w - 1, x + radius);
                    for (int k = x0; k <= x1; k++) {
                        int px = cur[row + k];
                        rr += (px >> 16) & 0xFF; gg += (px >> 8) & 0xFF; bb += px & 0xFF; cnt++;
                    }
                    tmp[row + x] = 0xFF000000 | ((rr / cnt) << 16) | ((gg / cnt) << 8) | (bb / cnt);
                }
            }
            for (int x = 0; x < w; x++) {
                for (int y = 0; y < h; y++) {
                    int rr = 0, gg = 0, bb = 0, cnt = 0;
                    int y0 = Math.max(0, y - radius), y1 = Math.min(h - 1, y + radius);
                    for (int k = y0; k <= y1; k++) {
                        int px = tmp[k * w + x];
                        rr += (px >> 16) & 0xFF; gg += (px >> 8) & 0xFF; bb += px & 0xFF; cnt++;
                    }
                    cur[y * w + x] = 0xFF000000 | ((rr / cnt) << 16) | ((gg / cnt) << 8) | (bb / cnt);
                }
            }
        }
        Bitmap out = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        out.setPixels(cur, 0, w, 0, 0, w, h);
        return out;
    }

    public static Bitmap getCachedThumb(String auraPath) {
        return auraPath == null ? null : THUMB_CACHE.get(auraPath);
    }

    public static void putCachedThumb(String auraPath, Bitmap bmp) {
        if (auraPath != null && bmp != null && !bmp.isRecycled()) THUMB_CACHE.put(auraPath, bmp);
    }

    public static Bitmap extractThumbSync(Context ctx, String auraPath, int maxDim) {
        Bitmap hit = THUMB_CACHE.get(auraPath);
        if (hit != null && !hit.isRecycled()) return hit;
        try {
            File src = new File(auraPath);
            if (!src.exists()) return null;
            File dir = new File(ctx.getCacheDir(), "art");
            if (!dir.exists()) dir.mkdirs();
            String sig = auraPath + "|" + src.length() + "|" + src.lastModified();
            File dst = new File(dir, "th_" + Integer.toHexString(sig.hashCode()) + "_" + src.length() + ".img");
            if (!dst.exists() || dst.length() == 0) {
                String mime = AuraNative.extractArtwork(auraPath, dst.getAbsolutePath());
                if (mime == null || mime.isEmpty() || !dst.exists() || dst.length() == 0) return null;
            }
            BitmapFactory.Options bo = new BitmapFactory.Options();
            bo.inJustDecodeBounds = true;
            BitmapFactory.decodeFile(dst.getAbsolutePath(), bo);
            if (bo.outWidth <= 0 || bo.outHeight <= 0) return null;
            int sample = 1, md = Math.max(bo.outWidth, bo.outHeight);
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

    public static void evictThumb(String auraPath) {
        if (auraPath != null) THUMB_CACHE.remove(auraPath);
    }
}
