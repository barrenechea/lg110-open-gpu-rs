#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "state_tracker/st_context.h"
#include "lg1xx_state.h"
#include "winsys_fake_kernel.h"

int run_corner(struct pipe_screen *screen);
unsigned __real_lg1xx_draw_state_emit_ib(const struct lg1xx_draw_state *,
                                         uint32_t *, unsigned);
unsigned __wrap_lg1xx_draw_state_emit_ib(const struct lg1xx_draw_state *,
                                         uint32_t *, unsigned);

static FILE *snapshot;
static unsigned emissions;

unsigned
__wrap_lg1xx_draw_state_emit_ib(const struct lg1xx_draw_state *state,
                                uint32_t *out, unsigned max_dw)
{
   unsigned n = __real_lg1xx_draw_state_emit_ib(state, out, max_dw);
   if (!snapshot)
      return n;

   if (++emissions > 2 || n != LG1XX_IB_DWORDS || n > max_dw ||
       fwrite(out, sizeof(*out), n, snapshot) != n) {
      fprintf(stderr, "CORNER emission %u failed (%u words)\n", emissions, n);
      exit(10);
   }
   static const struct {
      unsigned index;
      size_t size;
   } backed[] = {
#include "corner_bos.inc"
   };
   for (unsigned i = 0; i < ARRAY_SIZE(backed); ++i) {
      size_t size = backed[i].size;
      void *map = fake_kernel_bo_map(FIRST_BO_HANDLE + backed[i].index, size);
      if (fwrite(map, 1, size, snapshot) != size) {
         fprintf(stderr, "CORNER failed to write BO %u\n", backed[i].index);
         exit(11);
      }
   }
   return n;
}

static bool
checkpoint(unsigned expected)
{
   GLenum error = glGetError();
   if (error == GL_NO_ERROR && emissions == expected)
      return true;
   fprintf(stderr, "CORNER clear %u: GL error %#x, %u emissions\n",
           expected, error, emissions);
   return false;
}

static bool
clear_fbo(void)
{
#include "corner.inc"
   return checkpoint(2);
}

int
run_corner(struct pipe_screen *screen)
{
   const char *path = getenv("LG1XX_TEST_SNAPSHOT");
   if (!path || !(snapshot = fopen(path, "wb")))
      return 12;
   struct pipe_frontend_screen front = { .screen = screen };
   struct st_context_attribs attr = { .profile = API_OPENGLES2, .major = 2 };
   enum st_context_error error;
   struct st_context *st = st_api_create_context(&front, &attr, &error, NULL);
   bool ok = false;
   if (st && st_api_make_current(st, NULL, NULL)) {
      const char *version = (const char *)glGetString(GL_VERSION);
      ok = version && strncmp(version, "OpenGL ES 2.", 12) == 0 && clear_fbo();
      if (!st_api_make_current(NULL, NULL, NULL))
         ok = false;
   }
   if (st)
      st_destroy_context(st);
   st_screen_destroy(&front);
   return fclose(snapshot) == 0 && ok ? 0 : 13;
}
