#ifndef _MQUEUE_H_
#define _MQUEUE_H_

#include <sys/cdefs.h>
#include <fcntl.h>
#include <signal.h>
#include <time.h>

__BEGIN_DECLS

#define MQ_PRIO_MAX 32768

typedef struct _mq_queue *mqd_t;

struct mq_attr {
    long mq_flags;
    long mq_maxmsg;
    long mq_msgsize;
    long mq_curmsgs;
};

mqd_t mq_open(const char *name, int flags, ...);
int mq_close(mqd_t queue);
int mq_unlink(const char *name);
int mq_send(mqd_t queue, const char *message, size_t length, unsigned priority);
int mq_timedsend(mqd_t queue, const char *message, size_t length, unsigned priority, const struct timespec *until);
ssize_t mq_receive(mqd_t queue, char *out, size_t length, unsigned *priority);
ssize_t mq_timedreceive(mqd_t queue, char *__restrict out, size_t length, unsigned *__restrict priority,
                        const struct timespec *__restrict until);
int mq_getattr(mqd_t queue, struct mq_attr *out);
int mq_setattr(mqd_t queue, const struct mq_attr *__restrict attr, struct mq_attr *__restrict old);
int mq_notify(mqd_t queue, const struct sigevent *event);

__END_DECLS

#endif
