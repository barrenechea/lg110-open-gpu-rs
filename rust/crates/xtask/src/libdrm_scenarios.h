#ifndef LIBDRM_SCENARIOS_H
#define LIBDRM_SCENARIOS_H

#include <errno.h>
#include <pthread.h>
#include <stdbool.h>
#include <stddef.h>

#include "gsgpu.h"

#define CARD 0
#define RENDER 128
#define OTHER_CARD 1
#define LOW_START UINT64_C(0x200000)
#define LOW_END UINT64_C(0x800000000000)
#define PAGE UINT64_C(0x1000)
#define UNTOUCHED ((void *)0x5a5a5a5a5a5a5a5a)
#define UNTOUCHED_WORD 0x5a5a5a5a
#define UNTOUCHED_LONG UINT64_C(0x5a5a5a5a5a5a5a5a)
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
void interrupt_each_ioctl(void (*use)(gsgpu_device_handle), gsgpu_device_handle device);
void report_leftover_memory(void (*use)(void *), void *argument);
pthread_t start_paused_call(unsigned long request, void *(*call)(void *), void *argument);
void start_resumption_limit(void);
bool finish_paused_call(pthread_t thread);

extern const struct scenario buffer_scenarios[];
extern const size_t buffer_scenario_count;
extern const struct scenario va_scenarios[];
extern const size_t va_scenario_count;
extern const struct scenario cs_scenarios[];
extern const size_t cs_scenario_count;

#endif
