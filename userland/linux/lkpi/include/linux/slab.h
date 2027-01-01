/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_SLAB_H
#define HXLKPI_SLAB_H

#include <linux/compiler.h>
#include <linux/types.h>

#define __GFP_ZERO 0x100u
#define GFP_KERNEL 0xcc0u
#define GFP_ATOMIC 0x820u
#define GFP_NOWAIT 0x800u

void *kmalloc(size_t size, gfp_t flags);
void *krealloc(const void *memory, size_t size, gfp_t flags);
size_t ksize(const void *memory);
void kfree(const void *memory);

static inline void *kzalloc(size_t size, gfp_t flags)
{
	return kmalloc(size, flags | __GFP_ZERO);
}

static inline void *kmalloc_array(size_t count, size_t size, gfp_t flags)
{
	size_t bytes;

	if (__builtin_mul_overflow(count, size, &bytes))
		return NULL;
	return kmalloc(bytes, flags);
}

static inline void *kcalloc(size_t count, size_t size, gfp_t flags)
{
	return kmalloc_array(count, size, flags | __GFP_ZERO);
}

#define kvmalloc kmalloc
#define kvzalloc kzalloc
#define kvcalloc kcalloc
#define kvfree kfree

#endif
