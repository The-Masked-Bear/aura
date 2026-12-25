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
import java.util.Collections;
import java.util.List;
import java.util.Random;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Hardened foreground media playback service for AURA Android.
 *
 * - Serializes native open / seek / option / stop commands on a single background executor
 *   with generation counters (eliminates concurrent open races & main-thread ANRs).
 * - Strict AudioTrack.write() loop preserving unwritten tail across pause/resume (zero sample skips).
 * - Hardware sample-rate lock (`track.getSampleRate()` -> 16-tap windowed-sinc resampler).
 * - >= 250 ms ring buffer, 2048-frame JNI blocks, AudioFocus & becoming-noisy protection.
 * - Real Shuffle, Repeat (Off / All / One), Play Next, Queue editing, and Sleep Timer.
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

    public static final int REPEAT_OFF = 0;
    public static final int REPEAT_ALL = 1;
    public static final int REPEAT_ONE = 2;

    public interface Listener {
        void onTrackChanged(JSONObject info, String filePath, Bitmap art, String outputMode, boolean isSpatialMaster);
        void onPlaybackState(boolean playing, long posFrame, long totalFrames, int srcSr, int outSr, int underruns, float peakL, float peakR);
        void onStopped();
        void onError(String message);
    }

    public final class LocalBinder extends Binder {
        public MediaPlaybackService getService() { return MediaPlaybackService.this; }
    }

    private final IBinder binder = new LocalBinder();
    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final Object lock = new Object();
    private final ExecutorService cmdExec = Executors.newSingleThreadExecutor(r -> {
        Thread t = new Thread(r, "aura-cmd");
        t.setPriority(Thread.NORM_PRIORITY + 1);
        return t;
    });
    private final AtomicInteger openGen = new AtomicInteger(0);
    private final AtomicInteger seekGen = new AtomicInteger(0);
    private final AtomicInteger lastSeekReqId = new AtomicInteger(0);
    private final Random rng = new Random();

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

    private boolean spatialFx = false;
    private String profile = "reference";
    private float userGain = 1.0f;
    private float yawDeg = 0f;
    private float pitchDeg = 0f;
    private float rollDeg = 0f;

    // Queue + Shuffle + Repeat
    private final List<String> baseQueue = new ArrayList<>();
    private final List<String> playQueue = new ArrayList<>();
    private int queueIndex = -1;
    private boolean shuffleEnabled = false;
    private int repeatMode = REPEAT_OFF;
    private boolean noisyRegistered = false;

    // Sleep timer
    private long sleepDeadlineMs = 0L; // > 0 when timed sleep active
    private boolean sleepEndOfTrack = false;
    private final Runnable sleepRunnable = () -> {
        sleepDeadlineMs = 0L;
        sleepEndOfTrack = false;
        stopPlayback();
        notifyError("Sleep timer ended — playback stopped.");
    };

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
            applyEffectiveGainAsync();
            pause();
        } else if (change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) {
            resumeOnFocusGain = isPlaying();
            pause();
        } else if (change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK) {
            duckFactor = 0.25f;
            applyEffectiveGainAsync();
        } else if (change == AudioManager.AUDIOFOCUS_GAIN) {
            duckFactor = 1.0f;
            applyEffectiveGainAsync();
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
        shuffleEnabled = prefs.getBoolean("shuffle_enabled", false);
        repeatMode = prefs.getInt("repeat_mode", REPEAT_OFF);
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
    public void onTaskRemoved(Intent rootIntent) {
        if (!isPlaying()) {
            stopPlayback();
            stopSelf();
        }
        super.onTaskRemoved(rootIntent);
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
    public boolean isShuffleEnabled() { return shuffleEnabled; }
    public int getRepeatMode() { return repeatMode; }
    public boolean isSleepEndOfTrack() { return sleepEndOfTrack; }
    public long getSleepRemainingMs() {
        if (sleepDeadlineMs <= 0L) return 0L;
        return Math.max(0L, sleepDeadlineMs - System.currentTimeMillis());
    }

    public List<String> getQueuePaths() {
        synchronized (lock) {
            return new ArrayList<>(playQueue);
        }
    }

    public void setQueue(List<String> paths) {
        synchronized (lock) {
            baseQueue.clear();
            if (paths != null) {
                for (String p : paths) {
                    if (p != null && !p.isEmpty()) baseQueue.add(p);
                }
            }
            rebuildPlayQueueLocked();
        }
    }

    private void rebuildPlayQueueLocked() {
        playQueue.clear();
        playQueue.addAll(baseQueue);
        if (shuffleEnabled && playQueue.size() > 1) {
            Collections.shuffle(playQueue, rng);
            if (!currentPath.isEmpty()) {
                int ci = playQueue.indexOf(currentPath);
                if (ci > 0) {
                    Collections.swap(playQueue, 0, ci);
                }
            }
        }
        queueIndex = currentPath.isEmpty() ? -1 : playQueue.indexOf(currentPath);
    }

    public void setShuffle(boolean enabled) {
        synchronized (lock) {
            this.shuffleEnabled = enabled;
            if (prefs != null) prefs.edit().putBoolean("shuffle_enabled", enabled).apply();
            rebuildPlayQueueLocked();
        }
    }

    public void setRepeatMode(int mode) {
        int clamped = (mode < 0 || mode > 2) ? REPEAT_OFF : mode;
        this.repeatMode = clamped;
        if (prefs != null) prefs.edit().putInt("repeat_mode", clamped).apply();
    }

    public void playNextInQueue(String path) {
        if (path == null || path.isEmpty()) return;
        synchronized (lock) {
            playQueue.remove(path);
            if (!baseQueue.contains(path)) baseQueue.add(path);
            int curIdx = currentPath.isEmpty() ? -1 : playQueue.indexOf(currentPath);
            int insertAt = Math.min(playQueue.size(), curIdx + 1);
            playQueue.add(insertAt, path);
            if (!currentPath.isEmpty()) queueIndex = playQueue.indexOf(currentPath);
        }
    }

    public void removeFromQueue(String path) {
        if (path == null || path.isEmpty()) return;
        synchronized (lock) {
            baseQueue.remove(path);
            playQueue.remove(path);
            if (!currentPath.isEmpty()) queueIndex = playQueue.indexOf(currentPath);
        }
    }

    public void setSleepTimerMinutes(int minutes) {
        mainHandler.removeCallbacks(sleepRunnable);
        sleepEndOfTrack = false;
        if (minutes <= 0) {
            sleepDeadlineMs = 0L;
            return;
        }
        long delayMs = minutes * 60_000L;
        sleepDeadlineMs = System.currentTimeMillis() + delayMs;
        mainHandler.postDelayed(sleepRunnable, delayMs);
    }

    public void setSleepEndOfTrack(boolean enabled) {
        mainHandler.removeCallbacks(sleepRunnable);
        sleepDeadlineMs = 0L;
        sleepEndOfTrack = enabled;
    }

    public void cancelSleepTimer() {
        mainHandler.removeCallbacks(sleepRunnable);
        sleepDeadlineMs = 0L;
        sleepEndOfTrack = false;
    }

    public boolean hasPrev() {
        synchronized (lock) { return !playQueue.isEmpty(); }
    }

    public boolean hasNext() {
        synchronized (lock) { return playQueue.size() > 1; }
    }

    public void playNext() {
        String next = null;
        synchronized (lock) {
            if (playQueue.isEmpty()) return;
            int idx = playQueue.indexOf(currentPath);
            if (idx < 0) idx = queueIndex;
            int n = (idx + 1) % playQueue.size();
            next = playQueue.get(n);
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
            if (playQueue.isEmpty()) return;
            int idx = playQueue.indexOf(currentPath);
            if (idx < 0) idx = queueIndex;
            int p = (idx - 1 + playQueue.size()) % playQueue.size();
            prev = playQueue.get(p);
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
        final int myGen = openGen.incrementAndGet();
        stopRequested = true; // signal any currently running render loop to exit fast

        cmdExec.execute(() -> {
            if (myGen != openGen.get()) return;
            stopPlaybackOnCmdThread(false);
            if (myGen != openGen.get()) return;

            String raw = AuraNative.playerOpen(path);
            if (myGen != openGen.get()) {
                AuraNative.playerClose();
                return;
            }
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

            Bitmap art = null;
            if (!isDsd && obj.optBoolean("hasArt", false)) {
                art = loadArtBitmap(path);
            }
            if (myGen != openGen.get()) {
                AuraNative.playerClose();
                return;
            }

            boolean effectiveFx = !isDsd && (resetFxForNewTrack ? isSpatial : spatialFx);
            if (resetFxForNewTrack) {
                spatialFx = isSpatial;
            }

            AudioTrack track = createAudioTrack(fileSr);
            if (track == null) {
                notifyError("AudioTrack init failed for " + fileSr + " Hz. Try 48k Safe Mode.");
                AuraNative.playerClose();
                synchronized (lock) { playing = false; }
                return;
            }
            if (myGen != openGen.get()) {
                try { track.release(); } catch (Exception ignored) {}
                AuraNative.playerClose();
                return;
            }
            int actualSr = track.getSampleRate();
            if (actualSr <= 0) actualSr = fileSr;

            // Worker starts lazily in Rust on first playerRead(), so these set final params with zero restarts!
            AuraNative.playerSetOutRate(actualSr);
            AuraNative.playerSetOptions(effectiveFx, isDsd ? "reference" : profile, userGain * duckFactor);
            AuraNative.playerSetHead(yawDeg, pitchDeg, rollDeg);
            if (startFrame > 0L) {
                AuraNative.playerSeek(Math.min(frames, startFrame));
            }

            String modeLabel = buildModeLabel(isDsd, fileSr, actualSr, floatMode, effectiveFx);
            synchronized (lock) {
                if (myGen != openGen.get()) {
                    try { track.release(); } catch (Exception ignored) {}
                    AuraNative.playerClose();
                    return;
                }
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
                int qi = playQueue.indexOf(path);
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
                if (listener != null && myGen == openGen.get()) {
                    listener.onTrackChanged(fInfo, path, fArt, fMode, fSp);
                    listener.onPlaybackState(!startPaused, startFrame, fFrames, fSrcSr, fOutSr, 0, 0f, 0f);
                }
            });

            startRenderLoop(track, myGen);
        });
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
            File src = new File(auraPath);
            if (!src.exists()) return null;
            File artDir = new File(getCacheDir(), "art");
            if (!artDir.exists()) artDir.mkdirs();
            String sig = auraPath + "|" + src.length() + "|" + src.lastModified();
            File dst = new File(artDir, "art_" + Integer.toHexString(sig.hashCode()) + "_" + src.length() + ".img");
            if (!dst.exists() || dst.length() == 0) {
                String mime = AuraNative.extractArtwork(auraPath, dst.getAbsolutePath());
                if (mime == null || mime.isEmpty() || !dst.exists() || dst.length() == 0) return null;
            }
            BitmapFactory.Options bounds = new BitmapFactory.Options();
            bounds.inJustDecodeBounds = true;
            BitmapFactory.decodeFile(dst.getAbsolutePath(), bounds);
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null;
            int sample = 1;
            int maxDim = Math.max(bounds.outWidth, bounds.outHeight);
            while (maxDim / sample > 768) sample *= 2;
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

    private void startRenderLoop(AudioTrack track, int myGen) {
        audioThread = new Thread(() -> {
            Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO);
            final int blockFrames = 2048;
            final float[] fbuf = new float[blockFrames * 2];
            final short[] sbuf = new short[blockFrames * 2];
            int bufOff = 0;
            int bufLen = 0;
            int seenSeekGen = seekGen.get();
            long lastUiUpdate = 0;
            long lastMetaUpdate = 0;
            boolean eofAdvance = false;
            boolean eofStopForSleep = false;

            try {
                if (!paused && myGen == openGen.get()) track.play();
                while (!stopRequested && myGen == openGen.get()) {
                    int curSg = seekGen.get();
                    if (curSg != seenSeekGen) {
                        seenSeekGen = curSg;
                        bufOff = 0;
                        bufLen = 0;
                    }
                    if (paused) {
                        Thread.sleep(25);
                        continue;
                    }
                    // Only pull next PCM block when the previous block was written completely!
                    if (bufOff >= bufLen) {
                        int got = AuraNative.playerRead(fbuf, blockFrames);
                        if (seekGen.get() != seenSeekGen) {
                            // Seek happened while reading; discard stale samples immediately
                            continue;
                        }
                        if (got <= 0) {
                            if (stopRequested || myGen != openGen.get()) break;
                            // Reached clean EOF
                            if (sleepEndOfTrack) {
                                eofStopForSleep = true;
                                break;
                            }
                            if (repeatMode == REPEAT_ONE) {
                                AuraNative.playerSeek(0);
                                bufOff = 0;
                                bufLen = 0;
                                postState(true, 0, 0f, 0f);
                                continue;
                            }
                            boolean moreInQueue;
                            synchronized (lock) {
                                moreInQueue = !playQueue.isEmpty()
                                        && (repeatMode == REPEAT_ALL
                                        || (queueIndex >= 0 && queueIndex + 1 < playQueue.size()));
                            }
                            if (moreInQueue) {
                                eofAdvance = true;
                                break;
                            }
                            paused = true;
                            try { track.pause(); track.flush(); } catch (Exception ignored) {}
                            AuraNative.playerSeek(0);
                            bufOff = 0;
                            bufLen = 0;
                            updateNotificationAndSession(false, 0);
                            postState(false, 0, 0f, 0f);
                            continue;
                        }
                        bufLen = got * 2;
                        bufOff = 0;
                        if (!floatMode) {
                            for (int i = 0; i < bufLen; i++) {
                                float v = fbuf[i];
                                if (!Float.isFinite(v)) v = 0f;
                                if (v > 1f) v = 1f;
                                else if (v < -1f) v = -1f;
                                sbuf[i] = (short) Math.round(v * 32767f);
                            }
                        }
                    }

                    // Write strictly from bufOff to bufLen; pause breaks without discarding unwritten tail!
                    while (bufOff < bufLen && !stopRequested && !paused
                            && myGen == openGen.get() && seekGen.get() == seenSeekGen) {
                        int w;
                        if (floatMode) {
                            w = track.write(fbuf, bufOff, bufLen - bufOff, AudioTrack.WRITE_BLOCKING);
                        } else {
                            w = track.write(sbuf, bufOff, bufLen - bufOff, AudioTrack.WRITE_BLOCKING);
                        }
                        if (w < 0) {
                            notifyError("AudioTrack error (" + w + ") — try 16-bit or 48k Safe Mode.");
                            stopRequested = true;
                            break;
                        }
                        if (w == 0) {
                            Thread.sleep(4);
                            continue;
                        }
                        bufOff += w;
                    }

                    long now = System.currentTimeMillis();
                    if (now - lastUiUpdate > 65 && myGen == openGen.get()) {
                        lastUiUpdate = now;
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                            try { lastUnderruns = track.getUnderrunCount(); } catch (Throwable ignored) {}
                        }
                        long pos = AuraNative.playerPosition();
                        long pk = AuraNative.playerGetPeakLR();
                        float pL = Float.intBitsToFloat((int) (pk >>> 32));
                        float pR = Float.intBitsToFloat((int) (pk & 0xFFFFFFFFL));
                        postState(!paused, pos, pL, pR);
                        if (now - lastMetaUpdate > 900) {
                            lastMetaUpdate = now;
                            updateMediaSession(currentInfo, !paused, pos);
                        }
                    }
                }
            } catch (InterruptedException ignored) {
            } catch (Throwable t) {
                if (!stopRequested && myGen == openGen.get()) {
                    notifyError("Playback error: " + t.getMessage());
                }
            }

            if (eofStopForSleep && !stopRequested && myGen == openGen.get()) {
                mainHandler.post(() -> {
                    sleepEndOfTrack = false;
                    stopPlayback();
                    notifyError("Sleep timer ended — finished current track.");
                });
            } else if (eofAdvance && !stopRequested && myGen == openGen.get()) {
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
        final long clamped = Math.max(0L, Math.min(totalFrames, frame));
        final int reqId = lastSeekReqId.incrementAndGet();
        final int myGen = openGen.get();
        seekGen.incrementAndGet();
        cmdExec.execute(() -> {
            if (reqId != lastSeekReqId.get() || myGen != openGen.get()) return;
            AuraNative.playerSeek(clamped);
            synchronized (lock) {
                if (myGen == openGen.get() && audioTrack != null) {
                    try {
                        audioTrack.pause();
                        audioTrack.flush();
                        if (!paused) audioTrack.play();
                    } catch (Exception ignored) {}
                }
            }
            if (myGen == openGen.get()) {
                postState(!paused, clamped, 0f, 0f);
                updateMediaSession(currentInfo, !paused, clamped);
            }
        });
    }

    public void setHead(float yaw, float pitch, float roll) {
        yawDeg = yaw;
        pitchDeg = pitch;
        rollDeg = roll;
        AuraNative.playerSetHead(yaw, pitch, roll);
    }

    private void applyEffectiveGainAsync() {
        final boolean isDsd = currentInfo != null && currentInfo.optBoolean("isDsd", false);
        final boolean fx = !isDsd && spatialFx;
        final String prof = isDsd ? "reference" : profile;
        final float gain = userGain * duckFactor;
        cmdExec.execute(() -> AuraNative.playerSetOptions(fx, prof, gain));
    }

    public void setSpatialOptions(boolean enableFx, String drcProfile, float masterGain) {
        this.spatialFx = enableFx;
        this.profile = (drcProfile != null && !drcProfile.isEmpty()) ? drcProfile : "reference";
        this.userGain = masterGain;
        final boolean isDsd = currentInfo != null && currentInfo.optBoolean("isDsd", false);
        final boolean effFx = !isDsd && this.spatialFx;
        final String effProf = isDsd ? "reference" : this.profile;
        final float effGain = this.userGain * duckFactor;
        final int myGen = openGen.get();

        cmdExec.execute(() -> {
            if (myGen != openGen.get()) return;
            AuraNative.playerSetOptions(effFx, effProf, effGain);
            if (currentInfo != null && myGen == openGen.get()) {
                outputMode = buildModeLabel(isDsd, srcSampleRate, outSampleRate, floatMode, effFx);
                final JSONObject fInfo = currentInfo;
                final String fPath = currentPath;
                final Bitmap fArt = currentArt;
                final String fMode = outputMode;
                final boolean fSp = currentIsSpatialMaster;
                mainHandler.post(() -> {
                    if (listener != null && myGen == openGen.get()) {
                        listener.onTrackChanged(fInfo, fPath, fArt, fMode, fSp);
                    }
                });
            }
        });
    }

    public void stopPlayback() {
        cancelSleepTimer();
        openGen.incrementAndGet();
        stopRequested = true;
        cmdExec.execute(() -> stopPlaybackOnCmdThread(true));
    }

    private void stopPlaybackOnCmdThread(boolean stopFg) {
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
                    @SuppressWarnings("deprecation")
                    boolean ignored = true;
                    stopForeground(ignored);
                }
            } catch (Exception ignored) {}
            currentInfo = null;
            currentPath = "";
            currentArt = null;
            mainHandler.post(() -> {
                if (listener != null) listener.onStopped();
            });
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
        try { unregisterReceiver(noisyReceiver); } catch (Throwable ignored) {}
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

    @SuppressWarnings("deprecation")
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
        cancelSleepTimer();
        openGen.incrementAndGet();
        stopRequested = true;
        cmdExec.shutdownNow();
        stopPlaybackOnCmdThread(false);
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
