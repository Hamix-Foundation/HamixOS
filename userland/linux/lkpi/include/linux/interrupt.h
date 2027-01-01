/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_INTERRUPT_H
#define HXLKPI_INTERRUPT_H

#include <linux/types.h>

typedef enum irqreturn {
	IRQ_NONE,
	IRQ_HANDLED,
	IRQ_WAKE_THREAD,
} irqreturn_t;

typedef irqreturn_t (*irq_handler_t)(int irq, void *context);

#define IRQF_SHARED 0x80

int request_irq(unsigned int irq, irq_handler_t handler, unsigned long flags, const char *name, void *context);
const void *free_irq(unsigned int irq, void *context);

#endif
