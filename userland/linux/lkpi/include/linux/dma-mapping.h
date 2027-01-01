/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_DMA_MAPPING_H
#define HXLKPI_DMA_MAPPING_H

#include <linux/device.h>
#include <linux/types.h>

#define DMA_BIT_MASK(n) ((n) == 64 ? ~0ull : (1ull << (n)) - 1)

void *dma_alloc_coherent(struct device *dev, size_t size, dma_addr_t *bus, gfp_t flags);
void dma_free_coherent(struct device *dev, size_t size, void *memory, dma_addr_t bus);

#endif
