/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_JIFFIES_H
#define HXLKPI_JIFFIES_H

#include <linux/types.h>

#define HZ 1000
#define NSEC_PER_MSEC 1000000ull
#define MAX_JIFFY_OFFSET (~0ul >> 1)

u64 lkpi_now(void);

#define jiffies ((unsigned long)(lkpi_now() / NSEC_PER_MSEC))
#define time_after(a, b) ((long)((b) - (a)) < 0)
#define time_before(a, b) time_after(b, a)
#define time_after_eq(a, b) ((long)((a) - (b)) >= 0)

static inline unsigned long msecs_to_jiffies(unsigned int ms)
{
	return ms;
}

static inline unsigned int jiffies_to_msecs(unsigned long count)
{
	return (unsigned int)count;
}

#endif
