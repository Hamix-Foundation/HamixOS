/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_COMPLETION_H
#define HXLKPI_COMPLETION_H

#include <linux/spinlock.h>
#include <linux/wait.h>

struct completion {
	spinlock_t lock;
	unsigned int done;
	wait_queue_head_t wait;
};

static inline void init_completion(struct completion *x)
{
	spin_lock_init(&x->lock);
	x->done = 0;
	init_waitqueue_head(&x->wait);
}

static inline void reinit_completion(struct completion *x)
{
	spin_lock(&x->lock);
	x->done = 0;
	spin_unlock(&x->lock);
}

static inline void complete(struct completion *x)
{
	spin_lock(&x->lock);
	if (x->done != ~0u)
		x->done++;
	wake_up(&x->wait);
	spin_unlock(&x->lock);
}

static inline void complete_all(struct completion *x)
{
	spin_lock(&x->lock);
	x->done = ~0u;
	wake_up(&x->wait);
	spin_unlock(&x->lock);
}

static inline bool try_wait_for_completion(struct completion *x)
{
	bool is_done;

	spin_lock(&x->lock);
	is_done = x->done != 0;
	if (is_done && x->done != ~0u)
		x->done--;
	spin_unlock(&x->lock);
	return is_done;
}

static inline void wait_for_completion(struct completion *x)
{
	wait_event(x->wait, try_wait_for_completion(x));
}

static inline unsigned long wait_for_completion_timeout(struct completion *x, unsigned long timeout)
{
	return wait_event_timeout(x->wait, try_wait_for_completion(x), timeout);
}

#endif
