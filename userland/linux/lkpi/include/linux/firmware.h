/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_FIRMWARE_H
#define HXLKPI_FIRMWARE_H

#include <linux/types.h>

struct device;

struct firmware {
	size_t size;
	const u8 *data;
	size_t capacity;
};

int request_firmware(const struct firmware **out, const char *name, struct device *dev);
void release_firmware(const struct firmware *firmware);

#endif
