#include <jni.h>
#include <stdint.h>
#include <stdlib.h>

extern char *aura_jni_convert_file(
    const char *in_path,
    const char *out_path,
    int32_t level_code,
    int32_t parity_k,
    int32_t parity_p,
    const char *title,
    const char *artist);
extern char *aura_jni_verify_file(const char *path);
extern char *aura_jni_repair_file(const char *in_path, const char *out_path);
extern char *aura_jni_inspect_file(const char *path);
extern char *aura_jni_player_open(const char *path);
extern int32_t aura_jni_player_read(float *out_ptr, int32_t max_frames);
extern void aura_jni_player_seek(int64_t frame);
extern int64_t aura_jni_player_position(void);
extern void aura_jni_player_set_head(float yaw, float pitch, float roll);
extern void aura_jni_player_set_options(int32_t binaural, const char *profile, float gain);
extern void aura_jni_player_set_out_rate(int32_t out_rate_hz);
extern int64_t aura_jni_player_peak_lr(void);
extern char *aura_jni_extract_art(const char *aura_path, const char *out_path);
extern void aura_jni_player_close(void);
extern void aura_jni_free_str(char *ptr);

static jstring take_json(JNIEnv *env, char *s) {
    if (!s) {
        return (*env)->NewStringUTF(env, "{\"ok\":false,\"error\":\"null result\"}");
    }
    jstring out = (*env)->NewStringUTF(env, s);
    aura_jni_free_str(s);
    return out;
}

JNIEXPORT jstring JNICALL
Java_com_themaskedbear_aura_AuraNative_convertFile(
    JNIEnv *env, jclass cls,
    jstring inPath, jstring outPath,
    jint levelCode, jint parityK, jint parityP,
    jstring title, jstring artist) {
    (void)cls;
    if (!inPath || !outPath) {
        return (*env)->NewStringUTF(env, "{\"ok\":false,\"error\":\"null path\"}");
    }
    const char *cin = (*env)->GetStringUTFChars(env, inPath, NULL);
    const char *cout = (*env)->GetStringUTFChars(env, outPath, NULL);
    const char *ct = title ? (*env)->GetStringUTFChars(env, title, NULL) : "";
    const char *ca = artist ? (*env)->GetStringUTFChars(env, artist, NULL) : "";
    char *res = aura_jni_convert_file(cin, cout, levelCode, parityK, parityP, ct, ca);
    (*env)->ReleaseStringUTFChars(env, inPath, cin);
    (*env)->ReleaseStringUTFChars(env, outPath, cout);
    if (title) (*env)->ReleaseStringUTFChars(env, title, ct);
    if (artist) (*env)->ReleaseStringUTFChars(env, artist, ca);
    return take_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_com_themaskedbear_aura_AuraNative_verifyFile(JNIEnv *env, jclass cls, jstring path) {
    (void)cls;
    if (!path) return (*env)->NewStringUTF(env, "{\"ok\":false,\"error\":\"null path\"}");
    const char *cp = (*env)->GetStringUTFChars(env, path, NULL);
    char *res = aura_jni_verify_file(cp);
    (*env)->ReleaseStringUTFChars(env, path, cp);
    return take_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_com_themaskedbear_aura_AuraNative_repairFile(JNIEnv *env, jclass cls, jstring inPath, jstring outPath) {
    (void)cls;
    if (!inPath || !outPath) return (*env)->NewStringUTF(env, "{\"ok\":false,\"error\":\"null path\"}");
    const char *cin = (*env)->GetStringUTFChars(env, inPath, NULL);
    const char *cout = (*env)->GetStringUTFChars(env, outPath, NULL);
    char *res = aura_jni_repair_file(cin, cout);
    (*env)->ReleaseStringUTFChars(env, inPath, cin);
    (*env)->ReleaseStringUTFChars(env, outPath, cout);
    return take_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_com_themaskedbear_aura_AuraNative_inspectFile(JNIEnv *env, jclass cls, jstring path) {
    (void)cls;
    if (!path) return (*env)->NewStringUTF(env, "{\"ok\":false,\"error\":\"null path\"}");
    const char *cp = (*env)->GetStringUTFChars(env, path, NULL);
    char *res = aura_jni_inspect_file(cp);
    (*env)->ReleaseStringUTFChars(env, path, cp);
    return take_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_com_themaskedbear_aura_AuraNative_playerOpen(JNIEnv *env, jclass cls, jstring path) {
    (void)cls;
    if (!path) return (*env)->NewStringUTF(env, "{\"ok\":false,\"error\":\"null path\"}");
    const char *cp = (*env)->GetStringUTFChars(env, path, NULL);
    char *res = aura_jni_player_open(cp);
    (*env)->ReleaseStringUTFChars(env, path, cp);
    return take_json(env, res);
}

JNIEXPORT jint JNICALL
Java_com_themaskedbear_aura_AuraNative_playerRead(JNIEnv *env, jclass cls, jfloatArray outBuf, jint maxFrames) {
    (void)cls;
    if (!outBuf || maxFrames <= 0) return -1;
    jsize len = (*env)->GetArrayLength(env, outBuf);
    if ((int64_t)len < (int64_t)maxFrames * 2) return -1;
    jfloat *ptr = (*env)->GetFloatArrayElements(env, outBuf, NULL);
    if (!ptr) return -1;
    int32_t got = aura_jni_player_read(ptr, maxFrames);
    (*env)->ReleaseFloatArrayElements(env, outBuf, ptr, 0);
    return got;
}

JNIEXPORT void JNICALL
Java_com_themaskedbear_aura_AuraNative_playerSeek(JNIEnv *env, jclass cls, jlong frame) {
    (void)env; (void)cls;
    aura_jni_player_seek(frame);
}

JNIEXPORT jlong JNICALL
Java_com_themaskedbear_aura_AuraNative_playerPosition(JNIEnv *env, jclass cls) {
    (void)env; (void)cls;
    return aura_jni_player_position();
}

JNIEXPORT void JNICALL
Java_com_themaskedbear_aura_AuraNative_playerSetHead(JNIEnv *env, jclass cls, jfloat yaw, jfloat pitch, jfloat roll) {
    (void)env; (void)cls;
    aura_jni_player_set_head(yaw, pitch, roll);
}

JNIEXPORT void JNICALL
Java_com_themaskedbear_aura_AuraNative_playerSetOptions(JNIEnv *env, jclass cls, jboolean binaural, jstring profile, jfloat gain) {
    (void)cls;
    const char *cp = profile ? (*env)->GetStringUTFChars(env, profile, NULL) : "reference";
    aura_jni_player_set_options(binaural ? 1 : 0, cp, gain);
    if (profile) (*env)->ReleaseStringUTFChars(env, profile, cp);
}

JNIEXPORT void JNICALL
Java_com_themaskedbear_aura_AuraNative_playerSetOutRate(JNIEnv *env, jclass cls, jint outRateHz) {
    (void)env; (void)cls;
    aura_jni_player_set_out_rate(outRateHz);
}

JNIEXPORT jlong JNICALL
Java_com_themaskedbear_aura_AuraNative_playerGetPeakLR(JNIEnv *env, jclass cls) {
    (void)env; (void)cls;
    return aura_jni_player_peak_lr();
}

JNIEXPORT jstring JNICALL
Java_com_themaskedbear_aura_AuraNative_extractArtwork(JNIEnv *env, jclass cls, jstring auraPath, jstring outPath) {
    (void)cls;
    if (!auraPath || !outPath) return (*env)->NewStringUTF(env, "");
    const char *ca = (*env)->GetStringUTFChars(env, auraPath, NULL);
    const char *co = (*env)->GetStringUTFChars(env, outPath, NULL);
    char *res = aura_jni_extract_art(ca, co);
    (*env)->ReleaseStringUTFChars(env, auraPath, ca);
    (*env)->ReleaseStringUTFChars(env, outPath, co);
    if (!res) return (*env)->NewStringUTF(env, "");
    jstring out = (*env)->NewStringUTF(env, res);
    aura_jni_free_str(res);
    return out;
}

JNIEXPORT void JNICALL
Java_com_themaskedbear_aura_AuraNative_playerClose(JNIEnv *env, jclass cls) {
    (void)env; (void)cls;
    aura_jni_player_close();
}
