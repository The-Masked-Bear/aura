package com.themaskedbear.aura;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.net.HttpURLConnection;
import java.net.URL;
import java.security.MessageDigest;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Built-in GitHub Releases auto-updater for AURA Android.
 * Checks releases for newer `aura-android-v*.apk`, downloads with progress, verifies SHA-256
 * against the accompanying `.sha256` release asset, and launches Android's package installer.
 */
public final class AuraUpdater {
    private static final String RELEASES_API =
            "https://api.github.com/repos/The-Masked-Bear/aura/releases?per_page=20";
    private static final Pattern APK_VER_PAT = Pattern.compile("aura-android-v([0-9]+\\.[0-9]+\\.[0-9]+)\\.apk");

    public static final class UpdateInfo {
        public final String tagName;
        public final String version;
        public final String releaseUrl;
        public final String apkName;
        public final String apkUrl;
        public final String sha256Url;
        public final long sizeBytes;
        public final String updatedAt;
        public final String notes;
        public final boolean isNewer;

        UpdateInfo(String tagName, String version, String releaseUrl, String apkName,
                   String apkUrl, String sha256Url, long sizeBytes, String updatedAt,
                   String notes, boolean isNewer) {
            this.tagName = tagName;
            this.version = version;
            this.releaseUrl = releaseUrl;
            this.apkName = apkName;
            this.apkUrl = apkUrl;
            this.sha256Url = sha256Url;
            this.sizeBytes = sizeBytes;
            this.updatedAt = updatedAt;
            this.notes = notes;
            this.isNewer = isNewer;
        }
    }

    public interface CheckCallback {
        void onResult(UpdateInfo info, String error);
    }

    public interface DownloadCallback {
        void onProgress(long downloaded, long total, String stage);
        void onReady(File apkFile, String sha256Hex);
        void onError(String message);
    }

    private AuraUpdater() {}

    public static String getCurrentVersion(Context ctx) {
        try {
            PackageInfo pi = ctx.getPackageManager().getPackageInfo(ctx.getPackageName(), 0);
            return pi.versionName != null ? pi.versionName : "0.0.0";
        } catch (Exception e) {
            return "0.0.0";
        }
    }

    public static void checkForUpdate(Context ctx, CheckCallback cb) {
        final String curVer = getCurrentVersion(ctx);
        new Thread(() -> {
            HttpURLConnection conn = null;
            try {
                URL url = new URL(RELEASES_API);
                conn = (HttpURLConnection) url.openConnection();
                conn.setConnectTimeout(10000);
                conn.setReadTimeout(12000);
                conn.setRequestProperty("Accept", "application/vnd.github+json");
                conn.setRequestProperty("User-Agent", "AURA-Android/" + curVer);
                int code = conn.getResponseCode();
                if (code != 200) {
                    cb.onResult(null, "GitHub API returned HTTP " + code);
                    return;
                }
                StringBuilder sb = new StringBuilder();
                try (BufferedReader br = new BufferedReader(new InputStreamReader(conn.getInputStream(), "UTF-8"))) {
                    String line;
                    while ((line = br.readLine()) != null) sb.append(line);
                }
                JSONArray releases = new JSONArray(sb.toString());
                UpdateInfo best = null;
                for (int i = 0; i < releases.length(); i++) {
                    JSONObject rel = releases.optJSONObject(i);
                    if (rel == null || rel.optBoolean("draft", false)) continue;
                    JSONArray assets = rel.optJSONArray("assets");
                    if (assets == null) continue;
                    String apkName = "";
                    String apkUrl = "";
                    String apkVer = "";
                    long apkSize = 0;
                    String updAt = "";
                    java.util.HashMap<String, String> shaByName = new java.util.HashMap<>();
                    for (int j = 0; j < assets.length(); j++) {
                        JSONObject a = assets.optJSONObject(j);
                        if (a == null) continue;
                        String n = a.optString("name", "");
                        Matcher m = APK_VER_PAT.matcher(n);
                        if (m.matches()) {
                            apkName = n;
                            apkVer = m.group(1);
                            apkUrl = a.optString("browser_download_url", "");
                            apkSize = a.optLong("size", 0);
                            updAt = a.optString("updated_at", "");
                        } else if (n.endsWith(".apk.sha256") && n.startsWith("aura-android-v")) {
                            shaByName.put(n, a.optString("browser_download_url", ""));
                        }
                    }
                    String shaUrl = apkName.isEmpty() ? "" : shaByName.getOrDefault(apkName + ".sha256", "");
                    if (!apkUrl.isEmpty()) {
                        String tag = rel.optString("tag_name", "v" + apkVer);
                        String notes = rel.optString("body", "");
                        if (notes.length() > 600) notes = notes.substring(0, 600) + "…";
                        boolean newer = compareVersions(apkVer, curVer) > 0;
                        UpdateInfo cand = new UpdateInfo(
                                tag, apkVer,
                                rel.optString("html_url", "https://github.com/The-Masked-Bear/aura/releases"),
                                apkName, apkUrl, shaUrl, apkSize, updAt, notes, newer);
                        if (best == null || compareVersions(cand.version, best.version) > 0) {
                            best = cand;
                        }
                    }
                }
                if (best == null) {
                    cb.onResult(null, "No Android APK release found on GitHub.");
                } else {
                    cb.onResult(best, null);
                }
            } catch (Throwable t) {
                cb.onResult(null, t.getMessage() != null ? t.getMessage() : t.getClass().getSimpleName());
            } finally {
                if (conn != null) conn.disconnect();
            }
        }, "aura-update-check").start();
    }

    public static void downloadAndVerify(Context ctx, UpdateInfo info, DownloadCallback cb) {
        new Thread(() -> {
            try {
                File updatesDir = new File(ctx.getCacheDir(), "updates");
                if (!updatesDir.exists()) updatesDir.mkdirs();
                // Clean old cached APKs
                File[] old = updatesDir.listFiles();
                if (old != null) {
                    for (File f : old) f.delete();
                }

                String expectedHash = "";
                if (info.sha256Url != null && !info.sha256Url.isEmpty()) {
                    cb.onProgress(0, info.sizeBytes, "Fetching SHA-256 checksum...");
                    expectedHash = fetchChecksum(info.sha256Url);
                    if (expectedHash.isEmpty()) {
                        expectedHash = fetchChecksum(info.sha256Url);
                    }
                    if (expectedHash.isEmpty()) {
                        cb.onError("Could not fetch SHA-256 checksum for this release. Update aborted for safety.");
                        return;
                    }
                }

                File outApk = new File(updatesDir, "aura-update.apk");
                HttpURLConnection conn = (HttpURLConnection) new URL(info.apkUrl).openConnection();
                conn.setInstanceFollowRedirects(true);
                conn.setConnectTimeout(15000);
                conn.setReadTimeout(30000);
                conn.setRequestProperty("User-Agent", "AURA-Android/" + getCurrentVersion(ctx));
                int code = conn.getResponseCode();
                if (code != 200) {
                    conn.disconnect();
                    cb.onError("Download failed (HTTP " + code + ")");
                    return;
                }
                long total = conn.getContentLengthLong() > 0 ? conn.getContentLengthLong() : info.sizeBytes;
                MessageDigest md = MessageDigest.getInstance("SHA-256");
                long got = 0;
                long lastUi = 0;
                try (InputStream in = conn.getInputStream();
                     FileOutputStream out = new FileOutputStream(outApk)) {
                    byte[] buf = new byte[32 * 1024];
                    int r;
                    while ((r = in.read(buf)) >= 0) {
                        out.write(buf, 0, r);
                        md.update(buf, 0, r);
                        got += r;
                        long now = System.currentTimeMillis();
                        if (now - lastUi > 120) {
                            lastUi = now;
                            cb.onProgress(got, total, "Downloading " + info.apkName + "...");
                        }
                    }
                    out.flush();
                } finally {
                    conn.disconnect();
                }

                byte[] digest = md.digest();
                StringBuilder hex = new StringBuilder(digest.length * 2);
                for (byte b : digest) hex.append(String.format("%02x", b));
                String actualHash = hex.toString();

                if (!expectedHash.isEmpty() && !actualHash.equalsIgnoreCase(expectedHash)) {
                    outApk.delete();
                    cb.onError("SHA-256 verification failed! Download rejected for safety.");
                    return;
                }
                cb.onReady(outApk, actualHash);
            } catch (Throwable t) {
                cb.onError("Update error: " + (t.getMessage() != null ? t.getMessage() : t.getClass().getSimpleName()));
            }
        }, "aura-update-dl").start();
    }

    private static String fetchChecksum(String urlStr) {
        HttpURLConnection c = null;
        try {
            c = (HttpURLConnection) new URL(urlStr).openConnection();
            c.setInstanceFollowRedirects(true);
            c.setConnectTimeout(10000);
            c.setReadTimeout(10000);
            if (c.getResponseCode() != 200) return "";
            try (BufferedReader br = new BufferedReader(new InputStreamReader(c.getInputStream(), "UTF-8"))) {
                String line = br.readLine();
                if (line == null) return "";
                String first = line.trim().split("\\s+")[0];
                return first.matches("[0-9a-fA-F]{64}") ? first : "";
            }
        } catch (Exception e) {
            return "";
        } finally {
            if (c != null) c.disconnect();
        }
    }

    public static void launchInstaller(Activity activity, File apkFile) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                && !activity.getPackageManager().canRequestPackageInstalls()) {
            Intent perm = new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                    Uri.parse("package:" + activity.getPackageName()));
            activity.startActivity(perm);
            return;
        }
        Uri contentUri = AuraFileProvider.uriForUpdateApk(apkFile);
        Intent install = new Intent(Intent.ACTION_VIEW);
        install.setDataAndType(contentUri, "application/vnd.android.package-archive");
        install.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
        activity.startActivity(install);
    }

    public static int compareVersions(String a, String b) {
        String[] pa = a.replaceFirst("^v", "").split("\\.");
        String[] pb = b.replaceFirst("^v", "").split("\\.");
        int n = Math.max(pa.length, pb.length);
        for (int i = 0; i < n; i++) {
            int va = 0, vb = 0;
            try { if (i < pa.length) va = Integer.parseInt(pa[i].replaceAll("[^0-9]", "")); } catch (Exception ignored) {}
            try { if (i < pb.length) vb = Integer.parseInt(pb[i].replaceAll("[^0-9]", "")); } catch (Exception ignored) {}
            if (va != vb) return Integer.compare(va, vb);
        }
        return 0;
    }
}
