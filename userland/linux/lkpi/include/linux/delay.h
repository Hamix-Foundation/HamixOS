/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_DELAY_H
#define HXLKPI_DELAY_H

#include <linux/types.h>

void msleep(unsigned int ms);
void lkpi_delay(u64 us);

#define udelay(us) lkpi_delay(us)
#define mdelay(ms) lkpi_delay((u64)(ms) * 1000)
#define usleep_range(least, most) lkpi_delay(least)

#endif
