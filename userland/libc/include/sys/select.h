#ifndef _SYS_SELECT_H_
#define _SYS_SELECT_H_

#include <sys/cdefs.h>
#include <stdint.h>
#include <signal.h>
#include <sys/_timespec.h>
#include <sys/time.h>

__BEGIN_DECLS

#define FD_SETSIZE 1024
#define __FD_WORD_BITS 64

typedef struct {
    uint64_t __bits[FD_SETSIZE / __FD_WORD_BITS];
} fd_set;

#define FD_ZERO(set) do { for (unsigned __i = 0; __i < FD_SETSIZE / __FD_WORD_BITS; __i++) (set)->__bits[__i] = 0; } while (0)
#define FD_SET(fd, set) ((set)->__bits[(unsigned)(fd) / __FD_WORD_BITS] |= (uint64_t)1 << ((unsigned)(fd) % __FD_WORD_BITS))
#define FD_CLR(fd, set) ((set)->__bits[(unsigned)(fd) / __FD_WORD_BITS] &= ~((uint64_t)1 << ((unsigned)(fd) % __FD_WORD_BITS)))
#define FD_ISSET(fd, set) (((set)->__bits[(unsigned)(fd) / __FD_WORD_BITS] >> ((unsigned)(fd) % __FD_WORD_BITS)) & 1)

int select(int count, fd_set *__restrict read, fd_set *__restrict write, fd_set *__restrict error,
           struct timeval *__restrict timeout);
int pselect(int count, fd_set *__restrict read, fd_set *__restrict write, fd_set *__restrict error,
            const struct timespec *__restrict timeout, const sigset_t *__restrict mask);

__END_DECLS

#endif
