#include <inttypes.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>

#include "gsgpu_drm.h"
#include "libdrm_fake_kernel.h"
#include "libdrm_scenarios.h"

#define MANY 5000

static gsgpu_context_handle create(gsgpu_device_handle device)
{
	gsgpu_context_handle context = UNTOUCHED;

	CALL(gsgpu_cs_ctx_create, device, &context);
	require(context != UNTOUCHED);
	return context;
}

static gsgpu_semaphore_handle create_semaphore(void)
{
	gsgpu_semaphore_handle semaphore = UNTOUCHED;

	CALL(gsgpu_cs_create_semaphore, &semaphore);
	require(semaphore != UNTOUCHED);
	return semaphore;
}

static struct gsgpu_cs_request request_on(unsigned type, unsigned ring,
					  struct gsgpu_cs_ib_info *buffers, uint32_t count)
{
	return (struct gsgpu_cs_request){ .ip_type = type,
					  .ring = ring,
					  .number_of_ibs = count,
					  .ibs = buffers,
					  .seq_no = UNTOUCHED_LONG };
}

static void submit_requests_to(gsgpu_context_handle context, struct gsgpu_cs_request *requests,
			       uint32_t count)
{
	CALL(gsgpu_cs_submit, context, UINT64_C(0x8000000000000001), requests, count);
	for (uint32_t i = 0; i < count; i++)
		printf("sequence %#" PRIx64 "\n", requests[i].seq_no);
}

static uint64_t submit(gsgpu_context_handle context, unsigned type, unsigned ring)
{
	struct gsgpu_cs_ib_info buffer = { .ib_mc_address = 0x200000, .size = 16 };
	struct gsgpu_cs_request request = request_on(type, ring, &buffer, 1);

	submit_requests_to(context, &request, 1);
	return request.seq_no;
}

static void signal_on(gsgpu_context_handle context, unsigned type, unsigned ring,
		      gsgpu_semaphore_handle semaphore)
{
	CALL(gsgpu_cs_signal_semaphore, context, type, 0, ring, semaphore);
}

static void wait_on(gsgpu_context_handle context, unsigned type, unsigned ring,
		    gsgpu_semaphore_handle semaphore)
{
	CALL(gsgpu_cs_wait_semaphore, context, type, 0, ring, semaphore);
}

static void create_contexts(void)
{
	static const uint32_t priorities[] = { 0, 0x80000001, -512 };
	gsgpu_device_handle devices[] = { open_card(), initialize(open_node(OTHER_CARD, true)) };
	gsgpu_context_handle contexts[2][COUNT(priorities)], context = UNTOUCHED;

	for (int i = 0; i < 2; i++)
		for (size_t j = 0; j < COUNT(priorities); j++)
			CALL(gsgpu_cs_ctx_create2, devices[i], priorities[j], &contexts[i][j]);
	CALL(gsgpu_cs_ctx_create2, NULL, 0, &context);
	CALL(gsgpu_cs_ctx_create2, devices[0], 0, NULL);
	CALL(gsgpu_cs_ctx_create, NULL, &context);
	CALL(gsgpu_cs_ctx_create, devices[0], NULL);
	fail_ioctl(0, 1, ENOMEM);
	CALL(gsgpu_cs_ctx_create, devices[0], &context);
	printf("%s\n", context == UNTOUCHED ? "no context" : "a context");
	CALL(gsgpu_cs_ctx_free, NULL);
	fail_ioctl(0, 1, EACCES);
	for (int i = 0; i < 2; i++)
		for (size_t j = 0; j < COUNT(priorities); j++)
			CALL(gsgpu_cs_ctx_free, contexts[i][j]);
	CALL(gsgpu_device_deinitialize, devices[0]);
	CALL(gsgpu_device_deinitialize, devices[1]);
}

static void query_reset_states(void)
{
	gsgpu_device_handle device = open_card();
	gsgpu_context_handle contexts[] = { create(device), create(device) };
	uint32_t state = UNTOUCHED_WORD, hangs = UNTOUCHED_WORD;

	kernel.reset_status = 0x80000002;
	kernel.hangs = 0x90000003;
	fail_ioctl(0, 1, ENODEV);
	for (int i = 0; i < 2; i++) {
		CALL(gsgpu_cs_query_reset_state, contexts[1], &state, &hangs);
		DUMP(state);
		DUMP(hangs);
	}
	CALL(gsgpu_cs_query_reset_state, NULL, &state, &hangs);
	CALL(gsgpu_cs_ctx_free, contexts[0]);
	CALL(gsgpu_cs_ctx_free, contexts[1]);
}

static void submit_requests(void)
{
	gsgpu_device_handle device = open_card();
	gsgpu_context_handle context = create(device), other = create(device);
	struct gsgpu_bo_alloc_request allocation = { 0x1000, 0, GSGPU_GEM_DOMAIN_GTT, 0 };
	gsgpu_bo_handle buffers[3];
	gsgpu_bo_list_handle lists[2];
	struct gsgpu_cs_ib_info ibs[] = {
		{ UINT64_C(0xfffffff180000004), UINT64_C(0xffff800123456789), 0xc0000003 },
		{ 0, UINT64_C(0x200000), 1 },
		{ 2, UINT64_C(0x201000), 0x3fffffff },
		{ 3, UINT64_C(0x202000), 0 },
		{ 4, UINT64_C(0x203000), 5 },
	};
	struct gsgpu_cs_fence dependencies[] = {
		{ other, 9, 7, 10, UINT64_C(0x8000000100000002) },
		{ context, 0, 0, 1, 3 },
	};

	for (int i = 0; i < 3; i++)
		CALL(gsgpu_bo_alloc, device, &allocation, &buffers[i]);
	for (int i = 0; i < 2; i++)
		CALL(gsgpu_bo_list_create, device, 2, buffers, NULL, &lists[i]);

	struct gsgpu_cs_request full = request_on(6, 5, ibs, 1);
	full.flags = UINT64_MAX;
	full.resources = lists[1];
	full.number_of_dependencies = 2;
	full.dependencies = dependencies;
	full.fence_info = (struct gsgpu_cs_fence_info){ buffers[2], UINT64_C(0x120000005) };
	submit_requests_to(context, &full, 1);
	full.number_of_ibs = 4;
	full.number_of_dependencies = 0;
	full.dependencies = NULL;
	submit_requests_to(other, &full, 1);

	struct gsgpu_cs_request requests[] = {
		request_on(0, 0, ibs, 1), request_on(0, 0, ibs, 0), request_on(0, 1, &ibs[1], 2),
		request_on(0, 0, ibs, 5), request_on(0, 0, ibs, 1),
	};
	submit_requests_to(context, requests, 3);
	submit_requests_to(context, requests, COUNT(requests));
	for (size_t i = 0; i < COUNT(requests); i++)
		requests[i].seq_no = UNTOUCHED_LONG;
	fail_ioctl(1, 1, ENOMEM);
	submit_requests_to(context, requests, 3);

	CALL(gsgpu_cs_submit, context, 0, requests, 0);
	CALL(gsgpu_cs_submit, context, 0, UNTOUCHED, 0);
	CALL(gsgpu_cs_submit, context, 0, NULL, 0);
	CALL(gsgpu_cs_submit, NULL, 0, requests, 1);

	struct gsgpu_cs_fence *many = calloc(MANY, sizeof(*many));
	struct gsgpu_cs_request large = request_on(0, 0, ibs, 1);
	require(many);
	for (int i = 0; i < MANY; i++)
		many[i] = (struct gsgpu_cs_fence){ i % 2 ? other : context, 0, 0, 0, i };
	large.number_of_dependencies = MANY;
	large.dependencies = many;
	submit_requests_to(context, &large, 1);
	free(many);
}

static void submit_to_every_ring(void)
{
	gsgpu_context_handle context = create(open_card());
	struct gsgpu_cs_ib_info buffer = { .size = 1 };
	gsgpu_semaphore_handle semaphore = create_semaphore();

	for (unsigned type = 0; type < GSGPU_HW_IP_NUM; type++)
		for (unsigned ring = 0; ring < RINGS; ring++)
			submit(context, type, ring);
	for (unsigned type = 0; type < GSGPU_HW_IP_NUM; type++)
		for (unsigned ring = 0; ring < RINGS; ring++) {
			signal_on(context, type, ring, semaphore);
			wait_on(context, type, ring, semaphore);
			submit(context, type, ring);
		}
	for (uint32_t count = 0; count < 2; count++) {
		struct gsgpu_cs_request requests[] = {
			request_on(GSGPU_HW_IP_NUM, 0, &buffer, count),
			request_on(0, RINGS, &buffer, count),
		};

		submit_requests_to(context, &requests[0], 1);
		submit_requests_to(context, &requests[1], 1);
	}
	struct gsgpu_cs_request empty = request_on(0, 0, NULL, 0);
	empty.ip_instance = 1;
	submit_requests_to(context, &empty, 1);
	CALL(gsgpu_cs_destroy_semaphore, semaphore);
	CALL(gsgpu_cs_ctx_free, context);
}

static void refuse_semaphores(gsgpu_context_handle context)
{
	gsgpu_semaphore_handle semaphore = create_semaphore();

	wait_on(context, 0, 0, semaphore);
	for (int is_signaled = 0; is_signaled < 2; is_signaled++) {
		if (is_signaled)
			signal_on(context, 0, 0, semaphore);
		else {
			signal_on(NULL, 0, 0, semaphore);
			signal_on(context, GSGPU_HW_IP_NUM, 0, semaphore);
			signal_on(context, 0, RINGS, semaphore);
		}
		wait_on(NULL, 0, 0, semaphore);
		wait_on(context, GSGPU_HW_IP_NUM, 0, semaphore);
		wait_on(context, 0, RINGS, semaphore);
	}
	signal_on(context, 0, 0, semaphore);
	signal_on(context, 0, 0, NULL);
	wait_on(context, 0, 0, NULL);
	CALL(gsgpu_cs_create_semaphore, NULL);
	CALL(gsgpu_cs_destroy_semaphore, NULL);
	CALL(gsgpu_cs_destroy_semaphore, semaphore);
	CALL(gsgpu_cs_destroy_semaphore, semaphore);
}

static void send_semaphores(void)
{
	gsgpu_device_handle device = open_card();
	gsgpu_context_handle first = create(device), second = create(device);
	gsgpu_semaphore_handle semaphores[4];

	for (size_t i = 0; i < COUNT(semaphores); i++)
		semaphores[i] = create_semaphore();
	printf("before any submit\n");
	signal_on(first, 2, 1, semaphores[0]);
	wait_on(second, 0, 3, semaphores[0]);
	submit(second, 0, 3);
	signal_on(first, 2, 1, semaphores[0]);
	wait_on(first, 2, 1, semaphores[0]);
	submit(first, 2, 1);

	printf("the newest first, on their own ring\n");
	submit(first, 2, 0);
	signal_on(first, 2, 1, semaphores[0]);
	signal_on(first, 2, 0, semaphores[1]);
	signal_on(second, 0, 3, semaphores[2]);
	signal_on(second, 0, 3, semaphores[3]);
	wait_on(second, 0, 3, semaphores[0]);
	wait_on(second, 0, 3, semaphores[1]);
	wait_on(second, 0, 3, semaphores[2]);
	wait_on(second, 0, 4, semaphores[3]);
	signal_on(first, 0, 0, semaphores[0]);

	struct gsgpu_cs_ib_info buffer = { .size = 1 };
	struct gsgpu_cs_request request = request_on(0, 3, &buffer, 0);
	submit_requests_to(second, &request, 1);
	struct gsgpu_cs_fence dependency = { first, 2, 0, 1, 7 };
	request.number_of_ibs = 1;
	request.number_of_dependencies = 1;
	request.dependencies = &dependency;
	submit_requests_to(second, &request, 1);
	submit(second, 0, 3);
	submit(second, 0, 4);

	printf("a refused submit\n");
	signal_on(first, 2, 0, semaphores[0]);
	wait_on(second, 0, 3, semaphores[0]);
	fail_ioctl(0, 1, ENOMEM);
	submit(second, 0, 3);
	signal_on(second, 0, 3, semaphores[0]);
	wait_on(second, 0, 3, semaphores[0]);
	submit(second, 0, 3);

	printf("an empty submit\n");
	request.number_of_ibs = 0;
	submit_requests_to(second, &request, 1);
	signal_on(second, 0, 3, semaphores[0]);
	wait_on(second, 0, 3, semaphores[0]);
	submit(second, 0, 3);

	printf("a submit with too many buffers\n");
	signal_on(second, 0, 3, semaphores[0]);
	wait_on(second, 0, 3, semaphores[0]);
	request.number_of_ibs = 5;
	submit_requests_to(second, &request, 1);
	submit(second, 0, 3);

	printf("the same ring of another type and of another context\n");
	signal_on(second, 0, 3, semaphores[0]);
	wait_on(second, 0, 3, semaphores[0]);
	submit(second, 2, 3);
	submit(first, 0, 3);
	signal_on(second, 0, 3, semaphores[1]);
	wait_on(second, 0, 3, semaphores[1]);
	submit(second, 0, 3);

	printf("destroyed before the wait and in the queue\n");
	signal_on(first, 2, 1, semaphores[0]);
	CALL(gsgpu_cs_destroy_semaphore, semaphores[0]);
	wait_on(second, 0, 3, semaphores[0]);
	signal_on(first, 2, 0, semaphores[1]);
	wait_on(second, 0, 3, semaphores[1]);
	CALL(gsgpu_cs_destroy_semaphore, semaphores[1]);
	submit(second, 0, 3);

	refuse_semaphores(first);
	CALL(gsgpu_cs_destroy_semaphore, semaphores[2]);
	CALL(gsgpu_cs_destroy_semaphore, semaphores[3]);
	CALL(gsgpu_cs_ctx_free, first);
	CALL(gsgpu_cs_ctx_free, second);
}

static void free_contexts_with_semaphores(void)
{
	static const size_t counts[] = { 0, 1, 3 };
	gsgpu_device_handle device = open_card();
	gsgpu_context_handle other = create(device);
	gsgpu_semaphore_handle semaphores[3];

	for (size_t i = 0; i < COUNT(semaphores); i++)
		semaphores[i] = create_semaphore();
	for (int is_refused = 0; is_refused < 2; is_refused++)
		for (size_t i = 0; i < COUNT(counts); i++) {
			gsgpu_context_handle context = create(device);

			submit(context, 0, 0);
			for (size_t j = 0; j < counts[i]; j++) {
				bool is_last = j == 2;

				signal_on(context, 0, 0, semaphores[j]);
				wait_on(context, is_last ? GSGPU_HW_IP_NUM - 1 : 0,
					is_last ? RINGS - 1 : 0, semaphores[j]);
			}
			fail_ioctl(0, is_refused, EACCES);
			CALL(gsgpu_cs_ctx_free, context);
			for (size_t j = 0; j < COUNT(semaphores); j++) {
				signal_on(other, 1, 0, semaphores[j]);
				wait_on(other, 1, 0, semaphores[j]);
			}
			submit(other, 1, 0);
		}
	for (size_t i = 0; i < COUNT(semaphores); i++)
		CALL(gsgpu_cs_destroy_semaphore, semaphores[i]);
	CALL(gsgpu_cs_ctx_free, other);
}

static void use_a_second_instance(void)
{
	gsgpu_context_handle context = create(open_card());
	gsgpu_semaphore_handle semaphore = create_semaphore(), signaled = create_semaphore();
	gsgpu_semaphore_handle other = create_semaphore();
	struct gsgpu_cs_ib_info buffer = { .size = 1 };
	struct gsgpu_cs_request request = request_on(1, 3, &buffer, 1);

	request.ip_instance = 1;
	submit(context, 2, 3);
	signal_on(context, 2, 3, signaled);
	wait_on(context, 2, 3, signaled);
	signal_on(context, 2, 3, other);
	printf("instance 1 of type 1\n");
	CALL(gsgpu_cs_signal_semaphore, context, 1, 1, 3, semaphore);
	CALL(gsgpu_cs_wait_semaphore, context, 1, 1, 3, other);
	submit_requests_to(context, &request, 1);
	submit(context, 2, 3);
}

static void wait_on_two_rings(void)
{
	gsgpu_device_handle device = open_card();
	gsgpu_context_handle first = create(device), second = create(device);
	gsgpu_semaphore_handle semaphore = create_semaphore();

	submit(first, 0, 1);
	signal_on(first, 0, 1, semaphore);
	wait_on(first, 0, 2, semaphore);
	wait_on(second, 2, 3, semaphore);
	submit(second, 2, 3);
	submit(second, 2, 3);
	signal_on(second, 2, 3, semaphore);
}

static void query_fence(struct gsgpu_cs_fence *fence, uint64_t timeout, uint64_t flags)
{
	uint32_t expired = UNTOUCHED_WORD;

	CALL(gsgpu_cs_query_fence_status, fence, timeout, flags, &expired);
	printf("expired %#x\n", expired);
}

static void check_fences(void)
{
	static const uint64_t states[] = { 0, 1, UINT64_C(1) << 32 };
	static const uint64_t flags[] = { 0, 1, 2, UINT64_MAX, UINT64_C(1) << 32 };
	gsgpu_device_handle device = open_card();
	gsgpu_context_handle contexts[] = { create(device), create(device) };
	struct gsgpu_cs_fence fence = { contexts[1], 2, 7, 5, UINT64_C(0x8000000100000002) };

	for (size_t i = 0; i < COUNT(states); i++) {
		kernel.fence_status = states[i];
		query_fence(&fence, 5, 0);
	}
	kernel.fence_status = 0;
	for (size_t i = 0; i < COUNT(flags); i++) {
		query_fence(&fence, 5, flags[i]);
		query_fence(&fence, GSGPU_TIMEOUT_INFINITE, flags[i]);
		query_fence(&fence, GSGPU_TIMEOUT_INFINITE - 1, flags[i]);
	}
	fail_ioctl(0, 1, ENODEV);
	query_fence(&fence, 5, 0);
	kernel.is_clock_failing = true;
	query_fence(&fence, 5, 0);
	query_fence(&fence, 5, 1);
	kernel.is_clock_failing = false;

	for (uint64_t sequence = 0; sequence < 2; sequence++) {
		struct gsgpu_cs_fence refused[] = {
			{ NULL, 0, 0, 0, sequence },
			{ contexts[0], GSGPU_HW_IP_NUM, 0, 0, sequence },
			{ contexts[0], 0, 0, RINGS, sequence },
		};
		struct gsgpu_cs_fence last = { contexts[0], GSGPU_HW_IP_NUM - 1, 1, RINGS - 1,
					       sequence };

		for (size_t i = 0; i < COUNT(refused); i++)
			query_fence(&refused[i], 5, 0);
		query_fence(&last, 5, 0);
	}
	query_fence(NULL, 5, 0);
	CALL(gsgpu_cs_query_fence_status, &fence, 5, 0, NULL);
	CALL(gsgpu_cs_ctx_free, contexts[0]);
	CALL(gsgpu_cs_ctx_free, contexts[1]);
}

static void wait_for_fences_with(struct gsgpu_cs_fence *fences, uint32_t count, bool wait_all,
				 uint64_t timeout)
{
	uint32_t status = UNTOUCHED_WORD, first = UNTOUCHED_WORD;

	CALL(gsgpu_cs_wait_fences, fences, count, wait_all, timeout, &status, &first);
	printf("status %#x, first %#x\n", status, first);
}

static void wait_for_fences(void)
{
	gsgpu_device_handle device = open_card();
	gsgpu_device_handle other = initialize(open_node(OTHER_CARD, true));
	gsgpu_context_handle contexts[] = { create(device), create(device), create(other) };
	struct gsgpu_cs_fence fences[] = {
		{ contexts[1], 2, 7, 5, UINT64_C(0x8000000100000002) },
		{ contexts[0], 0, 0, 0, 0 },
		{ contexts[2], GSGPU_HW_IP_NUM - 1, 1, RINGS - 1, 3 },
	};
	uint32_t status = UNTOUCHED_WORD, first = UNTOUCHED_WORD;

	kernel.fence_status = 0x80000001;
	kernel.first_fence = 0x90000002;
	wait_for_fences_with(fences, 3, false, 5);
	wait_for_fences_with(fences, 1, true, GSGPU_TIMEOUT_INFINITE);
	wait_for_fences_with(&fences[2], 1, true, 5);
	CALL(gsgpu_cs_wait_fences, fences, 2, true, 5, &status, NULL);
	printf("status %#x\n", status);
	fail_ioctl(0, 1, ENODEV);
	wait_for_fences_with(fences, 2, true, 5);

	struct gsgpu_cs_fence refused[] = { { NULL, 0, 0, 0, 1 },
					    { contexts[0], GSGPU_HW_IP_NUM, 0, 0, 1 },
					    { contexts[0], 0, 0, RINGS, 1 } };
	for (size_t i = 0; i < COUNT(refused); i++) {
		struct gsgpu_cs_fence pair[] = { fences[0], refused[i] };

		wait_for_fences_with(&refused[i], 1, true, 5);
		wait_for_fences_with(pair, 2, true, 5);
	}
	wait_for_fences_with(NULL, 1, true, 5);
	wait_for_fences_with(fences, 0, true, 5);
	CALL(gsgpu_cs_wait_fences, fences, 1, true, 5, NULL, &first);
	printf("first %#x\n", first);

	struct gsgpu_cs_fence *many = calloc(MANY, sizeof(*many));
	require(many);
	for (int i = 0; i < MANY; i++)
		many[i] = (struct gsgpu_cs_fence){ contexts[i % 2], 0, 0, 0, i };
	wait_for_fences_with(many, MANY, false, 5);
	free(many);
}

static void use_every_submission(gsgpu_device_handle device)
{
	gsgpu_context_handle context = create(device);
	uint32_t state, hangs;

	CALL(gsgpu_cs_query_reset_state, context, &state, &hangs);
	struct gsgpu_cs_fence fence = { context, 0, 0, 0, submit(context, 0, 0) };
	query_fence(&fence, 5, 0);
	wait_for_fences_with(&fence, 1, true, 5);
	CALL(gsgpu_cs_ctx_free, context);
}

static void interrupt_submissions(void)
{
	gsgpu_device_handle device = open_card();

	interrupt_each_ioctl(use_every_submission, device);
	CALL(gsgpu_device_deinitialize, device);
}

static void submit_and_free(void *argument)
{
	gsgpu_device_handle device = argument;
	gsgpu_context_handle context = create(device), other = create(device);
	gsgpu_semaphore_handle sent = create_semaphore(), queued = create_semaphore();
	gsgpu_semaphore_handle signaled = create_semaphore();
	struct gsgpu_cs_ib_info buffer = { .size = 1 };
	struct gsgpu_cs_fence dependency = { other, 0, 0, 0, submit(other, 0, 0) };
	struct gsgpu_cs_request request = request_on(0, 0, &buffer, 1);

	request.number_of_dependencies = 1;
	request.dependencies = &dependency;
	for (int is_refused = 0; is_refused < 2; is_refused++) {
		signal_on(other, 0, 0, sent);
		wait_on(context, 0, 0, sent);
		fail_ioctl(0, is_refused, ENOMEM);
		submit_requests_to(context, &request, 1);
	}
	fail_ioctl(0, 1, ENOMEM);
	CALL(gsgpu_cs_ctx_create, device, &(gsgpu_context_handle){ NULL });
	wait_for_fences_with(&dependency, 1, true, 5);
	signal_on(other, 0, 0, queued);
	wait_on(context, 0, 0, queued);
	signal_on(other, 0, 0, signaled);
	CALL(gsgpu_cs_ctx_free, context);
	CALL(gsgpu_cs_ctx_free, other);
	CALL(gsgpu_cs_destroy_semaphore, sent);
	CALL(gsgpu_cs_destroy_semaphore, queued);
	CALL(gsgpu_cs_destroy_semaphore, signaled);
	CALL(gsgpu_cs_destroy_semaphore, signaled);
}

static void free_submission_memory(void)
{
	gsgpu_device_handle device = open_card();

	report_leftover_memory(submit_and_free, device);
	CALL(gsgpu_device_deinitialize, device);
}

struct shared_context {
	gsgpu_context_handle context;
	int result;
};

static void *submit_once(void *argument)
{
	struct shared_context *shared = argument;
	struct gsgpu_cs_ib_info buffer = { .size = 1 };
	struct gsgpu_cs_request request = request_on(0, 0, &buffer, 1);

	shared->result = gsgpu_cs_submit(shared->context, 0, &request, 1);
	return NULL;
}

static void *free_once(void *argument)
{
	struct shared_context *shared = argument;

	shared->result = gsgpu_cs_ctx_free(shared->context);
	return NULL;
}

static void use_a_context_during_a_submit(void)
{
	gsgpu_device_handle device = open_card();
	struct shared_context shared = { .context = create(device) };
	gsgpu_context_handle other = create(device);
	gsgpu_semaphore_handle sent = create_semaphore(), idle = create_semaphore();

	signal_on(other, 2, 0, sent);
	wait_on(shared.context, 0, 0, sent);
	pthread_t thread = start_paused_call(DRM_IOCTL_GSGPU_CS, submit_once, &shared);
	int signaled = gsgpu_cs_signal_semaphore(other, 0, 0, 0, sent);
	int refused_signal = gsgpu_cs_signal_semaphore(shared.context, 0, 0, 0, sent);
	int refused_wait = gsgpu_cs_wait_semaphore(shared.context, 0, 0, 0, idle);
	bool is_paused = finish_paused_call(thread);
	printf("the submit gives %d %s the signals %d and %d and the wait %d\n", shared.result,
	       is_paused ? "after" : "before", signaled, refused_signal, refused_wait);

	thread = start_paused_call(DRM_IOCTL_GSGPU_CS, submit_once, &shared);
	start_resumption_limit();
	signaled = gsgpu_cs_signal_semaphore(shared.context, 0, 0, 0, idle);
	is_paused = finish_paused_call(thread);
	printf("the submit gives %d %s the signal %d\n", shared.result,
	       is_paused ? "after" : "before", signaled);
	kernel.is_quiet = false;
	wait_on(other, 0, 0, idle);
	submit(other, 0, 0);
}

static void signal_during_a_free(void)
{
	gsgpu_device_handle device = open_card();
	struct shared_context shared = { .context = create(device) };
	gsgpu_context_handle other = create(device);
	gsgpu_semaphore_handle semaphore = create_semaphore();

	signal_on(shared.context, 0, 0, semaphore);
	wait_on(shared.context, 0, 0, semaphore);
	pthread_t thread = start_paused_call(DRM_IOCTL_GSGPU_CTX, free_once, &shared);
	int early = gsgpu_cs_signal_semaphore(other, 0, 0, 0, semaphore);
	bool is_paused = finish_paused_call(thread);
	int late = gsgpu_cs_signal_semaphore(other, 0, 0, 0, semaphore);
	printf("the free gives %d %s the first signal %d, the second gives %d\n", shared.result,
	       is_paused ? "after" : "before", early, late);
}

const struct scenario cs_scenarios[] = {
	SCENARIO(create_contexts),
	SCENARIO(query_reset_states),
	SCENARIO(submit_requests),
	SCENARIO(submit_to_every_ring),
	SCENARIO(send_semaphores),
	SCENARIO(free_contexts_with_semaphores),
	SCENARIO(use_a_second_instance),
	SCENARIO(wait_on_two_rings),
	SCENARIO(check_fences),
	SCENARIO(wait_for_fences),
	SCENARIO(interrupt_submissions),
	SCENARIO(free_submission_memory),
	SCENARIO(use_a_context_during_a_submit),
	SCENARIO(signal_during_a_free),
};
const size_t cs_scenario_count = COUNT(cs_scenarios);
