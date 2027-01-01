/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_STRING_H
#define HXLKPI_STRING_H

#include <linux/types.h>

void *memcpy(void *to, const void *from, size_t size);
void *memmove(void *to, const void *from, size_t size);
void *memset(void *memory, int byte, size_t size);
int memcmp(const void *a, const void *b, size_t size);

#endif
