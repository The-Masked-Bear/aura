package com.themaskedbear.aura;

/**
 * JNI bindings to the zero-dependency Rust AURA native engine (`libaura_jni.so`).
 */
public final class AuraNative {
    static {
        System.loadLibrary("aura_jni");
    }

    private AuraNative() {}

    public static native String convertFile(
            String inPath,
            String outPath,
            int levelCode,
            int parityK,
            int parityP,
            String title,
            String artist);

    public static native String verifyFile(String path);

    public static native String repairFile(String inPath, String outPath);

    public static native String inspectFile(String path);

    public static native String playerOpen(String path);

    /** Returns number of stereo frames written to {@code outBuf} (length >= maxFrames * 2). */
    public static native int playerRead(float[] outBuf, int maxFrames);

    public static native void playerSeek(long frame);

    public static native long playerPosition();

    public static native void playerSetHead(float yawDeg, float pitchDeg, float rollDeg);

    public static native void playerSetOptions(boolean binaural, String profile, float gain);

    public static native void playerSetOutRate(int outRateHz);

    /** Returns packed stereo peak bits: high 32 bits = L float, low 32 bits = R float. */
    public static native long playerGetPeakLR();

    /** Extracts embedded ARTW cover artwork to outPath without decoding audio; returns MIME or "". */
    public static native String extractArtwork(String auraPath, String outPath);

    public static native void playerClose();
}
