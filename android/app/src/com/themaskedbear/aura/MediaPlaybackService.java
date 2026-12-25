package com.themaskedbear.aura;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.SharedPreferences;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioTrack;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Binder;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Process;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.List;

/**
 * Foreground media playback service for AURA Android.
 *
 * Guarantees glitch-free, exact-speed playback via:
 * - Strict AudioTrack.write() loop (zero silently dropped partial writes / speed skips).
 * - Hardware sample-rate verification (`track.getSampleRate()` fed straight to Rust SincResampler).
 * - >= 250 ms ring buffer + 2048-frame JNI blocks for mobile CPU headroom.
 * - Explicit Output Mode selector: AUTO (32f native), 16-BIT PCM, or 48 kHz Safe.
 * - AudioManager focus handling, becoming-noisy headphone disconnect pause,
 *   playlist queue (Prev / Next / auto-advance), embedded album art, and live underrun/peak telemetry.
 */
public class MediaPlaybackService extends Service {
    public static final String CHANNEL_ID = "aura_playback";
    public static final int NOTIF_ID = 7001;
    public static final String ACTION_TOGGLE = "com.themaskedbear.aura.ACTION_TOGGLE";
    public static final String ACTION_PREV = "com.themaskedbear.aura.ACTION_PREV";
    public static final String ACTION_NEXT = "com.themaskedbear.aura.ACTION_NEXT";
    public static final String ACTION_STOP = "com.themaskedbear.aura.ACTION_STOP";

    public static final int OUT_MODE_AUTO_32F = 0;
    public static final int OUT_MODE_PCM_16 = 1;
    public static final int OUT_MODE_SAFE_48K = 2;

    public interface Listener {
        void onTrackChanged(JSONObject info, String filePath, Bitmap art, String outputMode, boolean isSpatialMaster);
        void onPlaybackState(boolean playing, long posFrame, long totalFrames, int srcSr, int outSr, int underruns, float peakL, float peakR);
        void onError(String message);
    }

    public final class LocalBinder extends Binder {
        public MediaPlaybackService getService() { return MediaPlaybackService.this; }
    }

    private final IBinder binder = new LocalBinder();
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final Object lock = new Object();

    private Listener listener;
    private MediaSession mediaSession;
    private AudioManager audioManager;
    private AudioFocusRequest focusRequest;
    private SharedPreferences prefs;

    private AudioTrack audioTrack;
    private Thread audioThread;

    private volatile boolean playing = false;
    private volatile boolean stopRequested = false;
    private volatile boolean paused = false;
    private volatile boolean floatMode = true;
    private volatile boolean resumeOnFocusGain = false;
    private volatile float duckFactor = 1.0f;

    private JSONObject currentInfo;
    private String currentPath = "";
    private Bitmap currentArt;
    private boolean currentIsSpatialMaster = false;
    private String outputMode = "AUTO 32f";
    private int srcSampleRate = 48000;
    private int outSampleRate = 48000;
    private long totalFrames = 0;
    private int lastUnderruns = 0;
    private int outputModePref = OUT_MODE_AUTO_32F;

    private boolean spatialFx = false; // Default DIRECT bit-transparent for stereo/mono!
    private String profile = "reference";
    private float userGain = 1.0f;
    private float yawDeg = 0f;
    private float pitchDeg = 0f;
    private float rollDeg = 0f;

    private final List<String> queue = new ArrayList<>();
    private int queueIndex = -1;
    private boolean noisyRegistered = false;

    private final BroadcastReceiver noisyReceiver = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(intent.getAction())) {
                if (isPlaying()) {
                    pause();
                    notifyError("Paused — audio output disconnected.");
                }
            }
        }
    };

    private final AudioManager.OnAudioFocusChangeListener focusListener = change -> {
        if (change == AudioManager.AUDIOFOCUS_LOSS) {
            resumeOnFocusGain = false;
            duckFactor = 1.0f;
            applyEffectiveGain();
            pause();
        } else if (change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) {
            resumeOnFocusGain = isPlaying();
            pause();
        } else if (change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK) {
            duckFactor = 0.25f;
            applyEffectiveGain();
        } else if (change == AudioManager.AUDIOFOCUS_GAIN) {
            duckFactor = 1.0f;
            applyEffectiveGain();
            if (resumeOnFocusGain) {
                resumeOnFocusGain = false;
                resume();
            }
        }
    };

    @Override
    public void onCreate() {
        super.onCreate();
        prefs = getSharedPreferences("aura_prefs", MODE_PRIVATE);
        outputModePref = prefs.getInt("output_mode", OUT_MODE_AUTO_32F);
        audioManager = (AudioManager) getSystemService(Context.AUDIO_SERVICE);
        createChannel();

        mediaSession = new MediaSession(this, "AURA");
        mediaSession.setCallback(new MediaSession.Callback() {
            @Override public void onPlay() { resume(); }
            @Override public void onPause() { pause(); }
            @Override public void onStop() { stopPlayback(); }
            @Override public void onSkipToNext() { playNext(); }
            @Override public void onSkipToPrevious() { playPrev(); }
            @Override public void onSeekTo(long posMs) {
                if (srcSampleRate > 0) {
                    seekFrame((posMs * srcSampleRate) / 1000L);
                }
            }
        });
        mediaSession.setActive(true);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && intent.getAction() != null) {
            String a = intent.getAction();
            if (ACTION_TOGGLE.equals(a)) togglePlayPause();
            else if (ACTION_PREV.equals(a)) playPrev();
            else if (ACTION_NEXT.equals(a)) playNext();
            else if (ACTION_STOP.equals(a)) stopPlayback();
        }
        return START_NOT_STICKY;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return binder;
    }

    public void setListener(Listener l) {
        this.listener = l;
        if (l != null && currentInfo != null) {
            l.onTrackChanged(currentInfo, currentPath, currentArt, outputMode, currentIsSpatialMaster);
            long pos = AuraNative.playerPosition();
            l.onPlaybackState(playing && !paused, pos, totalFrames, srcSampleRate, outSampleRate, lastUnderruns, 0f, 0f);
        }
    }

    public boolean isPlaying() { return playing && !paused; }
    public boolean hasTrack() { return currentInfo != null; }
    public JSONObject getCurrentInfo() { return currentInfo; }
    public String getCurrentPath() { return currentPath; }
    public Bitmap getCurrentArt() { return currentArt; }
    public String getOutputMode() { return outputMode; }
    public int getOutputModePref() { return outputModePref; }
    public int getSrcSampleRate() { return srcSampleRate; }
    public int getOutSampleRate() { return outSampleRate; }
    public long getTotalFrames() { return totalFrames; }
    public int getUnderruns() { return lastUnderruns; }
    public boolean isSpatialFx() { return spatialFx; }
    public boolean isCurrentSpatialMaster() { return currentIsSpatialMaster; }
    public String getProfile() { return profile; }

    public void setQueue(List<String> paths) {
        synchronized (lock) {
            queue.clear();
            if (paths != null) {
                for (String p : paths) {
                    if (p != null && !p.isEmpty()) queue.add(p);
                }
            }
            queueIndex = currentPath.isEmpty() ? -1 : queue.indexOf(currentPath);
        }
    }

    public boolean hasPrev() {
        synchronized (lock) { return !queue.isEmpty(); }
    }

    public boolean hasNext() {
        synchronized (lock) { return queue.size() > 1; }
    }

    public void playNext() {
        String next = null;
        synchronized (lock) {
            if (queue.isEmpty()) return;
            int idx = queue.indexOf(currentPath);
            if (idx < 0) idx = queueIndex;
            int n = (idx + 1) % queue.size();
            next = queue.get(n);
            queueIndex = n;
        }
        if (next != null && new File(next).exists()) {
            openAndPlay(next);
        }
    }

    public void playPrev() {
        long cur = AuraNative.playerPosition();
        if (srcSampleRate > 0 && cur > (long) srcSampleRate * 3L) {
            seekFrame(0);
            return;
        }
        String prev = null;
        synchronized (lock) {
            if (queue.isEmpty()) return;
            int idx = queue.indexOf(currentPath);
            if (idx < 0) idx = queueIndex;
            int p = (idx - 1 + queue.size()) % queue.size();
            prev = queue.get(p);
            queueIndex = p;
        }
        if (prev != null && new File(prev).exists()) {
            openAndPlay(prev);
        }
    }

    public void setOutputModePref(int mode) {
        this.outputModePref = mode;
        if (prefs != null) prefs.edit().putInt("output_mode", mode).apply();
        if (currentInfo != null && !currentPath.isEmpty()) {
            final String path = currentPath;
            final long pos = AuraNative.playerPosition();
            final boolean wasPaused = paused;
            openAndPlayAt(path, pos, wasPaused, false);
        }
    }

    public void openAndPlay(String path) {
        openAndPlayAt(path, 0L, false, true);
    }

    private void openAndPlayAt(String path, long startFrame, boolean startPaused, boolean resetFxForNewTrack) {
        stopPlaybackInternal(false);
        new Thread(() -> {
            String raw = AuraNative.playerOpen(path);
            JSONObject obj;
            try {
                obj = new JSONObject(raw);
            } catch (Exception e) {
                notifyError("Failed parsing player metadata: " + e.getMessage());
                return;
            }
            if (!obj.optBoolean("ok", false)) {
                notifyError(obj.optString("error", "Could not open .aura file."));
                return;
            }
            boolean isDsd = obj.optBoolean("isDsd", false);
            boolean isSpatial = obj.optBoolean("isSpatial", false);
            int fileSr = obj.optInt("outSampleRate", obj.optInt("sampleRate", 48000));
            if (fileSr <= 0) fileSr = 48000;
            long frames = obj.optLong("totalFrames", 0);

            // Extract embedded cover artwork safely without decoding audio
            Bitmap art = null;
            if (!isDsd && obj.optBoolean("hasArt", false)) {
                art = loadArtBitmap(path);
            }

            // Default: DIRECT bit-transparent for plain stereo/mono; Binaural only for spatial masters
            boolean effectiveFx = !isDsd && (resetFxForNewTrack ? isSpatial : spatialFx);
            if (resetFxForNewTrack) {
                spatialFx = isSpatial;
            }

            // Initialize AudioTrack honoring output mode preference and checking hardware sample rate
            AudioTrack track = createAudioTrack(fileSr);
            if (track == null) {
                notifyError("AudioTrack init failed for " + fileSr + " Hz. Try 48k SAFE mode.");
                AuraNative.playerClose();
                synchronized (lock) { playing = false; }
                return;
            }
            int actualSr = track.getSampleRate();
            if (actualSr <= 0) actualSr = fileSr;

            // Lock Rust resampler output rate to AudioTrack's EXACT hardware rate!
            AuraNative.playerSetOutRate(actualSr);
            AuraNative.playerSetOptions(effectiveFx, isDsd ? "reference" : profile, userGain * duckFactor);
            AuraNative.playerSetHead(yawDeg, pitchDeg, rollDeg);
            if (startFrame > 0L) {
                AuraNative.playerSeek(Math.min(frames, startFrame));
            }

            String modeLabel = buildModeLabel(isDsd, fileSr, actualSr, floatMode, effectiveFx);
            synchronized (lock) {
                currentInfo = obj;
                currentPath = path;
                currentArt = art;
                currentIsSpatialMaster = isSpatial;
                srcSampleRate = fileSr;
                outSampleRate = actualSr;
                totalFrames = frames;
                lastUnderruns = 0;
                outputMode = modeLabel;
                paused = startPaused;
                stopRequested = false;
                playing = true;
                audioTrack = track;
                int qi = queue.indexOf(path);
                if (qi >= 0) queueIndex = qi;
            }

            if (!startPaused) {
                requestFocus();
                registerNoisy();
            }

            updateMediaSession(obj, !startPaused, startFrame);
            try {
                Notification notif = buildNotification(obj, !startPaused);
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
                } else {
                    startForeground(NOTIF_ID, notif);
                }
            } catch (Exception ignored) {}

            final JSONObject fInfo = obj;
            final Bitmap fArt = art;
            final String fMode = modeLabel;
            final int fSrcSr = fileSr;
            final int fOutSr = actualSr;
            final long fFrames = frames;
            final boolean fSp = isSpatial;
            mainHandler.post(() -> {
                if (listener != null) {
                    listener.onTrackChanged(fInfo, path, fArt, fMode, fSp);
                    listener.onPlaybackState(!startPaused, startFrame, fFrames, fSrcSr, fOutSr, 0, 0f, 0f);
                }
            });

            startRenderLoop(track, actualSr);
        }, "aura-open").start();
    }

    private String buildModeLabel(boolean isDsd, int srcSr, int outSr, boolean isFloat, boolean fx) {
        String srPart = (srcSr == outSr)
                ? AuraLibrary.fmtRate(srcSr)
                : (AuraLibrary.fmtRate(srcSr) + "→" + AuraLibrary.fmtRate(outSr));
        String bits = isFloat ? "32f" : "16i";
        if (isDsd) return "DSD1 · " + srPart + " · " + bits;
        String pathTag = fx ? "SPATIAL" : ("reference".equals(profile) ? "DIRECT" : profile.toUpperCase());
        return srPart + " · " + bits + " · " + pathTag;
    }

    private Bitmap loadArtBitmap(String auraPath) {
        try {
            File artDir = new File(getCacheDir(), "art");
            if (!artDir.exists()) artDir.mkdirs();
            File dst = new File(artDir, "art_" + Integer.toHexString(auraPath.hashCode()) + ".img");
            String mime = AuraNative.extractArtwork(auraPath, dst.getAbsolutePath());
            if (mime == null || mime.isEmpty() || !dst.exists() || dst.length() == 0) {
                return null;
            }
            BitmapFactory.Options bounds = new BitmapFactory.Options();
            bounds.inJustDecodeBounds = true;
            BitmapFactory.decodeFile(dst.getAbsolutePath(), bounds);
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null;
            int sample = 1;
            int maxDim = Math.max(bounds.outWidth, bounds.outHeight);
            while (maxDim / sample > 640) sample *= 2;
            BitmapFactory.Options opts = new BitmapFactory.Options();
            opts.inSampleSize = sample;
            opts.inPreferredConfig = Bitmap.Config.ARGB_8888;
            return BitmapFactory.decodeFile(dst.getAbsolutePath(), opts);
        } catch (Throwable ignored) {
            return null;
        }
    }

    private int getHalNativeRate() {
        try {
            if (audioManager != null) {
                String v = audioManager.getProperty(AudioManager.PROPERTY_OUTPUT_SAMPLE_RATE);
                if (v != null) {
                    int r = Integer.parseInt(v.trim());
                    if (r >= 8000 && r <= 192000) return r;
                }
            }
        } catch (Throwable ignored) {}
        return 48000;
    }

    private AudioTrack tryBuildTrack(int sr, int encoding, boolean requireExactRate) {
        AudioAttributes attrs = new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                .build();
        try {
            int minBytes = AudioTrack.getMinBufferSize(sr, AudioFormat.CHANNEL_OUT_STEREO, encoding);
            if (minBytes <= 0) return null;
            int frameBytes = 2 * (encoding == AudioFormat.ENCODING_PCM_FLOAT ? 4 : 2);
            // Generous >= 250 ms buffer eliminates underruns on throttled mobile CPUs
            int wantBytes = Math.max(minBytes * 4, (sr / 4) * frameBytes);
            wantBytes = ((wantBytes + frameBytes - 1) / frameBytes) * frameBytes;
            AudioFormat fmt = new AudioFormat.Builder()
                    .setSampleRate(sr)
                    .setEncoding(encoding)
                    .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                    .build();
            AudioTrack.Builder b = new AudioTrack.Builder()
                    .setAudioAttributes(attrs)
                    .setAudioFormat(fmt)
                    .setBufferSizeInBytes(wantBytes)
                    .setTransferMode(AudioTrack.MODE_STREAM);
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                b.setPerformanceMode(AudioTrack.PERFORMANCE_MODE_NONE);
            }
            AudioTrack t = b.build();
            if (t.getState() == AudioTrack.STATE_INITIALIZED) {
                if (requireExactRate && t.getSampleRate() != sr) {
                    t.release();
                    return null;
                }
                floatMode = (encoding == AudioFormat.ENCODING_PCM_FLOAT);
                return t;
            }
            t.release();
        } catch (Throwable ignored) {}
        return null;
    }

    private AudioTrack createAudioTrack(int sr) {
        int halSr = getHalNativeRate();
        if (outputModePref == OUT_MODE_SAFE_48K) {
            AudioTrack t = tryBuildTrack(48000, AudioFormat.ENCODING_PCM_16BIT, false);
            if (t != null) return t;
            return tryBuildTrack(halSr, AudioFormat.ENCODING_PCM_16BIT, false);
        }
        if (outputModePref == OUT_MODE_PCM_16) {
            AudioTrack t = tryBuildTrack(sr, AudioFormat.ENCODING_PCM_16BIT, true);
            if (t != null) return t;
            t = tryBuildTrack(halSr, AudioFormat.ENCODING_PCM_16BIT, false);
            if (t != null) return t;
            return tryBuildTrack(48000, AudioFormat.ENCODING_PCM_16BIT, false);
        }
        // OUT_MODE_AUTO_32F: prefer native-rate exact 32-bit float, then 16-bit native, then HAL native rate
        AudioTrack t = tryBuildTrack(sr, AudioFormat.ENCODING_PCM_FLOAT, true);
        if (t != null) return t;
        t = tryBuildTrack(sr, AudioFormat.ENCODING_PCM_16BIT, true);
        if (t != null) return t;
        t = tryBuildTrack(halSr, AudioFormat.ENCODING_PCM_FLOAT, false);
        if (t != null) return t;
        t = tryBuildTrack(halSr, AudioFormat.ENCODING_PCM_16BIT, false);
        if (t != null) return t;
        return tryBuildTrack(48000, AudioFormat.ENCODING_PCM_16BIT, false);
    }

    private void startRenderLoop(AudioTrack track, int trackSr) {
        audioThread = new Thread(() -> {
            Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO);
            final int blockFrames = 2048;
            final float[] fbuf = new float[blockFrames * 2];
            final short[] sbuf = new short[blockFrames * 2];
            long lastUiUpdate = 0;
            long lastMetaUpdate = 0;
            boolean eofAdvance = false;

            try {
                if (!paused) track.play();
                while (!stopRequested) {
                    if (paused) {
                        Thread.sleep(25);
                        continue;
                    }
                    int got = AuraNative.playerRead(fbuf, blockFrames);
                    if (got <= 0) {
                        if (stopRequested) break;
                        // Reached clean EOF
                        if (hasNext() && queueIndex >= 0 && queueIndex + 1 < queue.size()) {
                            eofAdvance = true;
                            break;
                        }
                        paused = true;
                        try { track.pause(); track.flush(); } catch (Exception ignored) {}
                        AuraNative.playerSeek(0);
                        updateNotificationAndSession(false, 0);
                        postState(false, 0, 0f, 0f);
                        continue;
                    }
                    int samples = got * 2;
                    if (floatMode) {
                        int off = 0;
                        while (off < samples && !stopRequested && !paused) {
                            int w = track.write(fbuf, off, samples - off, AudioTrack.WRITE_BLOCKING);
                            if (w < 0) {
                                notifyError("AudioTrack float error (" + w + ") — try 16-BIT or 48k SAFE mode.");
                                stopRequested = true;
                                break;
                            }
                            if (w == 0) {
                                Thread.sleep(4);
                                continue;
                            }
                            off += w;
                        }
                    } else {
                        for (int i = 0; i < samples; i++) {
                            float v = fbuf[i];
                            if (!Float.isFinite(v)) v = 0f;
                            if (v > 1f) v = 1f;
                            else if (v < -1f) v = -1f;
                            sbuf[i] = (short) Math.round(v * 32767f);
                        }
                        int off = 0;
                        while (off < samples && !stopRequested && !paused) {
                            int w = track.write(sbuf, off, samples - off, AudioTrack.WRITE_BLOCKING);
                            if (w < 0) {
                                notifyError("AudioTrack PCM error (" + w + ") — try 48k SAFE mode.");
                                stopRequested = true;
                                break;
                            }
                            if (w == 0) {
                                Thread.sleep(4);
                                continue;
                            }
                            off += w;
                        }
                    }

                    long now = System.currentTimeMillis();
                    if (now - lastUiUpdate > 65) {
                        lastUiUpdate = now;
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                            try { lastUnderruns = track.getUnderrunCount(); } catch (Throwable ignored) {}
                        }
                        long pos = AuraNative.playerPosition();
                        long pk = AuraNative.playerGetPeakLR();
                        float pL = Float.intBitsToFloat((int) (pk >>> 32));
                        float pR = Float.intBitsToFloat((int) (pk & 0xFFFFFFFFL));
                        postState(true, pos, pL, pR);
                        if (now - lastMetaUpdate > 900) {
                            lastMetaUpdate = now;
                            updateMediaSession(currentInfo, true, pos);
                        }
                    }
                }
            } catch (InterruptedException ignored) {
            } catch (Throwable t) {
                if (!stopRequested) notifyError("Playback error: " + t.getMessage());
            }

            if (eofAdvance && !stopRequested) {
                mainHandler.post(this::playNext);
            }
        }, "aura-audio-out");
        audioThread.start();
    }

    public void togglePlayPause() {
        if (currentInfo == null) return;
        if (paused) resume(); else pause();
    }

    public void pause() {
        synchronized (lock) {
            if (!playing || paused) return;
            paused = true;
            if (audioTrack != null) {
                try { audioTrack.pause(); } catch (Exception ignored) {}
            }
        }
        long pos = AuraNative.playerPosition();
        updateNotificationAndSession(false, pos);
        postState(false, pos, 0f, 0f);
    }

    public void resume() {
        requestFocus();
        registerNoisy();
        synchronized (lock) {
            if (!playing || !paused) return;
            paused = false;
            if (audioTrack != null) {
                try { audioTrack.play(); } catch (Exception ignored) {}
            }
        }
        long pos = AuraNative.playerPosition();
        updateNotificationAndSession(true, pos);
        postState(true, pos, 0f, 0f);
    }

    public void seekFrame(long frame) {
        if (currentInfo == null) return;
        long clamped = Math.max(0L, Math.min(totalFrames, frame));
        AuraNative.playerSeek(clamped);
        synchronized (lock) {
            if (audioTrack != null) {
                try {
                    audioTrack.pause();
                    audioTrack.flush();
                    if (!paused) audioTrack.play();
                } catch (Exception ignored) {}
            }
        }
        postState(!paused, clamped, 0f, 0f);
        updateMediaSession(currentInfo, !paused, clamped);
    }

    public void setHead(float yaw, float pitch, float roll) {
        yawDeg = yaw;
        pitchDeg = pitch;
        rollDeg = roll;
        AuraNative.playerSetHead(yaw, pitch, roll);
    }

    private void applyEffectiveGain() {
        boolean isDsd = currentInfo != null && currentInfo.optBoolean("isDsd", false);
        AuraNative.playerSetOptions(!isDsd && spatialFx, isDsd ? "reference" : profile, userGain * duckFactor);
    }

    public void setSpatialOptions(boolean enableFx, String drcProfile, float masterGain) {
        this.spatialFx = enableFx;
        this.profile = (drcProfile != null && !drcProfile.isEmpty()) ? drcProfile : "reference";
        this.userGain = masterGain;
        boolean isDsd = currentInfo != null && currentInfo.optBoolean("isDsd", false);
        AuraNative.playerSetOptions(!isDsd && this.spatialFx, isDsd ? "reference" : this.profile, this.userGain * duckFactor);
        if (currentInfo != null) {
            outputMode = buildModeLabel(isDsd, srcSampleRate, outSampleRate, floatMode, !isDsd && this.spatialFx);
            final JSONObject fInfo = currentInfo;
            final String fPath = currentPath;
            final Bitmap fArt = currentArt;
            final String fMode = outputMode;
            final boolean fSp = currentIsSpatialMaster;
            mainHandler.post(() -> {
                if (listener != null) listener.onTrackChanged(fInfo, fPath, fArt, fMode, fSp);
            });
        }
    }

    public void stopPlayback() {
        stopPlaybackInternal(true);
    }

    private void stopPlaybackInternal(boolean stopFg) {
        stopRequested = true;
        paused = false;
        playing = false;
        Thread t;
        AudioTrack at;
        synchronized (lock) {
            t = audioThread;
            audioThread = null;
            at = audioTrack;
            audioTrack = null;
        }
        if (at != null) {
            try { at.pause(); at.flush(); at.stop(); } catch (Exception ignored) {}
        }
        if (t != null && t != Thread.currentThread()) {
            t.interrupt();
            try { t.join(500); } catch (InterruptedException ignored) {}
        }
        if (at != null) {
            try { at.release(); } catch (Exception ignored) {}
        }
        AuraNative.playerClose();
        unregisterNoisy();
        abandonFocus();
        if (stopFg) {
            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                    stopForeground(STOP_FOREGROUND_REMOVE);
                } else {
                    stopForeground(true);
                }
            } catch (Exception ignored) {}
            currentInfo = null;
            currentArt = null;
            postState(false, 0, 0f, 0f);
        }
    }

    private void requestFocus() {
        if (audioManager == null) return;
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                if (focusRequest == null) {
                    AudioAttributes attrs = new AudioAttributes.Builder()
                            .setUsage(AudioAttributes.USAGE_MEDIA)
                            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                            .build();
                    focusRequest = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                            .setAudioAttributes(attrs)
                            .setAcceptsDelayedFocusGain(false)
                            .setOnAudioFocusChangeListener(focusListener, mainHandler)
                            .build();
                }
                audioManager.requestAudioFocus(focusRequest);
            } else {
                @SuppressWarnings("deprecation")
                int ignored = audioManager.requestAudioFocus(
                        focusListener, AudioManager.STREAM_MUSIC, AudioManager.AUDIOFOCUS_GAIN);
            }
        } catch (Throwable ignored) {}
    }

    private void abandonFocus() {
        if (audioManager == null) return;
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && focusRequest != null) {
                audioManager.abandonAudioFocusRequest(focusRequest);
            } else {
                @SuppressWarnings("deprecation")
                int ignored = audioManager.abandonAudioFocus(focusListener);
            }
        } catch (Throwable ignored) {}
    }

    private void registerNoisy() {
        if (noisyRegistered) return;
        try {
            IntentFilter f = new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY);
            if (Build.VERSION.SDK_INT >= 33) {
                registerReceiver(noisyReceiver, f, Context.RECEIVER_NOT_EXPORTED);
            } else {
                registerReceiver(noisyReceiver, f);
            }
            noisyRegistered = true;
        } catch (Throwable ignored) {}
    }

    private void unregisterNoisy() {
        if (!noisyRegistered) return;
        try {
            unregisterReceiver(noisyReceiver);
        } catch (Throwable ignored) {}
        noisyRegistered = false;
    }

    private void postState(boolean isPlaying, long pos, float peakL, float peakR) {
        final int sSr = srcSampleRate;
        final int oSr = outSampleRate;
        final long tot = totalFrames;
        final int ur = lastUnderruns;
        mainHandler.post(() -> {
            if (listener != null) listener.onPlaybackState(isPlaying, pos, tot, sSr, oSr, ur, peakL, peakR);
        });
    }

    private void notifyError(String msg) {
        mainHandler.post(() -> {
            if (listener != null) listener.onError(msg);
        });
    }

    private void updateNotificationAndSession(boolean isPlaying, long pos) {
        if (currentInfo == null) return;
        updateMediaSession(currentInfo, isPlaying, pos);
        NotificationManager nm = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        if (nm != null) {
            nm.notify(NOTIF_ID, buildNotification(currentInfo, isPlaying));
        }
    }

    private void updateMediaSession(JSONObject info, boolean isPlaying, long posFrame) {
        if (mediaSession == null || info == null) return;
        String title = info.optString("title", "");
        if (title.isEmpty()) title = new File(currentPath).getName();
        String artist = info.optString("artist", "AURA Lossless");
        String album = info.optString("album", "");
        long durMs = Math.round(info.optDouble("duration", 0.0) * 1000.0);
        long posMs = srcSampleRate > 0 ? (posFrame * 1000L) / srcSampleRate : 0L;

        MediaMetadata.Builder mb = new MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, title)
                .putString(MediaMetadata.METADATA_KEY_ARTIST, artist)
                .putString(MediaMetadata.METADATA_KEY_ALBUM, album)
                .putLong(MediaMetadata.METADATA_KEY_DURATION, durMs);
        if (currentArt != null) {
            mb.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, currentArt);
        }
        mediaSession.setMetadata(mb.build());

        long actions = PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE
                | PlaybackState.ACTION_STOP | PlaybackState.ACTION_SEEK_TO
                | PlaybackState.ACTION_SKIP_TO_PREVIOUS | PlaybackState.ACTION_SKIP_TO_NEXT;
        mediaSession.setPlaybackState(new PlaybackState.Builder()
                .setActions(actions)
                .setState(isPlaying ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED,
                        posMs, 1.0f)
                .build());
    }

    private Notification buildNotification(JSONObject info, boolean isPlaying) {
        String title = info.optString("title", "");
        if (title.isEmpty()) title = new File(currentPath).getName();
        String artist = info.optString("artist", "");
        String sub = (artist.isEmpty() ? "" : artist + " · ") + outputMode;

        int imm = Build.VERSION.SDK_INT >= Build.VERSION_CODES.M ? PendingIntent.FLAG_IMMUTABLE : 0;
        PendingIntent openPi = PendingIntent.getActivity(
                this, 0,
                new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
                imm | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent prevPi = PendingIntent.getService(
                this, 1,
                new Intent(this, MediaPlaybackService.class).setAction(ACTION_PREV),
                imm | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent togglePi = PendingIntent.getService(
                this, 2,
                new Intent(this, MediaPlaybackService.class).setAction(ACTION_TOGGLE),
                imm | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent nextPi = PendingIntent.getService(
                this, 3,
                new Intent(this, MediaPlaybackService.class).setAction(ACTION_NEXT),
                imm | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent stopPi = PendingIntent.getService(
                this, 4,
                new Intent(this, MediaPlaybackService.class).setAction(ACTION_STOP),
                imm | PendingIntent.FLAG_UPDATE_CURRENT);

        Notification.Builder nb = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                ? new Notification.Builder(this, CHANNEL_ID)
                : new Notification.Builder(this);

        nb.setSmallIcon(R.drawable.ic_stat_aura)
                .setColor(0xFFA4DCA2)
                .setContentTitle(title)
                .setContentText(sub)
                .setContentIntent(openPi)
                .setOngoing(isPlaying)
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .addAction(new Notification.Action.Builder(
                        android.R.drawable.ic_media_previous, "Prev", prevPi).build())
                .addAction(new Notification.Action.Builder(
                        isPlaying ? android.R.drawable.ic_media_pause : android.R.drawable.ic_media_play,
                        isPlaying ? "Pause" : "Play", togglePi).build())
                .addAction(new Notification.Action.Builder(
                        android.R.drawable.ic_media_next, "Next", nextPi).build())
                .addAction(new Notification.Action.Builder(
                        android.R.drawable.ic_menu_close_clear_cancel, "Stop", stopPi).build());
        if (currentArt != null) {
            nb.setLargeIcon(currentArt);
        }

        Notification.MediaStyle style = new Notification.MediaStyle()
                .setMediaSession(mediaSession.getSessionToken())
                .setShowActionsInCompactView(0, 1, 2);
        nb.setStyle(style);
        return nb.build();
    }

    private void createChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            NotificationChannel ch = new NotificationChannel(
                    CHANNEL_ID, "AURA Audio Playback", NotificationManager.IMPORTANCE_LOW);
            ch.setDescription("Controls for active .aura lossless playback");
            NotificationManager nm = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
            if (nm != null) nm.createNotificationChannel(ch);
        }
    }

    @Override
    public void onDestroy() {
        stopPlaybackInternal(false);
        if (mediaSession != null) {
            mediaSession.release();
            mediaSession = null;
        }
        super.onDestroy();
    }

    public static float[] parsePeaks(JSONObject info) {
        JSONArray arr = info.optJSONArray("peaks");
        if (arr == null || arr.length() == 0) return new float[0];
        float[] out = new float[arr.length()];
        for (int i = 0; i < arr.length(); i++) {
            out[i] = (float) arr.optDouble(i, 0.25);
        }
        return out;
    }
}
