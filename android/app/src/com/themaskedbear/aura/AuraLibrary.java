package com.themaskedbear.aura;

import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.DocumentsContract;
import android.provider.MediaStore;
import android.provider.OpenableColumns;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Deque;
import java.util.List;
import java.util.Locale;

/**
 * Manages the app-local .aura library, SAF content:// URI staging, and Downloads export.
 */
public final class AuraLibrary {
    public static final class TrackEntry {
        public String id;
        public String title;
        public String artist;
        public String filePath;
        public String sourceFormat;
        public int sampleRate;
        public int bitsPerSample;
        public int channels;
        public double duration;
        public long fileSize;
        public long rawBytes;
        public boolean isDsd;
        public int fecStripes;
        public String blake3;
        public long addedAt;

        public JSONObject toJson() {
            JSONObject o = new JSONObject();
            try {
                o.put("id", id);
                o.put("title", title);
                o.put("artist", artist);
                o.put("filePath", filePath);
                o.put("sourceFormat", sourceFormat);
                o.put("sampleRate", sampleRate);
                o.put("bitsPerSample", bitsPerSample);
                o.put("channels", channels);
                o.put("duration", duration);
                o.put("fileSize", fileSize);
                o.put("rawBytes", rawBytes);
                o.put("isDsd", isDsd);
                o.put("fecStripes", fecStripes);
                o.put("blake3", blake3);
                o.put("addedAt", addedAt);
            } catch (Exception ignored) {}
            return o;
        }

        public static TrackEntry fromJson(JSONObject o) {
            TrackEntry e = new TrackEntry();
            e.id = o.optString("id", "");
            e.title = o.optString("title", "Untitled");
            e.artist = o.optString("artist", "");
            e.filePath = o.optString("filePath", "");
            e.sourceFormat = o.optString("sourceFormat", "AURA");
            e.sampleRate = o.optInt("sampleRate", 0);
            e.bitsPerSample = o.optInt("bitsPerSample", 0);
            e.channels = o.optInt("channels", 2);
            e.duration = o.optDouble("duration", 0.0);
            e.fileSize = o.optLong("fileSize", 0);
            e.rawBytes = o.optLong("rawBytes", 0);
            e.isDsd = o.optBoolean("isDsd", false);
            e.fecStripes = o.optInt("fecStripes", 0);
            e.blake3 = o.optString("blake3", "");
            e.addedAt = o.optLong("addedAt", 0);
            return e;
        }
    }

    private final Context ctx;
    private final File libFile;
    private final File auraDir;
    private final File cacheDir;

    public AuraLibrary(Context context) {
        this.ctx = context.getApplicationContext();
        this.libFile = new File(ctx.getFilesDir(), "library.json");
        this.auraDir = new File(ctx.getFilesDir(), "aura");
        this.cacheDir = new File(ctx.getCacheDir(), "staging");
        if (!auraDir.exists()) auraDir.mkdirs();
        if (!cacheDir.exists()) cacheDir.mkdirs();
    }

    public File getAuraDir() {
        if (!auraDir.exists()) auraDir.mkdirs();
        return auraDir;
    }

    public File getStagingDir() {
        if (!cacheDir.exists()) cacheDir.mkdirs();
        return cacheDir;
    }

    public synchronized List<TrackEntry> load() {
        List<TrackEntry> list = new ArrayList<>();
        if (!libFile.exists()) return list;
        try (FileInputStream fis = new FileInputStream(libFile)) {
            byte[] buf = new byte[(int) Math.min(libFile.length(), 4 * 1024 * 1024)];
            int n = 0;
            while (n < buf.length) {
                int r = fis.read(buf, n, buf.length - n);
                if (r < 0) break;
                n += r;
            }
            JSONArray arr = new JSONArray(new String(buf, 0, n, "UTF-8"));
            for (int i = 0; i < arr.length(); i++) {
                TrackEntry e = TrackEntry.fromJson(arr.getJSONObject(i));
                if (!e.filePath.isEmpty() && new File(e.filePath).exists()) {
                    list.add(e);
                }
            }
        } catch (Exception ignored) {}
        return list;
    }

    public synchronized void save(List<TrackEntry> list) {
        try {
            JSONArray arr = new JSONArray();
            for (TrackEntry e : list) {
                arr.put(e.toJson());
            }
            try (FileOutputStream fos = new FileOutputStream(libFile)) {
                fos.write(arr.toString().getBytes("UTF-8"));
            }
        } catch (Exception ignored) {}
    }

    public synchronized void upsert(TrackEntry entry) {
        List<TrackEntry> list = load();
        for (int i = list.size() - 1; i >= 0; i--) {
            if (list.get(i).filePath.equals(entry.filePath)) {
                list.remove(i);
            }
        }
        list.add(0, entry);
        save(list);
    }

    public synchronized void remove(String filePath, boolean deleteFile) {
        List<TrackEntry> list = load();
        for (int i = list.size() - 1; i >= 0; i--) {
            if (list.get(i).filePath.equals(filePath)) {
                list.remove(i);
            }
        }
        save(list);
        if (deleteFile) {
            File f = new File(filePath);
            if (f.exists() && f.getAbsolutePath().startsWith(auraDir.getAbsolutePath())) {
                f.delete();
            }
        }
    }

    public File uniqueAuraFile(String baseName) {
        String clean = sanitizeBaseName(baseName);
        File candidate = new File(getAuraDir(), clean + ".aura");
        int n = 1;
        while (candidate.exists()) {
            candidate = new File(getAuraDir(), clean + "_" + n + ".aura");
            n++;
        }
        return candidate;
    }

    public String getDisplayName(Uri uri) {
        if ("file".equals(uri.getScheme()) && uri.getPath() != null) {
            return new File(uri.getPath()).getName();
        }
        ContentResolver cr = ctx.getContentResolver();
        try (Cursor c = cr.query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                int idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                if (idx >= 0) {
                    String name = c.getString(idx);
                    if (name != null && !name.trim().isEmpty()) return name.trim();
                }
            }
        } catch (Exception ignored) {}
        String last = uri.getLastPathSegment();
        return (last != null && !last.isEmpty()) ? new File(last).getName() : "audio_file";
    }

    public File copyUriToFile(Uri uri, File dst) throws Exception {
        ContentResolver cr = ctx.getContentResolver();
        try (InputStream in = cr.openInputStream(uri);
             OutputStream out = new FileOutputStream(dst)) {
            if (in == null) throw new Exception("Unable to open selected file stream (null InputStream).");
            byte[] buf = new byte[64 * 1024];
            int r;
            while ((r = in.read(buf)) >= 0) {
                out.write(buf, 0, r);
            }
            out.flush();
        }
        if (dst.length() == 0) {
            throw new Exception("Selected file is empty (0 bytes) — make sure it is downloaded locally.");
        }
        return dst;
    }

    public String getMimeType(Uri uri) {
        try {
            String m = ctx.getContentResolver().getType(uri);
            return m != null ? m : "unknown";
        } catch (Exception e) {
            return "unknown";
        }
    }

    /** Fast 8-byte magic probe (`AURA\0\x01\0\0`) to recognize extensionless content:// URIs. */
    public boolean isAuraUri(Uri uri) {
        byte[] magic = new byte[]{ 'A', 'U', 'R', 'A', 0x00, 0x01, 0x00, 0x00 };
        try (InputStream in = ctx.getContentResolver().openInputStream(uri)) {
            if (in == null) return false;
            byte[] head = new byte[8];
            int got = 0;
            while (got < 8) {
                int r = in.read(head, got, 8 - got);
                if (r < 0) return false;
                got += r;
            }
            for (int i = 0; i < 8; i++) {
                if (head[i] != magic[i]) return false;
            }
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    /** Recursively scan a SAF document tree for files matching the given lowercase extensions. */
    public List<Uri> scanFolder(Uri treeUri, String[] exts, int maxFiles) {
        List<Uri> found = new ArrayList<>();
        ContentResolver cr = ctx.getContentResolver();
        String rootDocId = DocumentsContract.getTreeDocumentId(treeUri);
        Deque<String> queue = new ArrayDeque<>();
        queue.add(rootDocId);
        String[] cols = new String[]{
                DocumentsContract.Document.COLUMN_DOCUMENT_ID,
                DocumentsContract.Document.COLUMN_DISPLAY_NAME,
                DocumentsContract.Document.COLUMN_MIME_TYPE
        };
        int visitedDirs = 0;
        while (!queue.isEmpty() && found.size() < maxFiles && visitedDirs < 120) {
            String dirId = queue.poll();
            visitedDirs++;
            Uri childrenUri = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, dirId);
            try (Cursor c = cr.query(childrenUri, cols, null, null, null)) {
                if (c == null) continue;
                while (c.moveToNext() && found.size() < maxFiles) {
                    String docId = c.getString(0);
                    String name = c.getString(1);
                    String mime = c.getString(2);
                    if (DocumentsContract.Document.MIME_TYPE_DIR.equals(mime)) {
                        queue.add(docId);
                    } else if (name != null) {
                        String low = name.toLowerCase(Locale.US);
                        for (String ext : exts) {
                            if (low.endsWith(ext)) {
                                found.add(DocumentsContract.buildDocumentUriUsingTree(treeUri, docId));
                                break;
                            }
                        }
                    }
                }
            } catch (Exception ignored) {}
        }
        return found;
    }

    public void copyFileToUri(File src, Uri dstUri) throws Exception {
        try (InputStream in = new FileInputStream(src);
             OutputStream out = ctx.getContentResolver().openOutputStream(dstUri)) {
            if (out == null) throw new Exception("Unable to open destination URI for writing.");
            byte[] buf = new byte[64 * 1024];
            int r;
            while ((r = in.read(buf)) >= 0) {
                out.write(buf, 0, r);
            }
            out.flush();
        }
    }

    /** Export an .aura file into public Downloads/AURA (API 29+ MediaStore, else app external dir). */
    public String exportToDownloads(File src, String desiredName) throws Exception {
        String fileName = sanitizeFileName(desiredName);
        if (!fileName.toLowerCase().endsWith(".aura")) fileName += ".aura";

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ContentValues cv = new ContentValues();
            cv.put(MediaStore.Downloads.DISPLAY_NAME, fileName);
            cv.put(MediaStore.Downloads.MIME_TYPE, "application/octet-stream");
            cv.put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/AURA");
            cv.put(MediaStore.Downloads.IS_PENDING, 1);
            ContentResolver cr = ctx.getContentResolver();
            Uri uri = cr.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, cv);
            if (uri == null) throw new Exception("Could not create file in Downloads/AURA");
            try (InputStream in = new FileInputStream(src);
                 OutputStream out = cr.openOutputStream(uri)) {
                if (out == null) throw new Exception("Could not open Downloads output stream");
                byte[] buf = new byte[64 * 1024];
                int r;
                while ((r = in.read(buf)) >= 0) {
                    out.write(buf, 0, r);
                }
            }
            cv.clear();
            cv.put(MediaStore.Downloads.IS_PENDING, 0);
            cr.update(uri, cv, null, null);
            return "Downloads/AURA/" + fileName;
        } else {
            File ext = ctx.getExternalFilesDir(Environment.DIRECTORY_MUSIC);
            if (ext == null) ext = getAuraDir();
            File outFile = new File(ext, fileName);
            try (InputStream in = new FileInputStream(src);
                 OutputStream out = new FileOutputStream(outFile)) {
                byte[] buf = new byte[64 * 1024];
                int r;
                while ((r = in.read(buf)) >= 0) {
                    out.write(buf, 0, r);
                }
            }
            return outFile.getAbsolutePath();
        }
    }

    public static String sanitizeBaseName(String raw) {
        String name = raw == null ? "track" : raw;
        int slash = Math.max(name.lastIndexOf('/'), name.lastIndexOf('\\'));
        if (slash >= 0) name = name.substring(slash + 1);
        int dot = name.lastIndexOf('.');
        if (dot > 0) name = name.substring(0, dot);
        name = name.replaceAll("[^A-Za-z0-9._ -]", "_").trim();
        if (name.isEmpty()) name = "track";
        if (name.length() > 64) name = name.substring(0, 64);
        return name;
    }

    public static String sanitizeFileName(String raw) {
        String name = raw == null ? "track.aura" : raw;
        int slash = Math.max(name.lastIndexOf('/'), name.lastIndexOf('\\'));
        if (slash >= 0) name = name.substring(slash + 1);
        name = name.replaceAll("[^A-Za-z0-9._ -]", "_").trim();
        if (name.isEmpty()) name = "track.aura";
        return name;
    }

    public static String fmtBytes(long b) {
        if (b < 1024) return b + " B";
        if (b < 1024 * 1024) return String.format("%.1f KB", b / 1024.0);
        if (b < 1024L * 1024 * 1024) return String.format("%.2f MB", b / (1024.0 * 1024.0));
        return String.format("%.2f GB", b / (1024.0 * 1024.0 * 1024.0));
    }

    public static String fmtTime(double secs) {
        if (secs < 0 || Double.isNaN(secs) || Double.isInfinite(secs)) secs = 0;
        long total = (long) Math.floor(secs);
        long m = total / 60;
        long s = total % 60;
        return String.format("%d:%02d", m, s);
    }

    public static String fmtRate(int hz) {
        if (hz >= 1_000_000) return String.format("%.2f MHz", hz / 1_000_000.0);
        if (hz >= 1000) {
            if (hz % 1000 == 0) return (hz / 1000) + " kHz";
            return String.format("%.1f kHz", hz / 1000.0);
        }
        return hz + " Hz";
    }
}
