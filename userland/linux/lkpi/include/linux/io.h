/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_IO_H
#define HXLKPI_IO_H

#include <linux/compiler.h>
#include <linux/types.h>

void lkpi_dma_barrier(void);

#define mb() lkpi_dma_barrier()
#define rmb() lkpi_dma_barrier()
#define wmb() lkpi_dma_barrier()
#define dma_rmb() lkpi_dma_barrier()
#define dma_wmb() lkpi_dma_barrier()

#define LKPI_ACCESSORS(suffix, type) \
static inline type read##suffix(const volatile void __iomem *address) \
{ \
	type value = *(const volatile type *)address; \
	rmb(); \
	return value; \
} \
static inline type read##suffix##_relaxed(const volatile void __iomem *address) \
{ \
	return *(const volatile type *)address; \
} \
static inline void write##suffix(type value, volatile void __iomem *address) \
{ \
	wmb(); \
	*(volatile type *)address = value; \
} \
static inline void write##suffix##_relaxed(type value, volatile void __iomem *address) \
{ \
	*(volatile type *)address = value; \
}

LKPI_ACCESSORS(b, u8)
LKPI_ACCESSORS(w, u16)
LKPI_ACCESSORS(l, u32)
LKPI_ACCESSORS(q, u64)

#define ioread8 readb
#define ioread16 readw
#define ioread32 readl
#define iowrite8 writeb
#define iowrite16 writew
#define iowrite32 writel

void iounmap(volatile void __iomem *memory);

#endif
