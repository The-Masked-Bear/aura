package com.themaskedbear.aura;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.media.AudioAttributes;
import android.media.AudioFormat;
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

/**
 * Foreground media playback service rendering local .aura files straight through
 * AudioTrack ENCODING_PCM_FLOAT (32-bit IEEE float) with lock-screen MediaSession controls.
 */
public class MediaPlaybackService extends Service {
    public static final String CHANNEL_ID = "aura_playback";
    public static final int NOTIF_ID = 7001;
    public static final String ACTION_TOGGLE = "com.themaskedbear.aura.ACTION_TOGGLE";
    public static final String ACTION_STOP = "com.themaskedbear.aura.ACTION_STOP";

    public interface Listener {
        void onTrackChanged(JSONObject info, String filePath, String outputMode);
        void onPlaybackState(boolean playing, long posFrame, long totalFrames, int outSr);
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
    private AudioTrack audioTrack;
    private Thread audioThread;

    private volatile boolean playing = false;
    private volatile boolean stopRequested = false;
    private volatile boolean paused = false;
    private volatile boolean floatMode = true;

    private JSONObject currentInfo;
    private String currentPath = "";
    private String outputMode = "32-bit Float AudioTrack";
    private int outSampleRate = 48000;
    private long totalFrames = 0;

    private boolean binaural = true;
    private String profile = "reference";
    private float gain = 1.0f;
    private float yawDeg = 0f;
    private float pitchDeg = 0f;
    private float rollDeg = 0f;

    @Override
    public void onCreate() {
        super.onCreate();
        createChannel();
        mediaSession = new MediaSession(this, "AURA");
        mediaSession.setCallback(new MediaSession.Callback() {
            @Override public void onPlay() { resume(); }
            @Override public void onPause() { pause(); }
            @Override public void onStop() { stopPlayback(); }
            @Override public void onSeekTo(long posMs) {
                if (outSampleRate > 0) {
                    seekFrame((posMs * outSampleRate) / 1000L);
                }
            }
        });
        mediaSession.setActive(true);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && intent.getAction() != null) {
            if (ACTION_TOGGLE.equals(intent.getAction())) {
                togglePlayPause();
            } else if (ACTION_STOP.equals(intent.getAction())) {
                stopPlayback();
            }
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
            l.onTrackChanged(currentInfo, currentPath, outputMode);
            long pos = AuraNative.playerPosition();
            l.onPlaybackState(playing && !paused, pos, totalFrames, outSampleRate);
        }
    }

    public boolean isPlaying() { return playing && !paused; }
    public boolean hasTrack() { return currentInfo != null; }
    public JSONObject getCurrentInfo() { return currentInfo; }
    public String getCurrentPath() { return currentPath; }
    public String getOutputMode() { return outputMode; }
    public int getOutSampleRate() { return outSampleRate; }
    public long getTotalFrames() { return totalFrames; }
    public boolean isBinaural() { return binaural; }
    public String getProfile() { return profile; }

    public void openAndPlay(String path) {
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
            int sr = obj.optInt("outSampleRate", obj.optInt("sampleRate", 48000));
            if (sr <= 0) sr = 48000;
            long frames = obj.optLong("totalFrames", 0);

            synchronized (lock) {
                currentInfo = obj;
                currentPath = path;
                outSampleRate = sr;
                totalFrames = frames;
                paused = false;
                stopRequested = false;
                playing = true;
                if (!isDsd) {
                    AuraNative.playerSetOptions(binaural, profile, gain);
                    AuraNative.playerSetHead(yawDeg, pitchDeg, rollDeg);
                } else {
                    AuraNative.playerSetOptions(false, "reference", gain);
                }
            }

            AudioTrack track = createAudioTrack(sr);
            if (track == null) {
                notifyError("AudioTrack init failed for " + sr + " Hz.");
                AuraNative.playerClose();
                synchronized (lock) { playing = false; }
                return;
            }
            synchronized (lock) {
                audioTrack = track;
                outputMode = isDsd
                        ? ("DSD→PCM " + AuraLibrary.fmtRate(sr) + " Preview (" + (floatMode ? "32f" : "16i") + ")")
                        : (floatMode ? "32-bit Float AudioTrack" : "16-bit PCM Fallback");
            }

            updateMediaSession(obj, true, 0);
            try {
                Notification notif = buildNotification(obj, true);
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
                } else {
                    startForeground(NOTIF_ID, notif);
                }
            } catch (Exception ignored) {
                // On strict background launches without foreground permission, audio still runs in-app.
            }

            final JSONObject finalInfo = obj;
            final String finalMode = outputMode;
            final int finalSr = sr;
            final long finalFrames = frames;
            mainHandler.post(() -> {
                if (listener != null) {
                    listener.onTrackChanged(finalInfo, path, finalMode);
                    listener.onPlaybackState(true, 0, finalFrames, finalSr);
                }
            });

            startRenderLoop(track);
        }, "aura-open").start();
    }

    private AudioTrack createAudioTrack(int sr) {
        AudioAttributes attrs = new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                .build();
        // Prefer 32-bit IEEE float stereo output for zero-quantization playback!
        try {
            int minBytes = AudioTrack.getMinBufferSize(
                    sr, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_FLOAT);
            if (minBytes > 0) {
                AudioFormat fmt = new AudioFormat.Builder()
                        .setSampleRate(sr)
                        .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
                        .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                        .build();
                AudioTrack t = new AudioTrack.Builder()
                        .setAudioAttributes(attrs)
                        .setAudioFormat(fmt)
                        .setBufferSizeInBytes(Math.max(minBytes * 2, 512 * 2 * 4 * 6))
                        .setTransferMode(AudioTrack.MODE_STREAM)
                        .build();
                if (t.getState() == AudioTrack.STATE_INITIALIZED) {
                    floatMode = true;
                    return t;
                }
                t.release();
            }
        } catch (Throwable ignored) {}

        // Fallback to 16-bit PCM only if device rejects float AudioTrack
        try {
            int minBytes = AudioTrack.getMinBufferSize(
                    sr, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_16BIT);
            if (minBytes > 0) {
                AudioFormat fmt = new AudioFormat.Builder()
                        .setSampleRate(sr)
                        .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                        .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                        .build();
                AudioTrack t = new AudioTrack.Builder()
                        .setAudioAttributes(attrs)
                        .setAudioFormat(fmt)
                        .setBufferSizeInBytes(Math.max(minBytes * 2, 512 * 2 * 2 * 6))
                        .setTransferMode(AudioTrack.MODE_STREAM)
                        .build();
                if (t.getState() == AudioTrack.STATE_INITIALIZED) {
                    floatMode = false;
                    return t;
                }
                t.release();
            }
        } catch (Throwable ignored) {}
        return null;
    }

    private void startRenderLoop(AudioTrack track) {
        audioThread = new Thread(() -> {
            Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO);
            final int blockFrames = 512;
            final float[] fbuf = new float[blockFrames * 2];
            final short[] sbuf = new short[blockFrames * 2];
            long lastUiUpdate = 0;

            try {
                track.play();
                while (!stopRequested) {
                    if (paused) {
                        Thread.sleep(25);
                        continue;
                    }
                    int got = AuraNative.playerRead(fbuf, blockFrames);
                    if (got <= 0) {
                        if (stopRequested) break;
                        // Reached EOF cleanly -> pause at start ready for replay
                        paused = true;
                        try { track.pause(); track.flush(); } catch (Exception ignored) {}
                        AuraNative.playerSeek(0);
                        updateNotificationAndSession(false, 0);
                        postState(false, 0);
                        continue;
                    }
                    int samples = got * 2;
                    if (floatMode) {
                        track.write(fbuf, 0, samples, AudioTrack.WRITE_BLOCKING);
                    } else {
                        for (int i = 0; i < samples; i++) {
                            float v = Math.max(-1f, Math.min(1f, fbuf[i]));
                            sbuf[i] = (short) Math.round(v * 32767f);
                        }
                        track.write(sbuf, 0, samples, AudioTrack.WRITE_BLOCKING);
                    }

                    long now = System.currentTimeMillis();
                    if (now - lastUiUpdate > 80) {
                        lastUiUpdate = now;
                        long pos = AuraNative.playerPosition();
                        postState(true, pos);
                        updateMediaSession(currentInfo, true, pos);
                    }
                }
            } catch (InterruptedException ignored) {
            } catch (Throwable t) {
                notifyError("Playback error: " + t.getMessage());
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
        postState(false, pos);
    }

    public void resume() {
        synchronized (lock) {
            if (!playing || !paused) return;
            paused = false;
            if (audioTrack != null) {
                try { audioTrack.play(); } catch (Exception ignored) {}
            }
        }
        long pos = AuraNative.playerPosition();
        updateNotificationAndSession(true, pos);
        postState(true, pos);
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
        postState(!paused, clamped);
        updateMediaSession(currentInfo, !paused, clamped);
    }

    public void setHead(float yaw, float pitch, float roll) {
        yawDeg = yaw;
        pitchDeg = pitch;
        rollDeg = roll;
        AuraNative.playerSetHead(yaw, pitch, roll);
    }

    public void setSpatialOptions(boolean binauralMode, String drcProfile, float masterGain) {
        this.binaural = binauralMode;
        this.profile = drcProfile != null ? drcProfile : "reference";
        this.gain = masterGain;
        boolean isDsd = currentInfo != null && currentInfo.optBoolean("isDsd", false);
        AuraNative.playerSetOptions(!isDsd && this.binaural, isDsd ? "reference" : this.profile, this.gain);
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
        if (t != null) {
            t.interrupt();
            try { t.join(400); } catch (InterruptedException ignored) {}
        }
        if (at != null) {
            try { at.release(); } catch (Exception ignored) {}
        }
        AuraNative.playerClose();
        if (stopFg) {
            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                    stopForeground(STOP_FOREGROUND_REMOVE);
                } else {
                    stopForeground(true);
                }
            } catch (Exception ignored) {}
            currentInfo = null;
            postState(false, 0);
        }
    }

    private void postState(boolean isPlaying, long pos) {
        final int sr = outSampleRate;
        final long tot = totalFrames;
        mainHandler.post(() -> {
            if (listener != null) listener.onPlaybackState(isPlaying, pos, tot, sr);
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
        if (title.isEmpty()) title = new java.io.File(currentPath).getName();
        String artist = info.optString("artist", "AURA Lossless");
        long durMs = Math.round(info.optDouble("duration", 0.0) * 1000.0);
        long posMs = outSampleRate > 0 ? (posFrame * 1000L) / outSampleRate : 0L;

        mediaSession.setMetadata(new MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, title)
                .putString(MediaMetadata.METADATA_KEY_ARTIST, artist)
                .putLong(MediaMetadata.METADATA_KEY_DURATION, durMs)
                .build());
        mediaSession.setPlaybackState(new PlaybackState.Builder()
                .setActions(PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE
                        | PlaybackState.ACTION_STOP | PlaybackState.ACTION_SEEK_TO)
                .setState(isPlaying ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED,
                        posMs, 1.0f)
                .build());
    }

    private Notification buildNotification(JSONObject info, boolean isPlaying) {
        String title = info.optString("title", "");
        if (title.isEmpty()) title = new java.io.File(currentPath).getName();
        String sub = info.optBoolean("isDsd", false)
                ? "DSD1 → PCM Preview · Bit-Exact 1-bit Archive"
                : info.optString("format", "AURA Lossless") + " · " + AuraLibrary.fmtRate(outSampleRate);

        int imm = Build.VERSION.SDK_INT >= Build.VERSION_CODES.M ? PendingIntent.FLAG_IMMUTABLE : 0;
        PendingIntent openPi = PendingIntent.getActivity(
                this, 0,
                new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
                imm | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent togglePi = PendingIntent.getService(
                this, 1,
                new Intent(this, MediaPlaybackService.class).setAction(ACTION_TOGGLE),
                imm | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent stopPi = PendingIntent.getService(
                this, 2,
                new Intent(this, MediaPlaybackService.class).setAction(ACTION_STOP),
                imm | PendingIntent.FLAG_UPDATE_CURRENT);

        Notification.Builder nb = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                ? new Notification.Builder(this, CHANNEL_ID)
                : new Notification.Builder(this);

        nb.setSmallIcon(R.drawable.ic_stat_aura)
                .setContentTitle(title)
                .setContentText(sub)
                .setContentIntent(openPi)
                .setOngoing(isPlaying)
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .addAction(new Notification.Action.Builder(
                        isPlaying ? android.R.drawable.ic_media_pause : android.R.drawable.ic_media_play,
                        isPlaying ? "Pause" : "Play", togglePi).build())
                .addAction(new Notification.Action.Builder(
                        android.R.drawable.ic_menu_close_clear_cancel,
                        "Stop", stopPi).build());

        Notification.MediaStyle style = new Notification.MediaStyle()
                .setMediaSession(mediaSession.getSessionToken())
                .setShowActionsInCompactView(0, 1);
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
