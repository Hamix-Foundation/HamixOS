/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_BUG_H
#define HXLKPI_BUG_H

#include <linux/compiler.h>
#include <linux/printk.h>

#define BUG() do { printk(KERN_ERR "bug at %s:%d\n", __FILE__, __LINE__); __builtin_trap(); } while (0)
#define BUG_ON(condition) do { if (unlikely(condition)) BUG(); } while (0)
#define WARN(condition, fmt, ...) ({ \
	bool _warned = !!(condition); \
	if (unlikely(_warned)) \
		printk(KERN_WARNING "warning at %s:%d: " fmt, __FILE__, __LINE__, ##__VA_ARGS__); \
	unlikely(_warned); \
})
#define WARN_ON(condition) WARN(condition, "%s\n", #condition)
#define WARN_ON_ONCE(condition) ({ \
	static bool _seen; \
	bool _now = !!(condition); \
	if (_now && !_seen) { \
		_seen = true; \
		WARN(1, "%s\n", #condition); \
	} \
	unlikely(_now); \
})
#define BUILD_BUG_ON_INVALID(expression) ((void)(sizeof((long)(expression))))
#define BUILD_BUG_ON(condition) _Static_assert(!(condition), #condition)

#endif
