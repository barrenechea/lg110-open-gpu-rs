#define _GNU_SOURCE
#define XLIB_ILLEGAL_ACCESS
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <dlfcn.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

#define LOG(...) dprintf(STDOUT_FILENO, __VA_ARGS__)
/* A program may print the address of a display, so it must be the same in every run. */
#define DISPLAY_ADDRESS(number) ((void *)(0x200000000 + (number) * 0x100000))

enum { WINDOW = 0x1c0000a };

static int gc_mark;
/* Each value differs from the ones a program could take from the wrong place. */
static Visual visuals[] = {
    {
        .visualid = 0x1234567,
        .class = DirectColor,
        .red_mask = 0x3ff00000,
        .green_mask = 0xffc00,
        .blue_mask = 0x3ff,
        .bits_per_rgb = 11,
        .map_entries = 1024,
    },
    {
        .visualid = 0x7654321,
        .class = PseudoColor,
        .red_mask = 0xf800,
        .green_mask = 0x7e0,
        .blue_mask = 0x1f,
        .bits_per_rgb = 6,
        .map_entries = 64,
    },
};
static Screen screens[] = {
    [1] = {
        .root_visual = &visuals[1],
        .root_depth = 16,
    },
    [2] = {
        .root = 0x2a,
        .root_visual = &visuals[0],
        .root_depth = 30,
        .default_gc = (GC)&gc_mark,
        .white_pixel = 0xffffff,
        .black_pixel = 0x10,
    },
};
static XImage image;

static int number_of(Display *dpy) {
    return dpy == DISPLAY_ADDRESS(1) ? 1 : dpy == DISPLAY_ADDRESS(2) ? 2 : 0;
}

static int is_named(const char *variable, const char *name) {
    const char *value = getenv(variable);
    return value && !strcmp(value, name);
}

/* This library starts before a preloaded one, so the alarm ends a hang there too. */
__attribute__((constructor)) static void start_early(void) {
    alarm(60);
    if (getenv("STUB_EARLY"))
        LOG("early %d\n", dlsym(RTLD_DEFAULT, "getpid") != NULL);
    if (!getenv("STUB_EARLY_CALL"))
        return;
    unsigned (*get)(void *, void *, int, int *) = dlsym(RTLD_DEFAULT, "eglGetConfigAttrib");
    if (get)
        LOG("early attribute %u\n", get(NULL, NULL, 0x3024, NULL));
}

int XDefaultScreen(Display *dpy) { return DefaultScreen(dpy); }
Window XRootWindow(Display *dpy, int screen) { return RootWindow(dpy, screen); }
unsigned long XBlackPixel(Display *dpy, int screen) { return BlackPixel(dpy, screen); }
unsigned long XWhitePixel(Display *dpy, int screen) { return WhitePixel(dpy, screen); }
Visual *XDefaultVisual(Display *dpy, int screen) { return DefaultVisual(dpy, screen); }
GC XDefaultGC(Display *dpy, int screen) { return DefaultGC(dpy, screen); }
int XDefaultDepth(Display *dpy, int screen) { return DefaultDepth(dpy, screen); }
int XDisplayCells(Display *dpy, int screen) { return DisplayCells(dpy, screen); }
int XDisplayPlanes(Display *dpy, int screen) { return DisplayPlanes(dpy, screen); }
VisualID XVisualIDFromVisual(Visual *from) { return from->visualid; }

Display *XOpenDisplay(const char *name) {
    LOG("XOpenDisplay %s\n", name ? name : "NULL");
    if (getenv("STUB_NO_DISPLAY"))
        return NULL;
    void *address = name ? DISPLAY_ADDRESS(2) : DISPLAY_ADDRESS(1);
    struct _XDisplay *display = mmap(address, sizeof *display, PROT_READ | PROT_WRITE,
                                     MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE, -1, 0);
    if (display != address)
        return NULL;
    *display = (struct _XDisplay){
        .default_screen = name ? 1 : 2, .nscreens = 3, .screens = screens};
    return display;
}

Window XCreateSimpleWindow(Display *dpy, Window parent, int x, int y, unsigned width,
                           unsigned height, unsigned border_width, unsigned long border,
                           unsigned long background) {
    LOG("XCreateSimpleWindow %d %#lx %d %d %u %u %u %#lx %#lx\n", number_of(dpy), parent, x, y,
        width, height, border_width, border, background);
    return WINDOW;
}

int XStoreName(Display *dpy, Window window, const char *name) {
    return LOG("XStoreName %d %#lx %s\n", number_of(dpy), window, name);
}

int XMapWindow(Display *dpy, Window window) {
    return LOG("XMapWindow %d %#lx\n", number_of(dpy), window);
}

int XFlush(Display *dpy) {
    static int is_nested;
    LOG("XFlush %d\n", number_of(dpy));
    unsigned (*swap)(void *, void *) = dlsym(RTLD_DEFAULT, "gshim_eglSwapBuffers");
    if (getenv("STUB_NESTED_SWAP") && swap && !is_nested++)
        LOG("nested swap %u\n", swap(NULL, NULL));
    return 1;
}

static unsigned long read_pixel(XImage *from, int x, int y) {
    unsigned pixel;
    memcpy(&pixel, from->data + (size_t)y * from->bytes_per_line + (size_t)x * 4, sizeof pixel);
    return pixel;
}

static int destroy_image(XImage *from) {
    LOG("XDestroyImage\n");
    free(from->data);
    free(from);
    return 1;
}

#undef XGetPixel
#undef XDestroyImage
unsigned long XGetPixel(XImage *from, int x, int y) { return from->f.get_pixel(from, x, y); }
int XDestroyImage(XImage *from) { return from->f.destroy_image(from); }

XImage *XCreateImage(Display *dpy, Visual *from, unsigned depth, int format, int offset,
                     char *data, unsigned width, unsigned height, int pad, int bytes_per_line) {
    LOG("XCreateImage %d %#lx %u %d %d %u %u %d %d\n", number_of(dpy), from->visualid, depth,
        format, offset, width, height, pad, bytes_per_line);
    image = (XImage){.data = data, .bytes_per_line = bytes_per_line, .f.get_pixel = read_pixel};
    return getenv("STUB_NO_IMAGE") || width > INT_MAX / 32 ? NULL : &image;
}

GC XCreateGC(Display *dpy, Drawable window, unsigned long mask, XGCValues *values) {
    LOG("XCreateGC %d %#lx %#lx %p\n", number_of(dpy), window, mask, (void *)values);
    return getenv("STUB_NO_GC") ? NULL : (GC)&gc_mark;
}

int XPutImage(Display *dpy, Drawable window, GC gc, XImage *from, int src_x, int src_y,
              int x, int y, unsigned width, unsigned height) {
    const unsigned char *data = (const unsigned char *)from->data;
    size_t pixels = width > INT_MAX || height > INT_MAX ? 0 : (size_t)width * height;
    unsigned long hash = 0xcbf29ce484222325;
    /* demos/SHOW.c gives no row length and allocates 3 bytes for each pixel, so only the port
       may be read past them. */
    size_t size = pixels * (from->bytes_per_line ? 4 : 3);
    for (size_t i = 0; i < size; i++)
        hash = (hash ^ data[i]) * 0x100000001b3;
    LOG("XPutImage %d %#lx %d %d %d %d %d %d %u %u %#lx\n", number_of(dpy), window,
        gc == (GC)&gc_mark, from == &image, src_x, src_y, x, y, width, height, hash);
    if (getenv("STUB_WHOLE_IMAGE")) {
        size_t used = 0;
        for (size_t i = pixels * 3; i < pixels * 4; i++)
            used += data[i] != 0;
        LOG("tail %zu\n", used);
    }
    return 0;
}

XImage *XGetImage(Display *dpy, Drawable window, int x, int y, unsigned width, unsigned height,
                  unsigned long planes, int format) {
    LOG("XGetImage %d %#lx %d %d %u %u %#lx %d\n", number_of(dpy), window, x, y, width, height,
        planes, format);
    if (is_named("STUB_IMAGE", "none"))
        return NULL;
    XImage *copy = calloc(1, sizeof *copy);
    size_t size = (size_t)width * height * 4;
    *copy = (XImage){.data = malloc(size), .bytes_per_line = width * 4};
    copy->f.get_pixel = read_pixel;
    copy->f.destroy_image = destroy_image;
    memcpy(copy->data, image.data, size);
    if (is_named("STUB_IMAGE", "changed")) {
        copy->data[(3 * width + 5) * 4 + 1] += 1;
        copy->data[(4 * width + 2) * 4 + 1] -= 1;
        copy->data[(9 * width + 9) * 4 + 2] += 1;
    }
    return copy;
}

XVisualInfo *XGetVisualInfo(Display *dpy, long mask, XVisualInfo *template, int *count) {
    LOG("XGetVisualInfo %d %#lx %#lx\n", number_of(dpy), mask, template ? template->visualid : 0);
    int is_found = getenv("STUB_VISUAL") != NULL;
    if (count)
        *count = is_found;
    if (!is_found)
        return NULL;
    XVisualInfo *info = calloc(1, sizeof *info);
    *info = (XVisualInfo){.visual = visuals, .visualid = 0x77, .screen = 1, .depth = 15};
    return info;
}

int XDestroyWindow(Display *dpy, Window window) {
    return LOG("XDestroyWindow %d %#lx\n", number_of(dpy), window);
}

int XCloseDisplay(Display *dpy) { return LOG("XCloseDisplay %d\n", number_of(dpy)); }
