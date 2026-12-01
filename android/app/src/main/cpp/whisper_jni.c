// The app's bridge to whisper.cpp (`WhisperNative` in Whisper.kt): load a ggml model, transcribe
// 16 kHz mono samples with it, stop a transcription under way, let the model go. One
// transcription at a time per model: Whisper.kt keeps to that.

#include <android/log.h>
#include <jni.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>

#include "whisper.h"

#define TAG "whisper"

typedef struct {
    struct whisper_context *ctx;
    /// The transcription running now and the last one stopped, by the numbers Whisper.kt gives
    /// them: whisper.cpp asks between steps whether they are the same. A stop for one that has
    /// not started yet stops it as it starts; one for an earlier call touches nothing.
    atomic_llong running;
    atomic_llong stopped;
} mau_whisper;

/// whisper.cpp's warnings and errors to logcat; its chatter (model sizes, timings) is left out.
static void on_log(enum ggml_log_level level, const char *text, void *user) {
    (void) user;
    if (level == GGML_LOG_LEVEL_ERROR) __android_log_write(ANDROID_LOG_ERROR, TAG, text);
    else if (level == GGML_LOG_LEVEL_WARN) __android_log_write(ANDROID_LOG_WARN, TAG, text);
}

static bool should_abort(void *user) {
    mau_whisper *w = (mau_whisper *) user;
    return atomic_load(&w->stopped) == atomic_load(&w->running);
}

JNIEXPORT jlong JNICALL
Java_com_relsett_mau_WhisperNative_load(JNIEnv *env, jobject thiz, jstring path) {
    (void) thiz;
    whisper_log_set(on_log, NULL);
    const char *p = (*env)->GetStringUTFChars(env, path, NULL);
    if (p == NULL) return 0;
    struct whisper_context_params cparams = whisper_context_default_params();
    // The CPU: on the phones measured the GPU (Vulkan) was slower or wrong.
    cparams.use_gpu = false;
    cparams.flash_attn = true;
    struct whisper_context *ctx = whisper_init_from_file_with_params(p, cparams);
    (*env)->ReleaseStringUTFChars(env, path, p);
    if (ctx == NULL) return 0;
    mau_whisper *w = calloc(1, sizeof(mau_whisper));
    if (w == NULL) {
        whisper_free(ctx);
        return 0;
    }
    w->ctx = ctx;
    atomic_init(&w->running, 0);
    atomic_init(&w->stopped, -1);
    return (jlong) (intptr_t) w;
}

/// The text of `samples` (16 kHz mono, -1…1) as UTF-8, or null if whisper.cpp failed or call
/// number `call` was stopped. `language`: a Whisper code ("en"), or "auto" to detect it (`language`
/// below says which).
JNIEXPORT jbyteArray JNICALL
Java_com_relsett_mau_WhisperNative_transcribe(JNIEnv *env, jobject thiz, jlong handle, jlong call, jfloatArray samples,
                                              jstring language, jint threads, jint audio_ctx) {
    (void) thiz;
    mau_whisper *w = (mau_whisper *) (intptr_t) handle;
    if (w == NULL) return NULL;
    atomic_store(&w->running, call);
    const char *lang = (*env)->GetStringUTFChars(env, language, NULL);
    if (lang == NULL) return NULL;
    jsize n = (*env)->GetArrayLength(env, samples);
    jfloat *pcm = (*env)->GetFloatArrayElements(env, samples, NULL);
    if (pcm == NULL) {
        (*env)->ReleaseStringUTFChars(env, language, lang);
        return NULL;
    }

    struct whisper_full_params params = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
    params.n_threads = threads;
    params.greedy.best_of = 1;
    params.audio_ctx = audio_ctx;
    params.language = lang;
    params.detect_language = false;
    params.translate = false;
    params.no_timestamps = true;
    params.print_special = false;
    params.print_progress = false;
    params.print_realtime = false;
    params.print_timestamps = false;
    params.abort_callback = should_abort;
    params.abort_callback_user_data = w;

    int rc = whisper_full(w->ctx, params, pcm, n);
    (*env)->ReleaseFloatArrayElements(env, samples, pcm, JNI_ABORT);
    (*env)->ReleaseStringUTFChars(env, language, lang);
    if (rc != 0 || atomic_load(&w->stopped) == call) return NULL;

    size_t len = 0;
    int segments = whisper_full_n_segments(w->ctx);
    for (int i = 0; i < segments; i++) len += strlen(whisper_full_get_segment_text(w->ctx, i));
    jbyteArray out = (*env)->NewByteArray(env, (jsize) len);
    if (out == NULL) return NULL;
    size_t at = 0;
    for (int i = 0; i < segments; i++) {
        const char *t = whisper_full_get_segment_text(w->ctx, i);
        size_t l = strlen(t);
        (*env)->SetByteArrayRegion(env, out, (jsize) at, (jsize) l, (const jbyte *) t);
        at += l;
    }
    return out;
}

/// The language of the last transcription ("en"), detected or as asked.
JNIEXPORT jstring JNICALL
Java_com_relsett_mau_WhisperNative_language(JNIEnv *env, jobject thiz, jlong handle) {
    (void) thiz;
    mau_whisper *w = (mau_whisper *) (intptr_t) handle;
    if (w == NULL) return NULL;
    const char *l = whisper_lang_str(whisper_full_lang_id(w->ctx));
    return l == NULL ? NULL : (*env)->NewStringUTF(env, l);
}

/// Stops call number `call`, under way or still to come.
JNIEXPORT void JNICALL
Java_com_relsett_mau_WhisperNative_abort(JNIEnv *env, jobject thiz, jlong handle, jlong call) {
    (void) env;
    (void) thiz;
    mau_whisper *w = (mau_whisper *) (intptr_t) handle;
    if (w != NULL) atomic_store(&w->stopped, call);
}

JNIEXPORT void JNICALL
Java_com_relsett_mau_WhisperNative_free(JNIEnv *env, jobject thiz, jlong handle) {
    (void) env;
    (void) thiz;
    mau_whisper *w = (mau_whisper *) (intptr_t) handle;
    if (w == NULL) return;
    whisper_free(w->ctx);
    free(w);
}

/// What whisper.cpp was built with (for the log): NEON, DOTPROD, MATMUL_INT8…
JNIEXPORT jstring JNICALL
Java_com_relsett_mau_WhisperNative_systemInfo(JNIEnv *env, jobject thiz) {
    (void) thiz;
    return (*env)->NewStringUTF(env, whisper_print_system_info());
}
