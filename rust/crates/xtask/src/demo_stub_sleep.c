#include <stdio.h>
#include <time.h>
#include <unistd.h>

unsigned sleep(unsigned seconds) {
    dprintf(STDOUT_FILENO, "sleep %u.0\n", seconds);
    return 0;
}

int clock_nanosleep(clockid_t clock, int flags, const struct timespec *time,
                    struct timespec *left) {
    (void)clock;
    (void)flags;
    (void)left;
    dprintf(STDOUT_FILENO, "sleep %ld.%ld\n", (long)time->tv_sec, time->tv_nsec);
    return 0;
}
