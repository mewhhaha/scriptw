/* Optional Linux fast path for file builds. scripts/scriptw owns the CLI
 * grammar and handles other platforms, options, stdin and unusual paths.
 * The compiler still receives exactly one source-directory preopen. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/sendfile.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

static int same_file(const char *a, const char *b) {
    struct stat x, y;
    return !stat(a, &x) && !stat(b, &y) && x.st_dev == y.st_dev && x.st_ino == y.st_ino;
}

static int launch(char **args, int output) {
    pid_t pid;
    posix_spawn_file_actions_t actions;
    int err = posix_spawn_file_actions_init(&actions);
    if (!err) {
        if (output >= 0) err = posix_spawn_file_actions_adddup2(&actions, output, STDOUT_FILENO);
        if (!err) err = posix_spawn(&pid, args[0], &actions, NULL, args, environ);
        posix_spawn_file_actions_destroy(&actions);
    }
    if (err) {
        fprintf(stderr, "scriptw: %s: %s\n", args[0], strerror(err));
        return 1;
    }
    int status;
    while (waitpid(pid, &status, 0) < 0) {
        if (errno != EINTR) { perror("scriptw: waitpid"); return 1; }
    }
    return WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
}

static int toolchain(const char *path, char *aot, char *backend) {
    FILE *env = fopen(path, "r");
    if (!env) return 0;
    char *override = getenv("WTIME_AOT_BIN");
    char line[PATH_MAX + 32];
    while (fgets(line, sizeof line, env)) {
        char *value = strchr(line, '=');
        if (!value) continue;
        *value++ = 0;
        value[strcspn(value, "\n")] = 0;
        if (!strcmp(line, "WTIME_AOT_BIN") && strlen(value) < PATH_MAX) strcpy(aot, value);
        if (!strcmp(line, "AOT_BACKEND") && strlen(value) < 16) strcpy(backend, value);
    }
    fclose(env);
    if (override && !access(override, X_OK) && strlen(override) < PATH_MAX) strcpy(aot, override);
    return (!strcmp(backend, "x64") || !strcmp(backend, "aarch64")) && !access(aot, X_OK);
}

int main(int argc, char **argv) {
    const char suffix[] = "/build/bin/scriptw";
    char root[PATH_MAX], compiler[PATH_MAX+32], script[PATH_MAX+32], env[PATH_MAX+32];
    ssize_t len = readlink("/proc/self/exe", root, sizeof root);
    if (len <= (ssize_t)sizeof suffix - 1 || len >= (ssize_t)sizeof root ||
        memcmp(root + len - sizeof suffix + 1, suffix, sizeof suffix - 1)) {
        fputs("scriptw: cannot resolve build directory\n", stderr);
        return 2;
    }
    root[len - sizeof suffix + 1] = 0;
    snprintf(compiler, sizeof compiler, "%s/build/scriptw-compiler", root);
    snprintf(script, sizeof script, "%s/scripts/scriptw", root);
    snprintf(env, sizeof env, "%s/build/toolchain.env", root);

    if (argc < 3 || access(compiler, X_OK)) goto fallback;
    int native = !strcmp(argv[1], "precompile");
    char *target = "wasi", *src = NULL, *out = NULL;
    int module = 0, baseline = 0;
    if (!native) {
        if (strcmp(argv[1], "build") || (strcmp(argv[2], "wasi") && strcmp(argv[2], "wasm"))) goto fallback;
        target = argv[2];
    }
    for (int i = native ? 2 : 3; i < argc; ++i) {
        if (!strcmp(argv[i], "--module")) module = 1;
        else if (native && !strcmp(argv[i], "--baseline")) baseline = 1;
        else if (!strcmp(argv[i], "-o") || !strcmp(argv[i], "--output")) {
            if (++i == argc || !*argv[i]) goto fallback;
            out = argv[i];
        } else if (argv[i][0] == '-' || src) goto fallback;
        else src = argv[i];
    }
    if (!src || !*src) goto fallback;
    char default_out[PATH_MAX];
    size_t n = strlen(src);
    if (!out) {
        const char *base = strrchr(src, '/');
        base = base ? base + 1 : src;
        const char *dot = strrchr(base, '.');
        size_t stem = dot && dot != base && dot[1] ? (size_t)(dot-src) : n;
        if (stem + sizeof ".wasm" > sizeof default_out) goto fallback;
        memcpy(default_out, src, stem);
        strcpy(default_out + stem, native ? "" : ".wasm");
        out = default_out;
    }
    if (same_file(src, out)) goto fallback;
    if (n >= 4 && !strcmp(src+n-4, ".mjs")) module = 1;
    char input[PATH_MAX], dir[PATH_MAX], parent[PATH_MAX];
    if (!realpath(src, input) || strlen(out) >= sizeof parent) goto fallback;
    strcpy(dir, input);
    char *slash = strrchr(dir, '/');
    if (!slash || slash == dir) goto fallback;
    *slash = 0;
    strcpy(parent, out);
    slash = strrchr(parent, '/');
    if (slash && (slash == parent || !slash[1])) goto fallback;
    if (slash) *slash = 0;
    else strcpy(parent, ".");
    struct stat st;
    if (stat(parent, &st) || !S_ISDIR(st.st_mode)) goto fallback;
    if (lstat(out, &st) ? errno != ENOENT : !S_ISREG(st.st_mode)) goto fallback;
    char *args[14] = {compiler, "--allow-files", dir, "--", "build", target};
    int count = 6;
    if (module) args[count++] = "--module";
    args[count++] = input;
    const char *quiet = getenv("SCRIPTW_QUIET");
    int report = !quiet || strcmp(quiet, "1");
    if (!native && same_file(dir, parent)) {
        char label[PATH_MAX+16], dest[PATH_MAX];
        const char *base = strrchr(out, '/');
        if (snprintf(dest, sizeof dest, "%s/%s", dir, base ? base+1 : out) >= PATH_MAX) goto fallback;
        if (report) {
            snprintf(label, sizeof label, "%s: %s", target, out);
            args[count++] = "--report-build";
            args[count++] = label;
        }
        args[count++] = "-o";
        args[count++] = dest;
        execv(compiler, args);
        goto fallback;
    }

    /* Stage outside the guest. The output path is untouched on JS errors.
     * Anonymous descriptors are reclaimed even on interruption. */
    char aot[PATH_MAX] = "", backend[16] = "";
    if (native && !toolchain(env, aot, backend)) goto fallback;
    int fd = memfd_create("scriptw.wasm", 0);
    if (fd < 3) { if (fd >= 0) close(fd); goto fallback; }
    int status = launch(args, fd);
    if (status) return status;
    if (native) {
        char wasm[64];
        snprintf(wasm, sizeof wasm, "/proc/self/fd/%d", fd);
        char *link[8] = {aot, wasm, "--backend", backend};
        count = 4;
        if (baseline && !strcmp(backend, "x64")) link[count++] = "--baseline";
        link[count++] = "-o";
        link[count++] = out;
        status = launch(link, -1);
        if (status) return status;
        if (chmod(out, 0755)) { perror(out); return 1; }
    } else {
        if (fstat(fd, &st)) { perror("scriptw: fstat"); return 1; }
        int dest = open(out, O_WRONLY | O_CREAT | O_TRUNC, 0666);
        if (dest < 0) { perror(out); return 1; }
        off_t pos = 0;
        while (pos < st.st_size) {
            ssize_t sent = sendfile(dest, fd, &pos, st.st_size - pos);
            if (sent < 0 && errno == EINTR) continue;
            if (sent <= 0) { perror(out); return 1; }
        }
        if (close(dest)) { perror(out); return 1; }
        if (report) fprintf(stderr, "built %s: %s (%lld bytes)\n", target, out, (long long)pos);
    }
    return 0;

fallback:
    argv[0] = script;
    execv(script, argv);
    perror(script);
    return 2;
}
