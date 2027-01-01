#ifndef _UNISTD_H_
#define _UNISTD_H_

#include <sys/cdefs.h>
#include <sys/types.h>

#define _POSIX_VERSION 200809L
#define _POSIX2_VERSION 200809L
#define _POSIX_JOB_CONTROL 1
#define _POSIX_SAVED_IDS 1
#define _POSIX2_C_BIND 200809L
#define _POSIX2_CHAR_TERM 1
#define _POSIX_ASYNCHRONOUS_IO 200809L
#define _POSIX_MAPPED_FILES 200809L
#define _POSIX_MEMLOCK 200809L
#define _POSIX_MEMLOCK_RANGE 200809L
#define _POSIX_MEMORY_PROTECTION 200809L
#define _POSIX_MESSAGE_PASSING 200809L
#define _POSIX_SEMAPHORES 200809L
#define _POSIX_FSYNC 200809L
#define _POSIX_SHARED_MEMORY_OBJECTS 200809L
#define _POSIX_SYNCHRONIZED_IO 200809L
#define _POSIX_ADVISORY_INFO 200809L
#define _POSIX_BARRIERS 200809L
#define _POSIX_CLOCK_SELECTION 200809L
#define _POSIX_CPUTIME 200809L
#define _POSIX_READER_WRITER_LOCKS 200809L
#define _POSIX_REGEXP 1
#define _POSIX_SHELL 1
#define _POSIX_SPAWN 200809L
#define _POSIX_SPIN_LOCKS 200809L
#define _POSIX_THREAD_ATTR_STACKADDR 200809L
#define _POSIX_THREAD_ATTR_STACKSIZE 200809L
#define _POSIX_THREAD_CPUTIME 200809L
#define _POSIX_THREAD_PROCESS_SHARED 200809L
#define _POSIX_THREAD_SAFE_FUNCTIONS 200809L
#define _POSIX_TIMEOUTS 200809L
#define _POSIX_V6_LP64_OFF64 1
#define _XOPEN_CRYPT 1
#define _XOPEN_SHM 1
#define _POSIX_V7_LP64_OFF64 1
#define _POSIX_CHOWN_RESTRICTED 1
#define _POSIX_NO_TRUNC 1
#define _POSIX_VDISABLE 0xff
#define _POSIX_THREADS 200809L
#define _POSIX_TIMERS 200809L
#define _POSIX_MONOTONIC_CLOCK 200809L
#define _POSIX_IPV6 200809L
#define _POSIX_RAW_SOCKETS 200809L
#define _POSIX_REALTIME_SIGNALS 200809L
#define _POSIX_THREAD_PRIORITY_SCHEDULING 200809L
#define _XOPEN_VERSION 700
#define _XOPEN_UNIX 1
#define _XOPEN_ENH_I18N 1

__BEGIN_DECLS

#define STDIN_FILENO 0
#define STDOUT_FILENO 1
#define STDERR_FILENO 2

#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2

extern char **environ;

ssize_t read(int fd, void *buf, size_t count);
ssize_t write(int fd, const void *buf, size_t count);
ssize_t pread(int fd, void *buf, size_t count, off_t offset);
ssize_t pwrite(int fd, const void *buf, size_t count, off_t offset);
off_t lseek(int fd, off_t offset, int whence);

#define F_ULOCK 0
#define F_LOCK 1
#define F_TLOCK 2
#define F_TEST 3

int lockf(int fd, int function, off_t size);
int close(int fd);
#define POSIX_CLOSE_RESTART 0
int posix_close(int fd, int flag);
pid_t setpgrp(void);
int dup(int fd);
int dup2(int from, int to);
int dup3(int from, int to, int flags);
int faccessat(int dirfd, const char *path, int mode, int flags);
int fchownat(int dirfd, const char *path, uid_t owner, gid_t group, int flags);
int pipe(int fds[2]);
int pipe2(int fds[2], int flags);
int chroot(const char *path);
int unveil(const char *path, const char *permissions);
int pledge(const char *promises, const char *execpromises);
int chdir(const char *path);
char *getcwd(char *buf, size_t size);
int unlink(const char *path);
int link(const char *from, const char *to);
int fsync(int fd);
void sync(void);
void swab(const void *__restrict from, void *__restrict to, ssize_t count);
int ftruncate(int fd, off_t length);
int truncate(const char *path, off_t length);
int getpagesize(void);
int fdatasync(int fd);
int linkat(int fromfd, const char *from, int tofd, const char *to, int flags);
int unlinkat(int dirfd, const char *path, int flags);
int rmdir(const char *path);
pid_t getpid(void);
pid_t fork(void);
pid_t vfork(void);
pid_t _Fork(void);
pid_t getppid(void);
pid_t getpgid(pid_t pid);
pid_t getpgrp(void);
int setpgid(pid_t pid, pid_t pgid);
pid_t getsid(pid_t pid);
pid_t setsid(void);
pid_t tcgetpgrp(int fd);
int tcsetpgrp(int fd, pid_t pgrp);
int execve(const char *path, char *const argv[], char *const envp[]);
int fexecve(int fd, char *const argv[], char *const envp[]);
int execv(const char *path, char *const argv[]);
int execvp(const char *file, char *const argv[]);
int execvpe(const char *file, char *const argv[], char *const envp[]);
int execl(const char *path, const char *arg, ...);
int execlp(const char *file, const char *arg, ...);
int execle(const char *path, const char *arg, ...);
int isatty(int fd);
char *ttyname(int fd);
int ttyname_r(int fd, char *out, size_t size);
int fchdir(int fd);
ssize_t readlink(const char *__restrict path, char *__restrict buf, size_t size);
ssize_t readlinkat(int dirfd, const char *__restrict path, char *__restrict buf, size_t size);
int symlink(const char *target, const char *path);
int symlinkat(const char *target, int dirfd, const char *path);
long pathconf(const char *path, int name);
long fpathconf(int fd, int name);
size_t confstr(int name, char *buf, size_t size);
int getdomainname(char *buf, int size);
int nice(int increment);
char *getpass(const char *prompt);
void *setmode(const char *text);
mode_t getmode(const void *modes, mode_t mode);
void freemode(void *modes);
char *getusershell(void);
void setusershell(void);
void endusershell(void);
unsigned int ualarm(unsigned int micros, unsigned int interval);
ssize_t copy_file_range(int from, off_t *from_at, int to, off_t *to_at, size_t length, unsigned int flags);
int gethostname(char *buf, size_t size);
char *getlogin(void);
int getlogin_r(char *buf, size_t size);
void closefrom(int first);
int close_range(unsigned int first, unsigned int last, int flags);
int getdtablesize(void);

#define CLOSE_RANGE_CLOEXEC 0x4
#define _CS_PATH 1
#define _CS_V7_ENV 2
#define _CS_POSIX_V7_LP64_OFF64_CFLAGS 3
#define _CS_POSIX_V7_LP64_OFF64_LDFLAGS 4
#define _CS_POSIX_V7_LP64_OFF64_LIBS 5
#define _CS_POSIX_V7_WIDTH_RESTRICTED_ENVS 6
#define _CS_POSIX_V6_LP64_OFF64_CFLAGS _CS_POSIX_V7_LP64_OFF64_CFLAGS
#define _CS_POSIX_V6_LP64_OFF64_LDFLAGS _CS_POSIX_V7_LP64_OFF64_LDFLAGS
#define _CS_POSIX_V6_LP64_OFF64_LIBS _CS_POSIX_V7_LP64_OFF64_LIBS
#define _CS_POSIX_V6_WIDTH_RESTRICTED_ENVS _CS_POSIX_V7_WIDTH_RESTRICTED_ENVS

#define _SC_ARG_MAX 1
#define _SC_CHILD_MAX 2
#define _SC_CLK_TCK 3
#define _SC_NGROUPS_MAX 4
#define _SC_OPEN_MAX 5
#define _SC_JOB_CONTROL 6
#define _SC_SAVED_IDS 7
#define _SC_VERSION 8
#define _SC_BC_BASE_MAX 9
#define _SC_BC_DIM_MAX 10
#define _SC_BC_SCALE_MAX 11
#define _SC_BC_STRING_MAX 12
#define _SC_COLL_WEIGHTS_MAX 13
#define _SC_EXPR_NEST_MAX 14
#define _SC_LINE_MAX 15
#define _SC_RE_DUP_MAX 16
#define _SC_2_VERSION 17
#define _SC_2_C_BIND 18
#define _SC_2_C_DEV 19
#define _SC_2_CHAR_TERM 20
#define _SC_2_FORT_DEV 21
#define _SC_2_FORT_RUN 22
#define _SC_2_LOCALEDEF 23
#define _SC_2_SW_DEV 24
#define _SC_2_UPE 25
#define _SC_STREAM_MAX 26
#define _SC_TZNAME_MAX 27
#define _SC_ASYNCHRONOUS_IO 28
#define _SC_MAPPED_FILES 29
#define _SC_MEMLOCK 30
#define _SC_MEMLOCK_RANGE 31
#define _SC_MEMORY_PROTECTION 32
#define _SC_MESSAGE_PASSING 33
#define _SC_PRIORITIZED_IO 34
#define _SC_PRIORITY_SCHEDULING 35
#define _SC_REALTIME_SIGNALS 36
#define _SC_SEMAPHORES 37
#define _SC_FSYNC 38
#define _SC_SHARED_MEMORY_OBJECTS 39
#define _SC_SYNCHRONIZED_IO 40
#define _SC_TIMERS 41
#define _SC_AIO_LISTIO_MAX 42
#define _SC_AIO_MAX 43
#define _SC_AIO_PRIO_DELTA_MAX 44
#define _SC_DELAYTIMER_MAX 45
#define _SC_MQ_OPEN_MAX 46
#define _SC_PAGESIZE 47
#define _SC_RTSIG_MAX 48
#define _SC_SEM_NSEMS_MAX 49
#define _SC_SEM_VALUE_MAX 50
#define _SC_SIGQUEUE_MAX 51
#define _SC_TIMER_MAX 52
#define _SC_IOV_MAX 56
#define _SC_NPROCESSORS_CONF 57
#define _SC_NPROCESSORS_ONLN 58
#define _SC_2_PBS 59
#define _SC_2_PBS_ACCOUNTING 60
#define _SC_2_PBS_CHECKPOINT 61
#define _SC_2_PBS_LOCATE 62
#define _SC_2_PBS_MESSAGE 63
#define _SC_2_PBS_TRACK 64
#define _SC_ADVISORY_INFO 65
#define _SC_BARRIERS 66
#define _SC_CLOCK_SELECTION 67
#define _SC_CPUTIME 68
#define _SC_FILE_LOCKING 69
#define _SC_GETGR_R_SIZE_MAX 70
#define _SC_GETPW_R_SIZE_MAX 71
#define _SC_HOST_NAME_MAX 72
#define _SC_LOGIN_NAME_MAX 73
#define _SC_MONOTONIC_CLOCK 74
#define _SC_MQ_PRIO_MAX 75
#define _SC_READER_WRITER_LOCKS 76
#define _SC_REGEXP 77
#define _SC_SHELL 78
#define _SC_SPAWN 79
#define _SC_SPIN_LOCKS 80
#define _SC_SPORADIC_SERVER 81
#define _SC_THREAD_ATTR_STACKADDR 82
#define _SC_THREAD_ATTR_STACKSIZE 83
#define _SC_THREAD_CPUTIME 84
#define _SC_THREAD_DESTRUCTOR_ITERATIONS 85
#define _SC_THREAD_KEYS_MAX 86
#define _SC_THREAD_PRIO_INHERIT 87
#define _SC_THREAD_PRIO_PROTECT 88
#define _SC_THREAD_PRIORITY_SCHEDULING 89
#define _SC_THREAD_PROCESS_SHARED 90
#define _SC_THREAD_SAFE_FUNCTIONS 91
#define _SC_THREAD_SPORADIC_SERVER 92
#define _SC_THREAD_STACK_MIN 93
#define _SC_THREAD_THREADS_MAX 94
#define _SC_TIMEOUTS 95
#define _SC_THREADS 96
#define _SC_TRACE 97
#define _SC_TRACE_EVENT_FILTER 98
#define _SC_TRACE_INHERIT 99
#define _SC_TRACE_LOG 100
#define _SC_TTY_NAME_MAX 101
#define _SC_TYPED_MEMORY_OBJECTS 102
#define _SC_V6_ILP32_OFF32 103
#define _SC_V6_ILP32_OFFBIG 104
#define _SC_V6_LP64_OFF64 105
#define _SC_V6_LPBIG_OFFBIG 106
#define _SC_ATEXIT_MAX 107
#define _SC_XOPEN_CRYPT 108
#define _SC_XOPEN_ENH_I18N 109
#define _SC_XOPEN_LEGACY 110
#define _SC_XOPEN_REALTIME 111
#define _SC_XOPEN_REALTIME_THREADS 112
#define _SC_XOPEN_SHM 113
#define _SC_XOPEN_STREAMS 114
#define _SC_XOPEN_UNIX 115
#define _SC_XOPEN_VERSION 116
#define _SC_XOPEN_XCU_VERSION 117
#define _SC_IPV6 118
#define _SC_RAW_SOCKETS 119
#define _SC_SYMLOOP_MAX 120
#define _SC_PHYS_PAGES 121
#define _SC_AVPHYS_PAGES 122
#define _SC_PAGE_SIZE _SC_PAGESIZE
#define _SC_V7_ILP32_OFF32 _SC_V6_ILP32_OFF32
#define _SC_V7_ILP32_OFFBIG _SC_V6_ILP32_OFFBIG
#define _SC_V7_LP64_OFF64 _SC_V6_LP64_OFF64
#define _SC_V7_LPBIG_OFFBIG _SC_V6_LPBIG_OFFBIG
#define _PC_LINK_MAX 1
#define _PC_MAX_CANON 2
#define _PC_MAX_INPUT 3
#define _PC_NAME_MAX 4
#define _PC_PATH_MAX 5
#define _PC_PIPE_BUF 6
#define _PC_CHOWN_RESTRICTED 7
#define _PC_NO_TRUNC 8
#define _PC_VDISABLE 9
#define _PC_FILESIZEBITS 12
#define _PC_ALLOC_SIZE_MIN 10
#define _PC_REC_INCR_XFER_SIZE 14
#define _PC_REC_MAX_XFER_SIZE 15
#define _PC_REC_MIN_XFER_SIZE 16
#define _PC_REC_XFER_ALIGN 17
#define _PC_SYMLINK_MAX 18
#define _PC_2_SYMLINKS 19
#define _PC_ASYNC_IO 53
#define _PC_PRIO_IO 54
#define _PC_SYNC_IO 55
#define _PC_TIMESTAMP_RESOLUTION 64
#define _SC_SS_REPL_MAX 123
#define _SC_THREAD_ROBUST_PRIO_INHERIT 124
#define _SC_THREAD_ROBUST_PRIO_PROTECT 125
#define _SC_TRACE_EVENT_NAME_MAX 126
#define _SC_TRACE_NAME_MAX 127
#define _SC_TRACE_SYS_MAX 128
#define _SC_TRACE_USER_EVENT_MAX 129
#define _SC_XOPEN_UUCP 130
#define _CS_POSIX_V7_ILP32_OFF32_CFLAGS 7
#define _CS_POSIX_V7_ILP32_OFF32_LDFLAGS 8
#define _CS_POSIX_V7_ILP32_OFF32_LIBS 9
#define _CS_POSIX_V7_ILP32_OFFBIG_CFLAGS 10
#define _CS_POSIX_V7_ILP32_OFFBIG_LDFLAGS 11
#define _CS_POSIX_V7_ILP32_OFFBIG_LIBS 12
#define _CS_POSIX_V7_LPBIG_OFFBIG_CFLAGS 13
#define _CS_POSIX_V7_LPBIG_OFFBIG_LDFLAGS 14
#define _CS_POSIX_V7_LPBIG_OFFBIG_LIBS 15
#define _CS_POSIX_V7_THREADS_CFLAGS 16
#define _CS_POSIX_V7_THREADS_LDFLAGS 17
unsigned int sleep(unsigned int seconds);
unsigned int alarm(unsigned int seconds);
int pause(void);
int usleep(unsigned int micros);
_Noreturn void _exit(int status);

#define NGROUPS_MAX 16

uid_t getuid(void);
uid_t geteuid(void);
gid_t getgid(void);
gid_t getegid(void);
int setuid(uid_t uid);
int setgid(gid_t gid);
int seteuid(uid_t uid);
int setegid(gid_t gid);
int setreuid(uid_t real, uid_t effective);
int setregid(gid_t real, gid_t effective);
int setresuid(uid_t real, uid_t effective, uid_t saved);
int setresgid(gid_t real, gid_t effective, gid_t saved);
int getresuid(uid_t *real, uid_t *effective, uid_t *saved);
int getresgid(gid_t *real, gid_t *effective, gid_t *saved);
int getgroups(int size, gid_t *list);
int setgroups(int count, const gid_t *list);
int getgrouplist(const char *user, gid_t base, gid_t *groups, int *count);
int initgroups(const char *user, gid_t base);
int issetugid(void);

#define F_OK 0
#define X_OK 0x01
#define W_OK 0x02
#define R_OK 0x04

int access(const char *path, int mode);
int eaccess(const char *path, int mode);
int chown(const char *path, uid_t owner, gid_t group);
int fchown(int fd, uid_t owner, gid_t group);
int lchown(const char *path, uid_t owner, gid_t group);

#define GETENTROPY_MAX 256

long sysconf(int name);
int getentropy(void *buf, size_t len);
int getpeereid(int fd, uid_t *uid, gid_t *gid);
char *crypt(const char *key, const char *setting);
int crypt_checkpass(const char *pass, const char *goodhash);
int crypt_newhash(const char *pass, const char *pref, char *hash, size_t hashsize);

extern char *optarg;
extern int optind, opterr, optopt, optreset;
int getopt(int argc, char *const argv[], const char *options);

int daemon(int keep_directory, int keep_streams);
char *ctermid(char *out);

int sethostname(const char *name, int length);
char *getwd(char *out);
int syncfs(int fd);

int execvP(const char *file, const char *path, char *const argv[]);

int euidaccess(const char *path, int mode);
long gethostid(void);
char *cuserid(char *out);
char *get_current_dir_name(void);

int rresvport(int *port);
int rresvport_af(int *port, int family);

void setproctitle(const char *format, ...) __attribute__((__format__(__printf__, 1, 2)));
void setproctitle_fast(const char *format, ...) __attribute__((__format__(__printf__, 1, 2)));

__END_DECLS

#include <sys/_fortify_unistd.h>

#endif
