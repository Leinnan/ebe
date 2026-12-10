// Where the program of an Android app starts. NativeActivity loads `libmain.so` and the
// NDK's glue calls `android_main` on a thread of its own, which is the thread Raven draws
// on. It gives Raven the android_app it needs before Rinit (Raven owns the app's commands
// and input from then on) and calls the program's `main`, which builds the windows and
// runs the frames of `raven::run`.
//
// It also gives the program somewhere for what it prints: standard output and standard
// error become a pipe whose other end goes to the system's log, a line at a time, under the
// tag `ebe` (`ebe run` shows that tag). Android would otherwise drop them.
//
// When `main` returns the activity is finished and the process ends: Android would keep the
// process, and start the activity in it again with the statics of a program that is over.

#include <android/log.h>
#include <android_native_app_glue.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

extern int main(int argc, char** argv);
extern void Randroid_set_app(struct android_app* app);

// What the program writes comes out of the first end, read by `relay`.
static int output[2] = {-1, -1};
static atomic_int relayed;

static void* relay(void* unused) {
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

// Let the log have the last lines before the process goes.
static void drain(void) {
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

void android_main(struct android_app* app) {
	static char name[] = "app";
	static char* argv[] = {name, NULL};
	Randroid_set_app(app);
	if (pipe(output) == 0) {
		pthread_t reader;
		if (pthread_create(&reader, NULL, relay, NULL) == 0) {
			// a line at a time, as a terminal would give
			setvbuf(stdout, NULL, _IOLBF, 0);
			setvbuf(stderr, NULL, _IONBF, 0);
			dup2(output[1], STDOUT_FILENO);
			dup2(output[1], STDERR_FILENO);
			pthread_detach(reader);
			atexit(drain);
		} else {
			close(output[0]);
			close(output[1]);
		}
	}
	int status = main(1, argv);
	ANativeActivity_finish(app->activity);
	exit(status);
}
