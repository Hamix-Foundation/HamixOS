#ifndef _SYS_TIMERFD_H_
#define _SYS_TIMERFD_H_

#include <sys/cdefs.h>
#include <fcntl.h>
#include <time.h>

__BEGIN_DECLS

#define TFD_NONBLOCK O_NONBLOCK
#define TFD_CLOEXEC O_CLOEXEC
#define TFD_TIMER_ABSTIME TIMER_ABSTIME

int timerfd_create(clockid_t clock, int flags);
int timerfd_settime(int fd, int flags, const struct itimerspec *__restrict value, struct itimerspec *__restrict old);
int timerfd_gettime(int fd, struct itimerspec *value);

__END_DECLS

#endif
