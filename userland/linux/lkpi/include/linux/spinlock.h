/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_SPINLOCK_H
#define HXLKPI_SPINLOCK_H

#include <linux/types.h>

typedef struct spinlock {
	u32 word;
} spinlock_t;

void lkpi_lock(u32 *word);
int lkpi_trylock(u32 *word);
void lkpi_unlock(u32 *word);

#define __SPIN_LOCK_UNLOCKED(name) { 0 }
#define DEFINE_SPINLOCK(name) spinlock_t name = __SPIN_LOCK_UNLOCKED(name)

static inline void spin_lock_init(spinlock_t *lock)
{
	lock->word = 0;
}

static inline void spin_lock(spinlock_t *lock)
{
	lkpi_lock(&lock->word);
}

static inline void spin_unlock(spinlock_t *lock)
{
	lkpi_unlock(&lock->word);
}

static inline int spin_trylock(spinlock_t *lock)
{
	return lkpi_trylock(&lock->word);
}

#define spin_lock_irq(lock) spin_lock(lock)
#define spin_unlock_irq(lock) spin_unlock(lock)
#define spin_lock_bh(lock) spin_lock(lock)
#define spin_unlock_bh(lock) spin_unlock(lock)
#define spin_lock_irqsave(lock, flags) do { (flags) = 0; spin_lock(lock); } while (0)
#define spin_unlock_irqrestore(lock, flags) do { (void)(flags); spin_unlock(lock); } while (0)

#endif
