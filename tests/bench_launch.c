/* Isolate peak RSS from the Python driver and time fork through child exit. */
#define _GNU_SOURCE
#include <inttypes.h>
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static int64_t now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000 + ts.tv_nsec;
}

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    struct rusage usage;
    int status;
    int64_t start = now_ns();
    pid_t pid = fork();
    if (pid == 0) {
        alarm(120);
        execvp(argv[1], argv + 1);
        _exit(127);
    }
    if (pid < 0 || wait4(pid, &status, 0, &usage) != pid) return 3;
    int64_t elapsed = now_ns() - start;
    if (!WIFEXITED(status) || WEXITSTATUS(status)) return 4;
    fprintf(stderr, "\n%" PRId64 " %ld\n", elapsed, usage.ru_maxrss);
    return 0;
}
