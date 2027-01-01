/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_CONTAINER_OF_H
#define HXLKPI_CONTAINER_OF_H

#include <linux/stddef.h>

#define container_of(ptr, type, member) \
	((type *)((char *)(ptr) - offsetof(type, member)))

#endif
