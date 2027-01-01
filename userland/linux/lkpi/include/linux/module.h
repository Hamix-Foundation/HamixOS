/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_MODULE_H
#define HXLKPI_MODULE_H

#include <linux/compiler.h>
#include <linux/kernel.h>

#define THIS_MODULE ((void *)0)
#define KBUILD_MODNAME "hxlinux"

#define MODULE_LICENSE(x)
#define MODULE_AUTHOR(x)
#define MODULE_DESCRIPTION(x)
#define MODULE_VERSION(x)
#define MODULE_FIRMWARE(x)
#define MODULE_ALIAS(x)
#define MODULE_DEVICE_TABLE(type, name)
#define MODULE_PARM_DESC(name, text)
#define EXPORT_SYMBOL(symbol)
#define EXPORT_SYMBOL_GPL(symbol)

#define module_init(function) int lkpi_module_init(void) { return function(); }
#define module_exit(function) void lkpi_module_exit(void) { function(); }

#endif
