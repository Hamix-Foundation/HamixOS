#ifndef _ALLOCA_H_
#define _ALLOCA_H_

#include <sys/cdefs.h>
#include <stddef.h>

__BEGIN_DECLS

#define alloca(size) __builtin_alloca(size)

__END_DECLS

#endif
