// The age of the process in microseconds, for the load timeline of ebegine::kit. It returns 0
// where the system does not say when the process started.
#include <stdint.h>

#if defined(_WIN32)
#include <windows.h>

uint64_t ebegine_process_age_us(void) {
    FILETIME created, exited, kernel, user, now;
    if (!GetProcessTimes(GetCurrentProcess(), &created, &exited, &kernel, &user)) return 0;
    GetSystemTimeAsFileTime(&now);
    ULARGE_INTEGER from, to;
    from.LowPart = created.dwLowDateTime;
    from.HighPart = created.dwHighDateTime;
    to.LowPart = now.dwLowDateTime;
    to.HighPart = now.dwHighDateTime;
    return to.QuadPart > from.QuadPart ? (to.QuadPart - from.QuadPart) / 10 : 0;
}
#elif defined(__EMSCRIPTEN__)
#include <emscripten.h>

// not `emscripten_get_now`, which in a build with threads counts from 1970
EM_JS(double, ebegine_page_ms, (void), { return performance.now(); });

// since the page started to load
uint64_t ebegine_process_age_us(void) {
    return (uint64_t)(ebegine_page_ms() * 1000.0);
}
#elif defined(__APPLE__)
#include <sys/sysctl.h>
#include <sys/time.h>
#include <unistd.h>

uint64_t ebegine_process_age_us(void) {
    int name[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()};
    struct kinfo_proc info;
    size_t size = sizeof(info);
    struct timeval now;
    if (sysctl(name, 4, &info, &size, 0, 0) != 0 || size == 0) return 0;
    if (gettimeofday(&now, 0) != 0) return 0;
    struct timeval started = info.kp_proc.p_starttime;
    int64_t age = (int64_t)(now.tv_sec - started.tv_sec) * 1000000 + (now.tv_usec - started.tv_usec);
    return age > 0 ? (uint64_t)age : 0;
}
#elif defined(__linux__)
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

uint64_t ebegine_process_age_us(void) {
    char text[1024];
    FILE *file = fopen("/proc/self/stat", "r");
    if (!file) return 0;
    size_t length = fread(text, 1, sizeof(text) - 1, file);
    fclose(file);
    text[length] = 0;
    // the name, in parentheses, may hold spaces: the fields are counted from after it
    char *at = strrchr(text, ')');
    if (!at) return 0;
    // field 3 follows the parenthesis; the start time is field 22
    for (int field = 3; field <= 22; field++) {
        at = strchr(at + 1, ' ');
        if (!at) return 0;
        if (field == 22) break;
    }
    unsigned long long ticks = 0;
    if (sscanf(at + 1, "%llu", &ticks) != 1) return 0;
    long per_second = sysconf(_SC_CLK_TCK);
    struct timespec now;
    if (per_second <= 0 || clock_gettime(CLOCK_BOOTTIME, &now) != 0) return 0;
    int64_t since_boot = (int64_t)now.tv_sec * 1000000 + now.tv_nsec / 1000;
    int64_t age = since_boot - (int64_t)(ticks * 1000000ull / (unsigned long long)per_second);
    return age > 0 ? (uint64_t)age : 0;
}
#else
uint64_t ebegine_process_age_us(void) {
    return 0;
}
#endif
