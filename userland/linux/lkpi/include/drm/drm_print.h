/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_DRM_DRM_PRINT_H
#define HXLKPI_DRM_DRM_PRINT_H

#include <linux/bug.h>
#include <linux/printk.h>

struct drm_printer {
	const char *prefix;
};

#define drm_printf(printer, fmt, ...) printk("%s" fmt, (printer)->prefix, ##__VA_ARGS__)
#define DRM_ERROR(fmt, ...) pr_err(fmt, ##__VA_ARGS__)
#define DRM_DEBUG_KMS(fmt, ...) pr_debug(fmt, ##__VA_ARGS__)

#endif
