#include <inttypes.h>
#include <malloc.h>
#include <stdio.h>

#include "gsgpu_drm.h"
#include "libdrm_fake_kernel.h"
#include "libdrm_scenarios.h"

#define UNTOUCHED ((void *)0x5a5a5a5a5a5a5a5a)
#define UNTOUCHED_ADDRESS UINT64_C(0x5a5a5a5a5a5a5a5a)
#define GENERAL 0
#define LOW_32 GSGPU_VA_RANGE_32_BIT
#define HIGH GSGPU_VA_RANGE_HIGH
#define HIGH_32 (GSGPU_VA_RANGE_HIGH | GSGPU_VA_RANGE_32_BIT)
#define FOUR_GIB UINT64_C(0x100000000)
#define LOW_32_SIZE (FOUR_GIB - LOW_START)
#define LOW_SIZE (LOW_END - FOUR_GIB)
#define MAX_LIVE 48
#define MAX_DRAINED 64

struct layout {
	uint64_t start, end, high_start, high_end, alignment;
};

static const struct layout default_layout = { LOW_START, LOW_END, 0, 0, PAGE };
static const uint64_t flag_sets[] = { GENERAL, LOW_32, HIGH, HIGH_32 };
static const uint64_t ends[] = {
	0x80000000,	    0x100000000,	0x200000000,	    0xfffff00000,
	0x800000000000,	    0xffff800023456000, 0xffff800100000000, 0xffff800200000000,
	0xffffffff00000000, 0xffffffffffe00000,
};

static gsgpu_device_handle open_layout(const struct layout *layout)
{
	kernel.device.virtual_address_offset = layout->start;
	kernel.device.virtual_address_max = layout->end;
	kernel.device.high_va_offset = layout->high_start;
	kernel.device.high_va_max = layout->high_end;
	kernel.device.virtual_address_alignment = layout->alignment;
	printf("layout %#" PRIx64 " %#" PRIx64 " %#" PRIx64 " %#" PRIx64 " %#" PRIx64 "\n",
	       layout->start, layout->end, layout->high_start, layout->high_end,
	       layout->alignment);
	return open_card();
}

static gsgpu_va_handle allocate_type(gsgpu_device_handle device, enum gsgpu_gpu_va_range type,
				     uint64_t size, uint64_t alignment, uint64_t base,
				     uint64_t flags)
{
	uint64_t address = UNTOUCHED_ADDRESS;
	gsgpu_va_handle range = UNTOUCHED;

	printf("size %#" PRIx64 " alignment %#" PRIx64 " base %#" PRIx64 " flags %#" PRIx64 "\n",
	       size, alignment, base, flags);
	CALL(gsgpu_va_range_alloc, device, type, size, alignment, base, &address, &range, flags);
	printf("%s at %#" PRIx64 "\n", range == UNTOUCHED ? "no range" : "a range", address);
	return range == UNTOUCHED ? NULL : range;
}

static gsgpu_va_handle allocate(gsgpu_device_handle device, uint64_t size, uint64_t alignment,
				uint64_t base, uint64_t flags)
{
	return allocate_type(device, gsgpu_gpu_va_range_general, size, alignment, base, flags);
}

static void release(gsgpu_va_handle range)
{
	CALL(gsgpu_va_range_free, range);
}

static void release_all(gsgpu_va_handle *ranges, size_t count)
{
	for (size_t i = 0; i < count; i++)
		release(ranges[i]);
}

static void allocate_sizes(gsgpu_device_handle device)
{
	gsgpu_va_handle ranges[] = {
		allocate(device, 1, 0, 0, GENERAL),
		allocate(device, PAGE, 1, 0, GENERAL),
		allocate(device, PAGE, 3, 0, GENERAL),
		allocate(device, PAGE + 1, 0x10000, 0, GENERAL),
		allocate(device, PAGE, 0, 0, GENERAL),
		allocate(device, UINT64_C(1) << 63, 0, 0, GENERAL),
	};

	release_all(ranges, COUNT(ranges));
}

static void allocate_at_bases(gsgpu_device_handle device)
{
	static const struct {
		uint64_t size, base, flags;
	} requests[] = {
		{ 4 * PAGE, 0x300000000, GENERAL },
		{ PAGE, 0x300004000, GENERAL },
		{ PAGE, 0x2fffff000, GENERAL },
		{ PAGE, 0x300000000, GENERAL },
		{ 2 * PAGE, 0x300003000, GENERAL },
		{ 2 * PAGE, 0x2ffffe000, GENERAL },
		{ PAGE, 0x100000000, GENERAL },
		{ PAGE, 0x7ffffffff000, GENERAL },
		{ PAGE, 0x800000000000, GENERAL },
		{ PAGE, 0x400000800, GENERAL },
		{ PAGE, 0x1ff000, GENERAL },
		{ 2 * PAGE, 0xfffff000, GENERAL },
		{ PAGE, 0x300000000, LOW_32 },
	};
	gsgpu_va_handle ranges[COUNT(requests)];

	for (size_t i = 0; i < COUNT(requests); i++)
		ranges[i] = allocate(device, requests[i].size, 0, requests[i].base,
				     requests[i].flags);
	release_all(ranges, COUNT(ranges));

	gsgpu_va_handle fallback = allocate(device, PAGE, 0, 0x300000, GENERAL);
	release(fallback);
	release(allocate(device, PAGE, 0, 0x300000, LOW_32));
}

static void allocate_whole_managers(gsgpu_device_handle device)
{
	gsgpu_va_handle low_32[] = {
		allocate(device, LOW_32_SIZE, 0, 0, LOW_32),
		allocate(device, PAGE, 0, 0, LOW_32),
	};
	release_all(low_32, COUNT(low_32));

	gsgpu_va_handle low[] = {
		allocate(device, LOW_SIZE, 0, 0, GENERAL),
		allocate(device, PAGE, 0, 0, GENERAL),
	};
	release_all(low, COUNT(low));
}

static void allocate_ranges(void)
{
	gsgpu_device_handle device = open_layout(&default_layout);

	allocate_sizes(device);
	allocate_at_bases(device);
	allocate_whole_managers(device);
	release(allocate(device, PAGE, 0, 0, 4));
	release(allocate_type(device, 1, PAGE, 0, 0, GENERAL));
	release(allocate(device, PAGE, 0, 0, HIGH));
	release(allocate(device, PAGE, 0, 0, HIGH_32));
	release(NULL);
	CALL(gsgpu_device_deinitialize, device);
}

static void allocate_neighbours(gsgpu_device_handle device, gsgpu_va_handle *ranges, size_t count)
{
	for (size_t i = 0; i < count; i++)
		ranges[i] = allocate(device, 4 * PAGE, 0, 0, LOW_32);
}

static void free_ranges(void)
{
	static const struct {
		size_t range;
		uint64_t joined_size;
	} steps[] = {
		{ 1, 4 * PAGE },
		{ 2, 8 * PAGE },
		{ 0, 12 * PAGE },
		{ 4, LOW_32_SIZE - 16 * PAGE },
		{ 3, LOW_32_SIZE },
	};
	gsgpu_device_handle device = open_layout(&default_layout);
	gsgpu_va_handle ranges[5];

	allocate_neighbours(device, ranges, COUNT(ranges));
	for (size_t i = 0; i < COUNT(steps); i++) {
		release(ranges[steps[i].range]);
		gsgpu_va_handle joined = allocate(device, steps[i].joined_size, 0, 0, LOW_32);
		gsgpu_va_handle page = allocate(device, PAGE, 0, 0, LOW_32);
		release(joined);
		release(page);
	}

	allocate_neighbours(device, ranges, COUNT(ranges));
	release(ranges[1]);
	release(ranges[3]);
	allocate(device, 4 * PAGE, 0x5000, 0, LOW_32);
	allocate(device, PAGE, 0x5000, 0, LOW_32);
	CALL(gsgpu_device_deinitialize, device);
}

static void query_layout(gsgpu_device_handle device)
{
	uint64_t start = 1, end = 2;
	uint32_t high = 3;

	CALL(gsgpu_query_sw_info, device, gsgpu_sw_info_address32_hi, &high);
	CALL(gsgpu_query_sw_info, device, 1, &high);
	DUMP(high);
	CALL(gsgpu_va_range_query, device, 1, &start, &end);
	DUMP(start);
	CALL(gsgpu_va_range_query, device, gsgpu_gpu_va_range_general, &start, &end);
	DUMP(start);
	DUMP(end);
}

static void allocate_at_ends(gsgpu_device_handle device, uint64_t page, uint64_t flags)
{
	static const uint64_t bases[] = { 0x300000, 0x300000000, 0xffff800013000000,
					  0xffff800200000000 };
	gsgpu_va_handle ranges[COUNT(bases)];

	for (size_t i = 0; i < COUNT(bases); i++)
		ranges[i] = allocate(device, page, 0, bases[i], flags);
	for (size_t i = 0; i < COUNT(ends); i++) {
		release(allocate(device, 2 * page, 0, ends[i] - page, flags));
		release(allocate(device, page, 0, ends[i] - page, flags));
	}
	release_all(ranges, COUNT(ranges));
}

static void allocate_in_every_layout(void)
{
	static const struct layout layouts[] = {
		{ 0x200000, 0x800000000000, 0, 0, PAGE },
		{ 0x200000, 0x80000000, 0, 0, PAGE },
		{ 0, 0, 0, 0, PAGE },
		{ 0x200000, 0x800000000000, 0xffff800000000000, 0xffffffffffe00000, PAGE },
		{ 0x200000, 0x800000000000, 0xffff800012345000, 0xffff800023456000, PAGE },
		{ 0x200000, 0x800000000000, 0xffffffff00000000, 0xffffffffffffffff, PAGE },
		{ 0x200000, 0x800000000000, 0x100000000, 0x100000000, PAGE },
		{ 0x100000, 0xfffff00000, 0, 0, 0x4000 },
		{ 0x200000000, 0x800000000000, 0, 0, PAGE },
		{ 0x200000, 0x800000000000, 0xffff800012345000, 0xffffffffffe00000, PAGE },
		{ 0x200000, 0x800000000000, 0xfffffffe00000000, 0xffffffffffe00000, PAGE },
		{ 0x200000, 0x800000000000, 0xffff800012344000, 0xffff800123458000, 0x4000 },
	};

	for (size_t i = 0; i < COUNT(layouts); i++) {
		gsgpu_device_handle device = open_layout(&layouts[i]);
		gsgpu_va_handle ranges[2 * COUNT(flag_sets)];

		query_layout(device);
		for (size_t j = 0; j < COUNT(flag_sets); j++) {
			ranges[2 * j] = allocate(device, 0x2000, 0, 0, flag_sets[j]);
			ranges[2 * j + 1] = allocate(device, 0x2000, 0, 0, flag_sets[j]);
			allocate_at_ends(device, layouts[i].alignment, flag_sets[j]);
		}
		release(allocate(device, 0, 0, 0x200000000, LOW_32));
		release_all(ranges, COUNT(ranges));
		CALL(gsgpu_device_deinitialize, device);
	}
}

static void wrap_one_range(void)
{
	static const uint64_t last_page = -PAGE;
	static const struct {
		uint64_t size, alignment, base, flags, changed_base;
	} cases[] = {
		{ PAGE, 0, last_page, GENERAL, 0x1000 },
		{ PAGE, 0, last_page, LOW_32, 0x1000 },
		{ 0x800000001000, 0, last_page, GENERAL, 0x900000000000 },
		{ 0x800000001000, 0, last_page, LOW_32, 0x1000 },
		{ 0xfffffffe00000000, 0, 0x200000000, GENERAL, 0x1000 },
		{ 0xfffffffffffff000, 0, 0, GENERAL, 0x1000 },
		{ 0xfffffffffffff001, 0, 0, GENERAL, 0x1000 },
		{ PAGE, UINT64_C(1) << 63, 0, HIGH, 0x10000 },
		{ PAGE, UINT64_MAX, UINT64_MAX, GENERAL, 0x1000 },
	};
	static const struct layout layout = { 0x200000, 0x800000000000, 0xffff800000000000,
					      0xffffffffffe00000, PAGE };

	for (size_t i = 0; i < COUNT(cases); i++) {
		gsgpu_device_handle device = open_layout(&layout);
		uint64_t flags = cases[i].flags;
		gsgpu_va_handle ranges[] = {
			allocate(device, cases[i].size, cases[i].alignment, cases[i].base, flags),
			allocate(device, PAGE, 0, 0, flags),
			allocate(device, PAGE, 0, 0, flags),
			allocate(device, PAGE, 0, 0, flags),
			allocate(device, PAGE, 0, cases[i].changed_base, flags),
		};

		release_all(ranges, COUNT(ranges));
		allocate(device, PAGE, 0, 0, flags);
		CALL(gsgpu_device_deinitialize, device);
	}
}

static void wrap_two_ranges(void)
{
	static const struct {
		struct {
			uint64_t size, base;
		} ranges[2];
		size_t first_freed;
		uint64_t size_after, base_after;
	} cases[] = {
		{ { { 0x2000, 0xffffffffffffe000 }, { PAGE, 0xfffffffffffff000 } }, 1, PAGE, 0 },
		{ { { 0x2000, 0xffffffffffffe000 }, { PAGE, 0xfffffffffffff000 } }, 0, PAGE, 0 },
		{ { { 0x800000001000, 0xfffffffffffff000 }, { 0x800000001000, 0 } },
		  0, LOW_SIZE, FOUR_GIB },
		{ { { 0x800000001000, 0xfffffffffffff000 }, { PAGE, 0x800000000000 } },
		  0, LOW_SIZE, FOUR_GIB },
		{ { { 0x800000001000, 0xfffffffffffff000 }, { PAGE, 0x900000000000 } },
		  0, LOW_SIZE, FOUR_GIB },
	};

	for (size_t i = 0; i < COUNT(cases); i++) {
		gsgpu_device_handle device = open_layout(&default_layout);
		gsgpu_va_handle ranges[2];

		for (size_t j = 0; j < COUNT(ranges); j++)
			ranges[j] = allocate(device, cases[i].ranges[j].size, 0,
					     cases[i].ranges[j].base, GENERAL);
		release(ranges[cases[i].first_freed]);
		release(ranges[!cases[i].first_freed]);
		allocate(device, cases[i].size_after, 0, cases[i].base_after, GENERAL);
		CALL(gsgpu_device_deinitialize, device);
	}
}

static void wrap_addresses(void)
{
	wrap_one_range();
	wrap_two_ranges();

	gsgpu_device_handle device = open_layout(&default_layout);
	release(allocate(device, 0xffffffffffffc000, 0, 0x100004000, LOW_32));
	allocate(device, PAGE, 0, 0, LOW_32);
	CALL(gsgpu_device_deinitialize, device);
}

static void allocate_nothing_before_a_page(size_t first_freed)
{
	gsgpu_device_handle device = open_layout(&default_layout);
	gsgpu_va_handle ranges[] = {
		allocate(device, 0, 0, 0, GENERAL),
		allocate(device, PAGE, 0, 0, GENERAL),
	};

	release(ranges[first_freed]);
	release(ranges[!first_freed]);
	allocate(device, LOW_SIZE, 0, 0, GENERAL);
	CALL(gsgpu_device_deinitialize, device);
}

static void allocate_nothing_inside_a_hole(void)
{
	gsgpu_device_handle device = open_layout(&default_layout);
	gsgpu_va_handle nothing = allocate(device, 0, 0, 0x200000000, GENERAL);

	allocate(device, LOW_SIZE, 0, 0, GENERAL);
	release(nothing);
	allocate(device, LOW_SIZE, 0, 0, GENERAL);
	CALL(gsgpu_device_deinitialize, device);
}

static void allocate_nothing_at_an_empty_hole(void)
{
	gsgpu_device_handle device = open_layout(&default_layout);
	gsgpu_va_handle nothing = allocate(device, 0, 0, 0, GENERAL);
	gsgpu_va_handle page = allocate(device, PAGE, 0, 0, GENERAL);

	release(nothing);
	allocate(device, 0, 0, FOUR_GIB, GENERAL);
	release(page);
	allocate(device, LOW_SIZE, 0, 0, GENERAL);
	CALL(gsgpu_device_deinitialize, device);
}

static void allocate_nothing(void)
{
	allocate_nothing_before_a_page(0);
	allocate_nothing_before_a_page(1);
	allocate_nothing_inside_a_hole();
	allocate_nothing_at_an_empty_hole();
}

static void use_odd_device_alignments(void)
{
	static const uint64_t alignments[][2] = { { 0, 1 }, { 0x3000, 0 } };

	for (size_t i = 0; i < COUNT(alignments); i++) {
		struct layout layout = default_layout;
		uint64_t alignment = alignments[i][1];

		layout.alignment = alignments[i][0];
		gsgpu_device_handle device = open_layout(&layout);
		gsgpu_va_handle ranges[] = {
			allocate(device, PAGE + 1, alignment, 0, GENERAL),
			allocate(device, PAGE + 1, alignment, 0, GENERAL),
		};
		release_all(ranges, COUNT(ranges));
		CALL(gsgpu_device_deinitialize, device);
	}
}

static void keep_address_0(void)
{
	static const struct layout layout = { 0, 0, 0, 0, PAGE };
	gsgpu_device_handle device = open_layout(&layout);
	gsgpu_va_handle range = allocate(device, PAGE, 0, 0, GENERAL);

	release(range);
	release(range);
	allocate(device, PAGE, 0, 0, GENERAL);
	allocate(device, PAGE, 0, PAGE, GENERAL);
	CALL(gsgpu_device_deinitialize, device);
}

static void keep_ranges_of_two_devices_apart(void)
{
	gsgpu_device_handle first = open_layout(&default_layout);
	gsgpu_device_handle second = initialize(open_node(OTHER_CARD, true));

	allocate(first, PAGE, 0, 0, GENERAL);
	gsgpu_va_handle range = allocate(second, PAGE, 0, 0, GENERAL);
	CALL(gsgpu_device_deinitialize, first);
	release(range);
	CALL(gsgpu_device_deinitialize, second);
}

static uint64_t random_state;

static uint64_t splitmix64(void)
{
	uint64_t word = random_state += 0x9e3779b97f4a7c15;

	word = (word ^ word >> 30) * 0xbf58476d1ce4e5b9;
	word = (word ^ word >> 27) * 0x94d049bb133111eb;
	return word ^ word >> 31;
}

static uint64_t random_below(uint64_t limit)
{
	return splitmix64() % limit;
}

struct setup {
	struct layout layout;
	bool is_low_32_only;
	bool has_empty_ranges;
	bool is_extreme;
};

static uint64_t extreme_value(void)
{
	if (random_below(2)) {
		uint64_t word = splitmix64();

		return word >> random_below(64);
	}
	uint64_t end = ends[random_below(COUNT(ends))];
	return end + (random_below(9) - 4) * PAGE;
}

static gsgpu_va_handle allocate_extreme(gsgpu_device_handle device, uint64_t flags)
{
	uint64_t size = extreme_value();
	uint64_t alignment = random_below(4) ? 0 : extreme_value();
	uint64_t base = random_below(2) ? 0 : extreme_value() & -PAGE;

	return allocate(device, size, alignment, base, flags);
}

static gsgpu_va_handle allocate_in_window(gsgpu_device_handle device, const struct setup *setup,
					  uint64_t flags)
{
	const struct layout *layout = &setup->layout;
	uint64_t page = layout->alignment;
	uint64_t start = flags & HIGH ? layout->high_start : layout->start;
	uint64_t window = layout->end - layout->start;
	uint64_t size = random_below(7) * page;
	uint64_t alignment = 0, base = 0;

	if (!random_below(4))
		size += random_below(page);
	if (!size && !setup->has_empty_ranges)
		size = 1;
	if (random_below(2))
		alignment = random_below(2) ? random_below(17) * page : random_below(16 * page);
	if (!random_below(4)) {
		base = start - page + random_below(window + 2 * page);
		if (random_below(8))
			base -= base % (alignment > page ? alignment : page);
	}
	return allocate(device, size, alignment, base, flags);
}

static size_t release_random(gsgpu_va_handle *ranges, size_t count)
{
	size_t index = random_below(count);

	release(ranges[index]);
	ranges[index] = ranges[count - 1];
	return count - 1;
}

static size_t drain(gsgpu_device_handle device, const struct setup *setup, gsgpu_va_handle *ranges,
		    size_t count)
{
	static const uint64_t order[] = { LOW_32, GENERAL, HIGH_32, HIGH };

	for (size_t i = 0; i < COUNT(order); i++) {
		size_t end = count + MAX_DRAINED;

		if (setup->is_low_32_only && order[i] != LOW_32)
			continue;
		while ((ranges[count] = allocate(device, setup->layout.alignment, 0, 0, order[i])))
			require(count++ < end);
	}
	return count;
}

static void generate_with(const struct setup *setup)
{
	gsgpu_device_handle device = open_layout(&setup->layout);
	gsgpu_va_handle ranges[MAX_LIVE + COUNT(flag_sets) * (MAX_DRAINED + 1)];
	size_t count = 0;

	for (int step = 0; step < 2000; step++) {
		if (count == MAX_LIVE || (count && random_below(2))) {
			count = release_random(ranges, count);
			continue;
		}
		uint64_t flags = setup->is_low_32_only ? LOW_32 :
							 flag_sets[random_below(COUNT(flag_sets))];
		gsgpu_va_handle range = setup->is_extreme ? allocate_extreme(device, flags) :
							    allocate_in_window(device, setup, flags);
		if (range)
			ranges[count++] = range;
	}
	for (int round = 0; round < 2 && !setup->is_extreme; round++) {
		count = drain(device, setup, ranges, count);
		while (count)
			count = release_random(ranges, count);
	}
	if (!setup->has_empty_ranges)
		require(allocate(device, setup->layout.end - setup->layout.start, 0, 0, LOW_32));
	CALL(gsgpu_device_deinitialize, device);
}

static void generate_ranges(void)
{
	static const struct setup setups[] = {
		{ { 0x100000, 0x120000, 0, 0, PAGE }, true, true, false },
		{ { 0x100000, 0x120000, 0, 0, PAGE }, true, false, false },
		{ { 0x100000, 0x200000, 0, 0, 0x4000 }, true, true, false },
		{ { 0xfffe0000, 0x100020000, 0xffff8000fffc0000, 0xffff8000fffe0000, PAGE },
		  false, true, false },
		{ { 0x200000, 0x800000000000, 0xffff800012345000, 0xffffffffffe00000, PAGE },
		  false, true, true },
	};

	for (size_t i = 0; i < COUNT(setups); i++) {
		random_state = i;
		generate_with(&setups[i]);
	}
}

static gsgpu_bo_handle allocate_buffer(gsgpu_device_handle device)
{
	struct gsgpu_bo_alloc_request request = { PAGE, 0, GSGPU_GEM_DOMAIN_GTT, 0 };
	gsgpu_bo_handle buffer;

	require(!CALL(gsgpu_bo_alloc, device, &request, &buffer));
	return buffer;
}

static void map_ranges(void)
{
	static const uint64_t sizes[] = { 0, 1, 0x4001, 0x200001001, 0xffffffffffffc001 };
	const uint64_t offset = 0x123450123, address = 0xffff80006789a457, raw_size = 0x200001001;
	const uint64_t flags = 0x580000205;
	gsgpu_device_handle device = open_card();
	gsgpu_device_handle other = initialize(open_node(OTHER_CARD, true));
	gsgpu_bo_handle buffer = allocate_buffer(device);

	for (size_t i = 0; i < COUNT(sizes); i++)
		for (uint32_t operation = 0; operation <= 5; operation++)
			CALL(gsgpu_bo_va_op, buffer, offset, sizes[i], address, flags, operation);
	for (uint32_t operation = 0; operation <= 5; operation++)
		CALL(gsgpu_bo_va_op_raw, device, buffer, offset, raw_size, address, flags,
		     operation);
	CALL(gsgpu_bo_va_op_raw, device, NULL, offset, raw_size, address, flags,
	     GSGPU_VA_OP_CLEAR);
	CALL(gsgpu_bo_va_op_raw, device, NULL, offset, raw_size, address, flags, GSGPU_VA_OP_MAP);
	CALL(gsgpu_bo_va_op_raw, device, NULL, offset, raw_size, address,
	     flags | GSGPU_VM_PAGE_PRT, GSGPU_VA_OP_MAP);
	CALL(gsgpu_bo_va_op_raw, other, buffer, offset, raw_size, address, flags, GSGPU_VA_OP_MAP);
	fail_ioctl(0, 2, EACCES);
	CALL(gsgpu_bo_va_op, buffer, offset, PAGE, address, flags, GSGPU_VA_OP_MAP);
	CALL(gsgpu_bo_va_op_raw, device, buffer, offset, PAGE, address, flags, GSGPU_VA_OP_MAP);
	CALL(gsgpu_bo_free, buffer);
	CALL(gsgpu_device_deinitialize, other);
	CALL(gsgpu_device_deinitialize, device);
}

static void use_and_free_ranges(int fd)
{
	gsgpu_device_handle device = initialize(fd);
	gsgpu_va_handle ranges[] = {
		allocate(device, PAGE, 0, 0, GENERAL),
		allocate(device, PAGE, 0x10000, 0, GENERAL),
		allocate(device, PAGE, 0, 0x300000000, GENERAL),
		allocate(device, PAGE, 0, 0x300000, GENERAL),
		allocate(device, PAGE, 0, 0, LOW_32),
		allocate(device, PAGE, 0, 0x300000000, LOW_32),
	};

	release_all(ranges, COUNT(ranges));
	CALL(gsgpu_device_deinitialize, device);
}

static void free_range_memory(void)
{
	int fd = open_node(CARD, true);

	use_and_free_ranges(fd);
	size_t used = mallinfo2().uordblks;
	for (int i = 0; i < 10; i++)
		use_and_free_ranges(fd);
	printf("%zd bytes left\n", (ssize_t)(mallinfo2().uordblks - used));
}

const struct scenario va_scenarios[] = {
	SCENARIO(allocate_ranges),
	SCENARIO(free_ranges),
	SCENARIO(allocate_in_every_layout),
	SCENARIO(wrap_addresses),
	SCENARIO(allocate_nothing),
	SCENARIO(use_odd_device_alignments),
	SCENARIO(keep_address_0),
	SCENARIO(keep_ranges_of_two_devices_apart),
	SCENARIO(generate_ranges),
	SCENARIO(map_ranges),
	SCENARIO(free_range_memory),
};
const size_t va_scenario_count = COUNT(va_scenarios);
