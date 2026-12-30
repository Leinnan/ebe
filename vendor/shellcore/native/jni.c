#include "shellcore.h"

#include <jni.h>
#include <stdlib.h>

typedef struct WakeBridge {
    JavaVM *vm;
    jobject target;
    jmethodID method;
} WakeBridge;

/* Referenced by shim.c so that this object is linked into the library. */
void shellcore_jni_anchor(void) {}

static void jni_wake(void *ctx) {
    WakeBridge *bridge = (WakeBridge *)ctx;
    if (bridge == NULL || bridge->vm == NULL || bridge->target == NULL || bridge->method == NULL) {
        return;
    }
    JNIEnv *env = NULL;
    int detached = 0;
    jint st = (*bridge->vm)->GetEnv(bridge->vm, (void **)&env, JNI_VERSION_1_6);
    if (st == JNI_EDETACHED) {
        if ((*bridge->vm)->AttachCurrentThread(bridge->vm, (void **)&env, NULL) != JNI_OK) {
            return;
        }
        detached = 1;
    } else if (st != JNI_OK) {
        return;
    }
    (*env)->CallVoidMethod(env, bridge->target, bridge->method);
    if (detached) {
        (*bridge->vm)->DetachCurrentThread(bridge->vm);
    }
}

static jbyteArray to_byte_array(JNIEnv *env, ShellcoreBuffer buf) {
    if (buf.ptr == NULL || buf.len == 0) {
        shellcore_buffer_free(buf);
        return (*env)->NewByteArray(env, 0);
    }
    jbyteArray arr = (*env)->NewByteArray(env, (jsize)buf.len);
    if (arr != NULL) {
        (*env)->SetByteArrayRegion(env, arr, 0, (jsize)buf.len, (const jbyte *)buf.ptr);
    }
    shellcore_buffer_free(buf);
    return arr;
}

typedef struct JniCoreHandle {
    ShellcoreCore *core;
    WakeBridge *wake;
} JniCoreHandle;

JNIEXPORT jlong JNICALL Java_dev_ebe_shellcore_NativeBridge_nativeNew(
    JNIEnv *env,
    jclass clazz,
    jbyteArray config,
    jobject wake_target
) {
    (void)clazz;
    WakeBridge *wake = NULL;
    if (wake_target != NULL) {
        JavaVM *vm = NULL;
        if ((*env)->GetJavaVM(env, &vm) == JNI_OK) {
            jclass cls = (*env)->GetObjectClass(env, wake_target);
            jmethodID mid = (*env)->GetMethodID(env, cls, "onCoreWake", "()V");
            (*env)->DeleteLocalRef(env, cls);
            if (mid != NULL) {
                wake = (WakeBridge *)malloc(sizeof(WakeBridge));
                if (wake != NULL) {
                    wake->vm = vm;
                    wake->target = (*env)->NewGlobalRef(env, wake_target);
                    wake->method = mid;
                }
            }
        }
    }
    jsize len = config != NULL ? (*env)->GetArrayLength(env, config) : 0;
    jbyte *ptr = (config != NULL && len > 0) ? (*env)->GetByteArrayElements(env, config, NULL) : NULL;
    ShellcoreCore *core = shellcore_new(
        (const uint8_t *)ptr,
        (size_t)len,
        wake != NULL ? jni_wake : NULL,
        wake
    );
    if (ptr != NULL) {
        (*env)->ReleaseByteArrayElements(env, config, ptr, JNI_ABORT);
    }
    if (core == NULL) {
        if (wake != NULL) {
            if (wake->target != NULL) {
                (*env)->DeleteGlobalRef(env, wake->target);
            }
            free(wake);
        }
        return 0;
    }
    JniCoreHandle *handle = (JniCoreHandle *)malloc(sizeof(JniCoreHandle));
    handle->core = core;
    handle->wake = wake;
    return (jlong)(uintptr_t)handle;
}

JNIEXPORT jobject JNICALL Java_dev_ebe_shellcore_NativeBridge_nativeStart(
    JNIEnv *env,
    jclass clazz,
    jlong handle_id
) {
    (void)clazz;
    JniCoreHandle *h = (JniCoreHandle *)(uintptr_t)handle_id;
    ShellcoreBuffer out = {NULL, 0};
    int32_t rc = shellcore_start(h != NULL ? h->core : NULL, &out);
    jbyteArray bytes = to_byte_array(env, out);
    jclass res_cls = (*env)->FindClass(env, "dev/ebe/shellcore/CallResult");
    jmethodID ctor = (*env)->GetMethodID(env, res_cls, "<init>", "(I[B)V");
    jobject obj = (*env)->NewObject(env, res_cls, ctor, rc, bytes);
    (*env)->DeleteLocalRef(env, bytes);
    (*env)->DeleteLocalRef(env, res_cls);
    return obj;
}

JNIEXPORT jobject JNICALL Java_dev_ebe_shellcore_NativeBridge_nativeUpdate(
    JNIEnv *env,
    jclass clazz,
    jlong handle_id,
    jbyteArray event
) {
    (void)clazz;
    JniCoreHandle *h = (JniCoreHandle *)(uintptr_t)handle_id;
    jsize len = event != NULL ? (*env)->GetArrayLength(env, event) : 0;
    jbyte *ptr = (event != NULL && len > 0) ? (*env)->GetByteArrayElements(env, event, NULL) : NULL;
    ShellcoreBuffer out = {NULL, 0};
    int32_t rc = shellcore_update(h != NULL ? h->core : NULL, (const uint8_t *)ptr, (size_t)len, &out);
    if (ptr != NULL) {
        (*env)->ReleaseByteArrayElements(env, event, ptr, JNI_ABORT);
    }
    jbyteArray bytes = to_byte_array(env, out);
    jclass res_cls = (*env)->FindClass(env, "dev/ebe/shellcore/CallResult");
    jmethodID ctor = (*env)->GetMethodID(env, res_cls, "<init>", "(I[B)V");
    jobject obj = (*env)->NewObject(env, res_cls, ctor, rc, bytes);
    (*env)->DeleteLocalRef(env, bytes);
    (*env)->DeleteLocalRef(env, res_cls);
    return obj;
}

JNIEXPORT jobject JNICALL Java_dev_ebe_shellcore_NativeBridge_nativeResolve(
    JNIEnv *env,
    jclass clazz,
    jlong handle_id,
    jlong request_id,
    jbyteArray output
) {
    (void)clazz;
    JniCoreHandle *h = (JniCoreHandle *)(uintptr_t)handle_id;
    jsize len = output != NULL ? (*env)->GetArrayLength(env, output) : 0;
    jbyte *ptr = (output != NULL && len > 0) ? (*env)->GetByteArrayElements(env, output, NULL) : NULL;
    ShellcoreBuffer out = {NULL, 0};
    int32_t rc = shellcore_resolve(
        h != NULL ? h->core : NULL,
        (uint64_t)request_id,
        (const uint8_t *)ptr,
        (size_t)len,
        &out
    );
    if (ptr != NULL) {
        (*env)->ReleaseByteArrayElements(env, output, ptr, JNI_ABORT);
    }
    jbyteArray bytes = to_byte_array(env, out);
    jclass res_cls = (*env)->FindClass(env, "dev/ebe/shellcore/CallResult");
    jmethodID ctor = (*env)->GetMethodID(env, res_cls, "<init>", "(I[B)V");
    jobject obj = (*env)->NewObject(env, res_cls, ctor, rc, bytes);
    (*env)->DeleteLocalRef(env, bytes);
    (*env)->DeleteLocalRef(env, res_cls);
    return obj;
}

JNIEXPORT jint JNICALL Java_dev_ebe_shellcore_NativeBridge_nativeCancel(
    JNIEnv *env,
    jclass clazz,
    jlong handle_id,
    jlong request_id
) {
    (void)env;
    (void)clazz;
    JniCoreHandle *h = (JniCoreHandle *)(uintptr_t)handle_id;
    return shellcore_cancel(h != NULL ? h->core : NULL, (uint64_t)request_id);
}

JNIEXPORT jobject JNICALL Java_dev_ebe_shellcore_NativeBridge_nativePoll(
    JNIEnv *env,
    jclass clazz,
    jlong handle_id
) {
    (void)clazz;
    JniCoreHandle *h = (JniCoreHandle *)(uintptr_t)handle_id;
    ShellcoreBuffer out = {NULL, 0};
    int32_t rc = shellcore_poll(h != NULL ? h->core : NULL, &out);
    jbyteArray bytes = to_byte_array(env, out);
    jclass res_cls = (*env)->FindClass(env, "dev/ebe/shellcore/CallResult");
    jmethodID ctor = (*env)->GetMethodID(env, res_cls, "<init>", "(I[B)V");
    jobject obj = (*env)->NewObject(env, res_cls, ctor, rc, bytes);
    (*env)->DeleteLocalRef(env, bytes);
    (*env)->DeleteLocalRef(env, res_cls);
    return obj;
}

JNIEXPORT jobject JNICALL Java_dev_ebe_shellcore_NativeBridge_nativeView(
    JNIEnv *env,
    jclass clazz,
    jlong handle_id
) {
    (void)clazz;
    JniCoreHandle *h = (JniCoreHandle *)(uintptr_t)handle_id;
    ShellcoreBuffer out = {NULL, 0};
    int32_t rc = shellcore_view(h != NULL ? h->core : NULL, &out);
    jbyteArray bytes = to_byte_array(env, out);
    jclass res_cls = (*env)->FindClass(env, "dev/ebe/shellcore/CallResult");
    jmethodID ctor = (*env)->GetMethodID(env, res_cls, "<init>", "(I[B)V");
    jobject obj = (*env)->NewObject(env, res_cls, ctor, rc, bytes);
    (*env)->DeleteLocalRef(env, bytes);
    (*env)->DeleteLocalRef(env, res_cls);
    return obj;
}

JNIEXPORT jobject JNICALL Java_dev_ebe_shellcore_NativeBridge_nativeViewDelta(
    JNIEnv *env,
    jclass clazz,
    jlong handle_id
) {
    (void)clazz;
    JniCoreHandle *h = (JniCoreHandle *)(uintptr_t)handle_id;
    ShellcoreBuffer out = {NULL, 0};
    int32_t rc = shellcore_view_delta(h != NULL ? h->core : NULL, &out);
    jbyteArray bytes = to_byte_array(env, out);
    jclass res_cls = (*env)->FindClass(env, "dev/ebe/shellcore/CallResult");
    jmethodID ctor = (*env)->GetMethodID(env, res_cls, "<init>", "(I[B)V");
    jobject obj = (*env)->NewObject(env, res_cls, ctor, rc, bytes);
    (*env)->DeleteLocalRef(env, bytes);
    (*env)->DeleteLocalRef(env, res_cls);
    return obj;
}

JNIEXPORT jobject JNICALL Java_dev_ebe_shellcore_NativeBridge_nativeRecording(
    JNIEnv *env,
    jclass clazz,
    jlong handle_id
) {
    (void)clazz;
    JniCoreHandle *h = (JniCoreHandle *)(uintptr_t)handle_id;
    ShellcoreBuffer out = {NULL, 0};
    int32_t rc = shellcore_recording(h != NULL ? h->core : NULL, &out);
    jbyteArray bytes = to_byte_array(env, out);
    jclass res_cls = (*env)->FindClass(env, "dev/ebe/shellcore/CallResult");
    jmethodID ctor = (*env)->GetMethodID(env, res_cls, "<init>", "(I[B)V");
    jobject obj = (*env)->NewObject(env, res_cls, ctor, rc, bytes);
    (*env)->DeleteLocalRef(env, bytes);
    (*env)->DeleteLocalRef(env, res_cls);
    return obj;
}

JNIEXPORT jobject JNICALL Java_dev_ebe_shellcore_NativeBridge_nativeCrashRecording(
    JNIEnv *env,
    jclass clazz,
    jlong handle_id
) {
    (void)clazz;
    JniCoreHandle *h = (JniCoreHandle *)(uintptr_t)handle_id;
    ShellcoreBuffer out = {NULL, 0};
    int32_t rc = shellcore_crash_recording(h != NULL ? h->core : NULL, &out);
    jbyteArray bytes = to_byte_array(env, out);
    jclass res_cls = (*env)->FindClass(env, "dev/ebe/shellcore/CallResult");
    jmethodID ctor = (*env)->GetMethodID(env, res_cls, "<init>", "(I[B)V");
    jobject obj = (*env)->NewObject(env, res_cls, ctor, rc, bytes);
    (*env)->DeleteLocalRef(env, bytes);
    (*env)->DeleteLocalRef(env, res_cls);
    return obj;
}

JNIEXPORT jlong JNICALL Java_dev_ebe_shellcore_NativeBridge_nativeSchema(
    JNIEnv *env,
    jclass clazz,
    jlong handle_id
) {
    (void)env;
    (void)clazz;
    JniCoreHandle *h = (JniCoreHandle *)(uintptr_t)handle_id;
    return (jlong)shellcore_schema(h != NULL ? h->core : NULL);
}

JNIEXPORT jstring JNICALL Java_dev_ebe_shellcore_NativeBridge_nativeError(
    JNIEnv *env,
    jclass clazz,
    jlong handle_id
) {
    (void)clazz;
    JniCoreHandle *h = (JniCoreHandle *)(uintptr_t)handle_id;
    ShellcoreBuffer buf = shellcore_error(h != NULL ? h->core : NULL);
    if (buf.ptr == NULL || buf.len == 0) {
        shellcore_buffer_free(buf);
        return (*env)->NewStringUTF(env, "");
    }
    char *z = (char *)malloc(buf.len + 1);
    if (z == NULL) {
        shellcore_buffer_free(buf);
        return (*env)->NewStringUTF(env, "");
    }
    for (size_t i = 0; i < buf.len; i++) {
        z[i] = (char)buf.ptr[i];
    }
    z[buf.len] = '\0';
    shellcore_buffer_free(buf);
    jstring str = (*env)->NewStringUTF(env, z);
    free(z);
    return str;
}

JNIEXPORT void JNICALL Java_dev_ebe_shellcore_NativeBridge_nativeFree(
    JNIEnv *env,
    jclass clazz,
    jlong handle_id
) {
    (void)clazz;
    JniCoreHandle *h = (JniCoreHandle *)(uintptr_t)handle_id;
    if (h == NULL) {
        return;
    }
    shellcore_free(h->core);
    if (h->wake != NULL) {
        if (h->wake->target != NULL) {
            (*env)->DeleteGlobalRef(env, h->wake->target);
        }
        free(h->wake);
    }
    free(h);
}
