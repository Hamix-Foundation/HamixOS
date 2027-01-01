/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_WORKQUEUE_H
#define HXLKPI_WORKQUEUE_H

#include <linux/kernel.h>
#include <linux/timer.h>
#include <linux/types.h>

struct workqueue_struct;
struct work_struct;
typedef void (*work_func_t)(struct work_struct *work);

struct work_struct {
	work_func_t func;
	struct workqueue_struct *queue;
};

struct delayed_work {
	struct work_struct work;
	struct timer_list timer;
	struct workqueue_struct *queue;
};

struct workqueue_struct *lkpi_system_queue(void);
struct workqueue_struct *alloc_workqueue(const char *name, unsigned int flags, int most, ...);
void destroy_workqueue(struct workqueue_struct *queue);
void flush_workqueue(struct workqueue_struct *queue);
bool queue_work(struct workqueue_struct *queue, struct work_struct *work);
bool flush_work(struct work_struct *work);
bool cancel_work_sync(struct work_struct *work);

#define system_wq lkpi_system_queue()
#define schedule_work(work) queue_work(system_wq, work)
#define alloc_ordered_workqueue(name, flags) alloc_workqueue(name, flags, 1)
#define INIT_WORK(work, callback) do { \
	*(work) = (struct work_struct){ .func = (callback) }; \
} while (0)

static inline void lkpi_delayed_work_due(struct timer_list *timer)
{
	struct delayed_work *delayed = container_of(timer, struct delayed_work, timer);

	queue_work(delayed->queue, &delayed->work);
}

#define INIT_DELAYED_WORK(delayed, callback) do { \
	INIT_WORK(&(delayed)->work, callback); \
	timer_setup(&(delayed)->timer, lkpi_delayed_work_due, 0); \
} while (0)

static inline bool queue_delayed_work(struct workqueue_struct *queue, struct delayed_work *delayed,
				      unsigned long delay)
{
	if (timer_pending(&delayed->timer))
		return false;
	delayed->queue = queue;
	if (!delay)
		return queue_work(queue, &delayed->work);
	mod_timer(&delayed->timer, jiffies + delay);
	return true;
}

#define schedule_delayed_work(delayed, delay) queue_delayed_work(system_wq, delayed, delay)

static inline struct delayed_work *to_delayed_work(struct work_struct *work)
{
	return container_of(work, struct delayed_work, work);
}

static inline bool cancel_delayed_work_sync(struct delayed_work *delayed)
{
	bool was_pending = timer_delete_sync(&delayed->timer) != 0;

	return cancel_work_sync(&delayed->work) || was_pending;
}

#endif
