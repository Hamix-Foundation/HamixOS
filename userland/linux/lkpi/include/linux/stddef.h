/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_STDDEF_H
#define HXLKPI_STDDEF_H

#include <linux/types.h>

#define sizeof_field(type, member) sizeof(((type *)0)->member)
#define offsetofend(type, member) (offsetof(type, member) + sizeof_field(type, member))

#endif
