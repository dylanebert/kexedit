// Start from a small process: Linux wait4 can include a Python parent's pre-exec RSS.
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc != 4) return 1;
    pid_t child = fork();
    if (!child) {
        execv(argv[1], argv + 1);
        _exit(127);
    }
    struct rusage usage;
    int status;
    if (child < 0 || wait4(child, &status, 0, &usage) != child || status) return 1;
    fprintf(stderr, "%ld\n", usage.ru_maxrss);
}
