// Where the program of an Android app starts. SDL's activity loads the program as a
// library and calls a function of it on a thread of its own; `EbeActivity` names this one.
// It gives the program what it has everywhere else and an app's process lacks:
//
// - somewhere for what it prints: standard output and standard error are a terminal whose
//   other end goes to the system's log, a line at a time, under the tag `ebe` (`ebe run`
//   shows that tag). A terminal, so that the program writes its lines as they come;
// - a stack of 8 MiB, as a program's first thread has on a desktop, where Java gives its
//   threads one;
// - an end: when `main` returns the activity is finished and the process is over, after
//   what the program registered to run at exit. Android would otherwise keep the process,
//   and start the activity in it again with the statics of a program that is over.
//
// and then calls `main`.

#include <SDL3/SDL.h>
#include <android/log.h>
#include <dlfcn.h>
#include <jni.h>
#include <pthread.h>
#include <pty.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <termios.h>
#include <unistd.h>

extern int main(int argc, char **argv);

// What stands for this library where functions to run at exit are kept, and the function
// that runs those of one library.
extern void *__dso_handle;
extern void __cxa_finalize(void *library);

// What the program writes comes out of the first end, read by `relay`.
static int output[2] = {-1, -1};
static atomic_int relayed;

static void *relay(void *unused)
{
    char line[4096];
    size_t held = 0;
    ssize_t got;
    (void)unused;
    while ((got = read(output[0], line + held, sizeof line - 1 - held)) > 0) {
        size_t start = 0;
        held += (size_t)got;
        for (size_t at = 0; at < held; at++) {
            if (line[at] == '\n') {
                line[at] = 0;
                __android_log_write(ANDROID_LOG_INFO, "ebe", line + start);
                start = at + 1;
            }
        }
        if (start == 0 && held == sizeof line - 1) {
            // a line longer than the log takes: in parts
            line[held] = 0;
            __android_log_write(ANDROID_LOG_INFO, "ebe", line);
            held = 0;
        } else {
            held -= start;
            memmove(line, line + start, held);
        }
    }
    if (held > 0) {
        line[held] = 0;
        __android_log_write(ANDROID_LOG_INFO, "ebe", line);
    }
    atomic_store(&relayed, 1);
    return NULL;
}

// Let the log have the last lines before the process goes: a panic's message is one.
static void drain(void)
{
    if (output[1] < 0) {
        return;
    }
    fflush(NULL);
    close(1);
    close(2);
    close(output[1]);
    output[1] = -1;
    for (int waited = 0; waited < 500 && !atomic_load(&relayed); waited++) {
        usleep(1000);
    }
}

static void aborted(int signal_number)
{
    drain();
    signal(signal_number, SIG_DFL);
    raise(signal_number);
}

// A terminal that passes on what is written to it as it is: its two ends in `ends`, the
// one to read from first.
static int terminal(int ends[2])
{
    struct termios raw;
    if (openpty(&ends[0], &ends[1], NULL, NULL, NULL) != 0) {
        return 0;
    }
    if (tcgetattr(ends[1], &raw) == 0) {
        cfmakeraw(&raw);
        tcsetattr(ends[1], TCSANOW, &raw);
    }
    return 1;
}

// Tell Android the activity is over, so that it does not show it again when the process
// is gone.
static void finish_activity(void)
{
    JNIEnv *env = SDL_GetAndroidJNIEnv();
    jobject activity = SDL_GetAndroidActivity();
    if (env && activity) {
        jclass class = (*env)->GetObjectClass(env, activity);
        jmethodID finish = (*env)->GetMethodID(env, class, "finish", "()V");
        if (finish) {
            (*env)->CallVoidMethod(env, activity, finish);
        }
        if ((*env)->ExceptionCheck(env)) {
            (*env)->ExceptionClear(env);
        }
    }
}

// SDL keeps what its window draws to, the native window, under a lock: the system's thread
// takes the lock to take the native window away when the app leaves the screen, and to give
// another when it is back. A program that draws to it by itself, as wgpu does, holds the
// lock while it looks at the native window and sets a frame up on it, so that it is not
// taken meanwhile. The two functions are SDL's own, not of its API.
extern void Android_LockActivityMutex(void);
extern void Android_UnlockActivityMutex(void);

void ebe_sdl3_android_hold_window(void)
{
    Android_LockActivityMutex();
}

void ebe_sdl3_android_release_window(void)
{
    Android_UnlockActivityMutex();
}

// The files packed with the app that are directly in a directory of them, `""` for the top.
// SDL_EnumerateDirectory looks in the app's own directory first, which is there always, so
// the top of the packed files is out of its reach. SDL's own function again.
extern bool Android_JNI_EnumerateAssetDirectory(const char *path, SDL_EnumerateDirectoryCallback cb, void *userdata);

bool ebe_sdl3_android_list_assets(const char *path, SDL_EnumerateDirectoryCallback cb, void *userdata)
{
    return Android_JNI_EnumerateAssetDirectory(path, cb, userdata);
}

// Every sound device stopped or going again, as SDL does it for an app it holds while the
// app is off the screen; for one that waits by itself. SDL's own functions.
extern void AAUDIO_PauseDevices(void);
extern void AAUDIO_ResumeDevices(void);
extern void OPENSLES_PauseDevices(void);
extern void OPENSLES_ResumeDevices(void);

void ebe_sdl3_android_pause_audio(bool paused)
{
    if (paused) {
        OPENSLES_PauseDevices();
        AAUDIO_PauseDevices();
    } else {
        OPENSLES_ResumeDevices();
        AAUDIO_ResumeDevices();
    }
}

// A method of the activity (`EbeActivity`) that takes `sig`, or NULL when the activity is
// another one.
static jmethodID activity_method(JNIEnv **env_out, jobject *activity_out, const char *name, const char *sig)
{
    JNIEnv *env = SDL_GetAndroidJNIEnv();
    jobject activity = SDL_GetAndroidActivity();
    jmethodID method = NULL;
    if (env && activity) {
        jclass class = (*env)->GetObjectClass(env, activity);
        method = (*env)->GetMethodID(env, class, name, sig);
        if ((*env)->ExceptionCheck(env)) {
            (*env)->ExceptionClear(env);
            method = NULL;
        }
        (*env)->DeleteLocalRef(env, class);
    }
    *env_out = env;
    *activity_out = activity;
    return method;
}

// A tap of the motor: 0 light, 1 medium, 2 heavy.
void ebe_sdl3_haptic(int strength)
{
    JNIEnv *env;
    jobject activity;
    jmethodID method = activity_method(&env, &activity, "ebeHaptic", "(I)V");
    if (method) {
        (*env)->CallVoidMethod(env, activity, method, (jint)strength);
        if ((*env)->ExceptionCheck(env)) {
            (*env)->ExceptionClear(env);
        }
    }
}

// The Wi-Fi of many phones drops what is not addressed to the phone alone, to save power,
// unless an app holds a multicast lock.
void ebe_sdl3_android_multicast_lock(bool held)
{
    JNIEnv *env;
    jobject activity;
    jmethodID method = activity_method(&env, &activity, "ebeMulticastLock", "(Z)V");
    if (method) {
        (*env)->CallVoidMethod(env, activity, method, (jboolean)held);
        if ((*env)->ExceptionCheck(env)) {
            (*env)->ExceptionClear(env);
        }
    }
}

// The system's accessibility settings: bit 1 animations off, 4 bold text, 8 a screen
// reader exploring by touch. -1 when they cannot be asked for.
int ebe_sdl3_accessibility(void)
{
    JNIEnv *env;
    jobject activity;
    jmethodID method = activity_method(&env, &activity, "ebeAccessibility", "()I");
    int flags = -1;
    if (method) {
        flags = (*env)->CallIntMethod(env, activity, method);
        if ((*env)->ExceptionCheck(env)) {
            (*env)->ExceptionClear(env);
            flags = -1;
        }
    }
    return flags;
}

// How much bigger than usual the user asked the system to make text, as a number in text
// ("1.15"); kept until the next call.
const char *ebe_sdl3_text_size(void)
{
    static char text[32];
    JNIEnv *env;
    jobject activity;
    jmethodID method = activity_method(&env, &activity, "ebeFontScale", "()F");
    text[0] = 0;
    if (method) {
        float scale = (*env)->CallFloatMethod(env, activity, method);
        if ((*env)->ExceptionCheck(env)) {
            (*env)->ExceptionClear(env);
        } else {
            snprintf(text, sizeof text, "%.2f", (double)scale);
        }
    }
    return text;
}

// Asks the display for `fps` frames a second for what the window draws to (Android 11 and
// later; a display that can do several rates picks the nearest). The native window is
// another one each time the app is back on the screen, so it is asked of each: asking
// the same of the same again does nothing. False when nothing was asked.
bool ebe_sdl3_android_frame_rate(SDL_Window *window, float fps)
{
    static void *asked_of;
    static float asked;
    static int (*set_frame_rate)(void *window, float rate, int8_t compatibility);
    static bool looked;
    bool done = false;
    if (!looked) {
        // the function is Android 11's, in a library the program is not linked with: an
        // older system has neither, and the program still starts there
        void *library = dlopen("libnativewindow.so", RTLD_NOW);
        looked = true;
        if (library) {
            set_frame_rate = (int (*)(void *, float, int8_t))dlsym(library, "ANativeWindow_setFrameRate");
        }
    }
    if (!set_frame_rate || !window) {
        return false;
    }
    Android_LockActivityMutex();
    {
        void *native = SDL_GetPointerProperty(SDL_GetWindowProperties(window), SDL_PROP_WINDOW_ANDROID_WINDOW_POINTER, NULL);
        if (native && (native != asked_of || fps != asked)) {
            // 0: the rate is a wish, not that of a video that must not judder
            done = set_frame_rate(native, fps, 0) == 0;
            asked_of = native;
            asked = fps;
        } else if (!native) {
            asked_of = NULL;
        }
    }
    Android_UnlockActivityMutex();
    return done;
}

struct start {
    int argc;
    char **argv;
    int status;
};

static void *run(void *arg)
{
    struct start *start = arg;
    start->status = main(start->argc, start->argv);
    return NULL;
}

int ebe_android_main(int argc, char **argv)
{
    struct start start = {argc, argv, 1};
    pthread_t thread;
    pthread_attr_t attributes;

    if (terminal(output) || pipe(output) == 0) {
        pthread_t reader;
        setvbuf(stdout, NULL, _IOLBF, 0);
        setvbuf(stderr, NULL, _IONBF, 0);
        dup2(output[1], 1);
        dup2(output[1], 2);
        if (pthread_create(&reader, NULL, relay, NULL) == 0) {
            pthread_detach(reader);
            atexit(drain);
            signal(SIGABRT, aborted);
        }
    }
    pthread_attr_init(&attributes);
    pthread_attr_setstacksize(&attributes, 8u << 20);
    if (pthread_create(&thread, &attributes, run, &start) == 0) {
        pthread_join(thread, NULL);
    } else {
        run(&start);
    }
    pthread_attr_destroy(&attributes);
    finish_activity();
    // `exit` would also end the system's own libraries under the threads of the app that
    // still use them: only this library's functions run, then the process goes
    __cxa_finalize(&__dso_handle);
    _exit(start.status);
}
