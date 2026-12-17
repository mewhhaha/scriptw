// Sample user-space cycles in one newly launched child. The child's
// stdout stays available for the benchmark's correctness check.
#include <linux/perf_event.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

static void fail(const char *what) {
    perror(what);
    exit(1);
}

int main(int argc, char **argv) {
    if (argc != 4) return 2;
    int start[2];
    if (pipe(start)) fail("pipe");
    pid_t pid = fork();
    if (pid < 0) fail("fork");
    if (pid == 0) {
        close(start[1]);
        char byte;
        if (read(start[0], &byte, 1) != 1) _exit(1);
        close(start[0]);
        alarm(120);
        execl(argv[3], argv[3], (char *)NULL);
        fail("exec");
    }
    close(start[0]);
        alarm(120);
    struct perf_event_attr attr = {
        .size = sizeof(attr), .type = PERF_TYPE_HARDWARE,
        .config = PERF_COUNT_HW_CPU_CYCLES, .sample_type = PERF_SAMPLE_IP,
        .sample_period = strtoull(argv[1], NULL, 10),
        .disabled = 1, .enable_on_exec = 1, .exclude_kernel = 1, .exclude_hv = 1
    };
    int fd = syscall(SYS_perf_event_open, &attr, pid, -1, -1, 0);
    if (fd < 0) fail("perf_event_open");
    size_t bytes = 1025 * sysconf(_SC_PAGESIZE);
    struct perf_event_mmap_page *meta = mmap(NULL, bytes, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (meta == MAP_FAILED) fail("mmap");
    if (write(start[1], "x", 1) != 1) fail("start");
    close(start[1]);
    int status;
    if (waitpid(pid, &status, 0) != pid) fail("waitpid");
    if (!WIFEXITED(status) || WEXITSTATUS(status)) return 1;
    // No wrapping or concurrent writes. Reject incomplete profiles.
    uint64_t end = __atomic_load_n(&meta->data_head, __ATOMIC_ACQUIRE);
    if (!end || end >= meta->data_size) {
        fprintf(stderr, "Empty or full sample buffer, adjust the cycle period\n");
        return 1;
    }
    char *data = (char *)meta + meta->data_offset;
    FILE *out = fopen(argv[2], "w");
    if (!out) fail("samples");
    for (uint64_t pos = 0; pos < end;) {
        struct perf_event_header *h = (void *)(data + pos);
        if (!h->size || pos + h->size > end) return 1;
        if (h->type == PERF_RECORD_SAMPLE) {
            fprintf(out, "%llx\n", *(unsigned long long *)(h + 1));
        } else if (h->type == PERF_RECORD_LOST || h->type == PERF_RECORD_LOST_SAMPLES ||
                   h->type == PERF_RECORD_THROTTLE) {
            fprintf(stderr, "Lost or throttled samples\n");
            return 1;
        }
        pos += h->size;
    }
    return fclose(out) != 0;
}
