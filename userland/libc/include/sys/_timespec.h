#ifndef _SYS__TIMESPEC_H_
#define _SYS__TIMESPEC_H_

#include <sys/cdefs.h>
#include <stdint.h>

__BEGIN_DECLS

typedef int64_t time_t;

struct timespec {
	time_t tv_sec;
	long tv_nsec;
};

__END_DECLS

#endif
