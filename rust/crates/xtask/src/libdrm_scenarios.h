#ifndef LIBDRM_SCENARIOS_H
#define LIBDRM_SCENARIOS_H

#include <errno.h>
#include <stdbool.h>
#include <stddef.h>

#include "gsgpu.h"

#define CARD 0
#define RENDER 128
#define OTHER_CARD 1
#define LOW_START UINT64_C(0x200000)
#define LOW_END UINT64_C(0x800000000000)
#define PAGE UINT64_C(0x1000)
#define COUNT(array) (sizeof(array) / sizeof((array)[0]))

#define CALL(function, ...) report(#function, (errno = 0, function(__VA_ARGS__)))
#define DUMP(value) dump(#value, &(value), sizeof(value))
#define SCENARIO(function) { #function, function }

struct scenario {
	const char *name;
	void (*run)(void);
};

int report(const char *function, int result);
void dump(const char *name, const void *data, size_t size);
void require(bool condition);
gsgpu_device_handle initialize(int fd);
gsgpu_device_handle open_card(void);

extern const struct scenario buffer_scenarios[];
extern const size_t buffer_scenario_count;
extern const struct scenario va_scenarios[];
extern const size_t va_scenario_count;

#endif
