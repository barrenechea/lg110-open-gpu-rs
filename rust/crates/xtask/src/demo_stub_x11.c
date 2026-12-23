#define XLIB_ILLEGAL_ACCESS
#include <X11/Xlib.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

#define LOG(...) dprintf(STDOUT_FILENO, __VA_ARGS__)

enum { WINDOW = 0x1c0000a };

static int visual_mark, gc_mark;
static Screen screens[3] = {
    [2] = {
        .root = 0x2a,
        .root_visual = (Visual *)&visual_mark,
        .default_gc = (GC)&gc_mark,
        .white_pixel = 0xffffff,
        .black_pixel = 0x10,
    },
};
static struct _XDisplay display = {.default_screen = 2, .nscreens = 3, .screens = screens};
static XImage image;

static int is_open(Display *dpy) { return dpy == &display; }

int XDefaultScreen(Display *dpy) { return DefaultScreen(dpy); }
Window XRootWindow(Display *dpy, int screen) { return RootWindow(dpy, screen); }
unsigned long XBlackPixel(Display *dpy, int screen) { return BlackPixel(dpy, screen); }
unsigned long XWhitePixel(Display *dpy, int screen) { return WhitePixel(dpy, screen); }
Visual *XDefaultVisual(Display *dpy, int screen) { return DefaultVisual(dpy, screen); }
GC XDefaultGC(Display *dpy, int screen) { return DefaultGC(dpy, screen); }

Display *XOpenDisplay(const char *name) {
    LOG("XOpenDisplay %s\n", name ? name : "NULL");
    return getenv("STUB_NO_DISPLAY") ? NULL : &display;
}

Window XCreateSimpleWindow(Display *dpy, Window parent, int x, int y, unsigned width,
                           unsigned height, unsigned border_width, unsigned long border,
                           unsigned long background) {
    LOG("XCreateSimpleWindow %d %#lx %d %d %u %u %u %#lx %#lx\n", is_open(dpy), parent, x, y,
        width, height, border_width, border, background);
    return WINDOW;
}

int XStoreName(Display *dpy, Window window, const char *name) {
    return LOG("XStoreName %d %#lx %s\n", is_open(dpy), window, name);
}

int XMapWindow(Display *dpy, Window window) {
    return LOG("XMapWindow %d %#lx\n", is_open(dpy), window);
}

int XFlush(Display *dpy) { return LOG("XFlush %d\n", is_open(dpy)); }

XImage *XCreateImage(Display *dpy, Visual *visual, unsigned depth, int format, int offset,
                     char *data, unsigned width, unsigned height, int pad, int bytes_per_line) {
    LOG("XCreateImage %d %d %u %d %d %u %u %d %d\n", is_open(dpy),
        visual == (Visual *)&visual_mark, depth, format, offset, width, height, pad,
        bytes_per_line);
    image.data = data;
    return getenv("STUB_NO_IMAGE") ? NULL : &image;
}

int XPutImage(Display *dpy, Drawable window, GC gc, XImage *from, int src_x, int src_y,
              int x, int y, unsigned width, unsigned height) {
    const unsigned char *data = (const unsigned char *)from->data;
    size_t pixels = (size_t)width * height;
    unsigned long hash = 0xcbf29ce484222325;
    /* demos/SHOW.c allocates 3 bytes for each pixel, so only the port may be read past them. */
    for (size_t i = 0; i < pixels * 3; i++)
        hash = (hash ^ data[i]) * 0x100000001b3;
    LOG("XPutImage %d %#lx %d %d %d %d %d %d %u %u %#lx\n", is_open(dpy), window,
        gc == (GC)&gc_mark, from == &image, src_x, src_y, x, y, width, height, hash);
    if (getenv("STUB_WHOLE_IMAGE")) {
        size_t used = 0;
        for (size_t i = pixels * 3; i < pixels * 4; i++)
            used += data[i] != 0;
        LOG("tail %zu\n", used);
    }
    return 0;
}

int XDestroyWindow(Display *dpy, Window window) {
    return LOG("XDestroyWindow %d %#lx\n", is_open(dpy), window);
}

int XCloseDisplay(Display *dpy) { return LOG("XCloseDisplay %d\n", is_open(dpy)); }
