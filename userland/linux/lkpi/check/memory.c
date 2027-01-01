// SPDX-License-Identifier: GPL-2.0-or-later
#include <linux/kernel.h>
#include <linux/slab.h>

#include <drm/drm_mm.h>

#define HOLE_START 4096
#define HOLE_SIZE (1u << 20)
#define BLOCKS 256
#define BLOCK_SIZE 4096
#define LARGE_SIZE 65536

int lkpi_check_sources(void)
{
	struct drm_mm *space = kzalloc(sizeof(*space), GFP_KERNEL);
	struct drm_mm_node *nodes = kcalloc(BLOCKS + 1, sizeof(*nodes), GFP_KERNEL);
	struct drm_mm_node *large = &nodes[BLOCKS], *node;
	u64 last = 0;
	int i, count = 0;

	if (!space || !nodes)
		return __LINE__;
	drm_mm_init(space, HOLE_START, HOLE_SIZE);
	for (i = 0; i < BLOCKS - 1; i++)
		if (drm_mm_insert_node(space, &nodes[i], BLOCK_SIZE))
			return __LINE__;
	if (drm_mm_insert_node(space, large, LARGE_SIZE) != -ENOSPC)
		return __LINE__;
	for (i = 0; i < BLOCKS - 1; i++)
		if (nodes[i].start >= HOLE_START + HOLE_SIZE / 2)
			drm_mm_remove_node(&nodes[i]);
	if (drm_mm_insert_node_generic(space, large, LARGE_SIZE, LARGE_SIZE, 0, DRM_MM_INSERT_BEST))
		return __LINE__;
	if (large->start % LARGE_SIZE || large->start < HOLE_START + HOLE_SIZE / 2)
		return __LINE__;
	drm_mm_for_each_node(node, space) {
		if (node->start < last)
			return __LINE__;
		last = node->start + node->size;
		count++;
	}
	if (count != BLOCKS / 2 + 1)
		return __LINE__;
	for (i = 0; i <= BLOCKS; i++)
		if (drm_mm_node_allocated(&nodes[i]))
			drm_mm_remove_node(&nodes[i]);
	if (!drm_mm_clean(space))
		return __LINE__;
	drm_mm_takedown(space);
	kfree(nodes);
	kfree(space);
	return 0;
}
