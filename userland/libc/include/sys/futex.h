#ifndef _SYS_FUTEX_H_
#define _SYS_FUTEX_H_

#include <sys/cdefs.h>
#include <stdint.h>
#include <time.h>

__BEGIN_DECLS

int hx_futex_wait(const uint32_t *address, uint32_t expected, const struct timespec *timeout);
int hx_futex_wake(const uint32_t *address, int count);

__END_DECLS

#endif
