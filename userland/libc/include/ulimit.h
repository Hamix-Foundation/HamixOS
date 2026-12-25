#ifndef _ULIMIT_H_
#define _ULIMIT_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

#define UL_GETFSIZE 1
#define UL_SETFSIZE 2

long ulimit(int command, ...);

__END_DECLS

#endif
