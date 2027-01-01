/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_LOG2_H
#define HXLKPI_LOG2_H

#include <linux/bitops.h>

static inline bool is_power_of_2(unsigned long value)
{
	return value != 0 && (value & (value - 1)) == 0;
}

#define ilog2(value) (fls64(value) - 1)

static inline unsigned long roundup_pow_of_two(unsigned long value)
{
	return value > 1 ? 1UL << fls64(value - 1) : 1;
}

#endif
