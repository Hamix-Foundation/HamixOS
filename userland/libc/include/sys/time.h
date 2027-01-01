#ifndef _SYS_TIME_H_
#define _SYS_TIME_H_

#include <sys/cdefs.h>
#include <sys/_timespec.h>

__BEGIN_DECLS

typedef long suseconds_t;

struct timeval {
	time_t tv_sec;
	suseconds_t tv_usec;
};

struct timezone {
	int tz_minuteswest;
	int tz_dsttime;
};

#define ITIMER_REAL 0
#define ITIMER_VIRTUAL 1
#define ITIMER_PROF 2

struct itimerval {
	struct timeval it_interval;
	struct timeval it_value;
};

int setitimer(int which, const struct itimerval *__restrict replacement, struct itimerval *__restrict old);
int getitimer(int which, struct itimerval *out);
int gettimeofday(struct timeval *__restrict out, void *__restrict zone);
int futimesat(int fd, const char *path, const struct timeval times[2]);
int utimes(const char *path, const struct timeval times[2]);
int lutimes(const char *path, const struct timeval times[2]);
int futimes(int fd, const struct timeval times[2]);

int settimeofday(const struct timeval *now, const struct timezone *zone);

__END_DECLS

#include <sys/select.h>

#endif
