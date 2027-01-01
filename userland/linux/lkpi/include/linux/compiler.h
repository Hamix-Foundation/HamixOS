/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_COMPILER_H
#define HXLKPI_COMPILER_H

#define __iomem
#define __user
#define __force
#define __init
#define __exit
#define __must_check __attribute__((warn_unused_result))
#define __always_inline inline __attribute__((always_inline))
#define __maybe_unused __attribute__((unused))
#define __packed __attribute__((packed))
#define __aligned(x) __attribute__((aligned(x)))
#define __printf(text, first) __attribute__((__format__(__printf__, text, first)))
#define __attribute_const__ __attribute__((const))
#define __pure __attribute__((pure))
#define noinline __attribute__((noinline))
#define fallthrough __attribute__((fallthrough))
#define likely(x) __builtin_expect(!!(x), 1)
#define unlikely(x) __builtin_expect(!!(x), 0)
#define barrier() __asm__ __volatile__("" : : : "memory")

#define READ_ONCE(x) (*(const volatile __typeof__(x) *)&(x))
#define WRITE_ONCE(x, value) (*(volatile __typeof__(x) *)&(x) = (value))

#endif
