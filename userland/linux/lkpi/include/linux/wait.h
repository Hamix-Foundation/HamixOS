/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_WAIT_H
#define HXLKPI_WAIT_H

#include <linux/jiffies.h>
#include <linux/types.h>

typedef struct wait_queue_head {
	u32 turn;
} wait_queue_head_t;

#define DECLARE_WAIT_QUEUE_HEAD(name) wait_queue_head_t name = { 0 }

u32 lkpi_wait_begin(u32 *turn);
void lkpi_wait_until(u32 *turn, u32 seen, u64 deadline);
void lkpi_wake(u32 *turn);

static inline void init_waitqueue_head(wait_queue_head_t *queue)
{
	queue->turn = 0;
}

#define wake_up(queue) lkpi_wake(&(queue)->turn)
#define wake_up_all(queue) wake_up(queue)
#define wake_up_interruptible(queue) wake_up(queue)

#define wait_event(queue, condition) do { \
	for (;;) { \
		u32 _seen = lkpi_wait_begin(&(queue).turn); \
		if (condition) \
			break; \
		lkpi_wait_until(&(queue).turn, _seen, ~0ull); \
	} \
} while (0)

#define wait_event_timeout(queue, condition, timeout) ({ \
	u64 _end = lkpi_now() + (u64)(timeout) * NSEC_PER_MSEC; \
	long _left; \
	for (;;) { \
		u32 _seen = lkpi_wait_begin(&(queue).turn); \
		u64 _now = lkpi_now(); \
		_left = _now < _end ? (long)((_end - _now) / NSEC_PER_MSEC) : 0; \
		if (condition) { \
			_left = _left ? _left : 1; \
			break; \
		} \
		if (_now >= _end) \
			break; \
		lkpi_wait_until(&(queue).turn, _seen, _end); \
	} \
	_left; \
})

#define wait_event_interruptible(queue, condition) ({ wait_event(queue, condition); 0; })

#endif
