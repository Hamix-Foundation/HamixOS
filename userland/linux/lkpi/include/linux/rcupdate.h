/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_RCUPDATE_H
#define HXLKPI_RCUPDATE_H

#include <linux/compiler.h>

#define __rcu
#define rcu_assign_pointer(p, value) __atomic_store_n(&(p), value, __ATOMIC_RELEASE)
#define rcu_dereference_raw(p) __atomic_load_n(&(p), __ATOMIC_ACQUIRE)

#endif
