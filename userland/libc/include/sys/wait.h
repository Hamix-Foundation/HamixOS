#ifndef _SYS_WAIT_H_
#define _SYS_WAIT_H_

#include <sys/cdefs.h>
#include <sys/types.h>
#include <signal.h>
#include <sys/resource.h>

__BEGIN_DECLS

#define WNOHANG 1
#define WUNTRACED 2
#define WCONTINUED 4
#define WSTOPPED WUNTRACED
#define WNOWAIT 8
#define WEXITED 16

typedef enum { P_PID = 0, P_PGID = 2, P_ALL = 7 } idtype_t;

#define _WSTATUS(x) ((x) & 0177)
#define _WSTOPPED 0177
#define _WCONTINUED 0x13
#define WIFEXITED(x) (_WSTATUS(x) == 0)
#define WEXITSTATUS(x) (((x) >> 8) & 0xff)
#define WIFSIGNALED(x) (_WSTATUS(x) != _WSTOPPED && _WSTATUS(x) != 0 && (x) != _WCONTINUED)
#define WTERMSIG(x) (_WSTATUS(x))
#define WIFSTOPPED(x) (_WSTATUS(x) == _WSTOPPED)
#define WSTOPSIG(x) ((x) >> 8)
#define WIFCONTINUED(x) ((x) == _WCONTINUED)

pid_t wait(int *status);
pid_t waitpid(pid_t pid, int *status, int options);

pid_t wait3(int *status, int options, struct rusage *usage);
pid_t wait4(pid_t pid, int *status, int options, struct rusage *usage);
int waitid(idtype_t kind, id_t id, siginfo_t *info, int options);
pid_t wait6(idtype_t kind, id_t id, int *status, int options, struct __wrusage *usage, siginfo_t *info);

__END_DECLS

#endif
