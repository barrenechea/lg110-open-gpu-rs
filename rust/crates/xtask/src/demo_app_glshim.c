#define _GNU_SOURCE
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <libgen.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define LOG(...) dprintf(STDOUT_FILENO, __VA_ARGS__)

enum {
    EGL_CONFIG_CAVEAT = 0x3027,
    EGL_NATIVE_VISUAL_ID = 0x302E,
    /* demos/GLSHIM.c:203 takes this value for EGL_NATIVE_VISUAL_ID. */
    ATTRIBUTE_OF_THE_SHIM = 0x3030,
    EGL_RED_SIZE = 0x3024,
    EGL_SURFACE_TYPE = 0x3033,
    EGL_NONE = 0x3038,
    EGL_PIXMAP_BIT = 2,
    EGL_WINDOW_BIT = 4,
    EGL_SWAP_BEHAVIOR_PRESERVED_BIT = 0x400,
    EGL_PLATFORM_X11 = 0x31D5,
    EGL_PLATFORM_XCB = 0x31DC,
    EGL_PLATFORM_SURFACELESS = 0x31DD,
    GL_COLOR_BUFFER_BIT = 0x4000,
    GL_SCISSOR_TEST = 0x0C11,
    GL_TEXTURE_2D = 0x0DE1,
    GL_RGBA = 0x1908,
    GL_UNSIGNED_BYTE = 0x1401,
    GL_FRAMEBUFFER = 0x8D40,
    GL_COLOR_ATTACHMENT0 = 0x8CE0,
    GL_PACK_ROW_LENGTH = 0x0D02,
    GL_PACK_SKIP_ROWS = 0x0D03,
    GL_PACK_SKIP_PIXELS = 0x0D04,
    GL_PACK_ALIGNMENT = 0x0D05,
    GL_PIXEL_PACK_BUFFER = 0x88EB,
    GL_PIXEL_PACK_BUFFER_BINDING = 0x88ED,
};

static const struct {
    const char *name, *export;
} names[] = {
    {"eglGetDisplay", "gshim_eglGetDisplay"},
    {"eglGetPlatformDisplay", "gshim_eglGetPlatformDisplay"},
    {"eglGetPlatformDisplayEXT", "gshim_eglGetPlatformDisplay"},
    {"eglGetProcAddress", "gshim_eglGetProcAddress"},
    {"eglChooseConfig", "gshim_eglChooseConfig"},
    {"eglCreateWindowSurface", "gshim_eglCreateWindowSurface"},
    {"eglCreatePlatformWindowSurface", "gshim_eglCreatePlatformWindowSurface"},
    {"eglCreatePlatformWindowSurfaceEXT", "gshim_eglCreatePlatformWindowSurface"},
    {"eglSwapBuffers", "gshim_eglSwapBuffers"},
    {"eglGetConfigAttrib", "gshim_eglGetConfigAttrib"},
};

static const int unknown_attributes[] = {0x3333, 7, EGL_NONE};
static void *egl;
static void *(*get_proc_address)(const char *);

static int is_set(const char *variable, const char *value) {
    const char *actual = getenv(variable);
    return actual && !strcmp(actual, value);
}

static int number(const char *variable, int fallback) {
    const char *value = getenv(variable);
    return value ? atoi(value) : fallback;
}

static void print_library(void *handle, const char *name) {
    Dl_info info = {0};
    void *address = dlsym(handle, name);
    if (address)
        dladdr(address, &info);
    LOG("%s is in %s\n", name, info.dli_fname ? strrchr(info.dli_fname, '/') + 1 : "no library");
}

static void check_lookups(void) {
    void *first = dlsym(RTLD_DEFAULT, "XGetVisualInfo");
    LOG("the caller of dlsym is %s\n", first == dlsym(RTLD_NEXT, "XGetVisualInfo") ? "the app" : "the shim");
    LOG("egl %d, global %d\n", egl != NULL, dlsym(RTLD_DEFAULT, "eglBindAPI") != NULL);
    print_library(RTLD_DEFAULT, "eglBindAPI");
    print_library(dlopen("libGLESv2.so.2", RTLD_LAZY | RTLD_LOCAL), "eglBindAPI");
    LOG("plain %d %d\n", dlsym(egl, "eglBindAPI") != NULL, dlsym(egl, "no_such_name") != NULL);
    for (unsigned i = 0; i < sizeof names / sizeof *names; i++) {
        void *ours = dlsym(RTLD_DEFAULT, names[i].export);
        LOG("%s %d", names[i].name, ours && dlsym(egl, names[i].name) == ours);
        LOG(" %d\n", ours && get_proc_address(names[i].name) == ours);
    }
    LOG("null name %d\n", get_proc_address(NULL) != NULL);
}

static void *open_display(Display *x) {
    void *(*get_display)(void *) = dlsym(egl, "eglGetDisplay");
    void *(*get_platform_display)(unsigned, void *, const int *) =
        dlsym(egl, "eglGetPlatformDisplayEXT");
    if (is_set("APP_PLATFORM", "x11"))
        return get_platform_display(EGL_PLATFORM_X11, x, unknown_attributes);
    if (is_set("APP_PLATFORM", "xcb"))
        return get_platform_display(EGL_PLATFORM_XCB, (void *)0x10, NULL);
    if (is_set("APP_PLATFORM", "surfaceless"))
        return get_platform_display(EGL_PLATFORM_SURFACELESS, x, unknown_attributes);
    return get_display(x);
}

static const int *config_list(void) {
    static const int plain[] = {EGL_RED_SIZE, 8, EGL_NONE};
    static const int window[] = {
        EGL_SURFACE_TYPE, EGL_WINDOW_BIT | EGL_PIXMAP_BIT | EGL_SWAP_BEHAVIOR_PRESERVED_BIT,
        EGL_RED_SIZE, 8, EGL_NONE};
    static const int twice[] = {EGL_SURFACE_TYPE, EGL_WINDOW_BIT, EGL_RED_SIZE, 8,
                                EGL_SURFACE_TYPE, EGL_PIXMAP_BIT, EGL_NONE};
    static const int caveat[] = {EGL_CONFIG_CAVEAT, EGL_NONE, EGL_RED_SIZE, 8, EGL_NONE};
    static int long_list[2 * 66 + 1];
    for (int i = 0; i < 66; i++) {
        long_list[2 * i] = 0x4000 + i;
        long_list[2 * i + 1] = i;
    }
    long_list[2 * 66] = EGL_NONE;
    return is_set("APP_CONFIG", "null")            ? NULL
           : is_set("APP_CONFIG", "long")          ? long_list
           : is_set("APP_CONFIG", "window")        ? window
           : is_set("APP_CONFIG", "twice")         ? twice
           : is_set("APP_CONFIG", "caveat")        ? caveat
                                                   : plain;
}

static void *choose_config(void *display) {
    unsigned (*choose)(void *, const int *, void **, int, int *) = dlsym(egl, "eglChooseConfig");
    void *config = NULL;
    int count = 0;
    unsigned status = choose(display, config_list(), &config, 1, &count);
    LOG("choose %u, %d configs\n", status, count);
    return config;
}

static void read_attribute(void *display, void *config, int attribute) {
    unsigned (*get)(void *, void *, int, int *) = dlsym(egl, "eglGetConfigAttrib");
    int value = -1;
    unsigned status = get(display, config, attribute, &value);
    LOG("attribute %#x: %u, %#x\n", attribute, status, value);
}

static void find_visual(Display *x, XVisualInfo *template) {
    int count = -1;
    XVisualInfo *info = XGetVisualInfo(x, template ? VisualIDMask : -1L, template, &count);
    LOG("%d visuals\n", count);
    if (info)
        LOG("visual %d %#lx %d %d %d %#lx %#lx %#lx %d %d\n",
            info->visual == XDefaultVisual(x, XDefaultScreen(x)), info->visualid, info->screen,
            info->depth, info->class, info->red_mask, info->green_mask, info->blue_mask,
            info->colormap_size, info->bits_per_rgb);
    free(info);
}

static void *make_surface(void *display, void *config, Window window) {
    void *(*create)(void *, void *, Window, const int *) = dlsym(egl, "eglCreateWindowSurface");
    void *(*create_platform)(void *, void *, void *, const int *) =
        dlsym(egl, "eglCreatePlatformWindowSurface");
    /* A pointer to a 32-bit XCB window is not aligned for an Xlib one. */
    static _Alignas(Window) char unaligned[4 + sizeof window];
    memcpy(unaligned + 4, &window, sizeof window);
    if (is_set("APP_WINDOW", "xcb"))
        memset(unaligned + 8, 0x11, 4);
    void *surface = is_set("APP_PLATFORM", "x11") || is_set("APP_WINDOW", "xcb")
                        ? create_platform(display, config, unaligned + 4, unknown_attributes)
                        : create(display, config, window, unknown_attributes);
    if (is_set("APP_RESET", "display")) {
        void *(*get_display)(void *) = dlsym(egl, "eglGetDisplay");
        void *(*get_platform_display)(unsigned, void *, const int *) =
            dlsym(egl, "eglGetPlatformDisplay");
        LOG("displays %d", get_display(NULL) != NULL);
        LOG(" %d\n", get_platform_display(EGL_PLATFORM_X11, NULL, NULL) != NULL);
    }
    if (is_set("APP_RESET", "window"))
        create_platform(display, config, NULL, NULL);
    if (is_set("APP_RESET", "zero"))
        create(display, config, 0, NULL);
    if (is_set("APP_RESET", "zero-platform"))
        create_platform(display, config, &(Window){0}, NULL);
    LOG("surface %d\n", surface != NULL);
    return surface;
}

static void use_second_display(void) {
    if (!getenv("APP_SECOND"))
        return;
    Display *x = XOpenDisplay(":2");
    find_visual(x, NULL);
    void *(*get_platform_display)(unsigned, void *, const int *) =
        dlsym(egl, "eglGetPlatformDisplay");
    if (is_set("APP_SECOND", "platform"))
        get_platform_display(EGL_PLATFORM_X11, x, NULL);
}

static void change_target(void *display, void *config) {
    void *(*get_display)(void *) = dlsym(egl, "eglGetDisplay");
    void *(*create)(void *, void *, Window, const int *) = dlsym(egl, "eglCreateWindowSurface");
    if (is_set("APP_LATE", "display"))
        get_display(XOpenDisplay(":2"));
    if (is_set("APP_LATE", "window"))
        create(display, config, 0x1c0000b, NULL);
}

static void make_current(void *display, void *config, void *surface) {
    void *(*create)(void *, void *, void *, const int *) = dlsym(egl, "eglCreateContext");
    unsigned (*make)(void *, void *, void *, void *) = dlsym(egl, "eglMakeCurrent");
    if (create && make)
        make(display, surface, surface, create(display, config, NULL, NULL));
}

static void draw(int frame) {
    void (*clear_color)(float, float, float, float) = get_proc_address("glClearColor");
    void (*clear)(unsigned) = get_proc_address("glClear");
    void (*scissor)(int, int, int, int) = get_proc_address("glScissor");
    void (*enable)(unsigned) = get_proc_address("glEnable");
    void (*disable)(unsigned) = get_proc_address("glDisable");
    if (!clear_color || !clear || !scissor || !enable || !disable)
        return;
    disable(GL_SCISSOR_TEST);
    clear_color(0.2f, 0.4f, 0.6f, 0.3f);
    clear(GL_COLOR_BUFFER_BIT);
    enable(GL_SCISSOR_TEST);
    scissor(0, 0, 5, 3);
    clear_color(0.9f, 0.1f, (frame % 50) / 100.0f, 0.5f);
    clear(GL_COLOR_BUFFER_BIT);
    scissor(7, 1, 4, 9);
    clear_color(0.3f, 0.8f, 0.5f, 0.0f);
    clear(GL_COLOR_BUFFER_BIT);
}

static void bind_framebuffer(unsigned framebuffer) {
    void (*bind)(unsigned, unsigned) = get_proc_address("glBindFramebuffer");
    bind(GL_FRAMEBUFFER, framebuffer);
}

/* Returns a framebuffer of one color. */
static unsigned make_framebuffer(void) {
    void (*make_textures)(int, unsigned *) = get_proc_address("glGenTextures");
    void (*bind_texture)(unsigned, unsigned) = get_proc_address("glBindTexture");
    void (*fill)(unsigned, int, int, int, int, int, unsigned, unsigned, const void *) =
        get_proc_address("glTexImage2D");
    void (*make_framebuffers)(int, unsigned *) = get_proc_address("glGenFramebuffers");
    void (*attach)(unsigned, unsigned, unsigned, unsigned, int) =
        get_proc_address("glFramebufferTexture2D");
    void (*clear_color)(float, float, float, float) = get_proc_address("glClearColor");
    void (*clear)(unsigned) = get_proc_address("glClear");
    unsigned texture, framebuffer;
    make_textures(1, &texture);
    bind_texture(GL_TEXTURE_2D, texture);
    fill(GL_TEXTURE_2D, 0, GL_RGBA, 64, 48, 0, GL_RGBA, GL_UNSIGNED_BYTE, NULL);
    make_framebuffers(1, &framebuffer);
    bind_framebuffer(framebuffer);
    attach(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, texture, 0);
    clear_color(1.0f, 0.0f, 0.0f, 1.0f);
    clear(GL_COLOR_BUFFER_BIT);
    bind_framebuffer(0);
    return framebuffer;
}

static void set_pack_state(void) {
    void (*store)(unsigned, int) = get_proc_address("glPixelStorei");
    void (*bind)(unsigned, unsigned) = get_proc_address("glBindBuffer");
    if (is_set("APP_PACK", "alignment"))
        store(GL_PACK_ALIGNMENT, 8);
    if (is_set("APP_PACK", "row"))
        store(GL_PACK_ROW_LENGTH, 65536);
    if (is_set("APP_PACK", "skip")) {
        store(GL_PACK_SKIP_ROWS, 2);
        store(GL_PACK_SKIP_PIXELS, 3);
    }
    if (is_set("APP_PACK", "buffer"))
        bind(GL_PIXEL_PACK_BUFFER, 5);
}

static void report_pack_state(void) {
    void (*get)(unsigned, int *) = get_proc_address("glGetIntegerv");
    const struct {
        const char *name;
        unsigned parameter;
    } states[] = {{"alignment", GL_PACK_ALIGNMENT},
                  {"row", GL_PACK_ROW_LENGTH},
                  {"skip", GL_PACK_SKIP_ROWS},
                  {"skip", GL_PACK_SKIP_PIXELS},
                  {"buffer", GL_PIXEL_PACK_BUFFER_BINDING}};
    for (unsigned i = 0; i < sizeof states / sizeof *states; i++) {
        int value;
        if (!is_set("APP_PACK", states[i].name))
            continue;
        get(states[i].parameter, &value);
        LOG("pack %#x is %d\n", states[i].parameter, value);
    }
}

static void report_dump(void) {
    const char *path = getenv("GLSHIM_DUMP");
    struct stat status;
    if (!path)
        return;
    if (stat(path, &status) || !S_ISREG(status.st_mode)) {
        LOG("no dump file\n");
        return;
    }
    FILE *file = fopen(path, "rb");
    unsigned long hash = 0xcbf29ce484222325;
    for (int byte; file && (byte = getc(file)) != EOF;)
        hash = (hash ^ byte) * 0x100000001b3;
    LOG("dump of %ld bytes, %#lx\n", (long)status.st_size, hash);
    if (file)
        fclose(file);
    unlink(path);
}

int main(void) {
    if (is_set("APP_STDERR", "full"))
        dup2(open("/dev/full", O_WRONLY), STDERR_FILENO);
    egl = dlopen("libEGL.so.1", RTLD_LAZY | RTLD_LOCAL);
    get_proc_address = dlsym(egl, "eglGetProcAddress");
    check_lookups();

    Display *x = XOpenDisplay(NULL);
    void *display = open_display(x);
    LOG("display %d\n", display != NULL);
    void *config = choose_config(display);
    read_attribute(display, config, ATTRIBUTE_OF_THE_SHIM);
    read_attribute(display, config, EGL_RED_SIZE);
    find_visual(x, &(XVisualInfo){.visualid = 0x21});
    read_attribute(display, config, ATTRIBUTE_OF_THE_SHIM);
    read_attribute(display, config, EGL_NATIVE_VISUAL_ID);
    unsigned (*get)(void *, void *, int, int *) = dlsym(egl, "eglGetConfigAttrib");
    LOG("null value %u\n", get(display, config, ATTRIBUTE_OF_THE_SHIM, NULL));
    find_visual(x, NULL);
    if (getenv("APP_NULL_COUNT")) {
        XVisualInfo *info = XGetVisualInfo(x, -1L, NULL, NULL);
        LOG("no count %#lx\n", info ? info->visualid : 0);
        free(info);
    }

    if (getenv("APP_NO_MASK"))
        free(XGetVisualInfo(x, 0, &(XVisualInfo){.visualid = 0x21}, &(int){0}));

    Window window = XCreateSimpleWindow(x, XRootWindow(x, XDefaultScreen(x)), 0, 0, 1, 1, 0, 0, 0);
    void *surface = make_surface(display, config, window);
    use_second_display();
    make_current(display, config, surface);
    if (getenv("APP_PACK"))
        set_pack_state();

    unsigned framebuffer = getenv("APP_FRAMEBUFFER") ? make_framebuffer() : 0;
    unsigned (*swap)(void *, void *) = dlsym(egl, "eglSwapBuffers");
    char *folder = getenv("GLSHIM_DUMP") ? dirname(strdup(getenv("GLSHIM_DUMP"))) : NULL;
    int folder_frame = number("APP_FOLDER_AT", 0);
    for (int frame = 1; frame <= number("APP_FRAMES", 4); frame++) {
        draw(frame);
        if (framebuffer)
            bind_framebuffer(framebuffer);
        LOG("swap %d: %u\n", frame, swap(display, surface));
        if (framebuffer)
            bind_framebuffer(0);
        if (folder && frame == folder_frame)
            mkdir(folder, 0700);
        if (frame == 2)
            change_target(display, config);
    }
    if (getenv("APP_PACK"))
        report_pack_state();
    report_dump();
    if (folder && folder_frame)
        rmdir(folder);
    return 0;
}
