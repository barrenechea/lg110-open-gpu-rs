#include <dlfcn.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define EGL_NONE 0x3038
#define GL_SCISSOR_TEST 0x0C11
#define GL_FRAMEBUFFER_COMPLETE 0x8CD5

enum { MAX_SIDE = 800 };

struct target {
    int width, height;
    unsigned pixels[MAX_SIDE * MAX_SIDE];
};

static struct target window, texture;
static struct target *bound = &window;
static unsigned clear_pixel;
static int scissor[4], scissor_on;
static char display, config, context, surface;

static void log_call(const char *format, ...) {
    va_list args;
    va_start(args, format);
    vdprintf(STDOUT_FILENO, format, args);
    va_end(args);
}

static int is_named(const char *variable, const char *name) {
    const char *value = getenv(variable);
    return value && !strcmp(value, name);
}

static void exit_on_null_call(int number, siginfo_t *info, void *state) {
    (void)number;
    (void)state;
    _exit(info->si_addr ? OTHER_FAULT_EXIT : NULL_CALL_EXIT);
}

/* The host's core dump helper takes seconds for each crash. */
__attribute__((constructor)) static void catch_null_calls(void) {
    struct sigaction action = {.sa_sigaction = exit_on_null_call, .sa_flags = SA_SIGINFO};
    sigaction(SIGSEGV, &action, NULL);
}

static const char *classify(const void *given, const void *expected) {
    return !given ? "null" : given == expected ? "ok" : "wrong";
}

static int fails(const char *name) {
    int is_failing = is_named("STUB_FAIL", name);
    if (is_failing)
        log_call("FAIL ");
    return is_failing;
}

static void log_attributes(const int *list) {
    for (; list && *list != EGL_NONE; list += 2)
        log_call(" %#x=%d", list[0], list[1]);
    log_call("\n");
}

void *eglGetDisplay(void *native) {
    log_call("eglGetDisplay %p\n", native);
    return &display;
}

void *eglGetPlatformDisplay(unsigned platform, void *native, const int *list) {
    log_call("eglGetPlatformDisplay %#x %p", platform, native);
    log_attributes(list);
    return fails("eglGetPlatformDisplay") ? NULL : &display;
}

static void *eglGetPlatformDisplayEXT(unsigned platform, void *native, const int *list) {
    log_call("EXT ");
    return eglGetPlatformDisplay(platform, native, list);
}

unsigned eglInitialize(void *dpy, int *major, int *minor) {
    log_call("eglInitialize %s global=%d\n", classify(dpy, &display),
             dlsym(dlopen(NULL, RTLD_LAZY), "eglInitialize") != NULL);
    *major = 1;
    *minor = 5;
    return !fails("eglInitialize");
}

unsigned eglBindAPI(unsigned api) {
    log_call("eglBindAPI %#x\n", api);
    return !fails("eglBindAPI");
}

unsigned eglChooseConfig(void *dpy, const int *list, void **out, int size, int *count) {
    log_call("eglChooseConfig %s size=%d", classify(dpy, &display), size);
    log_attributes(list);
    *out = &config;
    *count = !fails("no config");
    return !fails("eglChooseConfig");
}

void *eglCreateContext(void *dpy, void *cfg, void *share, const int *list) {
    log_call("eglCreateContext %s %s %p", classify(dpy, &display), classify(cfg, &config), share);
    log_attributes(list);
    return fails("eglCreateContext") ? NULL : &context;
}

void *eglCreatePbufferSurface(void *dpy, void *cfg, const int *list) {
    log_call("eglCreatePbufferSurface %s %s", classify(dpy, &display), classify(cfg, &config));
    log_attributes(list);
    window.width = list[1];
    window.height = list[3];
    return fails("eglCreatePbufferSurface") ? NULL : &surface;
}

unsigned eglMakeCurrent(void *dpy, void *draw, void *read, void *ctx) {
    log_call("eglMakeCurrent %s %s %s %s\n", classify(dpy, &display), classify(draw, &surface),
             classify(read, &surface), classify(ctx, &context));
    return !fails("eglMakeCurrent");
}

static void glClearColor(float r, float g, float b, float a) {
    log_call("glClearColor %a %a %a %a\n", r, g, b, a);
    const float channels[4] = {r, g, b, a};
    unsigned char bytes[4];
    for (int i = 0; i < 4; i++)
        bytes[i] = channels[i] * 255 + 0.5f;
    memcpy(&clear_pixel, bytes, sizeof clear_pixel);
}

static void glClear(unsigned mask) {
    log_call("glClear %#x\n", mask);
    for (int y = 0; y < bound->height; y++)
        for (int x = 0; x < bound->width; x++) {
            if (scissor_on && (x < scissor[0] || x >= scissor[0] + scissor[2] ||
                               y < scissor[1] || y >= scissor[1] + scissor[3]))
                continue;
            bound->pixels[y * bound->width + x] = clear_pixel;
        }
}

static void glFinish(void) { log_call("glFinish\n"); }

static void glViewport(int x, int y, int width, int height) {
    log_call("glViewport %d %d %d %d\n", x, y, width, height);
}

static void glReadPixels(int x, int y, int width, int height, unsigned format,
                         unsigned type, unsigned char *out) {
    log_call("glReadPixels %d %d %d %d %#x %#x\n", x, y, width, height, format, type);
    if (getenv("STUB_NO_READ"))
        return;
    int flip = bound == &window && getenv("STUB_FLIP");
    for (int row = 0; row < height; row++) {
        int from = flip ? bound->height - 1 - y - row : y + row;
        memcpy(out + row * width * 4, bound->pixels + from * bound->width + x, width * 4);
    }
}

static void glScissor(int x, int y, int width, int height) {
    log_call("glScissor %d %d %d %d\n", x, y, width, height);
    memcpy(scissor, (int[4]){x, y, width, height}, sizeof scissor);
}

static void glEnable(unsigned cap) {
    log_call("glEnable %#x\n", cap);
    scissor_on |= cap == GL_SCISSOR_TEST;
}

static void glDisable(unsigned cap) {
    log_call("glDisable %#x\n", cap);
    scissor_on &= cap != GL_SCISSOR_TEST;
}

static unsigned glGetError(void) {
    static int next;
    const unsigned errors[] = {0x500, 0x506};
    log_call("glGetError\n");
    return getenv("STUB_GL_ERRORS") && next < 2 ? errors[next++] : 0;
}

static void glGenTextures(int count, unsigned *names) {
    log_call("glGenTextures %d\n", count);
    *names = 7;
}

static void glBindTexture(unsigned target, unsigned name) {
    log_call("glBindTexture %#x %u\n", target, name);
}

static void glTexImage2D(unsigned target, int level, int internal, int width, int height,
                         int border, unsigned format, unsigned type, const void *pixels) {
    log_call("glTexImage2D %#x %d %#x %d %d %d %#x %#x %p\n", target, level, internal, width,
             height, border, format, type, pixels);
    texture.width = width;
    texture.height = height;
}

static void glTexParameteri(unsigned target, unsigned name, int value) {
    log_call("glTexParameteri %#x %#x %#x\n", target, name, value);
}

static void glGenFramebuffers(int count, unsigned *names) {
    log_call("glGenFramebuffers %d\n", count);
    *names = 9;
}

static void glBindFramebuffer(unsigned target, unsigned name) {
    log_call("glBindFramebuffer %#x %u\n", target, name);
    bound = name ? &texture : &window;
}

static void glFramebufferTexture2D(unsigned target, unsigned attachment, unsigned kind,
                                   unsigned name, int level) {
    log_call("glFramebufferTexture2D %#x %#x %#x %u %d\n", target, attachment, kind, name, level);
}

static unsigned glCheckFramebufferStatus(unsigned target) {
    log_call("glCheckFramebufferStatus %#x\n", target);
    return fails("glCheckFramebufferStatus") ? 0x8CD6 : GL_FRAMEBUFFER_COMPLETE;
}

#define ENTRY(name) {#name, (void *)name}
static const struct {
    const char *name;
    void *address;
} entries[] = {
    ENTRY(eglGetPlatformDisplayEXT), ENTRY(glClearColor), ENTRY(glClear),
    ENTRY(glFinish), ENTRY(glViewport), ENTRY(glReadPixels),
    ENTRY(glScissor), ENTRY(glEnable), ENTRY(glDisable),
    ENTRY(glGetError), ENTRY(glGenTextures), ENTRY(glBindTexture),
    ENTRY(glTexImage2D), ENTRY(glTexParameteri), ENTRY(glGenFramebuffers),
    ENTRY(glBindFramebuffer), ENTRY(glFramebufferTexture2D), ENTRY(glCheckFramebufferStatus),
};

void *eglGetProcAddress(const char *name) {
    log_call("eglGetProcAddress %s\n", name);
    if (is_named("STUB_MISSING", name))
        return NULL;
    for (unsigned i = 0; i < sizeof entries / sizeof *entries; i++)
        if (!strcmp(entries[i].name, name))
            return entries[i].address;
    return NULL;
}
