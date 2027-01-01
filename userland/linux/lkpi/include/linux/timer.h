/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_TIMER_H
#define HXLKPI_TIMER_H

#include <linux/jiffies.h>
#include <linux/types.h>

struct timer_list {
	unsigned long expires;
	void (*function)(struct timer_list *timer);
	u64 due;
	u32 is_pending;
};

int mod_timer(struct timer_list *timer, unsigned long expires);
int timer_delete(struct timer_list *timer);
int timer_delete_sync(struct timer_list *timer);

#define timer_setup(timer, callback, flags) do { \
	*(timer) = (struct timer_list){ .function = (callback) }; \
} while (0)
#define timer_container_of(var, callback_timer, timer_fieldname) \
	container_of(callback_timer, __typeof__(*var), timer_fieldname)
#define from_timer timer_container_of
#define del_timer timer_delete
#define del_timer_sync timer_delete_sync

static inline void add_timer(struct timer_list *timer)
{
	mod_timer(timer, timer->expires);
}

static inline int timer_pending(const struct timer_list *timer)
{
	return __atomic_load_n(&timer->is_pending, __ATOMIC_RELAXED) != 0;
}

#endif
