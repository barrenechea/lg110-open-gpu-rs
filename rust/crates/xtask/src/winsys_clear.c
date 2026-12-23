#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "pipe/p_screen.h"
#include "pipe/p_context.h"
#include "lg1xx_public.h"
#include "lg1xx_winsys.h"
#include "winsys_fake_kernel.h"

int __wrap_drmGetCap(int fd, uint64_t cap, uint64_t *value);
int run_corner(struct pipe_screen *screen);
int run_layout(struct pipe_context *ctx, const char *mode);

int
__wrap_drmGetCap(int fd, uint64_t cap, uint64_t *value)
{
   (void)fd;
   (void)cap;
   *value = 0;
   return 0;
}

int
main(int argc, char **argv)
{
   if (argc != 2)
      return 1;
   alarm(15);
   if (strcmp(argv[1], "layout-readback") == 0)
      fake_kernel_set_info(INFO_IB_32);
   int fd = fake_kernel_open();
   if (fd < 0)
      return 2;
   struct lg1xx_winsys *ws = lg1xx_winsys_create(fd);
   if (!ws) {
      close(fd);
      return 3;
   }
   struct pipe_screen *screen = lg1xx_screen_create(ws);
   if (!screen) {
      lg1xx_winsys_destroy(ws);
      close(fd);
      return 4;
   }
   if (strcmp(argv[1], "corner") == 0) {
      int result = run_corner(screen);
      screen->destroy(screen);
      return close(fd) == 0 ? result : 6;
   }
   struct pipe_context *ctx = screen->context_create(screen, NULL, 0);
   if (!ctx) {
      screen->destroy(screen);
      close(fd);
      return 5;
   }
   if (strncmp(argv[1], "layout-", 7) == 0) {
      int result = run_layout(ctx, argv[1]);
      ctx->destroy(ctx);
      screen->destroy(screen);
      return close(fd) == 0 ? result : 6;
   }
   union pipe_color_union color = {
      .f = { strtof(argv[1], NULL), 0.5f, 0.75f, 1.0f },
   };
   ctx->clear(ctx, PIPE_CLEAR_COLOR0, ~0u, 255, NULL, &color, 1, 0);
   ctx->destroy(ctx);
   screen->destroy(screen);
   return close(fd) == 0 ? 0 : 6;
}
