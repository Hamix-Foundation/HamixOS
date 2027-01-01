/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_DEVICE_H
#define HXLKPI_DEVICE_H

#include <linux/compiler.h>
#include <linux/err.h>
#include <linux/printk.h>
#include <linux/slab.h>
#include <linux/types.h>

struct device {
	char name[32];
	void *driver_data;
	void *platform_data;
};

void lkpi_device_print(const char *name, const char *fmt, ...) __printf(2, 3);

static inline const char *dev_name(const struct device *dev)
{
	return dev->name;
}

static inline void *dev_get_drvdata(const struct device *dev)
{
	return dev->driver_data;
}

static inline void dev_set_drvdata(struct device *dev, void *data)
{
	dev->driver_data = data;
}

#define dev_err(dev, fmt, ...) lkpi_device_print(dev_name(dev), fmt, ##__VA_ARGS__)
#define dev_warn(dev, fmt, ...) lkpi_device_print(dev_name(dev), fmt, ##__VA_ARGS__)
#define dev_info(dev, fmt, ...) lkpi_device_print(dev_name(dev), fmt, ##__VA_ARGS__)
#define dev_dbg(dev, fmt, ...) do { if (0) lkpi_device_print(dev_name(dev), fmt, ##__VA_ARGS__); } while (0)

#endif
