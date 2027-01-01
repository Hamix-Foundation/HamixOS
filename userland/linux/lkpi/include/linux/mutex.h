/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_MUTEX_H
#define HXLKPI_MUTEX_H

#include <linux/spinlock.h>

struct mutex {
	u32 word;
};

#define DEFINE_MUTEX(name) struct mutex name = { 0 }

static inline void mutex_init(struct mutex *lock)
{
	lock->word = 0;
}

static inline void mutex_lock(struct mutex *lock)
{
	lkpi_lock(&lock->word);
}

static inline int mutex_lock_interruptible(struct mutex *lock)
{
	lkpi_lock(&lock->word);
	return 0;
}

static inline int mutex_trylock(struct mutex *lock)
{
	return lkpi_trylock(&lock->word);
}

static inline void mutex_unlock(struct mutex *lock)
{
	lkpi_unlock(&lock->word);
}

static inline void mutex_destroy(struct mutex *lock)
{
	(void)lock;
}

#endif
