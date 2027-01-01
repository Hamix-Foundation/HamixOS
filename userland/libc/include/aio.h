#ifndef _AIO_H_
#define _AIO_H_

#include <sys/cdefs.h>
#include <fcntl.h>
#include <signal.h>
#include <sys/types.h>
#include <time.h>

__BEGIN_DECLS

#define AIO_CANCELED 1
#define AIO_NOTCANCELED 2
#define AIO_ALLDONE 3
#define LIO_NOP 0
#define LIO_WRITE 1
#define LIO_READ 2
#define LIO_NOWAIT 0
#define LIO_WAIT 1
#define AIO_LISTIO_MAX 1024

struct aiocb {
	int aio_fildes;
	int aio_lio_opcode;
	off_t aio_offset;
	volatile void *aio_buf;
	size_t aio_nbytes;
	int aio_reqprio;
	int __state;
	ssize_t __result;
	struct sigevent aio_sigevent;
};

int aio_read(struct aiocb *control);
int aio_write(struct aiocb *control);
int aio_fsync(int operation, struct aiocb *control);
int aio_error(const struct aiocb *control);
ssize_t aio_return(struct aiocb *control);
int aio_suspend(const struct aiocb *const list[], int count, const struct timespec *timeout);
int aio_cancel(int fd, struct aiocb *control);
int lio_listio(int mode, struct aiocb *__restrict const list[__restrict], int count, struct sigevent *__restrict event);

__END_DECLS

#endif
