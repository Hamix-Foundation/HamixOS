#ifndef _POLL_H_
#define _POLL_H_

#include <sys/cdefs.h>
#include <signal.h>
#include <sys/_timespec.h>

__BEGIN_DECLS

#define POLLIN 0x1
#define POLLPRI 0x2
#define POLLOUT 0x4
#define POLLERR 0x8
#define POLLHUP 0x10
#define POLLNVAL 0x20
#define POLLRDNORM 0x40
#define POLLWRNORM POLLOUT
#define POLLRDBAND 0x80
#define POLLWRBAND 0x100

typedef unsigned int nfds_t;

struct pollfd {
	int fd;
	short events;
	short revents;
};

int poll(struct pollfd *fds, nfds_t count, int timeout);
int ppoll(struct pollfd *fds, nfds_t count, const struct timespec *__restrict timeout,
          const sigset_t *__restrict mask);

__END_DECLS

#endif
