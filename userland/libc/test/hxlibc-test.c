#include <byteswap.h>
#include <error.h>
#include <malloc.h>
#include <net/if_arp.h>
#include <netinet/if_ether.h>
#include <netinet/ip6.h>
#include <pty.h>
#include <sys/statfs.h>
#include <sys/sysmacros.h>
#ifdef __x86_64__
#include <cpuid.h>
#endif
#include <crypt.h>
#include <monetary.h>
#include <mqueue.h>
#include <wordexp.h>
#include <ucontext.h>
#include <aio.h>
#include <libintl.h>
#include <nl_types.h>
#include <stdatomic.h>
#include <resolv.h>
#include <sys/queue.h>
#include <threads.h>
#include <vis.h>
#include <sys/ipc.h>
#include <net/ethernet.h>
#include <complex.h>
#include <ctype.h>
#include <dlfcn.h>
#include <link.h>
#include <sys/auxv.h>
#include <sys/sysinfo.h>
#include <err.h>
#include <fnmatch.h>
#include <fstab.h>
#include <fts.h>
#include <ftw.h>
#include <search.h>
#include <getopt.h>
#include <glob.h>
#include <ifaddrs.h>
#include <net/if.h>
#include <sys/soundcard.h>
#include <netdb.h>
#include <regex.h>
#include <arpa/inet.h>
#include <sys/signalfd.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/sysctl.h>
#include <sys/user.h>
#include <inttypes.h>
#include <langinfo.h>
#include <libgen.h>
#include <limits.h>
#include <locale.h>
#include <sys/resource.h>
#include <sys/statvfs.h>
#include <utmpx.h>
#include <wchar.h>
#include <wctype.h>
#include <dirent.h>
#include <pthread.h>
#include <sched.h>
#include <semaphore.h>
#include <strings.h>
#include <sys/select.h>
#include <endian.h>
#include <errno.h>
#include <execinfo.h>
#include <float.h>
#include <fcntl.h>
#include <fenv.h>
#include <fmtmsg.h>
#include <iconv.h>
#include <grp.h>
#include <math.h>
#include <poll.h>
#include <pwd.h>
#include <setjmp.h>
#include <signal.h>
#include <spawn.h>
#include <stdbit.h>
#include <stdckdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <util.h>
#include <stdint.h>
#include <string.h>
#include <sys/event.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/mount.h>
#include <sys/msg.h>
#include <sys/sem.h>
#include <sys/shm.h>
#include <sys/timerfd.h>
#include <sys/tree.h>
#include <sys/file.h>
#include <syslog.h>
#include <sys/futex.h>
#include <net/if_dl.h>
#include <uuid.h>
#include <stringlist.h>
#include <sys/ioctl.h>
#include <sys/random.h>
#include <netinet/tcp.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/uio.h>
#include <sys/wait.h>
#include <sysexits.h>
#include <termios.h>
#include <time.h>
#include <uchar.h>
#include <unistd.h>

#define SELF "/bin/hxlibc-test"

_Static_assert(sizeof(struct stat) == 136, "struct stat matches hxlibc");
_Static_assert(sizeof(struct dirent) == 280, "struct dirent matches hxlibc");
_Static_assert(sizeof(struct termios) == 44, "struct termios matches the hxvfs wire");
_Static_assert(sizeof(struct tm) == 56, "struct tm matches hxlibc");
_Static_assert(sizeof(struct timespec) == 16 && sizeof(struct timeval) == 16, "time structures match hxlibc");

static int announced;
static int failures;

static void say(const char *text)
{
	write(STDOUT_FILENO, text, strlen(text));
}

static void say_number(long n)
{
	char digits[24];
	int at = sizeof(digits);
	int negative = n < 0;
	unsigned long v = negative ? -(unsigned long)n : (unsigned long)n;

	digits[--at] = '\0';
	do {
		digits[--at] = '0' + v % 10;
		v /= 10;
	} while (v != 0);
	if (negative)
		digits[--at] = '-';
	say(&digits[at]);
}

static void check(int ok, const char *what)
{
	if (announced) {
		say("  step: ");
		say(what);
		say("\n");
	}
	if (ok)
		return;
	failures++;
	say("  check failed: ");
	say(what);
	say(" (errno ");
	say_number(errno);
	say(")\n");
}

static int fails_with(long result, int expected)
{
	return result == -1 && errno == expected;
}

static ssize_t read_all(int fd, char *buf, size_t size)
{
	size_t got = 0;
	ssize_t n;

	while (got < size && (n = read(fd, buf + got, size - got)) > 0)
		got += n;
	return n < 0 ? -1 : (ssize_t)got;
}

static void errors(void)
{
	check(fails_with(close(99), EBADF), "close of a closed descriptor");
	check(fails_with(close(-1), EBADF), "close(-1)");
	check(fails_with(open("/nonexistent", O_RDONLY), ENOENT), "open of a missing file");
	check(fails_with(open("", O_RDONLY), ENOENT), "open of an empty path");
	check(fails_with(open("/tmp", O_RDONLY | 0x40000000), EINVAL), "unknown open flag");
	check(fails_with(open("/bin", O_WRONLY), EISDIR), "write to a directory");
	check(fails_with(write(42, "x", 1), EBADF), "write to a closed descriptor");
}

static void files(void)
{
	char buf[64];
	int fd = open("/tmp/libc", O_RDWR | O_CREAT | O_TRUNC, 0644);
	int copy, high;

	check(fd >= 3, "open picks the lowest free descriptor");
	check(write(fd, "hello libc", 10) == 10, "write");
	check(lseek(fd, 0, SEEK_CUR) == 10, "offset after write");
	check(lseek(fd, 0, SEEK_SET) == 0, "rewind");
	check(read(fd, buf, sizeof(buf)) == 10 && memcmp(buf, "hello libc", 10) == 0, "read back");
	check(read(fd, buf, sizeof(buf)) == 0, "end of file");
	check(lseek(fd, -4, SEEK_END) == 6, "seek from the end");
	check(fails_with(lseek(fd, 0, 7), EINVAL), "bad whence");
	copy = dup(fd);
	check(copy == fd + 1, "dup gives the next descriptor");
	check(read(copy, buf, 4) == 4 && memcmp(buf, "libc", 4) == 0, "dup shares the offset");
	check(lseek(fd, 0, SEEK_CUR) == 10, "offset moved for both");
	high = dup2(fd, 40);
	check(high == 40, "dup2 to a chosen number");
	check(dup2(fd, fd) == fd, "dup2 onto itself");
	check(close(copy) == 0 && close(high) == 0, "close the copies");
	check(fcntl(fd, F_GETFD) == 0, "no FD_CLOEXEC by default");
	check(fcntl(fd, F_SETFD, FD_CLOEXEC) == 0 && fcntl(fd, F_GETFD) == FD_CLOEXEC, "set FD_CLOEXEC");
	check((fcntl(fd, F_GETFL) & O_ACCMODE) == O_RDWR, "F_GETFL keeps the access mode");
	copy = fcntl(fd, F_DUPFD, 20);
	check(copy == 20, "F_DUPFD finds the lowest number from the argument");
	check(close(copy) == 0 && close(fd) == 0, "close");
	check(fails_with(open("/tmp/libc", O_RDWR | O_CREAT | O_EXCL, 0644), EEXIST), "O_EXCL on an existing file");
	check(fails_with(open("/tmp/libc", O_RDONLY | O_DIRECTORY), ENOTDIR), "O_DIRECTORY on a file");
	fd = open("/tmp/libc", O_WRONLY | O_APPEND);
	check(fd >= 0 && write(fd, "!", 1) == 1, "append");
	check(close(fd) == 0, "close the appender");
	fd = open("/tmp/libc", O_RDONLY);
	check(read(fd, buf, sizeof(buf)) == 11 && buf[10] == '!', "append went to the end");
	check(fails_with(write(fd, "x", 1), EBADF), "write to a read-only descriptor");
	check(close(fd) == 0 && unlink("/tmp/libc") == 0, "unlink");
	check(fails_with(unlink("/tmp/libc"), ENOENT), "unlink twice");
}

#define LARGE_BYTES 100000
#define WINDOW_BYTES 65536
#define LARGE_FILES 3

static char large[LARGE_BYTES], back[LARGE_BYTES];

static int matches(const char *got, size_t from, size_t count)
{
	return memcmp(got, large + from, count) == 0;
}

static ssize_t pread_all(int fd, char *buf, size_t size, off_t at)
{
	size_t got = 0;
	ssize_t n;

	while (got < size && (n = pread(fd, buf + got, size - got, at + got)) > 0)
		got += n;
	return n < 0 ? -1 : (ssize_t)got;
}

static void windows_run_out(void)
{
	int fds[LARGE_FILES];
	int i, ok = 1;

	for (i = 0; i < LARGE_FILES; i++)
		fds[i] = open("/tmp/large", O_RDONLY);
	for (i = 0; i < LARGE_FILES; i++)
		ok &= fds[i] >= 0 && pread_all(fds[i], back, 4000, 1000 * i) == 4000 && matches(back, 1000 * i, 4000);
	for (i = 0; i < LARGE_FILES; i++)
		close(fds[i]);
	check(ok, "large reads on more descriptors than the window limit");
}

static void large_reads(void)
{
	int fd = open("/tmp/large", O_RDWR | O_CREAT | O_TRUNC, 0644);
	int copy, dir, p[2];
	size_t i;

	for (i = 0; i < LARGE_BYTES; i++)
		large[i] = (char)(i * 13 + i / 977);
	check(fd >= 0 && pwrite(fd, large, LARGE_BYTES, 0) == LARGE_BYTES, "pwrite of 100000 bytes");
	check(lseek(fd, 0, SEEK_CUR) == 0, "pwrite keeps the offset");
	check(read(fd, back, WINDOW_BYTES) == WINDOW_BYTES && matches(back, 0, WINDOW_BYTES), "a large read fills a whole window");
	copy = dup(fd);
	check(read(copy, back, LARGE_BYTES) == LARGE_BYTES - WINDOW_BYTES &&
		      matches(back, WINDOW_BYTES, LARGE_BYTES - WINDOW_BYTES),
	      "a duplicate continues from the shared offset");
	check(read(fd, back, 10000) == 0, "end of a large file");
	check(pread(fd, back, 5000, 50000) == 5000 && matches(back, 50000, 5000), "pread in the middle");
	check(pread(fd, back, 5000, LARGE_BYTES - 100) == 100 && matches(back, LARGE_BYTES - 100, 100), "pread near the end");
	check(lseek(fd, 0, SEEK_CUR) == LARGE_BYTES, "pread keeps the offset");
	check(fails_with(pread(fd, back, 10, -1), EINVAL), "pread at a negative offset");
	check(close(copy) == 0 && close(fd) == 0, "close large files");
	windows_run_out();
	fd = open("/tmp/large", O_RDONLY);
	check(fd >= 0 && pread(fd, back, 8000, 0) == 8000 && matches(back, 0, 8000), "a window again after close");
	check(read(fd, back, 5000) == 5000 && matches(back, 0, 5000), "a whole read by messages");
	check(lseek(fd, 0, SEEK_SET) == 0 && read(fd, back, LARGE_BYTES) == LARGE_BYTES && matches(back, 0, LARGE_BYTES),
	      "one read of several windows");
	check(pread(fd, back, LARGE_BYTES, 10) == LARGE_BYTES - 10 && matches(back, 10, LARGE_BYTES - 10),
	      "one pread of several windows");
	memset(back, 0, sizeof(back));
	struct iovec halves[] = { { back, 30001 }, { back + 30001, 0 }, { back + 30001, LARGE_BYTES - 30001 } };
	check(lseek(fd, 0, SEEK_SET) == 0 && readv(fd, halves, 3) == LARGE_BYTES && matches(back, 0, LARGE_BYTES),
	      "readv fills every vector");
	close(fd);
	check(pipe(p) == 0 && write(p[1], large, 100) == 100, "pipe for a large read");
	check(read(p[0], back, 5000) == 100 && matches(back, 0, 100), "a large read from a pipe");
	check(fails_with(pread(p[0], back, 5000, 0), ESPIPE), "pread on a pipe");
	close(p[0]);
	close(p[1]);
	dir = open("/tmp", O_RDONLY | O_DIRECTORY);
	check(fails_with(read(dir, back, 5000), EISDIR), "a large read from a directory");
	close(dir);
	check(unlink("/tmp/large") == 0, "unlink the large file");
}

static void directories(void)
{
	char cwd[64];
	int fd;

	check(getcwd(cwd, sizeof(cwd)) != NULL && strcmp(cwd, "/") == 0, "starts in /");
	check(mkdir("/tmp/d", 0755) == 0, "mkdir");
	check(fails_with(mkdir("/tmp/d", 0755), EEXIST), "mkdir twice");
	check(chdir("/tmp/d") == 0, "chdir");
	check(getcwd(cwd, sizeof(cwd)) != NULL && strcmp(cwd, "/tmp/d") == 0, "getcwd after chdir");
	check(getcwd(cwd, 3) == NULL && errno == ERANGE, "getcwd with a small buffer");
	fd = open("inside", O_WRONLY | O_CREAT, 0600);
	check(fd >= 0 && close(fd) == 0, "relative create");
	check(fails_with(rmdir("/tmp/d"), ENOTEMPTY), "rmdir of a full directory");
	check(rename("inside", "../moved") == 0, "rename up");
	check(chdir("..") == 0 && getcwd(cwd, sizeof(cwd)) && strcmp(cwd, "/tmp") == 0, "chdir ..");
	check(unlink("moved") == 0 && rmdir("d") == 0, "clean up");
	check(fails_with(chdir("/etc/hxinit.conf"), ENOTDIR), "chdir to a file");
	check(chdir("/") == 0, "back to /");
}

static void pipes(void)
{
	int p[2];
	char buf[16];

	check(pipe(p) == 0, "pipe");
	check(write(p[1], "through", 7) == 7, "write into a pipe");
	check(read(p[0], buf, sizeof(buf)) == 7 && memcmp(buf, "through", 7) == 0, "read from a pipe");
	check(fails_with(lseek(p[0], 0, SEEK_SET), ESPIPE), "lseek on a pipe");
	check(fails_with(write(p[0], "x", 1), EBADF), "write to the read end");
	check(close(p[1]) == 0 && read(p[0], buf, 1) == 0, "end of file after the writer closed");
	check(close(p[0]) == 0, "close the reader");
	check(pipe2(p, O_CLOEXEC) == 0 && fcntl(p[0], F_GETFD) == FD_CLOEXEC, "pipe2 with O_CLOEXEC");
	check(close(p[0]) == 0, "close the reader");
	check(signal(SIGPIPE, SIG_IGN) == SIG_DFL, "ignore SIGPIPE");
	check(fails_with(write(p[1], "x", 1), EPIPE), "write without a reader");
	check(signal(SIGPIPE, SIG_DFL) == SIG_IGN, "restore SIGPIPE");
	check(close(p[1]) == 0, "close the writer");
}

static int run(char *const argv[], const posix_spawn_file_actions_t *actions, int *status)
{
	pid_t pid;
	int e = posix_spawn(&pid, SELF, actions, NULL, argv, environ);

	if (e != 0) {
		errno = e;
		return -1;
	}
	return waitpid(pid, status, 0) == pid ? 0 : -1;
}

static int print_directory(void)
{
	char here[256];

	if (getcwd(here, sizeof here) == NULL)
		return 5;
	printf("%s\n", here);
	return 0;
}

static int directory_of_child(posix_spawn_file_actions_t *extra, const char *program, char *out, size_t size)
{
	char *argv[] = {SELF, "pwd", NULL};
	posix_spawn_file_actions_t own;
	posix_spawn_file_actions_t *actions = extra ? extra : &own;
	pid_t pid;
	int p[2], status, e;
	ssize_t got;

	if (pipe2(p, O_CLOEXEC) != 0)
		return -1;
	if (!extra)
		posix_spawn_file_actions_init(&own);
	posix_spawn_file_actions_adddup2(actions, p[1], STDOUT_FILENO);
	e = posix_spawn(&pid, program, actions, NULL, argv, environ);
	if (!extra)
		posix_spawn_file_actions_destroy(&own);
	close(p[1]);
	if (e != 0) {
		close(p[0]);
		return e;
	}
	got = read(p[0], out, size - 1);
	close(p[0]);
	out[got > 0 ? got : 0] = 0;
	return waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0 ? 0 : -1;
}

static void inherited_directories(void)
{
	posix_spawn_file_actions_t actions;
	char seen[256];
	int tmp;

	check(mkdir("/tmp/inherit", 0755) == 0 && mkdir("/tmp/inherit/sub", 0755) == 0, "directories to inherit");
	check(chdir("/tmp/inherit/sub") == 0, "enter nested directory");
	check(directory_of_child(NULL, SELF, seen, sizeof seen) == 0 && strcmp(seen, "/tmp/inherit/sub\n") == 0,
	      "child inherits the working directory");
	check(chdir("/bin") == 0, "enter /bin");
	check(directory_of_child(NULL, "hxlibc-test", seen, sizeof seen) == 0 && strcmp(seen, "/bin\n") == 0,
	      "relative program path from the working directory");
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_addchdir(&actions, "/tmp/inherit");
	check(directory_of_child(&actions, SELF, seen, sizeof seen) == 0 && strcmp(seen, "/tmp/inherit\n") == 0,
	      "addchdir");
	posix_spawn_file_actions_destroy(&actions);
	tmp = open("/tmp", O_RDONLY | O_DIRECTORY);
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_addfchdir(&actions, tmp);
	check(directory_of_child(&actions, SELF, seen, sizeof seen) == 0 && strcmp(seen, "/tmp\n") == 0, "addfchdir");
	posix_spawn_file_actions_destroy(&actions);
	close(tmp);
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_addchdir(&actions, "/tmp/nowhere");
	check(directory_of_child(&actions, SELF, seen, sizeof seen) == ENOENT, "addchdir to a missing directory");
	posix_spawn_file_actions_destroy(&actions);
	check(chdir("/") == 0 && rmdir("/tmp/inherit/sub") == 0 && rmdir("/tmp/inherit") == 0, "remove inherited");
}

static void spawning(void)
{
	char *exit7[] = {SELF, "exit", "7", NULL};
	char *print[] = {SELF, "print", "from", "a", "child", NULL};
	char *upper[] = {SELF, "upper", NULL};
	posix_spawn_file_actions_t actions;
	char buf[64];
	int status = -1, p[2], q[2];
	pid_t pid, first, second;
	ssize_t got;

	check(run(exit7, NULL, &status) == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 7, "exit status 7");
	check(posix_spawn(&pid, "/bin/none", NULL, NULL, exit7, environ) == ENOENT, "spawn of a missing program");
	check(fails_with(waitpid(-1, &status, WNOHANG), ECHILD), "no children left");

	check(pipe2(p, O_CLOEXEC) == 0, "pipe for output");
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_adddup2(&actions, p[1], STDOUT_FILENO);
	check(posix_spawn(&pid, SELF, &actions, NULL, print, environ) == 0, "spawn with stdout in a pipe");
	posix_spawn_file_actions_destroy(&actions);
	check(close(p[1]) == 0, "parent closes its writer");
	got = read_all(p[0], buf, sizeof(buf));
	check(got == 13 && memcmp(buf, "from a child\n", 13) == 0, "output read to the end before waitpid");
	check(waitpid(pid, &status, 0) == pid && WEXITSTATUS(status) == 0, "printer exited");
	check(close(p[0]) == 0, "close the reader");

	check(pipe2(p, O_CLOEXEC) == 0 && pipe2(q, O_CLOEXEC) == 0, "pipes for a pipeline");
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_adddup2(&actions, p[1], STDOUT_FILENO);
	check(posix_spawn(&first, SELF, &actions, NULL, print, environ) == 0, "first stage");
	posix_spawn_file_actions_destroy(&actions);
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_adddup2(&actions, p[0], STDIN_FILENO);
	posix_spawn_file_actions_adddup2(&actions, q[1], STDOUT_FILENO);
	check(posix_spawn(&second, SELF, &actions, NULL, upper, environ) == 0, "second stage");
	posix_spawn_file_actions_destroy(&actions);
	check(close(p[0]) == 0 && close(p[1]) == 0 && close(q[1]) == 0, "parent closes the pipeline ends");
	got = read_all(q[0], buf, sizeof(buf));
	check(got == 13 && memcmp(buf, "FROM A CHILD\n", 13) == 0, "pipeline output");
	check(waitpid(second, &status, 0) == second && WEXITSTATUS(status) == 0, "second stage exited");
	check(waitpid(first, &status, 0) == first && WEXITSTATUS(status) == 0, "first stage exited");
	check(close(q[0]) == 0, "close the pipeline reader");

	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_addopen(&actions, STDOUT_FILENO, "/tmp/spawned", O_WRONLY | O_CREAT | O_TRUNC, 0644);
	check(run(print, &actions, &status) == 0 && WEXITSTATUS(status) == 0, "spawn with stdout in a file");
	posix_spawn_file_actions_destroy(&actions);
	{
		int fd = open("/tmp/spawned", O_RDONLY);

		check(fd >= 0 && read_all(fd, buf, sizeof(buf)) == 13 && memcmp(buf, "from a child\n", 13) == 0,
		    "file written by the child");
		check(close(fd) == 0 && unlink("/tmp/spawned") == 0, "clean up");
	}
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_addclose(&actions, 77);
	check(posix_spawn(&pid, SELF, &actions, NULL, print, environ) == EBADF, "close of a missing descriptor fails");
	posix_spawn_file_actions_destroy(&actions);
	check(posix_spawnp(&pid, "hxlibc-test", NULL, NULL, exit7, environ) == 0, "posix_spawnp searches /bin");
	check(waitpid(-1, &status, 0) == pid && WEXITSTATUS(status) == 7, "wait for any child");
}

static int report_inherited(void)
{
	struct sigaction old;
	sigset_t blocked;
	mode_t mask = umask(0);
	int report = 0;

	report |= mask == 027 ? 1 : 0;
	report |= sigaction(SIGUSR1, NULL, &old) == 0 && old.sa_handler == SIG_IGN ? 2 : 0;
	report |= sigprocmask(SIG_BLOCK, NULL, &blocked) == 0 && sigismember(&blocked, SIGUSR2) == 1 ? 4 : 0;
	return report;
}

static int spawn_with(const posix_spawnattr_t *attributes, char *const argv[])
{
	pid_t pid;
	int status = -1;

	if (posix_spawn(&pid, SELF, NULL, attributes, argv, environ) != 0 || waitpid(pid, &status, 0) != pid)
		return -1;
	return WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}

static int waited_status(pid_t child)
{
	int status = -1;
	pid_t waited;

	do
		waited = waitpid(child, &status, 0);
	while (waited == -1 && errno == EINTR);
	return waited == child ? status : -1;
}

static void inheritance(void)
{
	char *inherited[] = {SELF, "inherited", NULL};
	char *exec_inherited[] = {SELF, "exec-inherited", NULL};
	char *limited[] = {SELF, "limited", NULL};
	posix_spawnattr_t attributes;
	struct rlimit limit;
	pid_t child;
	sigset_t usr1, usr2, none, previous;
	mode_t saved;

	sigemptyset(&none);
	sigemptyset(&usr1);
	sigaddset(&usr1, SIGUSR1);
	sigemptyset(&usr2);
	sigaddset(&usr2, SIGUSR2);
	check(spawn_with(NULL, inherited) == 0, "defaults without changes");
	saved = umask(027);
	check(signal(SIGUSR1, SIG_IGN) != SIG_ERR, "ignore SIGUSR1");
	check(sigprocmask(SIG_BLOCK, &usr2, &previous) == 0, "block SIGUSR2");
	check(spawn_with(NULL, inherited) == 7, "umask, ignored and blocked signals pass to a child");
	check(spawn_with(NULL, exec_inherited) == 7, "and survive exec");
	check(posix_spawnattr_init(&attributes) == 0, "spawn attributes");
	check(posix_spawnattr_setflags(&attributes, POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK) == 0, "flags");
	check(posix_spawnattr_setsigdefault(&attributes, &usr1) == 0, "SIGUSR1 to default");
	check(posix_spawnattr_setsigmask(&attributes, &none) == 0, "empty mask");
	check(spawn_with(&attributes, inherited) == 1, "POSIX_SPAWN_SETSIGDEF and POSIX_SPAWN_SETSIGMASK");
	posix_spawnattr_destroy(&attributes);
	limit.rlim_cur = 40;
	limit.rlim_max = 50;
	child = fork();
	if (child == 0) {
		if (setrlimit(RLIMIT_NOFILE, &limit) != 0)
			_exit(1);
		limit.rlim_cur = limit.rlim_max = 0;
		if (setrlimit(RLIMIT_CORE, &limit) != 0)
			_exit(2);
		execv(SELF, limited);
		_exit(3);
	}
	check(waited_status(child) == 40 << 8, "resource limits survive exec");
	check(sigprocmask(SIG_SETMASK, &previous, NULL) == 0, "restore the mask");
	check(signal(SIGUSR1, SIG_DFL) != SIG_ERR, "restore SIGUSR1");
	umask(saved);
}

static int print(int argc, char **argv)
{
	int i;

	for (i = 2; i < argc; i++) {
		if (i > 2 && write(STDOUT_FILENO, " ", 1) != 1)
			return 4;
		if (write(STDOUT_FILENO, argv[i], strlen(argv[i])) < 0)
			return 4;
	}
	return write(STDOUT_FILENO, "\n", 1) == 1 ? 0 : 4;
}

static int shout(void)
{
	char buf[256];
	ssize_t n, i;

	while ((n = read(STDIN_FILENO, buf, sizeof(buf))) > 0) {
		for (i = 0; i < n; i++)
			if (buf[i] >= 'a' && buf[i] <= 'z')
				buf[i] -= 'a' - 'A';
		if (write(STDOUT_FILENO, buf, n) != n)
			return 4;
	}
	return n == 0 ? 0 : 5;
}

static int formats(const char *expected, const char *fmt, ...) __attribute__((format(printf, 2, 3)));

static int formats(const char *expected, const char *fmt, ...)
{
	char buf[128];
	va_list args;
	int n;

	va_start(args, fmt);
	n = vsnprintf(buf, sizeof(buf), fmt, args);
	va_end(args);
	if (n == (int)strlen(expected) && strcmp(buf, expected) == 0)
		return 1;
	printf("  \"%s\" gave \"%s\" (%d), expected \"%s\"\n", fmt, buf, n, expected);
	return 0;
}

static void formatting(void)
{
	char small[6];
	char *made = NULL;

	check(formats("42 -7 +5  3", "%d %i %+d % d", 42, -7, 5, 3), "%d family");
	errno = ENOENT;
	check(formats("[No such file or directory] 3", "[%m] %d", 3), "%m");
	check(formats("[w] [wide]", "[%C] [%S]", (wint_t)L'w', L"wide"), "wide %C and %S");
	check(formats("two one two", "%2$s %1$s %2$s", "one", "two"), "arguments by number");
	check(formats("[   7|2.50|-3000000000|1.5]", "[%3$*2$d|%1$.*4$f|%5$lld|%6$Lg]", 2.5, 4, 7, 2, -3000000000LL, 1.5L),
	      "numbered widths and types");
	const char *volatile mixed = "%1$d %d", *volatile gap = "%2$d", *volatile clash = "%1$d %1$s";
	check(snprintf(NULL, 0, mixed, 1, 2) < 0 && snprintf(NULL, 0, gap, 1, 2) < 0 && snprintf(NULL, 0, clash, 1) < 0,
	      "numbered arguments used wrongly");
	check(formats("[   42][42   ][00042]", "[%5d][%-5d][%05d]", 42, 42, 42), "width and zero");
	check(formats("[  007][-0042]", "[%5.3d][%05d]", 7, -42), "precision and sign");
	check(formats("ff FF 0xff 0XFF 17 017", "%x %X %#x %#X %o %#o", 255, 255, 255, 255, 15, 15), "bases");
	check(formats("4294967295 18446744073709551615", "%u %llu", 4294967295u, 18446744073709551615ull), "unsigned");
	check(formats("-9223372036854775808", "%lld", (long long)(-9223372036854775807LL - 1)), "long long min");
	check(formats("200 65535 -1", "%hhu %hu %zd", 200, 65535, (ssize_t)-1), "lengths");
	check(formats("[hi   ][  hello][hel](null)", "[%-5s][%7s][%.3s]%s", "hi", "hello", "hello", (char *)NULL), "strings");
	check(formats("xy%", "x%c%%", 'y'), "char and percent");
	check(formats("3.141593 3.14 3 3.", "%f %.2f %.0f %#.0f", 3.14159265, 3.14159265, 3.14159265, 3.0), "%f");
	check(formats("1.500000e+03 1.5E-07", "%e %.1E", 1500.0, 0.00000015), "%e");
	check(formats("100000 1e+06 0.0001 1e-05 1.5", "%g %g %g %g %g", 100000.0, 1000000.0, 0.0001, 0.00001, 1.5), "%g");
	check(formats("2.50000 -inf nan", "%#g %f %f", 2.5, -1.0 / 0.0, 0.0 / 0.0), "%#g and specials");
	check(formats("[  -1.5][+2.25]", "[%6.1f][%+.2f]", -1.5, 2.25), "float width and sign");
	check(formats("[ab   ][   12]", "[%-*s][%*d]", 5, "ab", 5, 12), "star width");
	check(formats("0x1000", "%p", (void *)0x1000), "%p");
	check(snprintf(small, sizeof(small), "%s", "truncated") == 9 && strcmp(small, "trunc") == 0, "snprintf truncates");
	check(snprintf(NULL, 0, "%d", 12345) == 5, "snprintf counts without a buffer");
	check(asprintf(&made, "%s-%d", "made", 7) == 6 && strcmp(made, "made-7") == 0, "asprintf");
	free(made);
	const char *volatile wide = "%2147483648d";
	const char *volatile starred = "%*d";
	const char *volatile precise = "%.4294967296d";
	const char *volatile after = "x%2147483647d";
	check(fails_with(snprintf(NULL, 0, wide, 1), EOVERFLOW), "a width beyond INT_MAX");
	check(fails_with(snprintf(NULL, 0, starred, INT_MIN, 1), EOVERFLOW), "a star width beyond INT_MAX");
	check(fails_with(snprintf(NULL, 0, precise, 1), EOVERFLOW), "a precision beyond INT_MAX");
	check(fails_with(snprintf(NULL, 0, after, 1), EOVERFLOW), "output beyond INT_MAX");
	check(formats("ab", "%.4294967296s", "ab"), "a string precision only limits");
}

static void memory(void)
{
	char *p = malloc(10), *q;
	int *zeros = calloc(100, sizeof(int));
	void *aligned = NULL, *p_unused = NULL;
	volatile size_t huge = (size_t)-1;
	void *volatile big;
	int i, clean = 1;

	check(p != NULL && zeros != NULL, "malloc and calloc");
	for (i = 0; i < 100; i++)
		clean &= zeros[i] == 0;
	check(clean, "calloc gives zeros");
	strcpy(p, "123456789");
	q = realloc(p, 100000);
	check(q != NULL && strcmp(q, "123456789") == 0, "realloc keeps the contents");
	q = realloc(q, 0);
	check(q != NULL, "realloc to zero gives a unique pointer");
	free(q);
	big = calloc(huge, 16);
	check(big == NULL && errno == ENOMEM, "calloc overflow");
	check(reallocarray(NULL, (size_t)-1, 2) == NULL && errno == ENOMEM, "reallocarray overflow");
	check(posix_memalign(&aligned, 4096, 100) == 0 && ((uintptr_t)aligned & 4095) == 0, "posix_memalign");
	check(posix_memalign(&p_unused, 3, 100) == EINVAL, "bad alignment");
	free(aligned);
	aligned = aligned_alloc(64, 256);
	check(aligned != NULL && ((uintptr_t)aligned & 63) == 0, "aligned_alloc");
	free(aligned);
	free(zeros);
	free(NULL);
	p = strdup("copy");
	check(p != NULL && strcmp(p, "copy") == 0, "strdup");
	check(malloc_usable_size(p) >= 5 && malloc_usable_size(NULL) == 0, "malloc_usable_size");
	free(p);
}

static void numbers(void)
{
	char *end;

	check(strtol("  -123xyz", &end, 10) == -123 && *end == 'x', "strtol");
	check(strtol("0x1f", NULL, 0) == 31 && strtol("017", NULL, 0) == 15, "strtol base 0");
	errno = 0;
	check(strtol("99999999999999999999", NULL, 10) == 9223372036854775807L && errno == ERANGE, "strtol overflow");
	check(strtoul("ff", NULL, 16) == 255 && atoi("42") == 42, "strtoul and atoi");
	check(strtol("abc", &end, 10) == 0 && strcmp(end, "abc") == 0, "no digits");
	check(strcmp(strerror(ENOENT), "No such file or directory") == 0, "strerror");
	check(strstr("haystack", "st") != NULL && strspn("aab", "a") == 2 && strcspn("abc", "c") == 2, "search");
}

static int close_to(double got, double expected)
{
	return fabs(got - expected) <= 1e-15 * fabs(expected);
}

static void mathematics(void)
{
	volatile double one = 1.0, two = 2.0, half = 0.5, big = 1e22, minus = -8.0;
	double whole, s, c;
	int e;

	check(close_to(sin(one), 0.8414709848078965) && close_to(cos(one), 0.5403023058681398), "sin and cos");
	check(close_to(sin(big), -0.8522008497671888) && close_to(tan(half), 0.5463024898437905), "large reduction");
	check(close_to(exp(one), M_E) && close_to(log(two), M_LN2) && log10(1000.0 * one) == 3.0, "exp and log");
	check(close_to(pow(two, half), M_SQRT2) && pow(minus, 1.0 / 3.0) != pow(minus, 1.0 / 3.0), "pow");
	check(pow(minus, 3.0 * one) == -512.0 && pow(-0.0 * one, -1.0) == -INFINITY, "pow special cases");
	check(cbrt(minus) == -2.0 && hypot(3.0 * one, 4.0 * one) == 5.0 && sqrt(two * two) == 2.0, "roots");
	check(close_to(atan2(one, -one), 3.0 * M_PI_4) && close_to(asin(one), M_PI_2), "inverse trigonometry");
	check(close_to(tanh(half), 0.46211715726000974) && close_to(acosh(two), 1.3169578969248166), "hyperbolic");
	check(floor(-half) == -1.0 && ceil(-half) == -0.0 && signbit(ceil(-half)) && round(half) == 1.0, "rounding");
	check(rint(2.5 * one) == 2.0 && lround(-2.5 * one) == -3 && llrint(3.5 * one) == 4, "integer rounding");
	check(fmod(7.0 * one, two) == 1.0 && remainder(7.0 * one, two) == -1.0, "remainders");
	check(frexp(8.0 * one, &e) == 0.5 && e == 4 && ldexp(half, 4) == 8.0, "frexp and ldexp");
	check(modf(-3.25 * one, &whole) == -0.25 && whole == -3.0, "modf");
	sincos(one, &s, &c);
	check(s == sin(one) && c == cos(one) && sinf((float)one) == (float)sin(one), "sincos and float");
	check(isnan(sqrt(-one)) && isinf(exp(1000.0 * one)) && exp(-1000.0 * one) == 0.0, "edge values");
	check(fpclassify(5e-324 * one) == FP_SUBNORMAL && ilogb(0.0 * one) == FP_ILOGB0, "classification");
}

static void float_parsing(void)
{
	char *end;

	errno = 0;
	check(strtod("  -1.5e3xyz", &end) == -1500.0 && *end == 'x' && errno == 0, "strtod");
	check(strtod("0x1.8p1", &end) == 3.0 && *end == 0 && atof("2.5") == 2.5, "strtod hex and atof");
	check(strtod("0.1", NULL) == 0.1 && strtof("0.1", NULL) == 0.1f, "strtod rounding");
	check(isinf(strtod("-INFINITY", NULL)) && isnan(strtod("nan(x)", &end)) && *end == 0, "strtod special");
	errno = 0;
	check(isinf(strtod("1e999", NULL)) && errno == ERANGE, "strtod overflow");
	errno = 0;
	check(strtod("1e-999", NULL) == 0.0 && errno == ERANGE, "strtod underflow");
	check(strtod("e5", &end) == 0.0 && strcmp(end, "e5") == 0 && strtod("1e+", &end) == 1.0 && *end == 'e', "strtod prefix");
}

static jmp_buf landing;
static sigjmp_buf signal_landing;

static void jump_back(int depth)
{
	volatile char frame[256];

	frame[0] = (char)depth;
	if (depth == 0)
		longjmp(landing, frame[0]);
	jump_back(depth - 1);
}

static void escape(int sig)
{
	siglongjmp(signal_landing, sig);
}

static void jumps(void)
{
	volatile int passes = 0;
	volatile double kept = 1.25;
	sigset_t mask;
	int got;

	got = setjmp(landing);
	passes++;
	if (got == 0)
		jump_back(20);
	check(passes == 2 && kept == 1.25, "setjmp and longjmp");
	if (setjmp(landing) == 0)
		longjmp(landing, 0);
	got = _setjmp(landing);
	if (got == 0)
		_longjmp(landing, 7);
	check(got == 7, "_setjmp and _longjmp");
	signal(SIGUSR1, escape);
	got = sigsetjmp(signal_landing, 1);
	if (got == 0)
		raise(SIGUSR1);
	sigprocmask(SIG_BLOCK, NULL, &mask);
	check(got == SIGUSR1 && !sigismember(&mask, SIGUSR1), "siglongjmp restores the mask");
	signal(SIGUSR1, SIG_DFL);
}

static volatile sig_atomic_t caught, last_caught, info_code;
static void count(int sig);
static void handle(int sig, void (*handler)(int), int flags);
static int kq_for_thread;

static void *trigger_later(void *unused)
{
	struct kevent change;
	struct timespec pause = {0, 20000000};

	(void)unused;
	nanosleep(&pause, NULL);
	EV_SET(&change, 7, EVFILT_USER, 0, NOTE_TRIGGER | NOTE_FFOR | 0x5, 0, NULL);
	kevent(kq_for_thread, &change, 1, NULL, 0, NULL);
	return NULL;
}

__attribute__((noinline)) static int smash_stack(size_t length)
{
	char buffer[16];
	char *volatile target = buffer;

	memset(target, 'A', length);
	return target[3];
}

static void stack_protection(void)
{
	char *smasher[] = {SELF, "smash", "40", NULL};
	char *gentle[] = {SELF, "smash", "8", NULL};
	int status = -1;

	check(run(gentle, NULL, &status) == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 'A',
	      "stack protector lets a correct write through");
	check(run(smasher, NULL, &status) == 0 && WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT,
	      "stack protector stops an overflow with SIGABRT");
	char *counter[] = {SELF, "percent-n", NULL};
	check(run(counter, NULL, &status) == 0 && WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT,
	      "printf with %n ends the process");
}

#define LOCK_FILE "/tmp/hx-locks"

static int record_lock(int fd, int command, short type, off_t start, off_t length, struct flock *out)
{
	struct flock lock;
	int result;

	memset(&lock, 0, sizeof lock);
	lock.l_type = type;
	lock.l_whence = SEEK_SET;
	lock.l_start = start;
	lock.l_len = length;
	result = fcntl(fd, command, &lock);
	if (out != NULL)
		*out = lock;
	return result;
}

static int probe_locks(void)
{
	int fd = open(LOCK_FILE, O_RDWR);
	struct flock held;

	if (fd < 0)
		return 2;
	if (record_lock(fd, F_SETLK, F_WRLCK, 5, 1, NULL) != -1 || errno != EAGAIN)
		return 3;
	if (record_lock(fd, F_GETLK, F_RDLCK, 0, 0, &held) != 0 || held.l_type != F_WRLCK || held.l_start != 0 ||
	    held.l_len != 10 || held.l_pid != getppid())
		return 4;
	if (record_lock(fd, F_SETLK, F_WRLCK, 10, 10, NULL) != 0)
		return 5;
	if (record_lock(fd, F_GETLK, F_WRLCK, 10, 0, &held) != 0 || held.l_type != F_UNLCK)
		return 6;
	return 0;
}

static int cross_locks(void)
{
	int fd = open(LOCK_FILE, O_RDWR);

	if (fd < 0 || record_lock(fd, F_SETLK, F_WRLCK, 100, 1, NULL) != 0)
		return 2;
	if (write(STDOUT_FILENO, "x", 1) != 1)
		return 3;
	return record_lock(fd, F_SETLKW, F_WRLCK, 0, 1, NULL) == 0 ? 0 : 4;
}

static void *wait_for_flock(void *argument)
{
	int fd = open(LOCK_FILE, O_RDWR);
	intptr_t result = flock(fd, LOCK_EX);

	*(volatile int *)argument = 1;
	close(fd);
	return (void *)result;
}

static void record_locks(int fd)
{
	char *probe[] = {SELF, "probe-locks", NULL}, *cross[] = {SELF, "cross-locks", NULL};
	posix_spawn_file_actions_t actions;
	int status = -1, p[2], other;
	char ready;
	pid_t pid;

	check(record_lock(fd, F_SETLK, F_WRLCK, 0, 10, NULL) == 0, "take a record lock");
	check(run(probe, NULL, &status) == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0,
	      "another process sees the record lock and its owner");
	check(record_lock(fd, F_SETLK, F_WRLCK, 10, 10, NULL) == 0, "locks of a dead process are gone");
	check(record_lock(fd, F_SETLK, F_UNLCK, 3, 4, NULL) == 0, "unlock the middle of a range");
	check(record_lock(fd, F_SETLK, F_WRLCK, 0, 1, NULL) == 0, "relock an own range");
	check(pipe(p) == 0, "pipe for the lock partner");
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_adddup2(&actions, p[1], STDOUT_FILENO);
	check(posix_spawn(&pid, SELF, &actions, NULL, cross, environ) == 0, "start the lock partner");
	posix_spawn_file_actions_destroy(&actions);
	check(read(p[0], &ready, 1) == 1, "the partner holds its lock");
	usleep(100000);
	check(record_lock(fd, F_SETLKW, F_WRLCK, 100, 1, NULL) == -1 && errno == EDEADLK, "a lock cycle is EDEADLK");
	other = open(LOCK_FILE, O_RDWR);
	check(other >= 0 && close(other) == 0, "closing any descriptor of the file drops its record locks");
	check(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0, "the waiting partner gets the lock");
	close(p[0]);
	close(p[1]);
	check(lseek(fd, 0, SEEK_SET) == 0 && lockf(fd, F_TLOCK, 4) == 0 && lockf(fd, F_TEST, 4) == 0 && lockf(fd, F_ULOCK, 4) == 0,
	      "lockf");
	check(record_lock(fd, F_SETLK, 9, 0, 1, NULL) == -1 && errno == EINVAL, "an unknown lock type");
}

static void file_locks(void)
{
	int fd = open(LOCK_FILE, O_RDWR | O_CREAT | O_TRUNC, 0600), second = open(LOCK_FILE, O_RDWR), copy = dup(fd);
	int reader = open(LOCK_FILE, O_RDONLY);
	volatile int woken = 0;
	void *result = (void *)-1;
	pthread_t waiter;

	check(fd >= 0 && second >= 0 && copy >= 0 && reader >= 0, "open the lock file");
	check(flock(fd, LOCK_EX) == 0 && flock(copy, LOCK_EX | LOCK_NB) == 0, "flock is shared by dup");
	check(flock(second, LOCK_SH | LOCK_NB) == -1 && errno == EWOULDBLOCK, "flock refuses a second open");
	check(flock(fd, LOCK_SH) == 0 && flock(second, LOCK_SH | LOCK_NB) == 0, "shared flock");
	check(flock(second, LOCK_UN) == 0 && flock(fd, LOCK_EX | LOCK_NB) == 0, "upgrade after the reader left");
	check(pthread_create(&waiter, NULL, wait_for_flock, (void *)&woken) == 0, "start a flock waiter");
	usleep(50000);
	check(!woken, "flock waits for the holder");
	check(close(fd) == 0, "close one of two descriptors");
	usleep(20000);
	check(!woken, "the lock lives as long as its last descriptor");
	check(close(copy) == 0 && pthread_join(waiter, &result) == 0 && result == NULL && woken, "the last close wakes the waiter");
	check(record_lock(reader, F_SETLK, F_WRLCK, 0, 1, NULL) == -1 && errno == EBADF, "a write lock needs a writable descriptor");
	check(flock(STDIN_FILENO, 99) == -1 && errno == EINVAL, "an unknown flock operation");
	record_locks(second);
	check(symlink("/nowhere", LOCK_FILE ".link") == 0, "a dangling link");
	check(faccessat(AT_FDCWD, LOCK_FILE ".link", F_OK, 0) == -1 && errno == ENOENT, "faccessat follows links");
	check(faccessat(AT_FDCWD, LOCK_FILE ".link", F_OK, AT_SYMLINK_NOFOLLOW) == 0, "faccessat checks the link itself");
	check(unlink(LOCK_FILE ".link") == 0, "remove the link");
	check(close(second) == 0 && close(reader) == 0 && unlink(LOCK_FILE) == 0, "remove the lock file");
}

static int misuse_heap(const char *how)
{
	char *volatile block = malloc(100);
	char *volatile large = malloc(100000);

	if (strcmp(how, "double") == 0) {
		free(block);
		free(block);
	} else if (strcmp(how, "double-large") == 0) {
		free(large);
		free(large);
	} else if (strcmp(how, "inside") == 0) {
		free(block + 16);
	} else if (strcmp(how, "stack") == 0) {
		char *volatile local = (char *)&block;
		free(local);
	}
	return 0;
}

static void heap_protection(void)
{
	static const char *const ways[] = {"double", "double-large", "inside", "stack"};
	size_t i;

	for (i = 0; i < sizeof ways / sizeof ways[0]; i++) {
		char *argv[] = {SELF, "misuse-heap", (char *)ways[i], NULL};
		int status = -1;

		check(run(argv, NULL, &status) == 0 && WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT, ways[i]);
	}
}

#define FORTIFY_ROOM 16

struct fortified {
	char text[FORTIFY_ROOM];
	char after[FORTIFY_ROOM];
};

static int write_bounded(const char *way, size_t length)
{
	struct fortified target;
	char source[2 * FORTIFY_ROOM + 1], *block = malloc(FORTIFY_ROOM);
	FILE *zero = fopen("/dev/zero", "r");
	int fd = open("/dev/zero", O_RDONLY);

	if (block == NULL || zero == NULL || fd < 0 || length >= sizeof source)
		return 2;
	memset(&target, 0, sizeof target);
	memset(source, 'a', length);
	source[length] = '\0';
	if (strcmp(way, "memcpy") == 0)
		memcpy(block, source, length + 1);
	else if (strcmp(way, "memset") == 0)
		memset(block, 1, length + 1);
	else if (strcmp(way, "strcpy") == 0)
		strcpy(target.text, source);
	else if (strcmp(way, "strcat") == 0)
		strcat(target.text, source);
	else if (strcmp(way, "strncat") == 0)
		strncat(target.text, source, length);
	else if (strcmp(way, "strlcpy") == 0)
		strlcpy(target.text, source, length + 1);
	else if (strcmp(way, "sprintf") == 0)
		sprintf(target.text, "%s", source);
	else if (strcmp(way, "snprintf") == 0)
		snprintf(target.text, length + 1, "%s", source);
	else if (strcmp(way, "read") == 0)
		check(read(fd, block, length + 1) == (ssize_t)length + 1, "read within bounds");
	else if (strcmp(way, "fread") == 0)
		check(fread(block, 1, length + 1, zero) == length + 1, "fread within bounds");
	else
		return 3;
	fclose(zero);
	close(fd);
	__asm__ volatile("" : : "r"(block), "r"(&target) : "memory");
	free(block);
	return target.after[0] == '\0' ? 0 : 4;
}

static void fortified_calls(void)
{
	static const char *const ways[] = {"memcpy",  "memset",  "strcpy",   "strcat", "strncat",
					   "strlcpy", "sprintf", "snprintf", "read",   "fread"};

	for (size_t i = 0; i < sizeof ways / sizeof ways[0]; i++) {
		char *fits[] = {SELF, "bounded", (char *)ways[i], "15", NULL};
		char *overflows[] = {SELF, "bounded", (char *)ways[i], "16", NULL};
		int status = -1;

		check(run(fits, NULL, &status) == 0 && WIFEXITED(status) && WEXITSTATUS(status) == 0, ways[i]);
		check(run(overflows, NULL, &status) == 0 && WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT, ways[i]);
	}
}

static int print_count(void)
{
	char buffer[8];
	int written = 0;

	snprintf(buffer, sizeof buffer, "ab%n", &written);
	return written;
}

static void masked_waits(void)
{
	int p[2];
	sigset_t blocked, open;
	fd_set readable;
	struct pollfd entry;
	struct timespec brief = {0, 20 * 1000 * 1000};

	check(pipe(p) == 0, "pipe for pselect");
	handle(SIGUSR2, count, 0);
	sigemptyset(&blocked);
	sigaddset(&blocked, SIGUSR2);
	sigemptyset(&open);
	check(sigprocmask(SIG_BLOCK, &blocked, NULL) == 0, "block SIGUSR2 before pselect");
	FD_ZERO(&readable);
	FD_SET(p[0], &readable);
	check(pselect(p[0] + 1, &readable, NULL, NULL, &brief, &open) == 0, "pselect times out without signals");
	caught = 0;
	raise(SIGUSR2);
	check(caught == 0, "SIGUSR2 waits in the mask");
	FD_SET(p[0], &readable);
	check(fails_with(pselect(p[0] + 1, &readable, NULL, NULL, NULL, &open), EINTR) && caught == 1,
	      "pselect opens the mask and returns EINTR");
	entry.fd = p[0];
	entry.events = POLLIN;
	entry.revents = 0;
	raise(SIGUSR2);
	check(fails_with(ppoll(&entry, 1, NULL, &open), EINTR) && caught == 2, "ppoll opens the mask and returns EINTR");
	check(write(p[1], "x", 1) == 1, "fill the pipe for ppoll");
	check(ppoll(&entry, 1, &brief, &open) == 1 && (entry.revents & POLLIN), "ppoll sees data");
	FD_SET(p[0], &readable);
	check(pselect(p[0] + 1, &readable, NULL, NULL, &brief, NULL) == 1 && FD_ISSET(p[0], &readable),
	      "pselect without a mask sees data");
	sigset_t now;
	check(sigprocmask(SIG_SETMASK, NULL, &now) == 0 && sigismember(&now, SIGUSR2), "mask restored after pselect");
	check(sigprocmask(SIG_UNBLOCK, &blocked, NULL) == 0, "unblock SIGUSR2");
	signal(SIGUSR2, SIG_DFL);
	close(p[0]);
	close(p[1]);
}

static size_t convert(const char *to, const char *from, const char *input, size_t length, char *output, size_t room)
{
	iconv_t cd = iconv_open(to, from);
	char *in = (char *)input, *out = output;
	size_t result;

	if (cd == (iconv_t)-1)
		return (size_t)-2;
	result = iconv(cd, &in, &length, &out, &room);
	iconv_close(cd);
	return result == (size_t)-1 ? result : (size_t)(out - output);
}

static void conversions(void)
{
	char out[64];
	iconv_t cd;
	char *in, *at;
	size_t left, room;
	static const char utf8[] = "A\xd0\x87\xf0\x9f\x98\x80";
	static const char utf16[] = "\x00" "A" "\x04\x07" "\xd8\x3d\xde\x00";
	static const char marked_le[] = "\xff\xfe" "A\x00" "\x07\x04";

	check(convert("UTF-16BE", "UTF-8", utf8, 7, out, sizeof out) == 8 && memcmp(out, utf16, 8) == 0,
	      "iconv UTF-8 to UTF-16 with a surrogate pair");
	check(convert("utf-8", "UTF-16", utf16, 8, out, sizeof out) == 7 && memcmp(out, utf8, 7) == 0,
	      "iconv UTF-16 to UTF-8");
	check(convert("UTF-8", "UTF-16", marked_le, 6, out, sizeof out) == 3 && memcmp(out, "A\xd0\x87", 3) == 0,
	      "iconv follows a little-endian byte order mark");
	check(convert("UTF-8", "LATIN1", "caf\xe9", 4, out, sizeof out) == 5 && memcmp(out, "caf\xc3\xa9", 5) == 0,
	      "iconv Latin-1 to UTF-8");
	check(convert("UTF-32LE", "UTF-8", "\xf0\x9f\x98\x80", 4, out, sizeof out) == 4 &&
	              memcmp(out, "\x00\xf6\x01\x00", 4) == 0,
	      "iconv UTF-8 to UTF-32LE");
	errno = 0;
	check(convert("UTF-16", "UTF-8", "\xc0\xaf", 2, out, sizeof out) == (size_t)-1 && errno == EILSEQ,
	      "iconv rejects overlong UTF-8");
	errno = 0;
	check(convert("UTF-16", "UTF-8", "\xe2\x82", 2, out, sizeof out) == (size_t)-1 && errno == EINVAL,
	      "iconv reports cut input");
	errno = 0;
	check(convert("UTF-16", "UTF-8", "AB", 2, out, 3) == (size_t)-1 && errno == E2BIG, "iconv reports a full output");
	errno = 0;
	check(iconv_open("UTF-8", "KOI8-U") == (iconv_t)-1 && errno == EINVAL, "iconv_open rejects unknown sets");
	cd = iconv_open("ISO-8859-1", "UTF-8");
	in = "\xd0\x87!";
	left = 3;
	at = out;
	room = sizeof out;
	check(iconv(cd, &in, &left, &at, &room) == 1 && left == 0 && at - out == 2 && memcmp(out, "?!", 2) == 0,
	      "iconv counts a character Latin-1 cannot hold");
	check(iconv(cd, NULL, NULL, NULL, NULL) == 0 && iconv_close(cd) == 0, "iconv reset and close");
}

static void floating_environment(void)
{
	volatile double zero = 0.0, one = 1.0, three = 3.0;
	volatile double result;
	fenv_t saved;
	fexcept_t flags;

	check(feclearexcept(FE_ALL_EXCEPT) == 0 && fetestexcept(FE_ALL_EXCEPT) == 0, "feclearexcept");
	result = one / zero;
	check(isinf(result) && fetestexcept(FE_DIVBYZERO), "division by zero raises FE_DIVBYZERO");
	result = one / three;
	check(fetestexcept(FE_INEXACT), "one third raises FE_INEXACT");
	check(fegetexceptflag(&flags, FE_DIVBYZERO) == 0 && feclearexcept(FE_DIVBYZERO) == 0 &&
	              !fetestexcept(FE_DIVBYZERO) && fesetexceptflag(&flags, FE_DIVBYZERO) == 0 &&
	              fetestexcept(FE_DIVBYZERO),
	      "fegetexceptflag and fesetexceptflag");
	check(feraiseexcept(FE_OVERFLOW) == 0 && fetestexcept(FE_OVERFLOW), "feraiseexcept");
	check(fegetround() == FE_TONEAREST, "rounding to nearest by default");
	check(fesetround(FE_UPWARD) == 0 && fegetround() == FE_UPWARD && one / three > 0.3333333333333333,
	      "rounding upward");
	check(fesetround(FE_DOWNWARD) == 0 && one / three < 0.33333333333333337, "rounding downward");
	check(fesetround(FE_TOWARDZERO) == 0 && fegetround() == FE_TOWARDZERO, "rounding toward zero");
	check(fesetround(-12345) != 0 && fegetround() == FE_TOWARDZERO, "unknown rounding mode refused");
	check(feholdexcept(&saved) == 0 && fetestexcept(FE_ALL_EXCEPT) == 0, "feholdexcept clears flags");
	result = one / zero;
	check(feupdateenv(&saved) == 0 && fegetround() == FE_TOWARDZERO && fetestexcept(FE_DIVBYZERO | FE_OVERFLOW) ==
	                                                                         (FE_DIVBYZERO | FE_OVERFLOW),
	      "feupdateenv merges flags");
	check(fesetenv(FE_DFL_ENV) == 0 && fegetround() == FE_TONEAREST && fetestexcept(FE_ALL_EXCEPT) == 0,
	      "fesetenv to the default environment");
	(void)result;
}

static void event_queues(void)
{
	struct kevent change[3], got[4];
	struct timespec none = {0, 0}, second = {1, 0};
	int kq = kqueue(), copy, p[2], n, ticks = 0, i;
	pthread_t thread;

	check(kq >= 0 && pipe(p) == 0, "kqueue and pipe");
	EV_SET(&change[0], p[0], EVFILT_READ, EV_ADD, 0, 0, (void *)0x1234);
	check(kevent(kq, change, 1, NULL, 0, NULL) == 0, "kevent add read");
	check(kevent(kq, NULL, 0, got, 4, &none) == 0, "kevent nothing ready");
	check(write(p[1], "k", 1) == 1, "write to pipe");
	n = kevent(kq, NULL, 0, got, 4, &second);
	check(n == 1 && (int)got[0].ident == p[0] && got[0].filter == EVFILT_READ && got[0].udata == (void *)0x1234,
	    "kevent reports readable");
	close(p[1]);
	n = kevent(kq, NULL, 0, got, 4, &none);
	check(n == 1 && (got[0].flags & EV_EOF), "kevent reports EOF");
	EV_SET(&change[0], p[0], EVFILT_READ, EV_DELETE, 0, 0, NULL);
	EV_SET(&change[1], 999, EVFILT_READ, EV_ADD | EV_RECEIPT, 0, 0, NULL);
	EV_SET(&change[2], 1, EVFILT_TIMER, EV_ADD | EV_RECEIPT, NOTE_MSECONDS, 10, NULL);
	n = kevent(kq, change, 3, got, 4, &none);
	check(n == 2 && (got[0].flags & EV_ERROR) && got[0].data == EBADF && got[1].data == 0, "EV_RECEIPT errors");
	for (i = 0; i < 3; i++) {
		n = kevent(kq, NULL, 0, got, 4, &second);
		if (n == 1 && got[0].filter == EVFILT_TIMER && got[0].data >= 1)
			ticks++;
	}
	check(ticks == 3, "periodic timer");
	EV_SET(&change[0], 1, EVFILT_TIMER, EV_DELETE, 0, 0, NULL);
	EV_SET(&change[1], 2, EVFILT_TIMER, EV_ADD | EV_ONESHOT, NOTE_USECONDS, 5000, NULL);
	check(kevent(kq, change, 2, NULL, 0, NULL) == 0, "replace timers");
	n = kevent(kq, NULL, 0, got, 4, &second);
	check(n == 1 && got[0].ident == 2 && kevent(kq, NULL, 0, got, 4, &none) == 0, "one-shot timer");
	signal(SIGUSR2, SIG_IGN);
	EV_SET(&change[0], SIGUSR2, EVFILT_SIGNAL, EV_ADD, 0, 0, NULL);
	check(kevent(kq, change, 1, NULL, 0, NULL) == 0, "kevent add signal");
	signal(SIGUSR2, count);
	raise(SIGUSR2);
	raise(SIGUSR2);
	n = kevent(kq, NULL, 0, got, 4, &none);
	check(n == 1 && got[0].filter == EVFILT_SIGNAL && got[0].data == 2, "signal counted");
	signal(SIGUSR2, SIG_DFL);
	EV_SET(&change[0], SIGUSR2, EVFILT_SIGNAL, EV_DELETE, 0, 0, NULL);
	EV_SET(&change[1], 7, EVFILT_USER, EV_ADD | EV_CLEAR, 0, 0, NULL);
	check(kevent(kq, change, 2, NULL, 0, NULL) == 0, "kevent add user");
	kq_for_thread = kq;
	check(pthread_create(&thread, NULL, trigger_later, NULL) == 0, "trigger thread");
	n = kevent(kq, NULL, 0, got, 4, &second);
	pthread_join(thread, NULL);
	check(n == 1 && got[0].filter == EVFILT_USER && (got[0].fflags & 0x5) == 0x5, "user event wakes a waiter");
	check(kevent(kq, NULL, 0, got, 4, &none) == 0, "EV_CLEAR resets the user event");
	copy = dup(kq);
	EV_SET(&change[0], 7, EVFILT_USER, 0, NOTE_TRIGGER, 0, NULL);
	check(copy >= 0 && kevent(copy, change, 1, got, 4, &none) == 1, "dup shares the queue");
	close(kq);
	check(kevent(copy, NULL, 0, got, 4, &none) == 0, "queue lives while a copy is open");
	close(copy);
	check(kevent(copy, NULL, 0, got, 4, &none) == -1 && errno == EBADF, "closed queue");
	EV_SET(&change[0], 0, 42, EV_ADD, 0, 0, NULL);
	kq = kqueue();
	check(kevent(kq, change, 1, NULL, 0, NULL) == -1 && errno == EINVAL, "unknown filter");
	close(kq);
	close(p[0]);
}

static void edge_triggered_events(void)
{
	struct kevent change[2], got[4];
	struct timespec none = {0, 0}, second = {1, 0};
	int kq = kqueue(), p[2];
	char data[8], chunk[1024] = {0};

	check(kq >= 0 && pipe2(p, O_CLOEXEC | O_NONBLOCK) == 0, "kqueue and a non-blocking pipe");
	check((fcntl(p[0], F_GETFL) & O_NONBLOCK) && (fcntl(p[1], F_GETFL) & O_NONBLOCK), "pipe2 sets O_NONBLOCK");
	check(read(p[0], data, 1) == -1 && errno == EAGAIN, "an empty non-blocking pipe");
	EV_SET(&change[0], p[0], EVFILT_READ, EV_ADD | EV_CLEAR, 0, 0, NULL);
	EV_SET(&change[1], p[1], EVFILT_WRITE, EV_ADD | EV_CLEAR, 0, 0, NULL);
	check(kevent(kq, change, 2, got, 4, &none) == 1 && got[0].filter == EVFILT_WRITE, "the write edge comes first");
	check(kevent(kq, NULL, 0, got, 4, &none) == 0, "the write edge is reported once");
	check(write(p[1], "abcd", 4) == 4, "fill the pipe");
	check(kevent(kq, NULL, 0, got, 4, &second) == 1 && got[0].filter == EVFILT_READ, "the read edge");
	check(kevent(kq, NULL, 0, got, 4, &none) == 0, "the read edge is reported once");
	check(read(p[0], data, 2) == 2 && kevent(kq, NULL, 0, got, 4, &none) == 0, "a full read keeps the edge quiet");
	check(read(p[0], data, sizeof(data)) == 2, "a short read drains the pipe");
	check(kevent(kq, NULL, 0, got, 4, &none) == 0, "nothing after draining");
	check(write(p[1], "e", 1) == 1 && kevent(kq, NULL, 0, got, 4, &second) == 1 && got[0].filter == EVFILT_READ,
	    "new data makes a new edge");
	while (write(p[1], chunk, sizeof(chunk)) > 0) {
	}
	check(errno == EAGAIN && kevent(kq, NULL, 0, got, 4, &none) == 0, "a full pipe is not writable");
	while (read(p[0], chunk, sizeof(chunk)) > 0) {
	}
	check(kevent(kq, NULL, 0, got, 4, &second) == 1 && got[0].filter == EVFILT_WRITE, "room makes a new write edge");
	EV_SET(&change[0], p[1], EVFILT_WRITE, EV_ADD | EV_CLEAR, 0, 0, NULL);
	check(kevent(kq, change, 1, got, 4, &none) == 1, "adding a note again rearms it");
	close(p[0]);
	close(p[1]);
	close(kq);
}

static void peer_identity(void)
{
	int pair[2];
	uid_t uid = 77;
	gid_t gid = 77;

	check(socketpair(AF_UNIX, SOCK_STREAM, 0, pair) == 0, "socketpair for the peer identity");
	check(getpeereid(pair[0], &uid, &gid) == 0 && uid == geteuid() && gid == getegid(), "getpeereid");
	close(pair[0]);
	close(pair[1]);
	check(getpeereid(STDOUT_FILENO, &uid, &gid) == -1, "getpeereid of something else");
}

static void random_sources(void)
{
	unsigned char bytes[300] = {0}, zero[300] = {0};
	int name[2] = {CTL_KERN, KERN_ARND};
	size_t length = 32;

	check(getrandom(bytes, sizeof(bytes), 0) == sizeof(bytes) && memcmp(bytes, zero, sizeof(bytes)) != 0, "getrandom");
	check(getrandom(bytes, 1, 0x100) == -1 && errno == EINVAL, "getrandom rejects unknown flags");
	memset(bytes, 0, sizeof(bytes));
	check(sysctl(name, 2, bytes, &length, NULL, 0) == 0 && length == 32 && memcmp(bytes, zero, 32) != 0 &&
	          memcmp(bytes + 32, zero, 32) == 0,
	    "KERN_ARND fills exactly what was asked");
}

static void link_times(void)
{
	struct timeval times[2] = {{1000, 0}, {2000, 0}};
	struct stat link, target;

	unlink("/tmp/time-link");
	check(symlink("/etc/hxinit.conf", "/tmp/time-link") == 0 && lutimes("/tmp/time-link", times) == 0, "lutimes");
	check(lstat("/tmp/time-link", &link) == 0 && link.st_mtime == 2000, "the link has the new time");
	check(stat("/tmp/time-link", &target) == 0 && target.st_mtime != 2000, "the target keeps its time");
	unlink("/tmp/time-link");
}

static void memory_streams(void)
{
	char *text = NULL;
	size_t size = 1;
	FILE *f = open_memstream(&text, &size);
	check(f != NULL && text != NULL && size == 0, "open_memstream starts empty");
	check(fprintf(f, "%s %d", "wayland", 42) == 10 && fflush(f) == 0, "print into a memory stream");
	check(size == 10 && strcmp(text, "wayland 42") == 0, "fflush publishes the text");
	for (int i = 0; i < 1000; i++)
		fputs("0123456789", f);
	check(fclose(f) == 0 && size == 10010 && text[size] == '\0', "the memory stream grows and closes");
	free(text);
}

static int lines_longer_than_the_buffer(void)
{
	static char written[10000], read_back[10002];
	char *got = NULL;
	size_t capacity = 0;
	FILE *f = fopen("/tmp/long-line", "w+");
	int held;

	if (f == NULL)
		return 0;
	memset(written, 'x', sizeof written - 1);
	written[sizeof written - 1] = '\n';
	held = fwrite(written, 1, 100, f) == 100 && fwrite(written + 100, 1, sizeof written - 100, f) == sizeof written - 100 &&
	       fwrite(written, 1, sizeof written, f) == sizeof written && fputs("tail", f) >= 0;
	rewind(f);
	held = held && fgets(read_back, sizeof read_back, f) == read_back && strlen(read_back) == sizeof written &&
	       memcmp(read_back, written, sizeof written) == 0;
	held = held && getline(&got, &capacity, f) == sizeof written && memcmp(got, written, sizeof written) == 0;
	held = held && fgets(read_back, 3, f) == read_back && strcmp(read_back, "ta") == 0 &&
	       getdelim(&got, &capacity, 'l', f) == 2 && strcmp(got, "il") == 0;
	free(got);
	fclose(f);
	unlink("/tmp/long-line");
	return held;
}

static int long_needles_agree_with_a_plain_search(void)
{
	char hay[256], needle[40];
	unsigned seed = 7;
	int round, i;

	for (round = 0; round < 4000; round++) {
		size_t length = 9 + seed % 20, unit = 1 + seed % 5, at, size = sizeof hay;
		const char *expected = NULL;

		for (i = 0; i < (int)size; i++) {
			seed = seed * 1103515245u + 12345u;
			hay[i] = (seed >> 16) % 7 ? 'a' : 'b';
		}
		for (i = 0; i < (int)length; i++)
			needle[i] = (size_t)i % unit == unit - 1 ? 'b' : 'a';
		if (round % 3 == 0)
			memcpy(hay + seed % (size - length), needle, length);
		for (at = 0; at + length <= size && expected == NULL; at++)
			if (memcmp(hay + at, needle, length) == 0)
				expected = hay + at;
		if (memmem(hay, size, needle, length) != expected)
			return 0;
	}
	return 1;
}

static void streams(void)
{
	FILE *f = fopen("/tmp/stream", "w+");
	char line[32], *got = NULL;
	size_t capacity = 0;
	int i;

	check(f != NULL, "fopen w+");
	for (i = 0; i < 1000; i++)
		fprintf(f, "line %d\n", i);
	check(ftell(f) == 8890, "ftell after writing");
	rewind(f);
	check(fgets(line, sizeof(line), f) != NULL && strcmp(line, "line 0\n") == 0, "fgets");
	check(fgetc(f) == 'l' && ungetc('L', f) == 'L' && fgetc(f) == 'L', "fgetc and ungetc");
	check(fseek(f, -9, SEEK_END) == 0 && getline(&got, &capacity, f) == 9 && strcmp(got, "line 999\n") == 0, "getline");
	check(getline(&got, &capacity, f) == -1 && feof(f), "end of file");
	clearerr(f);
	check(!feof(f), "clearerr");
	check(lines_longer_than_the_buffer(), "lines longer than the buffer");
	free(got);
	check(fclose(f) == 0, "fclose");
	f = fopen("/tmp/stream", "r");
	check(f != NULL && fread(line, 1, 5, f) == 5 && memcmp(line, "line ", 5) == 0, "fread");
	check(fclose(f) == 0 && remove("/tmp/stream") == 0, "remove");
	check(fopen("/tmp/stream", "r") == NULL && errno == ENOENT, "fopen of a missing file");
	check(fopen("/tmp/x", "q") == NULL && errno == EINVAL, "bad mode");
	f = fdopen(dup(STDOUT_FILENO), "w");
	check(f != NULL && fprintf(f, "hxlibc-test: through fdopen\n") == 28 && fclose(f) == 0, "fdopen");
}

static void metadata(void)
{
	struct stat st;
	DIR *dir;
	struct dirent *e;
	int fd, saw_tmp = 0, saw_etc = 0, entries = 0;

	check(stat("/etc/hxinit.conf", &st) == 0 && S_ISREG(st.st_mode) && st.st_size > 0, "stat of a file");
	check(stat("/tmp", &st) == 0 && S_ISDIR(st.st_mode) && (st.st_mode & 07777) == 01777, "stat of /tmp");
	check(stat("/dev/null", &st) == 0 && S_ISCHR(st.st_mode), "stat of /dev/null");
	check(stat("/nope", &st) == -1 && errno == ENOENT, "stat of a missing file");
	fd = open("/tmp/meta", O_WRONLY | O_CREAT, 0640);
	check(fd >= 0 && write(fd, "12345", 5) == 5, "create");
	check(fstat(fd, &st) == 0 && st.st_size == 5 && (st.st_mode & 0777) == 0640 && st.st_nlink == 1, "fstat");
	check(fstatat(AT_FDCWD, "tmp/meta", &st, 0) == 0 && st.st_size == 5, "fstatat");
	check(close(fd) == 0 && unlink("/tmp/meta") == 0, "clean up");
	{
		int p[2];

		check(pipe(p) == 0 && fstat(p[0], &st) == 0 && S_ISFIFO(st.st_mode), "fstat of a pipe");
		close(p[0]);
		close(p[1]);
	}
	dir = opendir("/");
	check(dir != NULL, "opendir");
	while (dir && (e = readdir(dir)) != NULL) {
		entries++;
		saw_tmp |= strcmp(e->d_name, "tmp") == 0 && e->d_type == DT_DIR;
		saw_etc |= strcmp(e->d_name, "etc") == 0 && e->d_type == DT_DIR;
	}
	check(saw_tmp && saw_etc && entries >= 6, "readdir lists the root");
	rewinddir(dir);
	e = readdir(dir);
	check(e != NULL && strcmp(e->d_name, ".") == 0, "rewinddir");
	check(dirfd(dir) >= 0 && closedir(dir) == 0, "closedir");
	check(opendir("/etc/hxinit.conf") == NULL && errno == ENOTDIR, "opendir of a file");
}

static void symbolic_links(void)
{
	struct stat st;
	char buf[64], resolved[256], start[256];
	DIR *dir;
	struct dirent *e;
	int fd, saw_link = 0;

	check(getcwd(start, sizeof start) != NULL, "remember the working directory");
	check(mkdir("/tmp/links", 0755) == 0 && chdir("/tmp/links") == 0, "enter /tmp/links");
	check(symlink("data", "alias") == 0, "symlink");
	fd = open("alias", O_WRONLY | O_CREAT, 0644);
	check(fd >= 0 && write(fd, "abc", 3) == 3 && close(fd) == 0, "create through a dangling symlink");
	check(stat("alias", &st) == 0 && S_ISREG(st.st_mode) && st.st_size == 3, "stat follows");
	check(lstat("alias", &st) == 0 && S_ISLNK(st.st_mode) && st.st_size == 4, "lstat");
	check(fstatat(AT_FDCWD, "alias", &st, AT_SYMLINK_NOFOLLOW) == 0 && S_ISLNK(st.st_mode), "fstatat nofollow");
	memset(buf, 0, sizeof buf);
	check(readlink("alias", buf, sizeof buf) == 4 && memcmp(buf, "data", 4) == 0, "readlink");
	check(readlink("alias", buf, 2) == 2 && memcmp(buf, "da", 2) == 0, "readlink truncates");
	check(readlink("data", buf, sizeof buf) == -1 && errno == EINVAL, "readlink of a file");
	check(open("alias", O_RDONLY | O_NOFOLLOW) == -1 && errno == ELOOP, "O_NOFOLLOW");
	check(symlink("alias", "alias") == -1 && errno == EEXIST, "symlink over a name");
	check(symlink("/tmp/links", "/tmp/links-dir") == 0, "directory symlink");
	check(realpath("/tmp/links-dir/alias", resolved) != NULL && strcmp(resolved, "/tmp/links/data") == 0,
	      "realpath resolves links");
	check(realpath("/tmp/links-dir/../links-dir/./alias", resolved) != NULL &&
		      strcmp(resolved, "/tmp/links/data") == 0,
	      "realpath with dot-dot");
	check(chdir("/tmp/links-dir") == 0 && getcwd(buf, sizeof buf) != NULL && strcmp(buf, "/tmp/links") == 0,
	      "getcwd is physical");
	check(symlink("loop", "loop") == 0 && stat("loop", &st) == -1 && errno == ELOOP, "ELOOP");
	check(lchown("alias", 1000, -1) == 0 && lstat("alias", &st) == 0 && st.st_uid == 1000, "lchown");
	check(stat("alias", &st) == 0 && st.st_uid == 0, "lchown leaves the target");
	check(fchmodat(AT_FDCWD, "alias", 0600, AT_SYMLINK_NOFOLLOW) == -1 && errno == EOPNOTSUPP, "lchmod");
	check(link("alias", "hard") == 0 && lstat("hard", &st) == 0 && S_ISREG(st.st_mode), "link follows");
	check(linkat(AT_FDCWD, "alias", AT_FDCWD, "hard-link", 0) == 0 && lstat("hard-link", &st) == 0 &&
		      S_ISLNK(st.st_mode),
	      "linkat without AT_SYMLINK_FOLLOW");
	dir = opendir(".");
	while (dir && (e = readdir(dir)) != NULL)
		saw_link |= strcmp(e->d_name, "alias") == 0 && e->d_type == DT_LNK;
	check(dir != NULL && closedir(dir) == 0 && saw_link, "readdir reports DT_LNK");
	check(unlink("alias") == 0 && stat("data", &st) == 0, "unlink removes only the link");
	check(unlink("loop") == 0 && unlink("hard") == 0 && unlink("hard-link") == 0 && unlink("data") == 0,
	      "clean up files");
	check(chdir(start) == 0 && unlink("/tmp/links-dir") == 0 && rmdir("/tmp/links") == 0, "clean up directories");
}

static void terminal(void)
{
	struct termios saved, t, raw;
	struct winsize size, again;
	int p[2], fd;

	check(isatty(STDIN_FILENO) == 1 && isatty(STDOUT_FILENO) == 1, "stdio is a terminal");
	check(pipe(p) == 0 && isatty(p[0]) == 0 && errno == ENOTTY, "a pipe is not a terminal");
	check(tcgetattr(p[1], &t) == -1 && errno == ENOTTY, "tcgetattr of a pipe");
	close(p[0]);
	close(p[1]);
	fd = open("/etc/hxinit.conf", O_RDONLY);
	check(fd >= 0 && isatty(fd) == 0 && errno == ENOTTY && close(fd) == 0, "a file is not a terminal");
	check(isatty(99) == 0 && errno == EBADF, "isatty of a bad descriptor");
	check(tcgetattr(STDIN_FILENO, &saved) == 0, "tcgetattr");
	check((saved.c_lflag & (ICANON | ECHO | ISIG)) == (ICANON | ECHO | ISIG), "canonical with echo");
	check((saved.c_iflag & ICRNL) && (saved.c_oflag & (OPOST | ONLCR)) == (OPOST | ONLCR), "newline mapping");
	check(saved.c_cc[VEOF] == 4 && saved.c_cc[VERASE] == 0x7f && saved.c_cc[VINTR] == 3, "control characters");
	check(cfgetospeed(&saved) == B38400, "speed");
	check(tcgetwinsize(STDOUT_FILENO, &size) == 0 && size.ws_row >= 24 && size.ws_col >= 80, "tcgetwinsize");
	check(ioctl(STDOUT_FILENO, TIOCGWINSZ, &again) == 0 && again.ws_row == size.ws_row &&
		  again.ws_col == size.ws_col, "ioctl TIOCGWINSZ");
	t = saved;
	t.c_lflag &= ~ECHO;
	check(tcsetattr(STDIN_FILENO, TCSANOW, &t) == 0 && tcgetattr(STDIN_FILENO, &t) == 0 && !(t.c_lflag & ECHO),
	      "tcsetattr turns echo off");
	check(tcsetattr(STDIN_FILENO, 7, &saved) == -1 && errno == EINVAL, "bad action");
	check(tcsetattr(STDIN_FILENO, TCSANOW, &saved) == 0 && tcgetattr(STDIN_FILENO, &t) == 0 &&
		  t.c_lflag == saved.c_lflag, "attributes restored");
	raw = saved;
	cfmakeraw(&raw);
	check(!(raw.c_lflag & (ICANON | ECHO | ISIG)) && !(raw.c_oflag & OPOST) && raw.c_cc[VMIN] == 1, "cfmakeraw");
	check(ioctl(STDOUT_FILENO, 0x1234) == -1 && errno == ENOTTY, "unknown ioctl");
}

static void pseudo_terminal(void)
{
	struct winsize wanted = {30, 100, 0, 0}, got;
	struct stat st;
	char name[32], path[32], buf[16];
	int master, slave, other;

	check(openpty(&master, &slave, name, NULL, NULL) == 0, "openpty");
	check(strncmp(name, "/dev/pts/", 9) == 0 && strcmp(ptsname(master), name) == 0, "ptsname");
	check(ptsname_r(master, path, 4) == ERANGE, "ptsname_r of a short buffer");
	check(stat(name, &st) == 0 && S_ISCHR(st.st_mode), "the slave is in /dev/pts");
	check(isatty(slave) == 1 && isatty(master) == 1, "both sides are terminals");
	check(write(master, "hi\n", 3) == 3 && read(slave, buf, sizeof(buf)) == 3 && memcmp(buf, "hi\n", 3) == 0,
	      "the slave reads a typed line");
	check(read(master, buf, sizeof(buf)) == 4 && memcmp(buf, "hi\r\n", 4) == 0, "the master reads the echo");
	check(write(slave, "ok\n", 3) == 3 && read(master, buf, sizeof(buf)) == 4 && memcmp(buf, "ok\r\n", 4) == 0,
	      "the master reads output");
	check(ioctl(master, TIOCSWINSZ, &wanted) == 0 && tcgetwinsize(slave, &got) == 0 && got.ws_row == 30 &&
		  got.ws_col == 100, "TIOCSWINSZ");
	other = posix_openpt(O_RDWR | O_NOCTTY);
	check(other >= 0 && grantpt(other) == 0 && unlockpt(other) == 0 && strcmp(ptsname(other), name) != 0,
	      "posix_openpt gives another pair");
	close(other);
	close(master);
	check(read(slave, buf, sizeof(buf)) == 0, "the slave reads end of file after hangup");
	close(slave);
	check(stat(name, &st) == -1 && errno == ENOENT, "a closed pair leaves /dev/pts");
}

static int count_name(const char *dir, const char *name)
{
	struct dirent *e;
	DIR *d = opendir(dir);
	int seen = 0;

	if (d == NULL)
		return -1;
	while ((e = readdir(d)) != NULL)
		seen += strcmp(e->d_name, name) == 0;
	closedir(d);
	return seen;
}

static void writable_root(void)
{
	char buf[64], first[16];
	struct stat before, after;
	int fd;

	fd = open("/usr/hxlibc-new", O_CREAT | O_WRONLY | O_EXCL, 0644);
	check(fd >= 0 && write(fd, "layer", 5) == 5 && close(fd) == 0, "create a file in /usr");
	fd = open("/usr/hxlibc-new", O_RDONLY);
	check(fd >= 0 && read(fd, buf, sizeof(buf)) == 5 && memcmp(buf, "layer", 5) == 0 && close(fd) == 0,
	      "read it back");
	check(count_name("/usr", "hxlibc-new") == 1 && count_name("/usr", "share") == 1, "/usr lists both layers");
	check(unlink("/usr/hxlibc-new") == 0 && access("/usr/hxlibc-new", F_OK) == -1 && errno == ENOENT,
	      "unlink the new file");
	check(stat("/etc/profile", &before) == 0, "stat a file of the initrd");
	fd = open("/etc/profile", O_RDONLY);
	check(fd >= 0 && read(fd, first, sizeof(first)) == sizeof(first) && close(fd) == 0, "read its start");
	fd = open("/etc/profile", O_WRONLY | O_APPEND);
	check(fd >= 0 && write(fd, "\n", 1) == 1 && close(fd) == 0, "append to it");
	fd = open("/etc/profile", O_RDONLY);
	check(stat("/etc/profile", &after) == 0 && after.st_size == before.st_size + 1 && fd >= 0 &&
		  read(fd, buf, sizeof(first)) == sizeof(first) && memcmp(buf, first, sizeof(first)) == 0 &&
		  close(fd) == 0, "the copy keeps the old content");
	check(truncate("/etc/profile", before.st_size) == 0, "truncate it back");
	check(rename("/etc/profile", "/etc/profile.saved") == 0 && access("/etc/profile", F_OK) == -1 &&
		  count_name("/etc", "profile") == 0 && count_name("/etc", "profile.saved") == 1,
	      "rename hides the initrd name");
	check(rename("/etc/profile.saved", "/etc/profile") == 0 && count_name("/etc", "profile") == 1,
	      "rename back");
	check(mkdir("/usr/hxlibc-dir", 0755) == 0 && rmdir("/usr/hxlibc-dir") == 0, "mkdir and rmdir in /usr");
	check(rename("/usr/share", "/usr/shared") == -1 && errno == EXDEV, "an initrd directory cannot move");
	check(rmdir("/usr") == -1 && errno == ENOTEMPTY, "a merged directory is not empty");
}

static long elapsed_ns(const struct timespec *from, const struct timespec *to)
{
	return (to->tv_sec - from->tv_sec) * 1000000000L + (to->tv_nsec - from->tv_nsec);
}

static int stamps(const char *expected, const char *format, time_t when)
{
	char out[128];
	struct tm tm;
	size_t len;

	if (gmtime_r(&when, &tm) == NULL)
		return 0;
	len = strftime(out, sizeof(out), format, &tm);
	if (len == strlen(expected) && strcmp(out, expected) == 0)
		return 1;
	say("  strftime \"");
	say(format);
	say("\" gave \"");
	say(out);
	say("\"\n");
	return 0;
}

static void times(void)
{
	struct timespec a, b, res, nap = { 0, 30000000 }, deadline;
	struct timeval tv;
	struct tm tm, *shared;
	char text[64], small[4];
	time_t t, epoch = 0, before_epoch = -1, leap_day = 951782400, march = 1709298309;

	check(clock_gettime(CLOCK_MONOTONIC, &a) == 0 && clock_gettime(CLOCK_MONOTONIC, &b) == 0 &&
		  elapsed_ns(&a, &b) >= 0, "monotonic clock");
	check(clock_getres(CLOCK_MONOTONIC, &res) == 0 && res.tv_sec == 0 && res.tv_nsec > 0 &&
		  res.tv_nsec <= 1000000, "clock resolution");
	check(clock_gettime(CLOCK_REALTIME, &a) == 0 && a.tv_sec > 1700000000 && a.tv_nsec < 1000000000,
	      "real time comes from the RTC");
	t = time(NULL);
	check(t >= a.tv_sec && t - a.tv_sec < 5, "time");
	check(gettimeofday(&tv, NULL) == 0 && tv.tv_sec >= a.tv_sec && tv.tv_usec < 1000000, "gettimeofday");
	check(timespec_get(&b, TIME_UTC) == TIME_UTC && b.tv_sec >= a.tv_sec, "timespec_get");
	check(clock_gettime(99, &a) == -1 && errno == EINVAL, "unknown clock");
	check(clock_settime(CLOCK_REALTIME, NULL) == -1 && errno == EFAULT, "clock_settime without a time");
	clock_gettime(CLOCK_MONOTONIC, &a);
	check(nanosleep(&nap, &res) == 0 && res.tv_sec == 0 && res.tv_nsec == 0, "nanosleep");
	clock_gettime(CLOCK_MONOTONIC, &b);
	check(elapsed_ns(&a, &b) >= nap.tv_nsec, "nanosleep sleeps long enough");
	check(usleep(10000) == 0 && sleep(0) == 0, "usleep and sleep");
	check(usleep(1000001) == 0, "usleep past a second");
	nap.tv_nsec = 1000000000;
	check(nanosleep(&nap, NULL) == -1 && errno == EINVAL, "nanosleep refuses a bad interval");
	clock_gettime(CLOCK_MONOTONIC, &deadline);
	deadline.tv_nsec += 20000000;
	if (deadline.tv_nsec >= 1000000000) {
		deadline.tv_sec++;
		deadline.tv_nsec -= 1000000000;
	}
	check(clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &deadline, NULL) == 0 &&
		  clock_gettime(CLOCK_MONOTONIC, &b) == 0 && elapsed_ns(&deadline, &b) >= 0, "absolute sleep");
	clock_gettime(CLOCK_REALTIME, &deadline);
	check(clock_nanosleep(CLOCK_REALTIME, TIMER_ABSTIME, &deadline, NULL) == 0, "past real-time deadline");
	check(clock_nanosleep(15, 0, &deadline, NULL) == EINVAL, "clock_nanosleep reports errors directly");

	check(gmtime_r(&epoch, &tm) == &tm && tm.tm_year == 70 && tm.tm_mon == 0 && tm.tm_mday == 1 &&
		  tm.tm_wday == 4 && tm.tm_yday == 0 && tm.tm_hour == 0, "gmtime of the epoch");
	check(gmtime_r(&before_epoch, &tm) != NULL && tm.tm_year == 69 && tm.tm_mon == 11 && tm.tm_mday == 31 &&
		  tm.tm_hour == 23 && tm.tm_min == 59 && tm.tm_sec == 59 && tm.tm_wday == 3, "gmtime before the epoch");
	shared = gmtime(&leap_day);
	check(shared != NULL && shared->tm_mon == 1 && shared->tm_mday == 29 && shared->tm_yday == 59 &&
		  shared->tm_wday == 2 && strcmp(shared->tm_zone, "UTC") == 0, "gmtime of a leap day");
	memset(&tm, 0, sizeof(tm));
	tm.tm_year = 124;
	tm.tm_mday = 61;
	tm.tm_hour = 13;
	tm.tm_min = 5;
	tm.tm_sec = 9;
	check(timegm(&tm) == march && tm.tm_mon == 2 && tm.tm_mday == 1 && tm.tm_yday == 60 && tm.tm_wday == 5,
	      "timegm normalizes");
	tm.tm_mon = 14;
	tm.tm_mday = 0;
	tm.tm_hour = -1;
	check(mktime(&tm) == 1740697509 && tm.tm_year == 125 && tm.tm_mon == 1 && tm.tm_mday == 27 &&
		  tm.tm_hour == 23, "mktime normalizes negative fields");
	check(difftime(10, 4) == 6.0, "difftime");
	check(stamps("2024-03-01 13:05:09 Fri Friday Mar March 061 5 5  1 24 20 PM 01 UTC +0000 %",
		     "%Y-%m-%d %H:%M:%S %a %A %b %B %j %u %w %e %y %C %p %I %Z %z %%", march),
	      "strftime fields");
	check(stamps("03/01/24 13:05 01:05:09 PM 08 09 1709298309", "%D %R %r %U %W %s", march), "strftime composites");
	check(stamps("Fri Mar  1 13:05:09 2024|03/01/24|13:05:09", "%c|%Ex|%OX", march), "strftime locale forms");
	check(stamps("2020-W53-7 20", "%G-W%V-%u %g", 1609632000), "ISO week of the previous year");
	check(stamps("2025-W01-1", "%G-W%V-%u", 1735516800), "ISO week of the next year");
	gmtime_r(&march, &tm);
	check(strftime(small, sizeof(small), "%Y", &tm) == 0, "strftime without room");
	check(asctime_r(&tm, text) == text && strcmp(text, "Fri Mar  1 13:05:09 2024\n") == 0, "asctime_r");
	check(ctime_r(&epoch, text) == text && strcmp(text, "Thu Jan  1 00:00:00 1970\n") == 0, "ctime_r");
	t = time(NULL);
	if (strftime(text, sizeof(text), "%F %T %Z", gmtime(&t)) > 0)
		printf("hxlibc-test: now %s\n", text);
}

static int raw_keys(void)
{
	struct termios saved, raw;
	unsigned char keys[3];
	int i, ok = 1;

	if (tcgetattr(STDIN_FILENO, &saved) != 0)
		return 1;
	raw = saved;
	cfmakeraw(&raw);
	if (tcsetattr(STDIN_FILENO, TCSAFLUSH, &raw) != 0)
		return 1;
	printf("hxlibc-test: raw ready\n");
	fflush(stdout);
	for (i = 0; i < 3; i++)
		ok &= read(STDIN_FILENO, &keys[i], 1) == 1;
	tcsetattr(STDIN_FILENO, TCSANOW, &saved);
	printf("\nhxlibc-test: raw got %02x %02x %02x\n", keys[0], keys[1], keys[2]);
	return ok ? 0 : 1;
}


static void count(int sig)
{
	caught++;
	last_caught = sig;
}

static siginfo_t last_info;

static void count_info(int sig, siginfo_t *info, void *context)
{
	(void)context;
	caught++;
	last_caught = sig;
	info_code = info->si_code;
	last_info = *info;
}

static void handle(int sig, void (*handler)(int), int flags)
{
	struct sigaction act;

	memset(&act, 0, sizeof(act));
	act.sa_handler = handler;
	act.sa_flags = flags;
	sigemptyset(&act.sa_mask);
	check(sigaction(sig, &act, NULL) == 0, "sigaction");
}

static int catch_signal(void)
{
	handle(SIGUSR1, count, 0);
	if (write(STDOUT_FILENO, "r", 1) != 1)
		return 4;
	while (caught == 0)
		;
	return last_caught == SIGUSR1 ? 3 : 5;
}

static int await_signal(void)
{
	pause();
	return 9;
}

static void signal_sets(void)
{
	sigset_t set;

	check(sigemptyset(&set) == 0 && sigismember(&set, SIGINT) == 0, "empty signal set");
	check(sigaddset(&set, SIGINT) == 0 && sigismember(&set, SIGINT) == 1, "add to a signal set");
	check(sigdelset(&set, SIGINT) == 0 && sigismember(&set, SIGINT) == 0, "delete from a signal set");
	check(sigfillset(&set) == 0 && sigismember(&set, SIGUSR2) == 1, "full signal set");
	check(fails_with(sigaddset(&set, 0), EINVAL) && fails_with(sigaddset(&set, NSIG), EINVAL), "bad signal numbers");
	check(strcmp(strsignal(SIGTERM), "Terminated") == 0, "strsignal");
}

static void local_signals(void)
{
	struct sigaction act, old;
	sigset_t set, pending;
	int p[2];

	caught = 0;
	handle(SIGUSR1, count, 0);
	check(raise(SIGUSR1) == 0 && caught == 1 && last_caught == SIGUSR1, "raise runs the handler");
	check(kill(getpid(), SIGUSR1) == 0 && caught == 2, "kill of itself runs the handler");
	check(kill(getpid(), 0) == 0, "kill with signal 0 checks the process");
	check(fails_with(kill(999999, SIGTERM), ESRCH), "kill of a missing process");
	memset(&act, 0, sizeof(act));
	check(fails_with(sigaction(SIGKILL, &act, NULL), EINVAL), "SIGKILL cannot be caught");
	act.sa_sigaction = count_info;
	act.sa_flags = SA_SIGINFO | SA_RESETHAND;
	sigemptyset(&act.sa_mask);
	check(sigaction(SIGUSR2, &act, NULL) == 0, "sigaction with SA_SIGINFO");
	check(raise(SIGUSR2) == 0 && caught == 3 && info_code == SI_USER, "siginfo reaches the handler");
	check(last_info.si_pid == getpid() && last_info.si_uid == getuid(), "raise names this process as the sender");
	check(sigaction(SIGUSR2, NULL, &old) == 0 && old.sa_handler == SIG_DFL, "SA_RESETHAND restores SIG_DFL");

	handle(SIGUSR2, SIG_IGN, 0);
	check(raise(SIGUSR2) == 0 && caught == 3, "ignored signal");

	sigemptyset(&set);
	sigaddset(&set, SIGUSR1);
	check(sigprocmask(SIG_BLOCK, &set, NULL) == 0, "block SIGUSR1");
	check(raise(SIGUSR1) == 0 && caught == 3, "blocked signal waits");
	check(sigpending(&pending) == 0 && sigismember(&pending, SIGUSR1) == 1, "blocked signal is pending");
	check(sigprocmask(SIG_UNBLOCK, &set, NULL) == 0 && caught == 4, "unblocking delivers it");
	check(sigpending(&pending) == 0 && sigismember(&pending, SIGUSR1) == 0, "nothing pending after delivery");

	handle(SIGPIPE, count, 0);
	check(pipe(p) == 0 && close(p[0]) == 0, "pipe without a reader");
	check(fails_with(write(p[1], "x", 1), EPIPE) && caught == 5 && last_caught == SIGPIPE, "SIGPIPE on a broken pipe");
	check(close(p[1]) == 0, "close the writer");
	handle(SIGPIPE, SIG_DFL, 0);
	handle(SIGUSR1, SIG_DFL, 0);
	handle(SIGUSR2, SIG_DFL, 0);
}

static void timed_signals(void)
{
	struct timespec nap = {5, 0}, left = {0, 0};
	sigset_t none;

	caught = 0;
	handle(SIGALRM, count, 0);
	check(alarm(1) == 0, "alarm armed");
	check(alarm(1) == 1, "alarm reports the time left");
	check(fails_with(pause(), EINTR) && caught == 1 && last_caught == SIGALRM, "pause ends with SIGALRM");
	check(alarm(1) == 0, "alarm armed again");
	check(fails_with(nanosleep(&nap, &left), EINTR) && caught == 2, "nanosleep interrupted");
	check(left.tv_sec >= 3 && left.tv_sec <= 4, "nanosleep reports the time left");
	check(alarm(2) == 0 && alarm(0) >= 1, "alarm cancelled");
	sigemptyset(&none);
	check(sigprocmask(SIG_SETMASK, NULL, &none) == 0 && sigismember(&none, SIGALRM) == 0, "mask restored");
	handle(SIGALRM, SIG_DFL, 0);
}

static void child_signals(void)
{
	char *catcher[] = {SELF, "catch", NULL};
	char *waiter[] = {SELF, "pause", NULL};
	char *aborter[] = {SELF, "abort", NULL};
	char *exit7[] = {SELF, "exit", "7", NULL};
	posix_spawn_file_actions_t actions;
	sigset_t set, none;
	int status = -1, p[2];
	pid_t pid;
	char ready;

	check(pipe2(p, O_CLOEXEC) == 0, "pipe for readiness");
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_adddup2(&actions, p[1], STDOUT_FILENO);
	check(posix_spawn(&pid, SELF, &actions, NULL, catcher, environ) == 0, "spawn a catcher");
	posix_spawn_file_actions_destroy(&actions);
	check(close(p[1]) == 0 && read(p[0], &ready, 1) == 1, "catcher is ready");
	check(kill(pid, SIGUSR1) == 0, "signal a running child");
	check(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 3, "handler ran in the child");
	check(close(p[0]) == 0, "close the readiness pipe");

	check(posix_spawn(&pid, SELF, NULL, NULL, waiter, environ) == 0, "spawn a waiter");
	caught = 0;
	handle(SIGALRM, count, 0);
	alarm(1);
	check(fails_with(waitpid(pid, &status, 0), EINTR) && caught == 1, "waitpid interrupted");
	check(kill(pid, SIGTERM) == 0, "terminate the waiter");
	check(waitpid(pid, &status, 0) == pid && WIFSIGNALED(status) && WTERMSIG(status) == SIGTERM, "killed by SIGTERM");
	handle(SIGALRM, SIG_DFL, 0);

	check(run(aborter, NULL, &status) == 0 && WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT, "abort raises SIGABRT");

	caught = 0;
	handle(SIGCHLD, count, SA_RESTART);
	sigemptyset(&set);
	sigaddset(&set, SIGCHLD);
	check(sigprocmask(SIG_BLOCK, &set, NULL) == 0, "block SIGCHLD");
	check(run(exit7, NULL, &status) == 0 && WEXITSTATUS(status) == 7, "child exits");
	sigemptyset(&none);
	check(fails_with(sigsuspend(&none), EINTR) && last_caught == SIGCHLD, "sigsuspend takes SIGCHLD");
	check(sigprocmask(SIG_UNBLOCK, &set, NULL) == 0, "unblock SIGCHLD");
	handle(SIGCHLD, SIG_DFL, 0);
}

static int signal_parent(void)
{
	return kill(getppid(), SIGUSR1) == 0 ? 0 : 1;
}

static siginfo_t awaited(int sig)
{
	struct timespec limit = {10, 0};
	siginfo_t info;
	sigset_t set;

	memset(&info, 0, sizeof info);
	sigemptyset(&set);
	sigaddset(&set, sig);
	check(sigtimedwait(&set, &info, &limit) == sig, "the signal arrives");
	return info;
}

static void signal_senders(void)
{
	char *exit7[] = {SELF, "exit", "7", NULL}, *waiter[] = {SELF, "pause", NULL};
	char *sender[] = {SELF, "signal-parent", NULL};
	sigset_t set, old;
	siginfo_t info;
	int status = -1;
	pid_t pid;

	sigemptyset(&set);
	sigaddset(&set, SIGCHLD);
	sigaddset(&set, SIGUSR1);
	check(sigprocmask(SIG_BLOCK, &set, &old) == 0, "block the signals under test");
	while (sigtimedwait(&set, NULL, &(struct timespec){0, 0}) > 0)
		;

	check(posix_spawn(&pid, SELF, NULL, NULL, sender, environ) == 0, "spawn a sender");
	info = awaited(SIGUSR1);
	check(info.si_code == SI_USER && info.si_pid == pid && info.si_uid == getuid(), "kill names its sender");
	info = awaited(SIGCHLD);
	check(info.si_code == CLD_EXITED && info.si_pid == pid && info.si_status == 0, "SIGCHLD of a clean exit");
	check(waitpid(pid, &status, 0) == pid, "reap the sender");

	check(posix_spawn(&pid, SELF, NULL, NULL, exit7, environ) == 0, "spawn a child that fails");
	info = awaited(SIGCHLD);
	check(info.si_code == CLD_EXITED && info.si_pid == pid && info.si_status == 7, "SIGCHLD carries the exit code");
	check(waitpid(pid, &status, 0) == pid, "reap the failed child");

	check(posix_spawn(&pid, SELF, NULL, NULL, waiter, environ) == 0, "spawn a child to stop");
	check(kill(pid, SIGSTOP) == 0, "stop the child");
	info = awaited(SIGCHLD);
	check(info.si_code == CLD_STOPPED && info.si_pid == pid && info.si_status == SIGSTOP, "SIGCHLD of a stop");
	check(kill(pid, SIGCONT) == 0, "continue the child");
	info = awaited(SIGCHLD);
	check(info.si_code == CLD_CONTINUED && info.si_pid == pid && info.si_status == SIGCONT, "SIGCHLD of a continue");
	check(kill(pid, SIGKILL) == 0, "kill the child");
	info = awaited(SIGCHLD);
	check(info.si_code == CLD_KILLED && info.si_pid == pid && info.si_status == SIGKILL, "SIGCHLD of a kill");
	check(waitpid(pid, &status, 0) == pid, "reap the killed child");
	check(sigprocmask(SIG_SETMASK, &old, NULL) == 0, "restore the mask");
}

static void *churn(void *unused)
{
	(void)unused;
	for (;;) {
		void *volatile block = malloc(200000);

		free(block);
	}
	return NULL;
}

static int busy_with_timer(void)
{
	struct sigevent event;
	struct itimerspec often = {{0, 1000000}, {0, 1000000}};
	pthread_t helper;
	timer_t timer;

	memset(&event, 0, sizeof event);
	event.sigev_notify = SIGEV_SIGNAL;
	event.sigev_signo = SIGUSR1;
	handle(SIGUSR1, count, SA_RESTART);
	if (timer_create(CLOCK_MONOTONIC, &event, &timer) != 0 || timer_settime(timer, 0, &often, NULL) != 0)
		return 1;
	if (pthread_create(&helper, NULL, churn, NULL) != 0 || write(STDOUT_FILENO, "r", 1) != 1)
		return 2;
	churn(NULL);
	return 3;
}

#define END_ROUNDS 40
#define TOUCHING_THREADS 4
#define TOUCHED_BYTES 65536
#define STOP_ROUNDS 300

static void stop_busy_child(int rounds)
{
	char *busy[] = {SELF, "busy-timer", NULL};
	struct timespec nap = {0, 1000000};
	posix_spawn_file_actions_t actions;
	int status = -1, p[2], stopped = 0, continued = 0;
	char ready;
	pid_t pid;

	check(pipe2(p, O_CLOEXEC) == 0, "pipe for the busy child");
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_adddup2(&actions, p[1], STDOUT_FILENO);
	check(posix_spawn(&pid, SELF, &actions, NULL, busy, environ) == 0, "spawn a busy child");
	posix_spawn_file_actions_destroy(&actions);
	check(close(p[1]) == 0 && read(p[0], &ready, 1) == 1, "the busy child is ready");
	check(close(p[0]) == 0, "close the busy child's pipe");
	for (int i = 0; i < rounds; i++) {
		kill(pid, SIGSTOP);
		stopped += waitpid(pid, &status, WUNTRACED) == pid && WIFSTOPPED(status);
		nanosleep(&nap, NULL);
		kill(pid, SIGCONT);
		continued += waitpid(pid, &status, WCONTINUED) == pid && WIFCONTINUED(status);
		nanosleep(&nap, NULL);
	}
	check(stopped == rounds && continued == rounds, "a busy process survives stops and continues");
	check(kill(pid, SIGKILL) == 0 && waitpid(pid, &status, 0) == pid, "end the busy child");
}

static void stops_while_busy(void)
{
	stop_busy_child(STOP_ROUNDS);
}

static void *touch_memory(void *arg)
{
	volatile char *area = arg;

	for (;;)
		for (size_t at = 0; at < TOUCHED_BYTES; at += 64)
			area[at]++;
	return NULL;
}

static int busy_with_memory(void)
{
	static char areas[TOUCHING_THREADS][TOUCHED_BYTES];
	pthread_t thread;

	for (int i = 1; i < TOUCHING_THREADS; i++)
		if (pthread_create(&thread, NULL, touch_memory, areas[i]) != 0)
			return 1;
	if (write(STDOUT_FILENO, "r", 1) != 1)
		return 1;
	touch_memory(areas[0]);
	return 0;
}

static void ends_while_busy(void)
{
	char *busy[] = {SELF, "busy-memory", NULL};
	posix_spawn_file_actions_t actions;
	int kept = 0;

	for (int i = 0; i < END_ROUNDS; i++) {
		int number = i % 2 == 0 ? SIGTERM : SIGKILL, status = -1, p[2];
		char ready;
		pid_t pid;

		check(pipe2(p, O_CLOEXEC) == 0, "pipe for a child touching memory");
		posix_spawn_file_actions_init(&actions);
		posix_spawn_file_actions_adddup2(&actions, p[1], STDOUT_FILENO);
		check(posix_spawn(&pid, SELF, &actions, NULL, busy, environ) == 0, "spawn a child touching memory");
		posix_spawn_file_actions_destroy(&actions);
		check(close(p[1]) == 0 && read(p[0], &ready, 1) == 1 && close(p[0]) == 0, "the child is ready");
		check(kill(pid, number) == 0, "end the child");
		sched_yield();
		nanosleep(&(struct timespec){0, 2000000}, NULL);
		kept += waitpid(pid, &status, 0) == pid && WIFSIGNALED(status) && WTERMSIG(status) == number;
	}
	check(kept == END_ROUNDS, "a dying process keeps the signal that ended it");
}

static int spin(void)
{
	say("hxlibc-test: spinning\n");
	for (;;)
		;
}

static int catch_interrupt(void)
{
	caught = 0;
	handle(SIGINT, count, 0);
	say("hxlibc-test: waiting for ^C\n");
	while (caught == 0)
		pause();
	say(last_caught == SIGINT ? "hxlibc-test: caught SIGINT\n" : "hxlibc-test: wrong signal\n");
	return last_caught == SIGINT ? 0 : 1;
}

static int foreground_is(pid_t group)
{
	struct timespec nap = {0, 10000000};
	int tries;

	for (tries = 0; tries < 200; tries++) {
		if (tcgetpgrp(STDIN_FILENO) == group)
			return 1;
		nanosleep(&nap, NULL);
	}
	return 0;
}

static void groups(void)
{
	char *waiter[] = {SELF, "pause", NULL};
	posix_spawnattr_t attr;
	pid_t me = getpid(), first, second, plain;
	int status = -1;
	short flags = 0;

	check(getpgrp() == getpgid(0) && getpgrp() > 0, "getpgrp");
	check(getsid(0) > 0 && getsid(0) == getsid(me), "getsid");
	check(fails_with(getpgid(999999), ESRCH), "getpgid of a missing process");
	check(fails_with(setpgid(0, 999999), EPERM), "join a missing group");
	if (getpgrp() == me) {
		check(fails_with(setsid(), EPERM), "a group leader cannot start a session");
		check(foreground_is(me), "the shell put this job in the foreground");
		check(fails_with(tcsetpgrp(STDIN_FILENO, 999999), EPERM), "foreground must be in the session");
		check(tcsetpgrp(STDIN_FILENO, me) == 0, "tcsetpgrp");
	}

	caught = 0;
	handle(SIGUSR1, count, 0);
	check(kill(0, SIGUSR1) == 0 && caught == 1, "kill of the own group");
	check(killpg(getpgrp(), SIGUSR1) == 0 && caught == 2, "killpg of the own group");
	handle(SIGUSR1, SIG_DFL, 0);

	posix_spawnattr_init(&attr);
	check(posix_spawnattr_setflags(&attr, POSIX_SPAWN_SETPGROUP) == 0, "spawn attribute flags");
	check(posix_spawnattr_getflags(&attr, &flags) == 0 && flags == POSIX_SPAWN_SETPGROUP, "read flags back");
	check(posix_spawn(&first, SELF, NULL, &attr, waiter, environ) == 0, "spawn into a new group");
	check(getpgid(first) == first, "the child leads its group");
	check(posix_spawnattr_setpgroup(&attr, first) == 0, "spawn attribute group");
	check(posix_spawn(&second, SELF, NULL, &attr, waiter, environ) == 0, "spawn into that group");
	check(getpgid(second) == first && getsid(second) == getsid(0), "the second child joined it");
	posix_spawnattr_destroy(&attr);
	check(killpg(first, SIGTERM) == 0, "killpg");
	check(waitpid(-first, &status, 0) > 0 && WIFSIGNALED(status) && WTERMSIG(status) == SIGTERM, "waitpid by group");
	check(waitpid(-first, &status, 0) > 0 && WTERMSIG(status) == SIGTERM, "both members ended");
	check(fails_with(waitpid(-first, &status, WNOHANG), ECHILD), "the group is empty");

	check(posix_spawn(&plain, SELF, NULL, NULL, waiter, environ) == 0, "spawn in the parent's group");
	check(getpgid(plain) == getpgrp(), "the child inherits the group");
	check(setpgid(plain, plain) == 0 && getpgid(plain) == plain, "setpgid of a child");
	check(kill(-plain, SIGKILL) == 0, "kill of a group");
	check(waitpid(plain, &status, 0) == plain && WIFSIGNALED(status) && WTERMSIG(status) == SIGKILL, "killed");
}

static int show_variable(const char *name)
{
	const char *value = getenv(name);

	say(value != NULL ? value : "(unset)");
	say("\n");
	return 0;
}

static int child_output(char *const argv[], char *const envp[], char *buf, size_t size)
{
	posix_spawn_file_actions_t actions;
	int p[2], status = -1;
	pid_t pid;
	ssize_t got;

	if (pipe2(p, O_CLOEXEC) != 0)
		return -1;
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_adddup2(&actions, p[1], STDOUT_FILENO);
	if (posix_spawn(&pid, SELF, &actions, NULL, argv, envp) != 0)
		pid = -1;
	posix_spawn_file_actions_destroy(&actions);
	close(p[1]);
	got = pid > 0 ? read_all(p[0], buf, size - 1) : -1;
	close(p[0]);
	if (pid <= 0 || waitpid(pid, &status, 0) != pid || got < 0)
		return -1;
	buf[got] = 0;
	return WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}

static void environment(void)
{
	char *greeting[] = {SELF, "env", "HX_GREETING", NULL};
	char *given[] = {"HX_GREETING=hello", "OTHER=x", NULL};
	char *exit7[] = {SELF, "exit", "7", NULL};
	char *many[64];
	char words[60][24];
	char put[] = "HX_PUT=direct";
	char buf[64];
	int status = -1, i;
	pid_t pid;

	check(getenv("HX_NONE") == NULL, "getenv of a missing variable");
	check(setenv("HX_A", "1", 1) == 0 && strcmp(getenv("HX_A"), "1") == 0, "setenv");
	check(setenv("HX_A", "2", 0) == 0 && strcmp(getenv("HX_A"), "1") == 0, "setenv keeps without overwrite");
	check(setenv("HX_A", "3", 1) == 0 && strcmp(getenv("HX_A"), "3") == 0, "setenv overwrites");
	check(fails_with(setenv("HX=B", "1", 1), EINVAL) && fails_with(setenv("", "1", 1), EINVAL), "bad names");
	check(putenv(put) == 0 && getenv("HX_PUT") == put + 7, "putenv keeps the string");
	check(unsetenv("HX_A") == 0 && getenv("HX_A") == NULL, "unsetenv");

	check(child_output(greeting, given, buf, sizeof(buf)) == 0 && strcmp(buf, "hello\n") == 0, "envp reaches a child");
	check(child_output(greeting, NULL, buf, sizeof(buf)) == 0 && strcmp(buf, "(unset)\n") == 0, "empty environment");
	check(setenv("HX_GREETING", "inherited", 1) == 0, "set a variable for children");
	check(child_output(greeting, environ, buf, sizeof(buf)) == 0 && strcmp(buf, "inherited\n") == 0,
	    "environ reaches a child");

	many[0] = SELF;
	many[1] = "argc";
	for (i = 0; i < 60; i++) {
		snprintf(words[i], sizeof(words[i]), "argument-number-%02d", i);
		many[i + 2] = words[i];
	}
	many[62] = NULL;
	check(posix_spawn(&pid, SELF, NULL, NULL, many, environ) == 0, "spawn with more than 512 bytes of arguments");
	check(waitpid(pid, &status, 0) == pid && WEXITSTATUS(status) == 62, "all arguments arrived");

	check(setenv("PATH", "/nowhere:/bin", 1) == 0, "set PATH");
	check(posix_spawnp(&pid, "hxlibc-test", NULL, NULL, exit7, environ) == 0, "posix_spawnp searches PATH");
	check(waitpid(pid, &status, 0) == pid && WEXITSTATUS(status) == 7, "found in the second directory");
	check(setenv("PATH", "/nowhere", 1) == 0, "PATH without the program");
	check(posix_spawnp(&pid, "hxlibc-test", NULL, NULL, exit7, environ) == ENOENT, "not found in PATH");
	check(unsetenv("PATH") == 0 && unsetenv("HX_GREETING") == 0 && unsetenv("HX_PUT") == 0, "clean up");
}

static pid_t start_child(char *const argv[])
{
	pid_t pid;

	return posix_spawn(&pid, SELF, NULL, NULL, argv, environ) == 0 ? pid : -1;
}

static int await_change(pid_t pid, int options, int *status)
{
	struct timespec pause_for = {0, 10000000};
	int attempt;
	pid_t got;

	for (attempt = 0; attempt < 500; attempt++) {
		errno = 0;
		got = waitpid(pid, status, options | WNOHANG);
		if (got != 0) {
			if (got != pid)
				printf("hxlibc-test: waitpid gave %d, errno %d\n", (int)got, errno);
			return got == pid;
		}
		nanosleep(&pause_for, NULL);
	}
	return 0;
}

static int await_readable(int fd)
{
	struct pollfd watched = {fd, POLLIN, 0};

	return poll(&watched, 1, 5000) == 1 && (watched.revents & POLLIN);
}

static int stopped_by(pid_t pid, int number)
{
	int status = 0;

	if (kill(pid, number) != 0) {
		printf("hxlibc-test: kill %d failed, errno %d\n", number, errno);
		return 0;
	}
	if (!await_change(pid, WUNTRACED, &status)) {
		printf("hxlibc-test: no stop reported for signal %d\n", number);
		return 0;
	}
	return WIFSTOPPED(status) && WSTOPSIG(status) == number && !WIFSIGNALED(status);
}

static int continued(pid_t pid)
{
	int status = 0;

	if (kill(pid, SIGCONT) != 0 || !await_change(pid, WCONTINUED, &status)) {
		printf("hxlibc-test: no continue reported, errno %d\n", errno);
		return 0;
	}
	if (!WIFCONTINUED(status))
		printf("hxlibc-test: continue status %#x\n", status);
	return WIFCONTINUED(status) && !WIFSIGNALED(status) && !WIFEXITED(status);
}

static void stop_and_continue(char *role)
{
	char *argv[] = {SELF, role, NULL};
	pid_t pid = start_child(argv);
	int status = 0;

	check(pid > 0, "spawn a child to stop");
	check(stopped_by(pid, SIGSTOP), "SIGSTOP is reported by WUNTRACED");
	check(waitpid(pid, &status, WNOHANG) == 0, "a stop is not reported without WUNTRACED");
	check(continued(pid), "SIGCONT is reported by WCONTINUED");
	check(kill(pid, SIGTSTP) == 0, "dbg kill tstp");
	check(waitpid(pid, &status, WUNTRACED) == pid && WIFSTOPPED(status) &&
	          WSTOPSIG(status) == SIGTSTP,
	      "SIGTSTP stops by default and wakes a blocking waitpid");
	check(kill(pid, SIGTERM) == 0, "signal a stopped child");
	check(waitpid(pid, &status, WNOHANG) == 0, "a stopped child holds SIGTERM");
	check(kill(pid, SIGCONT) == 0, "continue the child");
	check(await_change(pid, 0, &status) && WIFSIGNALED(status) && WTERMSIG(status) == SIGTERM,
	      "held SIGTERM ends the continued child");
	if (kill(pid, SIGKILL) == 0)
		waitpid(pid, &status, 0);
}

static void *tick(void *unused)
{
	struct timespec pause_for = {0, 1000000};

	(void)unused;
	for (;;) {
		if (write(STDOUT_FILENO, "t", 1) != 1)
			return NULL;
		nanosleep(&pause_for, NULL);
	}
}

static int ticking_thread(void)
{
	pthread_t worker;

	if (pthread_create(&worker, NULL, tick, NULL) != 0)
		return 2;
	for (;;)
		pause();
}

static ssize_t drain(int fd)
{
	char chunk[512];
	ssize_t got, total = 0;

	while ((got = read(fd, chunk, sizeof chunk)) > 0)
		total += got;
	return total;
}

static void stopping_threads(void)
{
	char *argv[] = {SELF, "tick", NULL};
	struct timespec quiet = {0, 50000000};
	posix_spawn_file_actions_t actions;
	int p[2], status = 0;
	pid_t pid = -1;

	check(pipe2(p, O_CLOEXEC) == 0 && fcntl(p[0], F_SETFL, O_NONBLOCK) == 0, "pipe for a ticking child");
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_adddup2(&actions, p[1], STDOUT_FILENO);
	check(posix_spawn(&pid, SELF, &actions, NULL, argv, environ) == 0, "spawn a child with a ticking thread");
	posix_spawn_file_actions_destroy(&actions);
	close(p[1]);
	check(await_readable(p[0]), "the worker thread ticks");
	check(stopped_by(pid, SIGSTOP), "stop the ticking child");
	drain(p[0]);
	nanosleep(&quiet, NULL);
	check(drain(p[0]) == 0, "a stopped process has no running threads");
	check(continued(pid), "continue the ticking child");
	check(await_readable(p[0]), "the worker thread ticks again after SIGCONT");
	kill(pid, SIGKILL);
	waitpid(pid, &status, 0);
	close(p[0]);
}

static int child_ends(pid_t pid, int code)
{
	int status = -1;

	return pid > 0 && waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == code;
}

static void reap(pid_t pid)
{
	int status;

	if (pid > 0 && kill(pid, SIGKILL) == 0)
		waitpid(pid, &status, 0);
}

static int caught_soon(int wanted)
{
	struct timespec nap = {0, 10000000};
	int tries;

	for (tries = 0; tries < 100 && caught < wanted; tries++)
		nanosleep(&nap, NULL);
	nanosleep(&nap, NULL);
	return caught == wanted;
}

static void late_child_signal(void)
{
	pid_t pid;
	int round, late = 0;

	handle(SIGCHLD, count, 0);
	for (round = 0; round < 50; round++) {
		handle(SIGCHLD, SIG_DFL, 0);
		pid = fork();
		if (pid == 0)
			_exit(0);
		check(pid > 0 && waitpid(pid, NULL, 0) == pid, "a child to forget");
		caught = 0;
		handle(SIGCHLD, count, 0);
		late += !caught_soon(0);
	}
	handle(SIGCHLD, SIG_DFL, 0);
	check(late == 0, "a child signal sent while ignored stays unheard");
}

static void quiet_stops(void)
{
	char *argv[] = {SELF, "pause", NULL};
	pid_t pid;

	caught = 0;
	handle(SIGCHLD, count, SA_NOCLDSTOP);
	pid = start_child(argv);
	check(stopped_by(pid, SIGSTOP) && continued(pid), "stop and continue under SA_NOCLDSTOP");
	check(caught_soon(0), "SA_NOCLDSTOP keeps stops and continues quiet");
	reap(pid);
	check(caught_soon(1), "SIGCHLD still reports the end");
	caught = 0;
	handle(SIGCHLD, count, 0);
	pid = start_child(argv);
	check(stopped_by(pid, SIGSTOP) && caught_soon(1), "without SA_NOCLDSTOP a stop raises SIGCHLD");
	reap(pid);
	handle(SIGCHLD, SIG_DFL, 0);
}

static volatile sig_atomic_t hung_up;

static void hang_up(int sig)
{
	(void)sig;
	hung_up = 1;
}

static int hangup_after_stop(void)
{
	handle(SIGHUP, hang_up, 0);
	raise(SIGSTOP);
	while (!hung_up)
		pause();
	return write(9, "h", 1) == 1 ? 0 : 1;
}

static int keep_stopped_group(void)
{
	char *argv[] = {SELF, "hangup", NULL};
	posix_spawnattr_t attr;
	int status = 0;
	pid_t pid;

	posix_spawnattr_init(&attr);
	posix_spawnattr_setflags(&attr, POSIX_SPAWN_SETPGROUP);
	if (posix_spawn(&pid, SELF, NULL, &attr, argv, environ) != 0)
		return 2;
	posix_spawnattr_destroy(&attr);
	if (waitpid(pid, &status, WUNTRACED) != pid || !WIFSTOPPED(status))
		return 3;
	return 0;
}

static int orphan_stop(void)
{
	if (setsid() < 0)
		return 2;
	raise(SIGTSTP);
	kill(0, SIGTTIN);
	return 0;
}

static void orphaned_groups(void)
{
	char *alone[] = {SELF, "orphan-stop", NULL};
	char *keeper[] = {SELF, "keeper", NULL};
	posix_spawn_file_actions_t actions;
	char got = 0;
	int p[2];
	pid_t pid;

	pid = start_child(alone);
	check(child_ends(pid, 0), "terminal stops are discarded in an orphaned group");
	check(pipe2(p, O_CLOEXEC) == 0, "pipe for a hangup");
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_adddup2(&actions, p[1], 9);
	check(posix_spawn(&pid, SELF, &actions, NULL, keeper, environ) == 0, "spawn a keeper of a stopped group");
	posix_spawn_file_actions_destroy(&actions);
	close(p[1]);
	check(child_ends(pid, 0), "the keeper saw its child stop");
	check(await_readable(p[0]) && read(p[0], &got, 1) == 1 && got == 'h',
	      "an orphaned stopped group gets SIGHUP and SIGCONT");
	close(p[0]);
}

static int mark(int fd, const char *text)
{
	int flags = fcntl(fd, F_GETFL);

	if (flags < 0 || (flags & O_ACCMODE) != O_WRONLY)
		return 1;
	return write(fd, text, strlen(text)) == (ssize_t)strlen(text) ? 0 : 1;
}

static int marked(char *const argv[], const posix_spawn_file_actions_t *actions, int from, const char *expected)
{
	char got[8] = {0};
	pid_t pid;

	if (posix_spawn(&pid, SELF, actions, NULL, argv, environ) != 0 || !child_ends(pid, 0))
		return 0;
	return await_readable(from) && read(from, got, sizeof got - 1) == (ssize_t)strlen(expected) &&
	       strcmp(got, expected) == 0;
}

static void inherited_files(void)
{
	char *five[] = {SELF, "mark", "5", "a", NULL};
	char *seven[] = {SELF, "mark", "7", "b", NULL};
	char *eight[] = {SELF, "mark", "8", "c", NULL};
	char *exec_six[] = {SELF, "exec-mark", NULL};
	posix_spawn_file_actions_t actions;
	int p[2];
	pid_t pid;

	check(pipe(p) == 0 && dup2(p[1], 5) == 5 && dup2(p[1], 6) == 6 && dup2(p[1], 8) == 8, "descriptors to pass");
	check(fcntl(8, F_SETFD, FD_CLOEXEC) == 0, "mark fd 8 close-on-exec");
	check(marked(five, NULL, p[0], "a"), "a child inherits fd 5 with its status");
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_adddup2(&actions, p[1], 7);
	check(marked(seven, &actions, p[0], "b"), "a dup2 file action reaches fd 7");
	posix_spawn_file_actions_destroy(&actions);
	pid = start_child(eight);
	check(child_ends(pid, 1), "a close-on-exec fd is not inherited");
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_addclose(&actions, 5);
	pid = -1;
	check(posix_spawn(&pid, SELF, &actions, NULL, five, environ) == 0 && child_ends(pid, 1),
	      "a close file action removes fd 5");
	posix_spawn_file_actions_destroy(&actions);
	check(marked(exec_six, NULL, p[0], "e"), "exec keeps fd 6");
	close(5);
	close(6);
	close(8);
	close(p[1]);
	close(p[0]);
}

static int background(void)
{
	return setpgid(0, 0) == 0 ? 0 : 2;
}

static int background_read(int ignored)
{
	char c;

	if (background() != 0)
		return 2;
	if (ignored)
		signal(SIGTTIN, SIG_IGN);
	return read(STDIN_FILENO, &c, 1) < 0 && errno == EIO ? 0 : 1;
}

static int background_control(int ignored)
{
	struct termios t;

	if (background() != 0 || tcgetattr(STDIN_FILENO, &t) != 0)
		return 2;
	if (ignored)
		signal(SIGTTOU, SIG_IGN);
	return tcsetattr(STDIN_FILENO, TCSANOW, &t) == 0 ? 0 : 1;
}

static int background_write(void)
{
	if (background() != 0)
		return 2;
	return write(STDOUT_FILENO, "", 0) == 0 && write(STDOUT_FILENO, "w\n", 2) == 2 ? 0 : 1;
}

static int stops_with(char *role, int number)
{
	char *argv[] = {SELF, role, NULL};
	pid_t pid = start_child(argv);
	int status = 0, ok;

	ok = pid > 0 && await_change(pid, WUNTRACED, &status) && WIFSTOPPED(status) && WSTOPSIG(status) == number;
	reap(pid);
	return ok;
}

static int runs_to(char *role, int code)
{
	char *argv[] = {SELF, role, NULL};

	return child_ends(start_child(argv), code);
}

static void background_terminal(void)
{
	struct termios saved, quiet;

	if (getpgrp() != getpid() || tcgetpgrp(STDIN_FILENO) != getpgrp()) {
		printf("hxlibc-test: no foreground terminal, background checks skipped\n");
		return;
	}
	check(stops_with("bg-read", SIGTTIN), "a background read stops with SIGTTIN");
	check(runs_to("bg-read-ignored", 0), "a background read with SIGTTIN ignored fails with EIO");
	check(stops_with("bg-tcsetattr", SIGTTOU), "background tcsetattr stops with SIGTTOU");
	check(runs_to("bg-tcsetattr-ignored", 0), "background tcsetattr with SIGTTOU ignored works");
	check(runs_to("bg-write", 0), "a background write without TOSTOP works");
	check(tcgetattr(STDIN_FILENO, &saved) == 0, "read terminal attributes");
	quiet = saved;
	quiet.c_lflag |= TOSTOP;
	check(tcsetattr(STDIN_FILENO, TCSANOW, &quiet) == 0, "set TOSTOP");
	check(stops_with("bg-write", SIGTTOU), "a background write under TOSTOP stops with SIGTTOU");
	check(tcsetattr(STDIN_FILENO, TCSANOW, &saved) == 0, "restore terminal attributes");
}

static void job_control(void)
{
	int status = 0;

	stop_and_continue("pause");
	stop_and_continue("spin");
	stopping_threads();
	late_child_signal();
	quiet_stops();
	orphaned_groups();
	background_terminal();
	check(fails_with(waitpid(-1, &status, 0x40), EINVAL), "unknown waitpid option");
}

static int print_pid(void)
{
	printf("%d\n", (int)getpid());
	return 0;
}

static int replace_self(char *role)
{
	execl(SELF, SELF, role, (char *)NULL);
	return 3;
}

static int replaced_pid(pid_t *spawned, char *out, size_t size)
{
	char *same_pid[] = {SELF, "exec", "pid", NULL};
	posix_spawn_file_actions_t actions;
	int p[2], status = -1;
	ssize_t got;

	if (pipe2(p, O_CLOEXEC) != 0)
		return -1;
	posix_spawn_file_actions_init(&actions);
	posix_spawn_file_actions_adddup2(&actions, p[1], STDOUT_FILENO);
	if (posix_spawn(spawned, SELF, &actions, NULL, same_pid, environ) != 0)
		*spawned = -1;
	posix_spawn_file_actions_destroy(&actions);
	close(p[1]);
	got = *spawned > 0 ? read_all(p[0], out, size - 1) : -1;
	close(p[0]);
	if (*spawned <= 0 || waitpid(*spawned, &status, 0) != *spawned || got < 0)
		return -1;
	out[got] = 0;
	return WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}

static void replacing(void)
{
	char *missing[] = {"none", NULL};
	char *exit7[] = {SELF, "exec", "exit7", NULL};
	char *search[] = {SELF, "execvp", NULL};
	char out[64], expected[32];
	int status = 0;
	pid_t pid;

	check(fails_with(execv("/bin/none", missing), ENOENT), "exec of a missing program");
	check(fails_with(execvp("none", missing), ENOENT), "execvp of a missing program");
	pid = start_child(exit7);
	check(pid > 0 && waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 7,
	      "exec runs the new image");
	check(replaced_pid(&pid, out, sizeof out) == 0, "exec with stdout in a pipe");
	snprintf(expected, sizeof expected, "%d\n", (int)pid);
	check(strcmp(out, expected) == 0, "exec keeps the pid and stdout");
	check(child_output(search, environ, out, sizeof out) == 0 && strcmp(out, "found\n") == 0,
	      "execvp searches PATH");
	inherited_files();
}

static int search_and_replace(void)
{
	char *argv[] = {"hxlibc-test", "print", "found", NULL};

	execvp("hxlibc-test", argv);
	return 3;
}

static void signals(void)
{
	signal_sets();
	local_signals();
	timed_signals();
	child_signals();
	signal_senders();
	say("hxlibc-test: stops while busy\n");
	stops_while_busy();
	ends_while_busy();
	groups();
	printf("hxlibc-test: job control\n");
	fflush(stdout);
	job_control();
	printf("hxlibc-test: exec\n");
	fflush(stdout);
	replacing();
}

static int copy_file(const char *from, const char *to, mode_t mode)
{
	char chunk[4096];
	ssize_t got;
	int in = open(from, O_RDONLY), out = open(to, O_CREAT | O_EXCL | O_WRONLY, 0600);
	int ok = in >= 0 && out >= 0;

	while (ok && (got = read(in, chunk, sizeof(chunk))) > 0)
		ok = write(out, chunk, (size_t)got) == got;
	close(in);
	close(out);
	return ok && chmod(to, mode) == 0 ? 0 : -1;
}

static int show_ids(void)
{
	uid_t real, effective, saved;

	if (getresuid(&real, &effective, &saved) != 0)
		return 2;
	if (getenv("LD_LIBRARY_PATH") || !getenv("HX_KEPT"))
		return 3;
	return real == 1000 && effective == 0 && saved == 0 && issetugid() == 1 ? 0 : 1;
}

static void user_programs(void)
{
	char *noexec[] = {"/tmp/hx-noexec", "exit", "7", NULL};
	char *dir[] = {"/tmp", NULL};
	char *ids[] = {"/var/hx-suid", "ids", NULL};
	char *ignored[] = {"/tmp/hx-suid", "ids", NULL};
	char *steered[] = {"LD_LIBRARY_PATH=/tmp", "HX_KEPT=1", NULL}, *plain[] = {"HX_KEPT=1", NULL};
	int status = -1;
	pid_t pid;

	check(posix_spawn(&pid, "/tmp/hx-noexec", NULL, NULL, noexec, environ) == EACCES, "a 0644 file is not run");
	check(posix_spawn(&pid, "/tmp", NULL, NULL, dir, environ) == EACCES, "a directory is not run");
	check(posix_spawn(&pid, "/var/hx-suid", NULL, NULL, ids, steered) == 0, "a 04711 root program runs");
	check(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0,
	    "the setuid program runs with effective and saved uid 0, without LD_ variables");
	check(posix_spawn(&pid, "/tmp/hx-suid", NULL, NULL, ignored, plain) == 0, "a setuid program in /tmp runs");
	check(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 1,
	    "nosuid /tmp keeps the caller's uid");
}

static void user_files(void)
{
	struct stat st;
	int fd;

	check(fails_with(open("/tmp/hx-secret", O_RDONLY), EACCES), "a user cannot read a 0600 root file");
	check(fails_with(access("/tmp/hx-secret", R_OK), EACCES), "access R_OK to the secret");
	check(access("/etc/passwd", R_OK) == 0, "access R_OK to /etc/passwd");
	check(fails_with(access("/bin/sh", W_OK), EACCES), "a user cannot write a system program");
	check(fails_with(unlink("/tmp/hx-secret"), EPERM), "sticky /tmp protects root's file");
	check(fails_with(chmod("/tmp/hx-secret", 0644), EPERM), "chmod of a foreign file");
	check(fails_with(mkdir("/tmp/hx-locked/sub", 0755), EACCES), "mkdir in a 0755 root directory");
	fd = open("/tmp/hx-mine", O_CREAT | O_EXCL | O_WRONLY, 0666);
	check(fd >= 0 && fstat(fd, &st) == 0 && st.st_uid == 1000 && (st.st_mode & 07777) == 0644,
	    "a new file belongs to the user, umask applied");
	check(fchmod(fd, 0600) == 0 && fstat(fd, &st) == 0 && (st.st_mode & 07777) == 0600, "fchmod by the owner");
	check(fails_with(fchown(fd, 0, (gid_t)-1), EPERM), "a user cannot give a file away");
	check(fchown(fd, (uid_t)-1, 1000) == 0 && fstat(fd, &st) == 0 && st.st_gid == 1000, "chgrp to an own group");
	close(fd);
	check(chdir("/tmp/hx-search") == 0, "chdir into a 0711 directory");
	check(opendir(".") == NULL && errno == EACCES, "a 0711 directory cannot be listed");
	check(stat("inside", &st) == 0, "lookup inside a 0711 directory");
	check(chdir("/") == 0, "back to /");
	check(unlink("/tmp/hx-mine") == 0, "the owner removes its file");
}

static int drop_privileges(void)
{
	gid_t list[NGROUPS_MAX];
	uid_t real = 9, effective = 9, saved = 9;

	check(seteuid(1000) == 0 && geteuid() == 1000 && getuid() == 0, "seteuid keeps the real uid");
	check(getresuid(&real, &effective, &saved) == 0 && real == 0 && effective == 1000 && saved == 0,
	    "getresuid after seteuid");
	check(seteuid(0) == 0 && geteuid() == 0, "seteuid back through the saved uid");
	check(initgroups("live", 1000) == 0, "initgroups");
	check(getgroups(NGROUPS_MAX, list) == 2 && list[0] == 1000 && list[1] == 0, "supplementary groups");
	check(fails_with(getgroups(1, list), EINVAL), "getgroups with a short list");
	check(setgid(1000) == 0 && getgid() == 1000 && getegid() == 1000, "setgid as root");
	check(setuid(1000) == 0 && getuid() == 1000 && geteuid() == 1000, "setuid as root");
	check(getresuid(&real, &effective, &saved) == 0 && saved == 1000, "setuid as root sets the saved uid");
	check(fails_with(setuid(0), EPERM) && getuid() == 1000, "no way back to root");
	check(fails_with(seteuid(0), EPERM), "seteuid to root refused");
	check(fails_with(setgroups(0, NULL), EPERM), "setgroups needs root");
	check(fails_with(setgid(0), EPERM), "setgid to a foreign group refused");
	check(fails_with(kill(getppid(), 0), EPERM), "a user cannot signal root");
	check(kill(getpid(), 0) == 0, "a user can signal itself");
	user_files();
	user_programs();
	return failures;
}

static void users(void)
{
	char *drop[] = {SELF, "drop", NULL};
	struct passwd entry, *found = NULL, *pw;
	struct group group, *gfound = NULL, *gr;
	char buf[256], tiny[8];
	struct stat st;
	int status = -1, count = 0, fd;
	pid_t pid;

	check(getuid() == 0 && geteuid() == 0 && getgid() == 0 && getegid() == 0, "init runs as root");
	check(issetugid() == 0, "an ordinary program is not tainted");
	pw = getpwnam("root");
	check(pw && pw->pw_uid == 0 && pw->pw_gid == 0 && strcmp(pw->pw_dir, "/root") == 0, "getpwnam root");
	pw = getpwuid(1000);
	check(pw && strcmp(pw->pw_name, "user") == 0 && strcmp(pw->pw_shell, "/bin/hxsh") == 0, "getpwuid 1000");
	check(getpwnam("nobody-here") == NULL, "unknown user");
	check(getpwnam_r("user", &entry, buf, sizeof(buf), &found) == 0 && found == &entry && entry.pw_uid == 1000,
	    "getpwnam_r");
	check(getpwnam_r("user", &entry, tiny, sizeof(tiny), &found) == ERANGE && found == NULL,
	    "getpwnam_r with a small buffer");
	gr = getgrnam("wheel");
	check(gr && gr->gr_gid == 0 && gr->gr_mem[0] && strcmp(gr->gr_mem[0], "root") == 0 && gr->gr_mem[1] &&
	    strcmp(gr->gr_mem[1], "live") == 0 && gr->gr_mem[2] == NULL, "getgrnam wheel with members");
	check(getgrgid_r(1000, &group, buf, sizeof(buf), &gfound) == 0 && gfound && strcmp(group.gr_name, "user") == 0,
	    "getgrgid_r");
	setpwent();
	while (getpwent())
		count++;
	endpwent();
	check(count == 6, "getpwent walks every user");
	check(umask(077) == 022, "default umask");
	fd = open("/tmp/hx-masked", O_CREAT | O_EXCL | O_WRONLY, 0666);
	check(fd >= 0 && fstat(fd, &st) == 0 && (st.st_mode & 07777) == 0600 && st.st_uid == 0, "umask 077");
	close(fd);
	check(umask(022) == 077 && unlink("/tmp/hx-masked") == 0, "restore the umask");
	fd = open("/tmp/hx-secret", O_CREAT | O_EXCL | O_WRONLY, 0600);
	check(fd >= 0 && close(fd) == 0, "root creates a secret");
	check(mkdir("/tmp/hx-locked", 0755) == 0 && mkdir("/tmp/hx-search", 0711) == 0, "root creates directories");
	fd = open("/tmp/hx-search/inside", O_CREAT | O_EXCL | O_WRONLY, 0644);
	check(fd >= 0 && close(fd) == 0, "a file inside the search-only directory");
	check(access("/tmp/hx-secret", R_OK | W_OK) == 0, "root may read and write anything");
	check(copy_file(SELF, "/tmp/hx-noexec", 0644) == 0 && copy_file(SELF, "/tmp/hx-suid", 04711) == 0 &&
	    copy_file(SELF, "/var/hx-suid", 04711) == 0, "copy the test program to /tmp and /var");
	check(posix_spawn(&pid, "/tmp/hx-noexec", NULL, NULL, drop, environ) == EACCES, "root cannot run a 0644 file");
	check(fails_with(access("/tmp/hx-secret", X_OK), EACCES), "root needs an x bit to execute");
	check(posix_spawn(&pid, SELF, NULL, NULL, drop, environ) == 0, "spawn a child to drop privileges");
	check(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0,
	    "the child dropped privileges");
	check(getuid() == 0, "the parent keeps root");
	check(unlink("/tmp/hx-secret") == 0 && unlink("/tmp/hx-search/inside") == 0, "clean up files");
	check(rmdir("/tmp/hx-search") == 0 && rmdir("/tmp/hx-locked") == 0, "clean up directories");
	check(unlink("/tmp/hx-noexec") == 0 && unlink("/tmp/hx-suid") == 0 && unlink("/var/hx-suid") == 0,
	    "clean up programs");
}

static void vectors(void)
{
	char first[4], second[8];
	char path[64];
	struct iovec out[2] = { { "abc", 3 }, { "defgh", 5 } };
	struct iovec in[2] = { { first, sizeof(first) }, { second, sizeof(second) } };
	int fd = open("/tmp/vectors", O_RDWR | O_CREAT | O_TRUNC, 0600);
	check(fd >= 0, "open for vectors");
	check(writev(fd, out, 2) == 8, "writev gathers");
	check(lseek(fd, 0, SEEK_SET) == 0, "rewind vectors");
	check(readv(fd, in, 2) == 8, "readv scatters");
	check(memcmp(first, "abcd", 4) == 0 && memcmp(second, "efgh", 4) == 0, "readv fills in order");
	check(fails_with(writev(fd, out, -1), EINVAL), "negative iovec count");
	check(close(fd) == 0, "close vectors");
	check(realpath("/tmp/../tmp/./vectors", path) == path && strcmp(path, "/tmp/vectors") == 0, "realpath");
	check(realpath("/tmp/none", path) == NULL && errno == ENOENT, "realpath of a missing file");
	fd = open("/tmp", O_RDONLY | O_DIRECTORY | O_NOFOLLOW);
	check(fd >= 0 && unlinkat(fd, "vectors", 0) == 0, "unlinkat");
	check(fails_with(unlinkat(fd, "vectors", 0), ENOENT), "unlinkat twice");
	check(fails_with(unlinkat(fd, "x", 1), EINVAL), "unlinkat unknown flag");
	check(close(fd) == 0, "close directory");
}

static void system_info(void)
{
	char text[64];
	unsigned char noise[32] = { 0 };
	int zero = 1;
	check(sysconf(_SC_PAGESIZE) == 4096, "page size");
	check(sysconf(_SC_NPROCESSORS_ONLN) >= 1, "cpu count");
	check(sysconf(_SC_OPEN_MAX) > 0, "open max");
	check(fails_with(sysconf(-5), EINVAL), "unknown sysconf name");
	check(strerror_r(ENOENT, text, sizeof(text)) == 0 && strcmp(text, "No such file or directory") == 0,
	      "strerror_r");
	check(strerror_r(ENOENT, text, 4) == ERANGE, "strerror_r too small");
	check(getentropy(noise, sizeof(noise)) == 0, "getentropy");
	for (size_t i = 0; i < sizeof(noise); i++)
		zero &= noise[i] == 0;
	check(!zero, "getentropy fills the buffer");
	check(fails_with(getentropy(noise, GETENTROPY_MAX + 1), EINVAL), "getentropy limit");
	check(arc4random_uniform(10) < 10, "arc4random_uniform");
	check(sched_yield() == 0, "sched_yield");
}

static uint32_t gate;
static pthread_key_t slot;
static int destroyed;

static void destroy_slot(void *value)
{
	destroyed += *(int *)value;
}

static void *worker(void *arg)
{
	static int mark = 7;
	check(pthread_getspecific(slot) == NULL, "fresh thread has no key value");
	check(pthread_setspecific(slot, &mark) == 0, "set key value in a thread");
	__atomic_store_n(&gate, 1, __ATOMIC_RELEASE);
	hx_futex_wake(&gate, 1);
	return (char *)arg + 1;
}


#define CONTENDERS 4
#define ROUNDS 2000
#define BARRIER_THREADS 3

static pthread_mutex_t counter_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t ready_cond = PTHREAD_COND_INITIALIZER;
static long counter;
static int ready;
static pthread_once_t once = PTHREAD_ONCE_INIT;
static int once_runs;
static pthread_barrier_t barrier;
static sem_t semaphore;
static pthread_rwlock_t table_lock = PTHREAD_RWLOCK_INITIALIZER;

static void *contend(void *arg)
{
	for (int i = 0; i < ROUNDS; i++) {
		pthread_mutex_lock(&counter_lock);
		counter++;
		pthread_mutex_unlock(&counter_lock);
	}
	return arg;
}

static void *announce(void *arg)
{
	pthread_mutex_lock(&counter_lock);
	ready = 1;
	pthread_cond_signal(&ready_cond);
	pthread_mutex_unlock(&counter_lock);
	return arg;
}

static void count_once(void)
{
	once_runs++;
}

static void *run_once(void *arg)
{
	pthread_once(&once, count_once);
	return arg;
}

static void *meet(void *arg)
{
	(void)arg;
	return (void *)(intptr_t)(pthread_barrier_wait(&barrier) == PTHREAD_BARRIER_SERIAL_THREAD);
}

static void *post_later(void *arg)
{
	sched_yield();
	sem_post(&semaphore);
	return arg;
}

static void *try_held(void *arg)
{
	return (void *)(intptr_t)pthread_mutex_trylock((pthread_mutex_t *)arg);
}

static void *try_read(void *arg)
{
	(void)arg;
	return (void *)(intptr_t)pthread_rwlock_tryrdlock(&table_lock);
}

static long joined(pthread_t thread)
{
	void *value = NULL;

	pthread_join(thread, &value);
	return (long)(intptr_t)value;
}

static void past(struct timespec *t, clockid_t clock)
{
	clock_gettime(clock, t);
	t->tv_sec -= 1;
}

static void mutexes(void)
{
	pthread_mutex_t m;
	pthread_mutexattr_t attr;
	pthread_t threads[CONTENDERS];
	int type = 0;

	check(pthread_mutex_init(&m, NULL) == 0 && pthread_mutex_lock(&m) == 0, "lock a default mutex");
	check(pthread_mutex_lock(&m) == EDEADLK, "relock of an error-checking mutex");
	check(pthread_create(&threads[0], NULL, try_held, &m) == 0 && joined(threads[0]) == EBUSY,
	      "trylock of a held mutex from another thread");
	check(pthread_mutex_unlock(&m) == 0 && pthread_mutex_unlock(&m) == EPERM, "unlock of an unowned mutex");
	check(pthread_mutex_destroy(&m) == 0, "destroy a mutex");
	check(pthread_mutexattr_init(&attr) == 0 && pthread_mutexattr_settype(&attr, PTHREAD_MUTEX_RECURSIVE) == 0 &&
		      pthread_mutexattr_gettype(&attr, &type) == 0 && type == PTHREAD_MUTEX_RECURSIVE,
	      "recursive mutex attribute");
	check(pthread_mutexattr_setpshared(&attr, PTHREAD_PROCESS_SHARED + 1) == EINVAL, "unknown sharing refused");
	check(pthread_mutex_init(&m, &attr) == 0 && pthread_mutex_lock(&m) == 0 && pthread_mutex_lock(&m) == 0 &&
		      pthread_mutex_trylock(&m) == 0,
	      "recursive locking");
	check(pthread_mutex_destroy(&m) == EBUSY, "destroy of a held mutex");
	check(pthread_mutex_unlock(&m) == 0 && pthread_mutex_unlock(&m) == 0 && pthread_mutex_unlock(&m) == 0 &&
		      pthread_mutex_unlock(&m) == EPERM,
	      "recursive unlocking");
	counter = 0;
	for (int i = 0; i < CONTENDERS; i++)
		pthread_create(&threads[i], NULL, contend, NULL);
	for (int i = 0; i < CONTENDERS; i++)
		pthread_join(threads[i], NULL);
	check(counter == CONTENDERS * ROUNDS, "a contended mutex lost no increments");
}

static void conditions(void)
{
	pthread_t thread;
	pthread_cond_t cond;
	pthread_condattr_t attr;
	struct timespec until;
	clockid_t clock = 0;
	int waited = 0;

	ready = 0;
	pthread_mutex_lock(&counter_lock);
	pthread_create(&thread, NULL, announce, NULL);
	while (!ready && waited == 0)
		waited = pthread_cond_wait(&ready_cond, &counter_lock);
	pthread_mutex_unlock(&counter_lock);
	pthread_join(thread, NULL);
	check(ready && waited == 0, "pthread_cond_wait woke on a signal");
	check(pthread_condattr_init(&attr) == 0 && pthread_condattr_setclock(&attr, CLOCK_MONOTONIC) == 0 &&
		      pthread_condattr_getclock(&attr, &clock) == 0 && clock == CLOCK_MONOTONIC &&
		      pthread_cond_init(&cond, &attr) == 0,
	      "condition on the monotonic clock");
	past(&until, CLOCK_MONOTONIC);
	pthread_mutex_lock(&counter_lock);
	check(pthread_cond_timedwait(&cond, &counter_lock, &until) == ETIMEDOUT, "timed wait in the past");
	check(pthread_mutex_unlock(&counter_lock) == 0, "the mutex is held again after a timed out wait");
	check(pthread_cond_wait(&cond, &counter_lock) == EPERM, "wait without the mutex");
	check(pthread_cond_broadcast(&cond) == 0 && pthread_cond_destroy(&cond) == 0, "broadcast with no waiters");
}

static void other_locks(void)
{
	pthread_t threads[BARRIER_THREADS];
	pthread_spinlock_t spin;
	struct timespec until;
	long serial = 0;
	int value = -1;

	check(pthread_rwlock_rdlock(&table_lock) == 0 && pthread_rwlock_rdlock(&table_lock) == 0, "two readers");
	check(pthread_rwlock_trywrlock(&table_lock) == EBUSY, "no writer while reading");
	check(pthread_rwlock_unlock(&table_lock) == 0 && pthread_rwlock_unlock(&table_lock) == 0, "readers leave");
	check(pthread_rwlock_wrlock(&table_lock) == 0, "a writer");
	check(pthread_rwlock_wrlock(&table_lock) == EDEADLK, "a writer locking again");
	pthread_create(&threads[0], NULL, try_read, NULL);
	check(joined(threads[0]) == EBUSY, "no reader while writing");
	check(pthread_rwlock_unlock(&table_lock) == 0 && pthread_rwlock_unlock(&table_lock) == EPERM, "writer leaves");
	past(&until, CLOCK_REALTIME);
	check(pthread_rwlock_timedwrlock(&table_lock, &until) == 0 && pthread_rwlock_unlock(&table_lock) == 0,
	      "timed write lock of a free lock");
	for (int i = 0; i < BARRIER_THREADS; i++)
		pthread_create(&threads[i], NULL, run_once, NULL);
	for (int i = 0; i < BARRIER_THREADS; i++)
		pthread_join(threads[i], NULL);
	pthread_once(&once, count_once);
	check(once_runs == 1, "pthread_once ran once");
	check(pthread_barrier_init(&barrier, NULL, BARRIER_THREADS + 1) == 0, "barrier");
	for (int i = 0; i < BARRIER_THREADS; i++)
		pthread_create(&threads[i], NULL, meet, NULL);
	serial = pthread_barrier_wait(&barrier) == PTHREAD_BARRIER_SERIAL_THREAD;
	for (int i = 0; i < BARRIER_THREADS; i++)
		serial += joined(threads[i]);
	check(serial == 1 && pthread_barrier_destroy(&barrier) == 0, "exactly one serial thread at the barrier");
	check(sem_init(&semaphore, 0, 0) == 0 && fails_with(sem_trywait(&semaphore), EAGAIN), "empty semaphore");
	sem_init(&semaphore, 0, 0);
	past(&until, CLOCK_REALTIME);
	check(fails_with(sem_timedwait(&semaphore, &until), ETIMEDOUT), "semaphore timeout");
	pthread_create(&threads[0], NULL, post_later, NULL);
	check(sem_wait(&semaphore) == 0, "sem_wait woken by sem_post");
	pthread_join(threads[0], NULL);
	check(sem_post(&semaphore) == 0 && sem_getvalue(&semaphore, &value) == 0 && value == 1, "sem_getvalue");
	check(sem_trywait(&semaphore) == 0 && sem_destroy(&semaphore) == 0, "sem_trywait");
	check(pthread_spin_init(&spin, PTHREAD_PROCESS_PRIVATE) == 0 && pthread_spin_lock(&spin) == 0 &&
		      pthread_spin_trylock(&spin) == EBUSY && pthread_spin_unlock(&spin) == 0 &&
		      pthread_spin_destroy(&spin) == 0,
	      "spin lock");
}

static int ascending(const void *a, const void *b)
{
	int x = *(const int *)a, y = *(const int *)b;

	return (x > y) - (x < y);
}

static int ordered_by(const void *a, const void *b, void *direction)
{
	return ascending(a, b) * *(int *)direction;
}

static void sorting(void)
{
	static int values[1000];
	int ok = 1, down = -1, key = 0;
	unsigned seed = 42;

	for (int i = 0; i < 1000; i++)
		values[i] = rand_r(&seed) % 5000;
	qsort(values, 1000, sizeof(int), ascending);
	for (int i = 1; i < 1000; i++)
		ok &= values[i - 1] <= values[i];
	check(ok, "qsort of 1000 numbers");
	key = values[500];
	check(bsearch(&key, values, 1000, sizeof(int), ascending) != NULL, "bsearch finds a member");
	key = -1;
	check(bsearch(&key, values, 1000, sizeof(int), ascending) == NULL, "bsearch misses a stranger");
	qsort_r(values, 1000, sizeof(int), ordered_by, &down);
	for (int i = 1; i < 1000; i++)
		ok &= values[i - 1] >= values[i];
	check(ok, "qsort_r with an argument");
	qsort(values, 5, sizeof(int), ascending);
	check(values[0] <= values[1] && values[3] <= values[4], "qsort of a short array");
	srand(7);
	key = rand();
	srand(7);
	check(rand() == key && key >= 0 && key <= RAND_MAX, "srand repeats rand");
	check(abs(-5) == 5 && labs(-6L) == 6 && llabs(-7LL) == 7, "abs");
	check(div(-7, 2).quot == -3 && div(-7, 2).rem == -1 && lldiv(9, 4).rem == 1, "div rounds toward zero");
	check(atoll("-9000000000") == -9000000000LL, "atoll");
}

static void more_strings(void)
{
	char text[] = "one,two;;three";
	char buf[16], *cursor = text, *saved = NULL, *token;

	check(strcmp(strtok(text, ",;"), "one") == 0 && strcmp(strtok(NULL, ",;"), "two") == 0 &&
		      strcmp(strtok(NULL, ",;"), "three") == 0 && strtok(NULL, ",;") == NULL,
	      "strtok");
	strcpy(text, "a,b");
	check(strcmp(strtok_r(text, ",", &saved), "a") == 0 && strcmp(strtok_r(NULL, ",", &saved), "b") == 0,
	      "strtok_r");
	strcpy(text, "x,,y");
	cursor = text;
	token = strsep(&cursor, ",");
	check(strcmp(token, "x") == 0 && strcmp(strsep(&cursor, ","), "") == 0 && strcmp(strsep(&cursor, ","), "y") == 0 &&
		      cursor == NULL,
	      "strsep keeps empty fields");
	memset(buf, 'z', sizeof(buf));
	strncpy(buf, "hi", 5);
	check(memcmp(buf, "hi\0\0\0z", 6) == 0, "strncpy pads with zeros");
	strcpy(buf, "ab");
	check(strcmp(strncat(buf, "cdef", 2), "abcd") == 0, "strncat");
	check(stpcpy(buf, "xyz") == buf + 3, "stpcpy returns the end");
	check(strcasecmp("HamixOS", "hAMIXos") == 0 && strncasecmp("abcX", "ABCy", 3) == 0 && strcasecmp("a", "B") < 0,
	      "strcasecmp");
	strcpy(buf, "hello");
	check(strpbrk(buf, "xl") == buf + 2 && strpbrk(buf, "xyz") == NULL, "strpbrk finds the first");
	strcpy(buf, "abcabd");
	check(memmem(buf, 6, "abd", 3) == buf + 3 && memmem(buf, 6, "abe", 3) == NULL, "memmem finds a run");
	check(long_needles_agree_with_a_plain_search(), "memmem with long needles");
	check(memrchr(buf, 'a', 6) == buf + 3, "memrchr");
}

static void options(void)
{
	char *argv[] = {"prog", "-ab", "-c", "value", "-dinline", "--", "rest", NULL};
	char *bad[] = {"prog", "-x", "-c", NULL};
	int argc = 7, seen[4] = {0}, c;
	const char *c_arg = NULL, *d_arg = NULL;

	optind = 1;
	while ((c = getopt(argc, argv, "abc:d:")) != -1) {
		if (c >= 'a' && c <= 'd')
			seen[c - 'a']++;
		if (c == 'c')
			c_arg = optarg;
		if (c == 'd')
			d_arg = optarg;
	}
	check(seen[0] == 1 && seen[1] == 1 && seen[2] == 1 && seen[3] == 1, "getopt saw every option");
	check(c_arg && strcmp(c_arg, "value") == 0 && d_arg && strcmp(d_arg, "inline") == 0, "getopt arguments");
	check(optind == 6 && strcmp(argv[optind], "rest") == 0, "getopt stops after --");
	optreset = 1;
	optind = 1;
	check(getopt(3, bad, ":c:") == '?' && optopt == 'x', "unknown option");
	check(getopt(3, bad, ":c:") == ':' && optopt == 'c', "missing argument");
	optreset = 1;
	optind = 1;
}

static void selecting(void)
{
	int p[2];
	fd_set readable, writable;
	struct timeval now = {0, 0};

	check(pipe(p) == 0, "pipe for select");
	FD_ZERO(&readable);
	FD_SET(p[0], &readable);
	check(select(p[0] + 1, &readable, NULL, NULL, &now) == 0 && !FD_ISSET(p[0], &readable), "select on an empty pipe");
	FD_SET(p[0], &readable);
	FD_ZERO(&writable);
	FD_SET(p[1], &writable);
	check(write(p[1], "s", 1) == 1, "fill the pipe for select");
	check(select(p[1] + 1, &readable, &writable, NULL, NULL) == 2 && FD_ISSET(p[0], &readable) && FD_ISSET(p[1], &writable),
	      "select reports both ends");
	FD_ZERO(&readable);
	FD_SET(77, &readable);
	check(fails_with(select(78, &readable, NULL, NULL, &now), EBADF), "select on a closed descriptor");
	check(fails_with(select(-1, NULL, NULL, NULL, &now), EINVAL), "select with a negative count");
	close(p[0]);
	close(p[1]);
}

static int cleanups_run;
static pthread_mutex_t cancel_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t cancel_cond = PTHREAD_COND_INITIALIZER;
static volatile int cancel_ready;

static void note_cleanup(void *value)
{
	cleanups_run += (int)(intptr_t)value;
}

static void unlock_cleanup(void *mutex)
{
	cleanups_run += 100;
	pthread_mutex_unlock(mutex);
}

static void exit_deep(int depth)
{
	if (depth == 0)
		pthread_exit((void *)(intptr_t)77);
	exit_deep(depth - 1);
}

static void *exits_early(void *unused)
{
	(void)unused;
	pthread_cleanup_push(note_cleanup, (void *)1);
	pthread_cleanup_push(note_cleanup, (void *)10);
	exit_deep(5);
	pthread_cleanup_pop(0);
	pthread_cleanup_pop(0);
	return NULL;
}

static void *waits_forever(void *unused)
{
	(void)unused;
	pthread_mutex_lock(&cancel_lock);
	pthread_cleanup_push(unlock_cleanup, &cancel_lock);
	cancel_ready = 1;
	for (;;)
		pthread_cond_wait(&cancel_cond, &cancel_lock);
	pthread_cleanup_pop(1);
	return NULL;
}

static void *sleeps_long(void *unused)
{
	(void)unused;
	cancel_ready = 1;
	sleep(60);
	return NULL;
}

static void *ignores_cancel(void *unused)
{
	int old = -1;
	(void)unused;
	pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, &old);
	cancel_ready = 1;
	while (cancel_ready != 2)
		sched_yield();
	pthread_setcancelstate(PTHREAD_CANCEL_ENABLE, &old);
	pthread_testcancel();
	return (void *)(intptr_t)(old == PTHREAD_CANCEL_DISABLE ? 5 : 6);
}

static char *volatile stack_seen;

static void *reports_stack(void *unused)
{
	char here;
	(void)unused;
	stack_seen = &here;
	return NULL;
}

static void wait_ready(void)
{
	while (!cancel_ready)
		sched_yield();
}

static void thread_endings(void)
{
	pthread_t thread;
	pthread_attr_t attr;
	void *result = NULL;
	struct timespec before, after;
	check(pthread_create(&thread, NULL, exits_early, NULL) == 0 && pthread_join(thread, &result) == 0 &&
	          result == (void *)77 && cleanups_run == 11,
	      "pthread_exit from a nested call runs cleanup handlers");
	cleanups_run = 0;
	cancel_ready = 0;
	pthread_create(&thread, NULL, waits_forever, NULL);
	wait_ready();
	pthread_mutex_lock(&cancel_lock);
	pthread_mutex_unlock(&cancel_lock);
	check(pthread_cancel(thread) == 0 && pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED &&
	          cleanups_run == 100,
	      "cancel wakes pthread_cond_wait and runs cleanup with the mutex held");
	check(pthread_mutex_trylock(&cancel_lock) == 0 && pthread_mutex_unlock(&cancel_lock) == 0,
	      "cancel cleanup released the mutex");
	cancel_ready = 0;
	clock_gettime(CLOCK_MONOTONIC, &before);
	pthread_create(&thread, NULL, sleeps_long, NULL);
	wait_ready();
	check(pthread_cancel(thread) == 0 && pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED,
	      "cancel interrupts sleep");
	clock_gettime(CLOCK_MONOTONIC, &after);
	check(after.tv_sec - before.tv_sec < 30, "cancelled sleep ends early");
	cancel_ready = 0;
	pthread_create(&thread, NULL, ignores_cancel, NULL);
	wait_ready();
	pthread_cancel(thread);
	cancel_ready = 2;
	check(pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED, "disabled cancel waits for enable");
	int type = -1;
	check(pthread_setcanceltype(PTHREAD_CANCEL_ASYNCHRONOUS, &type) == 0 && type == PTHREAD_CANCEL_DEFERRED &&
	          pthread_setcanceltype(PTHREAD_CANCEL_DEFERRED, &type) == 0 && type == PTHREAD_CANCEL_ASYNCHRONOUS &&
	          pthread_setcanceltype(1, NULL) == EINVAL,
	      "cancellation types");
	size_t size = 64 * 1024;
	char *stack = malloc(size);
	check(pthread_attr_init(&attr) == 0 && pthread_attr_setstack(&attr, stack, size) == 0, "pthread_attr_setstack");
	check(pthread_create(&thread, &attr, reports_stack, NULL) == 0 && pthread_join(thread, NULL) == 0 &&
	          stack_seen >= stack && stack_seen < stack + size,
	      "thread runs on the given stack");
	check(pthread_attr_setstack(&attr, NULL, size) == EINVAL, "null stack rejected");
	free(stack);
}

static void *outlives_main(void *unused)
{
	(void)unused;
	struct timespec brief = { 0, 100 * 1000 * 1000 };
	nanosleep(&brief, NULL);
	say("hxlibc-test: worker outlived main\n");
	return NULL;
}

static int main_exits(void)
{
	pthread_t thread;
	pthread_create(&thread, NULL, outlives_main, NULL);
	pthread_exit(NULL);
}

static void *block_everything(void *inherited)
{
	sigset_t all, seen;

	sigemptyset(&seen);
	pthread_sigmask(SIG_BLOCK, NULL, &seen);
	*(int *)inherited = sigismember(&seen, SIGUSR2);
	sigfillset(&all);
	pthread_sigmask(SIG_BLOCK, &all, NULL);
	return NULL;
}

static void thread_signal_masks(void)
{
	pthread_t thread;
	sigset_t usr2, mine;
	int inherited = 0;

	sigemptyset(&usr2);
	sigaddset(&usr2, SIGUSR2);
	sigprocmask(SIG_BLOCK, &usr2, NULL);
	check(pthread_create(&thread, NULL, block_everything, &inherited) == 0 && pthread_join(thread, NULL) == 0,
	      "a thread blocks every signal");
	check(inherited == 1, "a new thread inherits the signal mask");
	sigprocmask(SIG_UNBLOCK, &usr2, NULL);
	sigprocmask(SIG_BLOCK, NULL, &mine);
	check(!sigismember(&mine, SIGTERM) && !sigismember(&mine, SIGUSR1),
	      "another thread's mask leaves the main thread's alone");
	handle(SIGUSR1, count, 0);
	caught = 0;
	kill(getpid(), SIGUSR1);
	check(caught == 1, "the main thread still takes signals");
}

static void threads(void)
{
	pthread_t thread;
	pthread_attr_t attr;
	size_t stack = 0;
	void *result = NULL;
	char base[2];
	struct timespec brief = { 0, 20 * 1000 * 1000 };
	thread_signal_masks();
	check(pthread_key_create(&slot, destroy_slot) == 0, "pthread_key_create");
	check(pthread_attr_init(&attr) == 0 && pthread_attr_setstacksize(&attr, 128 * 1024) == 0, "thread attributes");
	check(pthread_attr_getstacksize(&attr, &stack) == 0 && stack == 128 * 1024, "stack size kept");
	check(pthread_attr_setstacksize(&attr, 16) == EINVAL, "stack below the minimum");
	check(fails_with(hx_futex_wait(&gate, 1, NULL), EAGAIN), "futex wait on a changed value");
	check(fails_with(hx_futex_wait(&gate, 0, &brief), ETIMEDOUT), "futex wait times out");
	check(pthread_create(&thread, &attr, worker, base) == 0, "pthread_create");
	while (__atomic_load_n(&gate, __ATOMIC_ACQUIRE) == 0)
		hx_futex_wait(&gate, 0, NULL);
	check(pthread_join(thread, &result) == 0 && result == base + 1, "pthread_join returns the value");
	check(destroyed == 7, "key destructor ran at thread exit");
	check(pthread_join(pthread_self(), NULL) == ESRCH, "join of the main thread");
	check(pthread_equal(pthread_self(), pthread_self()), "pthread_equal");
	check(pthread_key_delete(slot) == 0 && pthread_setspecific(slot, &gate) == EINVAL, "deleted key");
	check(pthread_attr_destroy(&attr) == 0, "pthread_attr_destroy");
}

static void classes(void)
{
	int counts[6] = { 0 };
	for (int c = 0; c < 256; c++) {
		counts[0] += isalpha(c) != 0;
		counts[1] += isdigit(c) != 0;
		counts[2] += isspace(c) != 0;
		counts[3] += ispunct(c) != 0;
		counts[4] += iscntrl(c) != 0;
		counts[5] += isprint(c) != 0;
	}
	check(counts[0] == 52 && counts[1] == 10 && counts[2] == 6, "letters, digits and spaces in the C locale");
	check(counts[3] == 32 && counts[4] == 33 && counts[5] == 95, "punctuation, controls and printables");
	check(isalnum('z') && !isalnum('_') && isxdigit('F') && !isxdigit('g'), "isalnum and isxdigit");
	check(isblank('\t') && !isblank('\n') && isgraph('~') && !isgraph(' '), "isblank and isgraph");
	check(isupper('Q') && !isupper('q') && islower('q') && !islower(0xd0), "case tests");
	check(toupper('a') == 'A' && tolower('Z') == 'z' && toupper('1') == '1' && toupper(0xe9) == 0xe9, "case mapping");
	check(!isalpha(-1) && tolower(-1) == -1, "EOF is no class");
}

static int poll_key(void)
{
	struct pollfd key = { STDIN_FILENO, POLLIN, 0 };
	char line[64];
	ssize_t n;

	int status = fcntl(STDIN_FILENO, F_GETFL);

	check(poll(&key, 1, 0) == 0, "no key typed yet");
	check(fcntl(STDIN_FILENO, F_SETFL, status | O_NONBLOCK) == 0, "nonblocking terminal");
	errno = 0;
	check(read(STDIN_FILENO, line, 1) == -1 && errno == EAGAIN, "terminal without input: EAGAIN");
	printf("hxlibc-test: poll waiting\n");
	fflush(stdout);
	if (poll(&key, 1, -1) != 1 || !(key.revents & POLLIN))
		return 1;
	n = read(STDIN_FILENO, line, sizeof(line) - 1);
	fcntl(STDIN_FILENO, F_SETFL, status);
	if (n <= 0)
		return 1;
	line[n] = 0;
	printf("hxlibc-test: polled %s", line);
	return failures != 0;
}

static int late_writer_fd;

static void *late_writer(void *arg)
{
	struct timespec nap = { 0, 30 * 1000 * 1000 };
	(void)arg;
	nanosleep(&nap, NULL);
	check(write(late_writer_fd, "z", 1) == 1, "late write");
	return NULL;
}

static void polling(void)
{
	int p[2];
	char c;
	struct pollfd pair[2];
	struct pollfd bad = { 77, POLLIN, 0 };
	struct pollfd ignored = { -1, POLLIN, 7 };
	struct timespec before, after;
	pthread_t writer;
	int fd;

	check(pipe(p) == 0, "pipe for poll");
	pair[0] = (struct pollfd){ p[0], POLLIN, 0 };
	pair[1] = (struct pollfd){ p[1], POLLOUT, 0 };
	check(poll(pair, 2, 0) == 1 && pair[0].revents == 0 && pair[1].revents == POLLOUT, "empty pipe: only writable");
	clock_gettime(CLOCK_MONOTONIC, &before);
	check(poll(pair, 1, 40) == 0, "poll times out");
	clock_gettime(CLOCK_MONOTONIC, &after);
	check((after.tv_sec - before.tv_sec) * 1000000000L + (after.tv_nsec - before.tv_nsec) >= 40000000L,
	      "poll waits for the timeout");
	late_writer_fd = p[1];
	check(pthread_create(&writer, NULL, late_writer, NULL) == 0, "start late writer");
	check(poll(pair, 1, -1) == 1 && pair[0].revents == POLLIN, "poll wakes on data from another thread");
	check(pthread_join(writer, NULL) == 0, "join late writer");
	check(read(p[0], &c, 1) == 1 && c == 'z', "read polled byte");
	check(close(p[1]) == 0, "close writer");
	check(poll(pair, 1, 0) == 1 && (pair[0].revents & POLLHUP), "hang-up after the writer closes");
	check(close(p[0]) == 0, "close reader");
	check(pipe(p) == 0 && close(p[0]) == 0, "pipe without a reader");
	pair[1] = (struct pollfd){ p[1], POLLOUT, 0 };
	check(poll(&pair[1], 1, 0) == 1 && (pair[1].revents & POLLERR), "error without a reader");
	check(close(p[1]) == 0, "close lonely writer");
	check(poll(&bad, 1, 0) == 1 && bad.revents == POLLNVAL, "closed descriptor");
	check(poll(&ignored, 1, 0) == 0 && ignored.revents == 0, "negative descriptor is skipped");
	fd = open("/tmp/polled", O_RDWR | O_CREAT | O_TRUNC, 0600);
	pair[0] = (struct pollfd){ fd, POLLIN | POLLOUT, 0 };
	check(poll(pair, 1, -1) == 1 && pair[0].revents == (POLLIN | POLLOUT), "regular file is always ready");
	check(close(fd) == 0 && unlink("/tmp/polled") == 0, "remove polled file");
}

static void nonblocking(void)
{
	int p[2];
	int on = 1, copy;
	char buf[1024];
	size_t filled = 0;
	ssize_t n;

	check(pipe(p) == 0, "pipe for nonblocking");
	check(fcntl(p[0], F_SETFL, O_NONBLOCK) == 0 && (fcntl(p[0], F_GETFL) & O_NONBLOCK), "set O_NONBLOCK");
	errno = 0;
	check(read(p[0], buf, 1) == -1 && errno == EAGAIN, "empty pipe: EAGAIN");
	check(write(p[1], "ab", 2) == 2 && read(p[0], buf, sizeof buf) == 2 && buf[0] == 'a', "nonblocking read gets data");
	check(ioctl(p[1], FIONBIO, &on) == 0 && (fcntl(p[1], F_GETFL) & O_NONBLOCK), "FIONBIO");
	memset(buf, 'x', sizeof buf);
	while ((n = write(p[1], buf, sizeof buf)) > 0)
		filled += (size_t)n;
	check(n == -1 && errno == EAGAIN && filled > 0, "full pipe: EAGAIN");
	copy = dup(p[0]);
	check(copy >= 0 && (fcntl(copy, F_GETFL) & O_NONBLOCK) && fcntl(copy, F_SETFL, 0) == 0 &&
	          !(fcntl(p[0], F_GETFL) & O_NONBLOCK) && (fcntl(p[1], F_GETFL) & O_NONBLOCK) && close(copy) == 0,
	      "dup shares O_NONBLOCK");
	check(fcntl(p[0], F_SETFL, O_NONBLOCK) == 0, "set O_NONBLOCK again");
	check(fcntl(p[0], F_SETFL, 0) == 0 && !(fcntl(p[0], F_GETFL) & O_NONBLOCK), "clear O_NONBLOCK");
	check(read(p[0], buf, 1) == 1, "blocking read after clearing");
	check(ioctl(p[0], FIOCLEX) == 0 && fcntl(p[0], F_GETFD) == FD_CLOEXEC, "FIOCLEX");
	check(ioctl(p[0], FIONCLEX) == 0 && fcntl(p[0], F_GETFD) == 0, "FIONCLEX");
	check(close(p[0]) == 0 && close(p[1]) == 0, "close nonblocking pipe");
}

static void spawn_attributes(void)
{
	posix_spawnattr_t attr;
	sigset_t set, got;
	char *argv[] = { "hxlibc-test", "exit", "3", NULL };
	pid_t pid;
	int status;

	check(posix_spawnattr_init(&attr) == 0, "spawnattr init");
	sigemptyset(&set);
	sigaddset(&set, SIGPIPE);
	check(posix_spawnattr_setsigdefault(&attr, &set) == 0, "setsigdefault");
	check(posix_spawnattr_getsigdefault(&attr, &got) == 0 && sigismember(&got, SIGPIPE) == 1, "getsigdefault");
	sigemptyset(&set);
	check(posix_spawnattr_setsigmask(&attr, &set) == 0, "setsigmask");
	check(posix_spawnattr_setflags(&attr, POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK) == 0, "spawn flags");
	check(posix_spawn(&pid, "/bin/hxlibc-test", NULL, &attr, argv, environ) == 0, "spawn with signal attributes");
	check(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 3, "child of signal spawn");
	sigaddset(&set, SIGUSR1);
	check(posix_spawnattr_setsigmask(&attr, &set) == 0, "non-empty mask stored");
	check(posix_spawnattr_getsigmask(&attr, &got) == 0 && sigismember(&got, SIGUSR1) == 1, "getsigmask");
	check(posix_spawn(&pid, "/bin/hxlibc-test", NULL, &attr, argv, environ) == 0, "non-empty child mask");
	check(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 3, "child with a mask");
	check(posix_spawnattr_destroy(&attr) == 0, "spawnattr destroy");
}

static void at_exit(void)
{
	say("hxlibc-test: atexit handler ran\n");
}

static int write_read_only_page(void)
{
	volatile char *page = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);

	if (page == MAP_FAILED || mprotect((void *)page, 4096, PROT_READ) != 0)
		return 2;
	page[0] = 1;
	return 0;
}

static int all_bytes(const volatile unsigned char *p, size_t n, unsigned char value)
{
	for (size_t i = 0; i < n; i++)
		if (p[i] != value)
			return 0;
	return 1;
}

static void memory_maps(void)
{
	const size_t page = (size_t)getpagesize();
	const size_t big = 8u << 20;
	static const char text[] = "mapped file contents";
	char *const argv[] = {SELF, "mapped-fault", NULL};
	unsigned char *p, *q, *r;
	pid_t pid;
	int fd, status;

	check(page == (size_t)sysconf(_SC_PAGESIZE) && page == 4096, "getpagesize");
	p = mmap(NULL, 3 * page, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
	check(p != MAP_FAILED && ((uintptr_t)p % page) == 0 && all_bytes(p, 3 * page, 0), "anonymous mapping is zeroed");
	memset(p, 0xab, 3 * page);
	check(mprotect(p, page, PROT_READ) == 0 && p[0] == 0xab, "mprotect to read-only keeps the data");
	check(fails_with(mprotect(p, page, PROT_WRITE | PROT_EXEC), ENOTSUP), "W^X in mprotect");
	check(mprotect(p, page, PROT_NONE) == 0 && mprotect(p, page, PROT_READ | PROT_WRITE) == 0 && p[1] == 0xab,
	    "PROT_NONE and back keeps the data");
	check(msync(p, 3 * page, MS_SYNC) == 0 && msync(p, page, MS_ASYNC | MS_INVALIDATE) == 0, "msync");
	check(munmap(p, 3 * page) == 0, "munmap");
	check(fails_with(mprotect(p, page, PROT_READ), ENOMEM), "mprotect after munmap");
	check(fails_with(msync(p, page, MS_SYNC), ENOMEM), "msync after munmap");
	q = mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
	check(q != MAP_FAILED && all_bytes(q, page, 0), "a reused page is zeroed");
	check(munmap(q, page) == 0, "munmap the reused page");

	r = mmap(NULL, 16 * page, PROT_NONE, MAP_PRIVATE | MAP_ANON, -1, 0);
	check(r != MAP_FAILED, "reserve with PROT_NONE");
	q = mmap(r + 4 * page, 2 * page, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON | MAP_FIXED, -1, 0);
	check(q == r + 4 * page && all_bytes(q, 2 * page, 0), "MAP_FIXED inside the reservation");
	q[page] = 7;
	check(munmap(r + 4 * page, page) == 0 && q[page] == 7, "partial munmap keeps the rest");
	check(fails_with(mprotect(r, 8 * page, PROT_READ), ENOMEM), "mprotect over a hole");
	check(munmap(r, 16 * page) == 0, "munmap the reservation");

	p = mmap(NULL, big, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
	check(p != MAP_FAILED, "map 8 MiB");
	if (p != MAP_FAILED) {
		p[0] = 1;
		p[big - 1] = 2;
		check(p[0] == 1 && p[big - 1] == 2 && munmap(p, big) == 0, "touch and unmap 8 MiB");
	}

	check(mmap(NULL, 0, PROT_READ, MAP_PRIVATE | MAP_ANON, -1, 0) == MAP_FAILED && errno == EINVAL, "zero length");
	check(mmap(NULL, page, PROT_READ, MAP_ANON, -1, 0) == MAP_FAILED && errno == EINVAL, "neither shared nor private");
	check(mmap(NULL, page, PROT_READ, MAP_PRIVATE | MAP_ANON, 0, 0) == MAP_FAILED && errno == EINVAL,
	    "anonymous with a descriptor");
	check(mmap(NULL, page, PROT_WRITE | PROT_EXEC, MAP_PRIVATE | MAP_ANON, -1, 0) == MAP_FAILED && errno == ENOTSUP,
	    "W^X in mmap");
	check(mmap((void *)((uintptr_t)text & ~(uintptr_t)(page - 1)), page, PROT_READ, MAP_PRIVATE | MAP_ANON | MAP_FIXED, -1, 0) == MAP_FAILED && errno == EINVAL,
	    "MAP_FIXED over memory mmap does not own");
	check(posix_madvise(NULL, page, POSIX_MADV_WILLNEED) == 0 && posix_madvise(NULL, page, 99) == EINVAL,
	    "posix_madvise");

	fd = open("/tmp/mapped", O_RDWR | O_CREAT | O_TRUNC, 0600);
	check(fd >= 0 && write(fd, text, sizeof(text)) == (ssize_t)sizeof(text), "write a file to map");
	p = mmap(NULL, 2 * page, PROT_READ, MAP_PRIVATE, fd, 0);
	check(p != MAP_FAILED && memcmp(p, text, sizeof(text)) == 0 && all_bytes(p + sizeof(text), 2 * page - sizeof(text), 0),
	    "private file mapping");
	check(p == MAP_FAILED || munmap(p, 2 * page) == 0, "unmap the file mapping");
	check(mmap(NULL, page, PROT_READ, MAP_PRIVATE, fd, 1) == MAP_FAILED && errno == EINVAL, "unaligned file offset");
	q = mmap(NULL, page, PROT_READ, MAP_SHARED, fd, 0);
	check(q != MAP_FAILED && memcmp(q, text, sizeof(text)) == 0, "shared mapping of a file in /tmp");
	check(q == MAP_FAILED || munmap(q, page) == 0, "unmap the shared file mapping");
	check(close(fd) == 0, "close the mapped file");
	fd = open("/bin/sh", O_RDONLY);
	check(fd >= 0 && mmap(NULL, page, PROT_READ, MAP_SHARED, fd, 0) == MAP_FAILED && errno == ENODEV,
	    "the initrd has no shared mappings");
	check(fd >= 0 && close(fd) == 0, "close the initrd file");
	fd = open("/tmp/mapped", O_WRONLY);
	check(mmap(NULL, page, PROT_READ, MAP_PRIVATE, fd, 0) == MAP_FAILED && errno == EACCES,
	    "map a write-only descriptor");
	check(close(fd) == 0 && unlink("/tmp/mapped") == 0, "clean up the mapped file");

	check(posix_spawn(&pid, SELF, NULL, NULL, argv, environ) == 0, "spawn a child that writes a read-only page");
	check(waitpid(pid, &status, 0) == pid && WIFSIGNALED(status) && WTERMSIG(status) == SIGSEGV,
	    "writing a read-only page is SIGSEGV");
}

#define SHARED_NAME "/hx-shared"

static int write_shared_object(void)
{
	int fd = shm_open(SHARED_NAME, O_RDWR, 0);
	char *p;

	if (fd < 0)
		return 2;
	p = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	if (p == MAP_FAILED)
		return 3;
	close(fd);
	strcpy(p + 100, "from the child");
	return munmap(p, 4096) == 0 ? 0 : 4;
}

static int touch_truncated_object(void)
{
	int fd = memfd_create("truncated", MFD_CLOEXEC);
	volatile char *p;

	if (fd < 0 || ftruncate(fd, 4096) != 0)
		return 2;
	p = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	if (p == MAP_FAILED || ftruncate(fd, 0) != 0)
		return 3;
	p[0] = 1;
	return 0;
}

static void shared_memory(void)
{
	const size_t page = 4096;
	char *const writer[] = {SELF, "shm-writer", NULL};
	char *const truncated[] = {SELF, "shm-truncated", NULL};
	char *p, *q, buffer[16];
	struct stat st;
	pid_t pid;
	int fd, ro, status;

	check(fails_with(shm_open("no-slash", O_RDWR | O_CREAT, 0600), EINVAL), "shm name without a slash");
	check(fails_with(shm_open("/a/b", O_RDWR | O_CREAT, 0600), EINVAL), "shm name with two components");
	check(fails_with(shm_open(SHARED_NAME, O_WRONLY | O_CREAT, 0600), EINVAL), "write-only shm_open");
	check(fails_with(shm_open(SHARED_NAME, O_RDWR, 0), ENOENT), "missing shm object");
	fd = shm_open(SHARED_NAME, O_RDWR | O_CREAT | O_EXCL, 0600);
	check(fd >= 0 && (fcntl(fd, F_GETFD) & FD_CLOEXEC), "shm_open creates with FD_CLOEXEC");
	check(fails_with(shm_open(SHARED_NAME, O_RDWR | O_CREAT | O_EXCL, 0600), EEXIST), "shm_open O_EXCL");
	check(ftruncate(fd, 2 * page) == 0 && fstat(fd, &st) == 0 && st.st_size == (off_t)(2 * page), "ftruncate");
	check(fails_with(ftruncate(fd, -1), EINVAL), "ftruncate to a negative length");
	p = mmap(NULL, 2 * page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	q = mmap(NULL, 2 * page, PROT_READ, MAP_SHARED, fd, 0);
	check(p != MAP_FAILED && q != MAP_FAILED && p != q, "two shared mappings");
	if (p == MAP_FAILED || q == MAP_FAILED)
		return;
	strcpy(p + page + 8, "shared");
	check(strcmp(q + page + 8, "shared") == 0, "a write shows through the other mapping");
	check(pread(fd, buffer, 7, page + 8) == 7 && strcmp(buffer, "shared") == 0, "read sees the mapped write");
	check(pwrite(fd, "pw", 2, 0) == 2 && p[0] == 'p' && q[1] == 'w', "a write shows in both mappings");
	check(close(fd) == 0 && p[0] == 'p', "the mapping outlives close");
	check(posix_spawn(&pid, SELF, NULL, NULL, writer, environ) == 0, "spawn a child that writes the object");
	check(waitpid(pid, &status, 0) == pid && WIFEXITED(status) && WEXITSTATUS(status) == 0,
	    "the child mapped the object by name");
	check(strcmp(p + 100, "from the child") == 0, "the parent sees the child's write");
	check(shm_unlink(SHARED_NAME) == 0 && fails_with(shm_unlink(SHARED_NAME), ENOENT), "shm_unlink");
	check(strcmp(q + 100, "from the child") == 0, "the mapping outlives shm_unlink");
	check(munmap(p, 2 * page) == 0 && munmap(q, 2 * page) == 0, "unmap the shared mappings");

	fd = shm_open(SHARED_NAME, O_RDWR | O_CREAT, 0600);
	check(fd >= 0 && ftruncate(fd, page) == 0, "a one-page object");
	check(mmap(NULL, 2 * page, PROT_READ, MAP_SHARED, fd, 0) == MAP_FAILED && errno == ENXIO, "map past the end");
	ro = shm_open(SHARED_NAME, O_RDONLY, 0);
	check(ro >= 0 && mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_SHARED, ro, 0) == MAP_FAILED && errno == EACCES,
	    "a writable mapping needs a read-write descriptor");
	q = mmap(NULL, page, PROT_READ, MAP_SHARED, ro, 0);
	check(q != MAP_FAILED && fails_with(mprotect(q, page, PROT_READ | PROT_WRITE), EACCES),
	    "mprotect cannot add write to a read-only mapping");
	check(q == MAP_FAILED || munmap(q, page) == 0, "unmap the read-only mapping");
	check(close(ro) == 0 && close(fd) == 0 && shm_unlink(SHARED_NAME) == 0, "clean up the one-page object");

	fd = memfd_create("buffer", MFD_CLOEXEC);
	check(fd >= 0 && ftruncate(fd, page) == 0, "memfd_create");
	p = mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	check(p != MAP_FAILED && p[5] == 0, "map a memfd");
	if (p != MAP_FAILED) {
		p[5] = 42;
		check(pread(fd, buffer, 1, 5) == 1 && buffer[0] == 42 && munmap(p, page) == 0, "memfd data");
	}
	check(close(fd) == 0, "close the memfd");
	fd = shm_open(SHM_ANON, O_RDWR, 0600);
	check(fd >= 0 && close(fd) == 0, "SHM_ANON");
	check(fails_with(memfd_create("x", 0x80), EINVAL), "memfd_create with an unknown flag");

	check(posix_spawn(&pid, SELF, NULL, NULL, truncated, environ) == 0, "spawn a child that truncates its mapping");
	check(waitpid(pid, &status, 0) == pid && WIFSIGNALED(status) && WTERMSIG(status) == SIGSEGV,
	    "a page cut off by ftruncate faults");
}

static char alternate[SIGSTKSZ];
static volatile sig_atomic_t alarms, alarm_on_alternate;

static void count_alarm(int sig)
{
	char marker;
	(void)sig;
	alarms++;
	alarm_on_alternate = &marker >= alternate && &marker < alternate + sizeof(alternate);
}

static volatile int timer_hits;
static volatile int timer_code;
static volatile int timer_cookie;
static volatile int thread_ticks;

static void count_timer(int sig, siginfo_t *info, void *context)
{
	(void)sig;
	(void)context;
	timer_hits++;
	timer_code = info->si_code;
	timer_cookie = info->si_value.sival_int;
}

static void tick_thread(union sigval value)
{
	__atomic_fetch_add(&thread_ticks, value.sival_int, __ATOMIC_ACQ_REL);
}

static void nap_ms(long ms)
{
	struct timespec left = { ms / 1000, (ms % 1000) * 1000000 };
	while (nanosleep(&left, &left) != 0 && errno == EINTR)
		;
}

static void posix_timers(void)
{
	struct sigaction act;
	struct sigevent event;
	struct itimerspec spec, now;
	timer_t timer;
	sigset_t blocked;

	memset(&act, 0, sizeof(act));
	act.sa_sigaction = count_timer;
	act.sa_flags = SA_SIGINFO;
	sigemptyset(&act.sa_mask);
	check(sigaction(SIGUSR1, &act, NULL) == 0, "timer handler");
	memset(&event, 0, sizeof(event));
	event.sigev_notify = SIGEV_SIGNAL;
	event.sigev_signo = SIGUSR1;
	event.sigev_value.sival_int = 4242;
	check(timer_create(CLOCK_MONOTONIC, &event, &timer) == 0, "timer_create with a signal");
	memset(&spec, 0, sizeof(spec));
	spec.it_value.tv_nsec = 20 * 1000 * 1000;
	spec.it_interval.tv_nsec = 20 * 1000 * 1000;
	check(timer_settime(timer, 0, &spec, NULL) == 0, "timer_settime periodic");
	check(timer_gettime(timer, &now) == 0 && now.it_interval.tv_nsec == 20 * 1000 * 1000 &&
	          (now.it_value.tv_sec > 0 || now.it_value.tv_nsec > 0),
	      "timer_gettime of an armed timer");
	nap_ms(300);
	memset(&spec, 0, sizeof(spec));
	check(timer_settime(timer, 0, &spec, &now) == 0 && now.it_interval.tv_nsec == 20 * 1000 * 1000,
	      "timer disarmed, old value returned");
	check(timer_hits >= 3, "periodic timer signals");
	check(timer_code == SI_TIMER && timer_cookie == 4242, "timer siginfo has SI_TIMER and the value");
	int hits = timer_hits;
	nap_ms(80);
	check(timer_hits == hits, "disarmed timer stays quiet");
	sigemptyset(&blocked);
	sigaddset(&blocked, SIGUSR1);
	sigprocmask(SIG_BLOCK, &blocked, NULL);
	spec.it_value.tv_nsec = 5 * 1000 * 1000;
	spec.it_interval.tv_nsec = 5 * 1000 * 1000;
	timer_settime(timer, 0, &spec, NULL);
	nap_ms(100);
	memset(&spec, 0, sizeof(spec));
	timer_settime(timer, 0, &spec, NULL);
	hits = timer_hits;
	sigprocmask(SIG_UNBLOCK, &blocked, NULL);
	check(timer_hits == hits + 1 && timer_getoverrun(timer) > 0, "blocked timer signal counts overruns");
	check(timer_delete(timer) == 0 && timer_delete(timer) == -1 && errno == EINVAL, "timer_delete");
	memset(&event, 0, sizeof(event));
	event.sigev_notify = SIGEV_THREAD;
	event.sigev_notify_function = tick_thread;
	event.sigev_value.sival_int = 3;
	check(timer_create(CLOCK_REALTIME, &event, &timer) == 0, "timer_create with a thread");
	spec.it_value.tv_nsec = 10 * 1000 * 1000;
	timer_settime(timer, 0, &spec, NULL);
	for (int i = 0; i < 200 && __atomic_load_n(&thread_ticks, __ATOMIC_ACQUIRE) == 0; i++)
		nap_ms(5);
	check(thread_ticks == 3, "SIGEV_THREAD runs the function");
	check(timer_delete(timer) == 0, "thread timer deleted");
	event.sigev_notify = SIGEV_NONE;
	check(timer_create(CLOCK_MONOTONIC, &event, &timer) == 0, "timer_create without notification");
	spec.it_value.tv_sec = 5;
	spec.it_value.tv_nsec = 0;
	timer_settime(timer, 0, &spec, NULL);
	check(timer_gettime(timer, &now) == 0 && now.it_value.tv_sec <= 5 && now.it_value.tv_sec >= 4,
	      "SIGEV_NONE timer counts down");
	check(timer_delete(timer) == 0, "silent timer deleted");
	check(timer_create(12345, NULL, &timer) == -1 && errno == EINVAL, "unknown clock rejected");
	act.sa_handler = SIG_DFL;
	act.sa_flags = 0;
	sigaction(SIGUSR1, &act, NULL);
}

static void alarms_and_stacks(void)
{
	stack_t stack = {alternate, sizeof(alternate), 0}, old;
	check(sigaltstack(&stack, NULL) == 0, "sigaltstack installs a stack");
	check(sigaltstack(NULL, &old) == 0 && old.ss_sp == alternate && old.ss_flags == 0, "sigaltstack reports it");
	stack_t tiny = {alternate, 100, 0};
	check(fails_with(sigaltstack(&tiny, NULL), ENOMEM), "sigaltstack refuses a tiny stack");
	struct sigaction action = {0};
	action.sa_handler = count_alarm;
	action.sa_flags = SA_ONSTACK;
	check(sigaction(SIGALRM, &action, NULL) == 0, "SA_ONSTACK handler");
	struct itimerval once = {{0, 0}, {0, 20000}}, now;
	check(setitimer(ITIMER_REAL, &once, NULL) == 0, "setitimer arms");
	check(getitimer(ITIMER_REAL, &now) == 0 && (now.it_value.tv_sec > 0 || now.it_value.tv_usec > 0), "getitimer sees time left");
	while (alarms == 0)
		pause();
	check(alarms == 1 && alarm_on_alternate, "the alarm handler ran on the alternate stack");
	struct itimerval periodic = {{0, 10000}, {0, 10000}}, off = {{0, 0}, {0, 0}},
	                 rapid = {{0, 1}, {10, 0}};
	check(setitimer(ITIMER_REAL, &periodic, NULL) == 0, "periodic timer");
	while (alarms < 4)
		pause();
	check(setitimer(ITIMER_REAL, &off, &now) == 0 && now.it_interval.tv_usec == 10000, "setitimer returns the old interval");
	check(setitimer(ITIMER_REAL, &rapid, NULL) == 0 && setitimer(ITIMER_REAL, &off, &now) == 0 &&
	          now.it_interval.tv_usec >= 1 && now.it_interval.tv_usec < 1000,
	      "a period shorter than the clock allows is rounded up");
	check(fails_with(setitimer(ITIMER_VIRTUAL, &off, NULL), EINVAL), "only ITIMER_REAL");
	signal(SIGALRM, SIG_DFL);
	stack_t disable = {NULL, 0, SS_DISABLE};
	check(sigaltstack(&disable, NULL) == 0 && sigaltstack(NULL, &old) == 0 && old.ss_flags == SS_DISABLE, "SS_DISABLE");
}

static void scanning(void)
{
	int a = 0, n = 0;
	unsigned u = 0;
	long l = 0;
	double d = 0;
	float f = 0;
	char word[16] = "", rest[16] = "";
	check(sscanf("  42 -17 0x1f", "%d %ld %x", &a, &l, &u) == 3 && a == 42 && l == -17 && u == 31, "sscanf integers");
	check(sscanf("3.5e2 -0.25", "%lf %f", &d, &f) == 2 && d == 350.0 && f == -0.25f, "sscanf floats");
	check(sscanf("key=value;tail", "%15[^=]=%15[^;];%n", word, rest, &n) == 2 && strcmp(word, "key") == 0 &&
	          strcmp(rest, "value") == 0 && n == 10,
	      "sscanf scan sets and %n");
	check(sscanf("abc", "%d", &a) == 0, "sscanf matching failure");
	check(sscanf("", "%d", &a) == EOF, "sscanf input failure");
	check(sscanf("7 abc % 9", "%2$d %1$15[^ ] %% %3$d", word, &a, &n) == 3 && a == 7 && n == 9 &&
	      strcmp(word, "abc") == 0, "sscanf arguments by number");
	check(sscanf("07 010", "%i %i", &a, &n) == 2 && a == 7 && n == 8, "sscanf %i bases");
	check(sscanf("MemTotal:  8000 kB", "MemTotal: %ld kB", &l) == 1 && l == 8000, "sscanf literal text");
	FILE *f2 = fopen("/tmp/scan", "w+");
	check(f2 && fputs("12 apples\n", f2) >= 0 && fseek(f2, 0, SEEK_SET) == 0, "file for fscanf");
	check(fscanf(f2, "%d %15s", &a, word) == 2 && a == 12 && strcmp(word, "apples") == 0, "fscanf");
	fclose(f2);
	unlink("/tmp/scan");
}

static void wide_text(void)
{
	check(setlocale(LC_ALL, "C") && MB_CUR_MAX == 1, "C locale is single byte");
	check(strcmp(nl_langinfo(CODESET), "ASCII") == 0, "C codeset");
	check(setlocale(LC_ALL, "C.UTF-8") && MB_CUR_MAX == 4, "C.UTF-8 locale");
	check(strcmp(setlocale(LC_CTYPE, NULL), "C.UTF-8") == 0 && strcmp(nl_langinfo(CODESET), "UTF-8") == 0, "UTF-8 codeset");
	check(setlocale(LC_ALL, "xx_YY") == NULL, "unknown locale is refused");
	check(strcmp(localeconv()->decimal_point, ".") == 0, "localeconv");
	wchar_t wide[16];
	const char *text = "Ґанок €😀";
	check(mbstowcs(wide, text, 16) == 8 && wide[0] == 0x490 && wide[7] == 0x1f600, "mbstowcs decodes UTF-8");
	char back[32];
	check(wcstombs(back, wide, sizeof(back)) == strlen(text) && strcmp(back, text) == 0, "wcstombs encodes UTF-8");
	mbstate_t state = {0};
	wchar_t one;
	check(mbrtowc(&one, "\xe2\x82", 2, &state) == (size_t)-2 && mbrtowc(&one, "\xac", 1, &state) == 1 && one == 0x20ac,
	      "mbrtowc continues a split character");
	memset(&state, 0, sizeof(state));
	check(mbrtowc(&one, "\xc0\x80", 2, &state) == (size_t)-1 && errno == EILSEQ, "overlong UTF-8 is rejected");
	check(mbrtowc(&one, "\xed\xa0\x80", 3, &state) == (size_t)-1, "surrogates are rejected");
	check(wcwidth(L'a') == 1 && wcwidth(0x4e2d) == 2 && wcwidth(0x301) == 0 && wcwidth(1) == -1, "wcwidth");
	check(towupper(0x491) == 0x490 && towlower(L'Є') == L'є' && iswupper(L'Ї') && iswalpha(0x4e2d), "Cyrillic case");
	check(wcslen(L"тест") == 4 && wcscmp(L"abc", L"abd") < 0 && wcsstr(L"hello", L"ll") != NULL, "wide strings");
	check(wcstol(L"  -123x", NULL, 10) == -123, "wcstol");
	setlocale(LC_ALL, "C");
}

static int only_dots(const struct dirent *entry)
{
	return entry->d_name[0] != '.';
}

static void portable_files(void)
{
	char template[] = "/tmp/libc.XXXXXX";
	int fd = mkstemp(template);
	check(fd >= 0 && strncmp(template, "/tmp/libc.", 10) == 0 && strcmp(template + 10, "XXXXXX") != 0, "mkstemp");
	struct statvfs fs;
	check(fstatvfs(fd, &fs) == 0 && fs.f_bsize > 0 && fs.f_namemax == 255, "fstatvfs");
	check(statvfs("/tmp", &fs) == 0, "statvfs");
	check(pathconf("/tmp", _PC_NAME_MAX) == 255 && fpathconf(fd, _PC_PATH_MAX) == PATH_MAX, "pathconf");
	close(fd);
	char link[8];
	check(fails_with(readlink(template, link, sizeof(link)), EINVAL), "readlink of a regular file");
	unlink(template);
	char directory[] = "/tmp/dir.XXXXXX";
	check(mkdtemp(directory) != NULL, "mkdtemp");
	char path[64];
	snprintf(path, sizeof(path), "%s/b", directory);
	close(open(path, O_CREAT | O_WRONLY, 0644));
	snprintf(path, sizeof(path), "%s/a", directory);
	close(open(path, O_CREAT | O_WRONLY, 0644));
	struct dirent **names;
	int found = scandir(directory, &names, only_dots, alphasort);
	check(found == 2 && strcmp(names[0]->d_name, "a") == 0 && strcmp(names[1]->d_name, "b") == 0, "scandir sorts");
	for (int i = 0; i < found; i++)
		free(names[i]);
	free(names);
	int home = open("/", O_RDONLY | O_DIRECTORY);
	int there = open(directory, O_RDONLY | O_DIRECTORY);
	char cwd[64];
	check(fchdir(there) == 0 && getcwd(cwd, sizeof(cwd)) && strcmp(cwd, directory) == 0, "fchdir");
	check(fchdir(home) == 0, "fchdir back");
	close(home);
	close(there);
	unlink(path);
	snprintf(path, sizeof(path), "%s/b", directory);
	unlink(path);
	rmdir(directory);
	char name[] = "/usr/lib/libc.a", other[] = "/usr/lib/", root[] = "/";
	check(strcmp(basename(name), "libc.a") == 0 && strcmp(dirname(other), "/usr") == 0 && strcmp(dirname(root), "/") == 0,
	      "basename and dirname");
	check(fnmatch("*.c", "main.c", 0) == 0 && fnmatch("*.c", "dir/main.c", FNM_PATHNAME) == FNM_NOMATCH &&
	          fnmatch("[a-c]?x", "bzx", 0) == 0 && fnmatch("*", ".hidden", FNM_PERIOD) == FNM_NOMATCH &&
	          fnmatch("A*", "abc", FNM_CASEFOLD) == 0,
	      "fnmatch");
	FILE *t = tmpfile();
	check(t && fputs("temp", t) >= 0 && fseek(t, 0, SEEK_SET) == 0 && fgetc(t) == 't', "tmpfile");
	fclose(t);
	FILE *p = popen("echo piped", "r");
	char line[32] = "";
	check(p && fgets(line, sizeof(line), p) && strcmp(line, "piped\n") == 0, "popen reads a command");
	check(p && pclose(p) == 0, "pclose returns the status");
	check(system("exit 3") == 3 << 8, "system returns the exit status");
	char host[64];
	check(gethostname(host, sizeof(host)) == 0 && strcmp(host, "hamixos") == 0, "gethostname");
}

static void resources(void)
{
	struct rlimit limit;
	check(getrlimit(RLIMIT_NOFILE, &limit) == 0 && limit.rlim_cur == 1024, "RLIMIT_NOFILE");
	struct rlimit lower = {8, limit.rlim_max};
	check(setrlimit(RLIMIT_NOFILE, &lower) == 0 && sysconf(_SC_OPEN_MAX) == 8, "lowering RLIMIT_NOFILE");
	int fds[8], opened = 0;
	while (opened < 8 && (fds[opened] = open("/", O_RDONLY)) >= 0)
		opened++;
	check(opened < 8 && errno == EMFILE, "RLIMIT_NOFILE is enforced");
	for (int i = 0; i < opened; i++)
		close(fds[i]);
	check(setrlimit(RLIMIT_NOFILE, &limit) == 0, "restore RLIMIT_NOFILE");
	static int many[900];
	int wide = 0;
	while (wide < 900 && (many[wide] = open("/", O_RDONLY)) >= 0)
		wide++;
	check(wide == 900 && many[899] >= 900, "900 descriptors at once");
	while (wide > 0)
		close(many[--wide]);
	struct rlimit cpu = {10, 10};
	check(fails_with(setrlimit(RLIMIT_CPU, &cpu), EINVAL), "unenforced limits are refused");
	volatile double sink = 0;
	for (int i = 0; i < 2000000; i++)
		sink += i;
	struct rusage usage;
	check(getrusage(RUSAGE_SELF, &usage) == 0 && (usage.ru_utime.tv_sec > 0 || usage.ru_utime.tv_usec > 0), "getrusage counts CPU time");
	struct timespec cpu_time;
	check(clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &cpu_time) == 0 && (cpu_time.tv_sec > 0 || cpu_time.tv_nsec > 0), "process CPU clock");
	check(clock_gettime(CLOCK_THREAD_CPUTIME_ID, &cpu_time) == 0, "thread CPU clock");
	check(clock() > 0, "clock()");
}

static void python_support(void)
{
	check(erf(0.5) > 0.5204998778 && erf(0.5) < 0.5204998779 && erfc(3.0) > 2.209049699e-5 && erfc(3.0) < 2.20904970e-5, "erf and erfc");
	check(tgamma(5.0) == 24.0 && fabs(tgamma(0.5) - 1.7724538509055159) < 1e-15, "tgamma");
	check(fabs(lgamma(10.0) - 12.801827480081469) < 1e-12 && signgam == 1, "lgamma");
	check(fma(0x1p-30 + 1, 0x1p-30 + 1, -1) == 0x1p-29 + 0x1p-60, "fma rounds once");
	char *end;
	check(strtoimax("-9223372036854775808", &end, 10) == INT64_MIN && *end == 0, "strtoimax");
	char buf[32];
	snprintf(buf, sizeof(buf), "%" PRId64 " %" PRIx32, (int64_t)-5, (uint32_t)255);
	check(strcmp(buf, "-5 ff") == 0, "inttypes format macros");
	srandom(7);
	long first = random();
	srandom(7);
	check(random() == first && first >= 0, "random is repeatable");
	char state[256];
	char *previous = initstate(3, state, sizeof(state));
	long third = random();
	setstate(previous);
	initstate(3, state, sizeof(state));
	check(previous != NULL && random() == third, "initstate and setstate");
	srand48(1);
	double r = drand48();
	srand48(1);
	check(r >= 0 && r < 1 && drand48() == r, "drand48");
	check(strcasestr("Hello World", "WORLD") != NULL && ffs(8) == 4 && fls(8) == 4, "BSD string helpers");
	struct tm tm = {0};
	check(strptime("2026-12-09 13:45:07", "%Y-%m-%d %H:%M:%S", &tm) != NULL && tm.tm_year == 126 && tm.tm_mon == 11 &&
	          tm.tm_mday == 9 && tm.tm_hour == 13 && tm.tm_sec == 7,
	      "strptime");
	check(dlopen("libfoo.so", RTLD_NOW) == NULL && dlerror() != NULL && dlerror() == NULL, "dlopen reports a missing library");
	check(strcmp(getprogname(), "hxlibc-test") == 0, "getprogname");
	pthread_setname_np(pthread_self(), "main");
	char name[16];
	check(pthread_getname_np(pthread_self(), name, sizeof(name)) == 0 && strcmp(name, "main") == 0, "thread names");
	check(pthread_kill(pthread_self(), 0) == 0, "pthread_kill probes a thread");
}

int hxlibc_test_host_value = 1234;
_Thread_local int hxlibc_test_thread_value = 11;

#define PLUGIN "/usr/lib/hxlibc-test/plugin.so"

struct plugin_threads {
	void *plugin;
	int (*step)(void);
	int (*host)(int);
	int *value;
	int first;
	int host_before;
	int host_after;
};

static void *use_plugin_threads(void *arg)
{
	struct plugin_threads *use = arg;

	use->first = use->step();
	use->value = dlsym(use->plugin, "plugin_thread_value");
	use->host_before = use->host(33);
	use->host_after = hxlibc_test_thread_value;
	return use->value != NULL && *use->value == 8 ? use : NULL;
}

static int find_plugin(struct dl_phdr_info *info, size_t size, void *data)
{
	(void)size;
	if (strstr(info->dlpi_name, "plugin.so") == NULL)
		return 0;
	*(int *)data = info->dlpi_phnum > 2 && info->dlpi_tls_modid > 1;
	return 9;
}

static void plugin_thread_variables(void *plugin)
{
	struct plugin_threads use = { .plugin = plugin };
	int (*aligned)(void) = (int (*)(void))dlsym(plugin, "plugin_thread_aligned_well");
	int described = 0;
	pthread_t thread;
	void *result = NULL;

	use.step = (int (*)(void))dlsym(plugin, "plugin_thread_step");
	use.host = (int (*)(int))dlsym(plugin, "plugin_thread_host");
	check(use.step != NULL && use.step() == 816 && use.step() == 927, "thread-local variables of a shared object");
	check(aligned != NULL && aligned(), "their alignment is kept");
	check(use.host != NULL && use.host(22) == 11 && hxlibc_test_thread_value == 22,
	      "a shared object uses a thread-local variable of the program");
	check(pthread_create(&thread, NULL, use_plugin_threads, &use) == 0 && pthread_join(thread, &result) == 0 &&
	      result == &use && use.first == 816, "every thread gets its own copy");
	check(use.host_before == 11 && use.host_after == 33 && hxlibc_test_thread_value == 22,
	      "the program's variable stays separate too");
	int *value = dlsym(plugin, "plugin_thread_value");
	check(value != NULL && *value == 9 && value != use.value, "dlsym finds the caller's copy");
	check(dl_iterate_phdr(find_plugin, &described) == 9 && described, "dl_iterate_phdr reports shared objects");
}

static void test_dynamic_loading(void)
{
	void *plugin = dlopen(PLUGIN, RTLD_NOW);
	if (plugin == NULL) {
		const char *why = dlerror();
		printf("hxlibc-test: dlopen: %s\n", why ? why : "(no message)");
		check(0, "dlopen loads a shared object");
		return;
	}
	int *ready = dlsym(plugin, "plugin_ready");
	check(ready != NULL && *ready == 42, "shared object constructors run");
	int (*counter)(void) = (int (*)(void))dlsym(plugin, "plugin_counter");
	check(counter != NULL && counter() == 1 && counter() == 2, "functions and private data of a shared object");
	size_t (*length)(const char *) = (size_t (*)(const char *))dlsym(plugin, "plugin_length");
	check(length != NULL && length("hamix") == 5, "shared objects call the libc of the program");
	int (*host)(void) = (int (*)(void))dlsym(plugin, "plugin_host_value");
	check(host != NULL && host() == 1234, "shared objects see exported program data");
	int (*format)(char *, size_t, int) = (int (*)(char *, size_t, int))dlsym(plugin, "plugin_format");
	char text[32];
	check(format != NULL && format(text, sizeof(text), 7) > 0 && strcmp(text, "plugin data 7") == 0,
	      "relocated pointers inside a shared object");
	plugin_thread_variables(plugin);
	check(dlopen(PLUGIN, RTLD_NOW) == plugin, "dlopen of a loaded object returns the same handle");
	check(dlsym(plugin, "plugin_missing") == NULL && strstr(dlerror(), "plugin_missing") != NULL,
	      "dlsym names the missing symbol");
	Dl_info info;
	check(dladdr((void *)counter, &info) == 1 && info.dli_sname != NULL &&
	          strcmp(info.dli_sname, "plugin_counter") == 0 && strstr(info.dli_fname, "plugin.so") != NULL,
	      "dladdr finds the object and symbol");
	check(dlsym(RTLD_DEFAULT, "strlen") == (void *)strlen, "dlsym finds exported program symbols");
	const char *unsafe_copy = "/dev/shm/plugin.so";
	check(copy_file(PLUGIN, unsafe_copy, 0755) == 0 && dlopen(unsafe_copy, RTLD_NOW) == NULL &&
	          strstr(dlerror(), "noexec") != NULL,
	      "dlopen refuses a noexec file system");
	int copy = open(unsafe_copy, O_RDONLY);
	check(copy >= 0 && mmap(NULL, 4096, PROT_READ | PROT_EXEC, MAP_PRIVATE, copy, 0) == MAP_FAILED && errno == EACCES,
	      "mmap refuses code from a noexec file system");
	void *readable = mmap(NULL, 4096, PROT_READ, MAP_SHARED, copy, 0);
	check(readable != MAP_FAILED && mprotect(readable, 4096, PROT_READ | PROT_EXEC) == -1 && errno == EACCES,
	      "mprotect refuses code from a noexec file system");
	check(munmap(readable, 4096) == 0 && close(copy) == 0 && unlink(unsafe_copy) == 0, "remove the copy");
	check(dlopen("/nowhere/missing.so", RTLD_NOW) == NULL && strstr(dlerror(), "missing.so") != NULL,
	      "dlopen names the missing file");
	check(dlclose(plugin) == 0 && dlclose(plugin) == 0 && dlclose(plugin) == -1, "dlclose counts references");
}

struct image_walk {
	int calls;
	int loads;
	int has_text;
};

static int count_segments(struct dl_phdr_info *info, size_t size, void *data)
{
	struct image_walk *walk = data;
	uintptr_t text = (uintptr_t)&count_segments;
	walk->calls++;
	if (size < sizeof(*info))
		return 1;
	for (int i = 0; i < info->dlpi_phnum; i++) {
		const Elf64_Phdr *h = &info->dlpi_phdr[i];
		if (h->p_type != PT_LOAD)
			continue;
		walk->loads++;
		uintptr_t start = info->dlpi_addr + h->p_vaddr;
		if (text >= start && text < start + h->p_memsz && (h->p_flags & PF_X))
			walk->has_text = 1;
	}
	return 7;
}

static _Thread_local int thread_exit_runs;
static int thread_exit_order[2];

static void note_thread_exit(void *slot)
{
	thread_exit_order[thread_exit_runs++] = *(int *)slot;
}

int __cxa_thread_atexit_impl(void (*run)(void *), void *object, void *dso);

static void *register_thread_exits(void *unused)
{
	(void)unused;
	static int first = 1, second = 2;
	__cxa_thread_atexit_impl(note_thread_exit, &first, NULL);
	__cxa_thread_atexit_impl(note_thread_exit, &second, NULL);
	return NULL;
}

static void graphics_support(void)
{
	struct image_walk walk = {0};
	check(dl_iterate_phdr(count_segments, &walk) == 7 && walk.calls == 1 && walk.loads >= 2 && walk.has_text,
	      "dl_iterate_phdr finds the running code");
	const Elf64_Phdr *headers = (const Elf64_Phdr *)getauxval(AT_PHDR);
	check(headers != NULL && getauxval(AT_PHENT) == sizeof(Elf64_Phdr) && getauxval(AT_PHNUM) > 0 &&
	          getauxval(AT_PAGESZ) == (unsigned long)sysconf(_SC_PAGESIZE),
	      "getauxval describes the image");
	errno = 0;
	check(getauxval(AT_HWCAP2 + 1000) == 0 && errno == ENOENT, "getauxval reports unknown entries");
#ifdef __aarch64__
	unsigned long capabilities = getauxval(AT_HWCAP);
	check((capabilities & HWCAP_ASIMD) != 0 && (!(capabilities & HWCAP_PMULL) || (capabilities & HWCAP_AES)),
	      "getauxval describes the processor");
#endif
	check(crypt_checkpass("secret", NULL) == -1 && errno == EACCES, "a missing password hash never matches");
	cpu_set_t set;
	CPU_ZERO(&set);
	check(sched_getaffinity(0, sizeof(set), &set) == 0 && CPU_COUNT(&set) == get_nprocs() && CPU_ISSET(0, &set) &&
	          get_nprocs() == sysconf(_SC_NPROCESSORS_ONLN),
	      "sched_getaffinity and get_nprocs");
	pthread_t thread;
	check(pthread_create(&thread, NULL, register_thread_exits, NULL) == 0 && pthread_join(thread, NULL) == 0 &&
	          thread_exit_order[0] == 2 && thread_exit_order[1] == 1,
	      "thread exit destructors run in reverse");
}

static int constructed;

__attribute__((constructor)) static void construct(void)
{
	constructed = 1;
}

static void cxx_and_mesa_support(void)
{
	check(constructed == 1, "constructors run before main");
	locale_t c = newlocale(LC_ALL_MASK, "C", (locale_t)0);
	check(c != (locale_t)0, "newlocale C");
	check(isalpha_l('a', c) && !isdigit_l('a', c) && toupper_l('q', c) == 'Q' && tolower_l('Q', c) == 'q',
	      "ctype with a locale");
	check(iswalpha_l(L'\u0436', c) && towupper_l(L'\u0436', c) == L'\u0416' &&
	          iswctype_l(L'7', wctype_l("digit", c), c),
	      "wide ctype with a locale");
	check(strcoll_l("a", "b", c) < 0 && wcscoll_l(L"b", L"a", c) > 0, "collation with a locale");
	char *end = NULL;
	check(strtod_l("2.5x", &end, c) == 2.5 && *end == 'x' && strtof_l("0.5", NULL, c) == 0.5f,
	      "strtod_l and strtof_l");
	long double wide = strtold("1.25e3", &end);
	check(wide == 1250.0L && *end == '\0', "strtold");
	check(strtold_l("-0.75", NULL, c) == -0.75L && wcstold(L"8.5", NULL) == 8.5L, "strtold_l and wcstold");
	wchar_t text[32];
	check(swprintf(text, 32, L"%d-%ls", 42, L"\u0436") == 4 && wcscmp(text, L"42-\u0436") == 0, "swprintf");
	check(swprintf(text, 3, L"%s", "long") < 0, "swprintf reports truncation");
	char narrow[16];
	check(snprintf(narrow, sizeof(narrow), "%ls|%lc|%.3ls", L"\u0436a", (wint_t)L'\u0436', L"\u0436\u0436") == 9 &&
		      strcmp(narrow, "\u0436a|\u0436|\u0436") == 0,
	      "printf %ls and %lc");
	char stamp[16];
	struct tm noon = {.tm_hour = 12, .tm_mday = 1, .tm_year = 100};
	check(strftime_l(stamp, sizeof(stamp), "%H:%M", &noon, c) == 5 && strcmp(stamp, "12:00") == 0, "strftime_l");
	freelocale(c);
	check(htobe16(0x1234) == 0x3412 && le32toh(0x01020304u) == 0x01020304u && BYTE_ORDER == LITTLE_ENDIAN,
	      "endian.h");
	check(EX_USAGE == 64 && EX_IOERR == 74, "sysexits.h");
	struct flock lock = {.l_type = F_WRLCK, .l_whence = SEEK_SET};
	errno = 0;
	check(fcntl(1, F_SETLK, &lock) == -1 && errno == EINVAL, "record locks need a file");
	check(S_ISBLK(S_IFBLK) && !S_ISBLK(S_IFCHR), "S_ISBLK");
	errno = 0;
	check(flock(1, LOCK_EX) == -1 && errno == EOPNOTSUPP, "flock needs a file");
	errno = 0;
	check(flock(1, 99) == -1 && errno == EINVAL, "flock rejects unknown operations");
	long pages = sysconf(_SC_PHYS_PAGES);
	long free_pages = sysconf(_SC_AVPHYS_PAGES);
	check(pages > 0 && free_pages > 0 && free_pages <= pages, "sysconf counts memory pages");
	check(secure_getenv("HOME") == getenv("HOME"), "secure_getenv without set-id");
	check(sizeof(Elf64_Nhdr) == 12 && NT_GNU_BUILD_ID == 3, "ELF note header");
	check(_IOR('t', 104, struct winsize) == TIOCGWINSZ && _IO('f', 1) == FIOCLEX, "ioccom encodes like BSD");
	sync();
	openlog("hxlibc-test", LOG_PID, LOG_USER);
	int everything = setlogmask(LOG_UPTO(LOG_WARNING));
	check(setlogmask(0) == LOG_UPTO(LOG_WARNING) && everything == 0xff, "setlogmask");
	syslog(LOG_DEBUG, "masked out");
	syslog(LOG_WARNING, "syslog reaches the system log");
	setlogmask(everything);
	closelog();
}

static int send_with_descriptor(int socket, const char *text, int passed)
{
	char control[CMSG_SPACE(sizeof(int))];
	struct iovec iov = {.iov_base = (void *)text, .iov_len = strlen(text)};
	struct msghdr message = {.msg_iov = &iov, .msg_iovlen = 1, .msg_control = control,
	                         .msg_controllen = sizeof(control)};
	struct cmsghdr *header = CMSG_FIRSTHDR(&message);
	header->cmsg_len = CMSG_LEN(sizeof(int));
	header->cmsg_level = SOL_SOCKET;
	header->cmsg_type = SCM_RIGHTS;
	memcpy(CMSG_DATA(header), &passed, sizeof(int));
	return (int)sendmsg(socket, &message, MSG_NOSIGNAL);
}

static int receive_with_descriptor(int socket, char *out, size_t size, int *passed)
{
	char control[CMSG_SPACE(sizeof(int))];
	struct iovec iov = {.iov_base = out, .iov_len = size};
	struct msghdr message = {.msg_iov = &iov, .msg_iovlen = 1, .msg_control = control,
	                         .msg_controllen = sizeof(control)};
	ssize_t got = recvmsg(socket, &message, MSG_CMSG_CLOEXEC);
	struct cmsghdr *header = CMSG_FIRSTHDR(&message);
	*passed = -1;
	if (header && header->cmsg_level == SOL_SOCKET && header->cmsg_type == SCM_RIGHTS)
		memcpy(passed, CMSG_DATA(header), sizeof(int));
	return (int)got;
}

static void *answer_later(void *peer)
{
	usleep(50000);
	ssize_t sent = write(*(int *)peer, "!", 1);
	return (void *)sent;
}

static void poll_wakes_on_input_with_full_output(void)
{
	int pair[2];
	check(socketpair(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK, 0, pair) == 0, "socketpair for a full poll");
	char chunk[1024] = {0};
	while (write(pair[0], chunk, sizeof(chunk)) > 0) {
	}
	struct pollfd p = {.fd = pair[0], .events = POLLIN | POLLOUT};
	check(poll(&p, 1, 0) == 0, "a full socket is neither readable nor writable");
	pthread_t thread;
	check(pthread_create(&thread, NULL, answer_later, &pair[1]) == 0, "answering thread");
	struct timespec start, end;
	clock_gettime(CLOCK_MONOTONIC, &start);
	int ready = poll(&p, 1, 5000);
	clock_gettime(CLOCK_MONOTONIC, &end);
	long waited = (end.tv_sec - start.tv_sec) * 1000 + (end.tv_nsec - start.tv_nsec) / 1000000;
	check(ready == 1 && (p.revents & POLLIN) && waited < 2000, "poll for input and output wakes on input");
	pthread_join(thread, NULL);
	close(pair[0]);
	close(pair[1]);
}

static void unix_sockets(void)
{
	int pair[2];
	char buf[32] = {0};
	check(socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, pair) == 0, "socketpair");
	check(write(pair[0], "ping", 4) == 4 && read(pair[1], buf, sizeof(buf)) == 4 && memcmp(buf, "ping", 4) == 0,
	      "data through a socket pair");
	int type = 0;
	socklen_t length = sizeof(type);
	check(getsockopt(pair[0], SOL_SOCKET, SO_TYPE, &type, &length) == 0 && type == SOCK_STREAM, "SO_TYPE");
	int memory = memfd_create("shared", MFD_CLOEXEC);
	check(memory >= 0 && ftruncate(memory, 4096) == 0, "memfd for passing");
	char *mine = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, memory, 0);
	check(mine != MAP_FAILED, "map the memfd");
	check(send_with_descriptor(pair[0], "buffer", memory) == 6, "sendmsg with SCM_RIGHTS");
	int passed = -1;
	memset(buf, 0, sizeof(buf));
	check(receive_with_descriptor(pair[1], buf, sizeof(buf), &passed) == 6 && strcmp(buf, "buffer") == 0 &&
	          passed >= 0 && passed != memory,
	      "recvmsg gives a new descriptor");
	check((fcntl(passed, F_GETFD) & FD_CLOEXEC) != 0, "MSG_CMSG_CLOEXEC");
	char *theirs = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, passed, 0);
	if (mine != MAP_FAILED && theirs != MAP_FAILED) {
		strcpy(mine, "shared pixels");
		check(strcmp(theirs, "shared pixels") == 0, "the passed memfd shares memory");
		munmap(theirs, 4096);
		munmap(mine, 4096);
	}
	close(passed);
	close(memory);
	struct pollfd p = {.fd = pair[1], .events = POLLIN};
	check(poll(&p, 1, 0) == 0, "nothing to read");
	check(send(pair[0], "x", 1, MSG_DONTWAIT) == 1 && poll(&p, 1, 1000) == 1 && (p.revents & POLLIN), "poll sees data");
	check(recv(pair[1], buf, 1, 0) == 1, "recv");
	close(pair[0]);
	check(recv(pair[1], buf, 1, 0) == 0, "end of stream after close");
	check(fails_with((int)send(pair[1], "x", 1, MSG_NOSIGNAL), EPIPE), "EPIPE without a peer");
	close(pair[1]);
	poll_wakes_on_input_with_full_output();

	struct sockaddr_un address = {.sun_family = AF_UNIX};
	strcpy(address.sun_path, "/tmp/hxlibc.sock");
	unlink(address.sun_path);
	int server = socket(AF_UNIX, SOCK_STREAM, 0);
	check(server >= 0 && bind(server, (struct sockaddr *)&address, sizeof(address)) == 0 && listen(server, 4) == 0,
	      "bind and listen");
	struct stat st;
	check(stat(address.sun_path, &st) == 0 && S_ISSOCK(st.st_mode), "the address is a socket");
	int client = socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK, 0);
	check(connect(client, (struct sockaddr *)&address, sizeof(address)) == 0, "connect");
	int served = accept4(server, NULL, NULL, SOCK_CLOEXEC);
	check(served >= 0, "accept");
	check(fails_with((int)recv(client, buf, 1, 0), EAGAIN), "non-blocking recv");
	check(send(served, "hi", 2, 0) == 2 && recv(client, buf, 2, MSG_WAITALL) == 2 && memcmp(buf, "hi", 2) == 0,
	      "server to client");
	struct sockaddr_un other = {.sun_family = AF_UNIX};
	strcpy(other.sun_path, "/tmp/hxlibc-none.sock");
	int lost = socket(AF_UNIX, SOCK_STREAM, 0);
	check(fails_with(connect(lost, (struct sockaddr *)&other, sizeof(other)), ENOENT), "no such address");
	close(lost);
	close(served);
	close(client);
	close(server);
	check(unlink(address.sun_path) == 0, "unlink the address");
}

static void address_of_socket(struct sockaddr_un *address, const char *path)
{
	memset(address, 0, sizeof(*address));
	address->sun_family = AF_UNIX;
	strcpy(address->sun_path, path);
}

static void message_sockets(void)
{
	static char big[40000], got[40001];
	struct sockaddr_un service, mine, from;
	socklen_t length = sizeof(from);
	struct timeval limit = {.tv_usec = 50000}, shown;
	struct timespec before, after;
	int receiver = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0), sender = socket(AF_UNIX, SOCK_DGRAM, 0);
	int pair[2], type = 0, server, client, served = -1, status;
	char small[8] = {0};
	size_t i;

	for (i = 0; i < sizeof(big); i++)
		big[i] = (char)(i * 7 + i / 256);
	address_of_socket(&service, "/tmp/hxlibc-log.sock");
	address_of_socket(&mine, "/tmp/hxlibc-mine.sock");
	unlink(service.sun_path);
	unlink(mine.sun_path);
	check(bind(receiver, (struct sockaddr *)&service, sizeof(service)) == 0, "bind a datagram socket");
	check(bind(sender, (struct sockaddr *)&mine, sizeof(mine)) == 0, "bind the sender");
	check(fails_with((int)send(sender, "x", 1, 0), ENOTCONN), "a datagram without a destination");
	check(sendto(sender, "one", 3, 0, (struct sockaddr *)&service, sizeof(service)) == 3 &&
	          sendto(sender, "", 0, 0, (struct sockaddr *)&service, sizeof(service)) == 0 &&
	          sendto(sender, "three", 5, 0, (struct sockaddr *)&service, sizeof(service)) == 5,
	      "sendto a local socket");
	check(recvfrom(receiver, got, sizeof(got), MSG_PEEK, (struct sockaddr *)&from, &length) == 3 &&
	          strcmp(from.sun_path, mine.sun_path) == 0,
	      "peek at a datagram and its sender");
	check(recv(receiver, got, sizeof(got), 0) == 3 && memcmp(got, "one", 3) == 0, "datagrams keep their bounds");
	check(recv(receiver, got, sizeof(got), 0) == 0, "an empty datagram");
	check(recv(receiver, small, 2, 0) == 2 && memcmp(small, "th", 2) == 0, "a datagram is cut");
	check(fails_with((int)recv(receiver, got, sizeof(got), MSG_DONTWAIT), EAGAIN), "the cut rest is gone");
	check(connect(sender, (struct sockaddr *)&service, sizeof(service)) == 0 &&
	          write(sender, big, sizeof(big)) == (ssize_t)sizeof(big) &&
	          read(receiver, got, sizeof(got)) == (ssize_t)sizeof(big) && memcmp(got, big, sizeof(big)) == 0,
	      "a big datagram through read and write");
	length = sizeof(from);
	check(getpeername(sender, (struct sockaddr *)&from, &length) == 0 &&
	          strcmp(from.sun_path, service.sun_path) == 0,
	      "getpeername of a local socket");
	check(setsockopt(receiver, SOL_SOCKET, SO_RCVTIMEO, &limit, sizeof(limit)) == 0, "SO_RCVTIMEO");
	length = sizeof(shown);
	check(getsockopt(receiver, SOL_SOCKET, SO_RCVTIMEO, &shown, &length) == 0 && shown.tv_sec == 0 &&
	          shown.tv_usec == limit.tv_usec,
	      "SO_RCVTIMEO is kept");
	clock_gettime(CLOCK_MONOTONIC, &before);
	check(fails_with((int)recv(receiver, got, 1, 0), EAGAIN), "a receive times out");
	clock_gettime(CLOCK_MONOTONIC, &after);
	check((after.tv_sec - before.tv_sec) * 1000000000L + after.tv_nsec - before.tv_nsec >= 50000000L,
	      "a receive waits for its timeout");
	struct iovec parts[2] = {{.iov_base = "ab", .iov_len = 2}, {.iov_base = "cd", .iov_len = 2}};
	struct mmsghdr many[2] = {{.msg_hdr = {.msg_iov = &parts[0], .msg_iovlen = 2}},
				  {.msg_hdr = {.msg_iov = &parts[1], .msg_iovlen = 1}}};
	check(sendmmsg(sender, many, 2, 0) == 2 && many[0].msg_len == 4 && many[1].msg_len == 2, "sendmmsg");
	char text[2][8] = {{0}};
	struct iovec into[2] = {{.iov_base = text[0], .iov_len = 8}, {.iov_base = text[1], .iov_len = 1}};
	struct mmsghdr taken[2] = {{.msg_hdr = {.msg_iov = &into[0], .msg_iovlen = 1}},
				   {.msg_hdr = {.msg_iov = &into[1], .msg_iovlen = 1}}};
	check(recvmmsg(receiver, taken, 2, 0, NULL) == 2 && strcmp(text[0], "abcd") == 0 && text[1][0] == 'c' &&
	          (taken[1].msg_hdr.msg_flags & MSG_TRUNC) != 0 && taken[0].msg_hdr.msg_flags == 0,
	      "recvmmsg and MSG_TRUNC");
	close(receiver);
	check(fails_with((int)send(sender, "x", 1, 0), ECONNREFUSED), "the receiver is gone");
	close(sender);
	unlink(service.sun_path);
	unlink(mine.sun_path);

	check(socketpair(AF_UNIX, SOCK_SEQPACKET, 0, pair) == 0, "a pair of packet sockets");
	length = sizeof(type);
	check(getsockopt(pair[0], SOL_SOCKET, SO_TYPE, &type, &length) == 0 && type == SOCK_SEQPACKET, "SO_TYPE of packets");
	if (fork() == 0) {
		for (i = 0; i < 20; i++)
			if (write(pair[1], big, sizeof(big)) != (ssize_t)sizeof(big))
				_exit(1);
		_exit(0);
	}
	close(pair[1]);
	for (i = 0; i < 20; i++)
		if (read(pair[0], got, sizeof(got)) != (ssize_t)sizeof(big) || memcmp(got, big, sizeof(big)) != 0)
			break;
	check(i == 20 && wait(&status) > 0 && status == 0, "many big packets between processes");
	check(read(pair[0], got, sizeof(got)) == 0, "the end of packets");
	close(pair[0]);

	address_of_socket(&service, "/tmp/hxlibc-packets.sock");
	unlink(service.sun_path);
	server = socket(AF_UNIX, SOCK_SEQPACKET, 0);
	client = socket(AF_UNIX, SOCK_STREAM, 0);
	check(bind(server, (struct sockaddr *)&service, sizeof(service)) == 0 && listen(server, 2) == 0,
	      "listen for packets");
	check(fails_with(connect(client, (struct sockaddr *)&service, sizeof(service)), EPROTOTYPE), "EPROTOTYPE");
	close(client);
	client = socket(AF_UNIX, SOCK_SEQPACKET, 0);
	check(connect(client, (struct sockaddr *)&service, sizeof(service)) == 0 &&
	          (served = accept(server, NULL, NULL)) >= 0 && send(client, "ab", 2, 0) == 2 &&
	          send(client, "cd", 2, 0) == 2 && recv(served, got, sizeof(got), 0) == 2,
	      "packets over a connection");
	close(served);
	close(client);
	close(server);
	unlink(service.sun_path);

	check(socketpair(AF_UNIX, SOCK_STREAM, 0, pair) == 0 && write(pair[0], big, 3000) == 3000 &&
	          recv(pair[1], got, 3000, MSG_PEEK) == 3000 && memcmp(got, big, 3000) == 0 &&
	          recv(pair[1], got + 5000, 3000, MSG_WAITALL) == 3000 && memcmp(got + 5000, big, 3000) == 0,
	      "peek at a stream");
	close(pair[0]);
	close(pair[1]);
}

static sigjmp_buf fault_escape;
static volatile sig_atomic_t fault_number, fault_code;
static void *volatile fault_address;
static volatile int fault_on_alternate;
static char *fault_page;
static char fault_stack[2][65536];

static void escape_fault(int number, siginfo_t *info, void *context)
{
	stack_t current;

	(void)context;
	fault_number = number;
	fault_code = info->si_code;
	fault_address = info->si_addr;
	sigaltstack(NULL, &current);
	fault_on_alternate = (current.ss_flags & SS_ONSTACK) != 0;
	siglongjmp(fault_escape, 1);
}

static void repair_fault(int number, siginfo_t *info, void *context)
{
	(void)context;
	fault_number = number;
	fault_address = info->si_addr;
	mprotect(fault_page, 4096, PROT_READ | PROT_WRITE);
}

static __attribute__((noinline)) int overflow_stack(volatile char *previous)
{
	volatile char block[4096];

	block[0] = previous != NULL ? previous[0] : 1;
	return block[0] == 0 ? 0 : overflow_stack(block) + block[0];
}

static void *fault_in_thread(void *argument)
{
	stack_t mine = {.ss_sp = fault_stack[1], .ss_size = sizeof(fault_stack[1])};
	sigset_t mask;

	(void)argument;
	sigaltstack(&mine, NULL);
	if (sigsetjmp(fault_escape, 1) == 0)
		overflow_stack(NULL);
	pthread_sigmask(SIG_SETMASK, NULL, &mask);
	return (void *)(long)(fault_number == SIGSEGV && fault_on_alternate && !sigismember(&mask, SIGSEGV));
}

static int ends_with_signal(void (*crash)(void))
{
	int status = 0;
	pid_t child = fork();

	if (child == 0) {
		crash();
		_exit(0);
	}
	waitpid(child, &status, 0);
	return WIFSIGNALED(status) ? WTERMSIG(status) : 0;
}

static void crash_illegal(void)
{
	__builtin_trap();
}

static void crash_blocked(void)
{
	sigset_t set;

	sigemptyset(&set);
	sigaddset(&set, SIGSEGV);
	sigprocmask(SIG_BLOCK, &set, NULL);
	*(volatile int *)16 = 1;
}

static void crash_caught(void)
{
	if (sigsetjmp(fault_escape, 1) == 0)
		*(volatile int *)24 = 1;
	_exit(fault_number == SIGSEGV && fault_address == (void *)24 ? 33 : 34);
}

static int report_limits(void)
{
	struct rlimit files, cores;

	getrlimit(RLIMIT_NOFILE, &files);
	getrlimit(RLIMIT_CORE, &cores);
	return files.rlim_max == 50 && cores.rlim_cur == 0 && cores.rlim_max == 0 ? (int)files.rlim_cur : 0;
}

static void fault_signals(void)
{
	struct sigaction action = {.sa_flags = SA_SIGINFO | SA_ONSTACK}, old[3];
	stack_t alternate = {.ss_sp = fault_stack[0], .ss_size = sizeof(fault_stack[0])};
	stack_t none = {.ss_flags = SS_DISABLE};
	pthread_t thread;
	void *result = NULL;
	volatile int round;
	int status = 0;
	pid_t child;

	fault_page = mmap(NULL, 4096, PROT_READ, MAP_PRIVATE | MAP_ANON, -1, 0);
	action.sa_sigaction = repair_fault;
	check(sigaction(SIGSEGV, &action, &old[0]) == 0, "catch SIGSEGV");
	*(volatile char *)(fault_page + 5) = 7;
	check(fault_page[5] == 7 && fault_number == SIGSEGV && fault_address == fault_page + 5,
	      "a handler repairs a fault and the store goes on");
	munmap(fault_page, 4096);
	sigaltstack(&alternate, NULL);
	action.sa_sigaction = escape_fault;
	sigaction(SIGSEGV, &action, NULL);
	sigaction(SIGILL, &action, &old[1]);
	sigaction(SIGTRAP, &action, &old[2]);
	for (round = 0; round < 50; round++) {
		fault_number = 0;
		if (sigsetjmp(fault_escape, 1) == 0)
			*(volatile int *)(long)(round * 8) = 1;
		if (fault_number != SIGSEGV || fault_address != (void *)(long)(round * 8) || !fault_on_alternate)
			break;
	}
	check(round == 50, "leave a fault with siglongjmp again and again");
	fault_number = 0;
	if (sigsetjmp(fault_escape, 1) == 0)
		overflow_stack(NULL);
	check(fault_number == SIGSEGV && fault_on_alternate, "survive a stack overflow");
	fault_number = 0;
	if (sigsetjmp(fault_escape, 1) == 0)
		__builtin_trap();
	check(fault_number == SIGILL || fault_number == SIGTRAP, "catch an illegal instruction");
	fault_number = 0;
	check(pthread_create(&thread, NULL, fault_in_thread, NULL) == 0 && pthread_join(thread, &result) == 0 &&
	          result == (void *)1,
	      "a thread handles its own fault");
	check(ends_with_signal(crash_blocked) == SIGSEGV, "a blocked fault ends the process");
	child = fork();
	if (child == 0)
		crash_caught();
	check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 33,
	      "a child catches faults after fork");
	sigaction(SIGSEGV, &old[0], NULL);
	sigaction(SIGILL, &old[1], NULL);
	sigaction(SIGTRAP, &old[2], NULL);
	sigaltstack(&none, NULL);
	status = ends_with_signal(crash_illegal);
	check(status == SIGILL || status == SIGTRAP, "the status names the signal of a fault");
#ifdef __x86_64__
	action.sa_sigaction = escape_fault;
	sigaction(SIGFPE, &action, NULL);
	volatile int zero = 0;
	fault_number = 0;
	if (sigsetjmp(fault_escape, 1) == 0)
		zero = 1000 / zero;
	check(fault_number == SIGFPE && fault_code == FPE_INTDIV, "catch a division by zero");
	signal(SIGFPE, SIG_DFL);
#endif
}

static long elapsed_ms(const struct timespec *since)
{
	struct timespec now;

	clock_gettime(CLOCK_MONOTONIC, &now);
	return (now.tv_sec - since->tv_sec) * 1000 + (now.tv_nsec - since->tv_nsec) / 1000000;
}

static void timed_terminal(void)
{
	struct termios raw, cooked = {0};
	struct timespec start;
	char buf[32] = {0};
	int master, slave, status;
	pid_t child;

	signal(SIGUSR2, count);
	check(openpty(&master, &slave, NULL, NULL, NULL) == 0 && tcgetattr(slave, &cooked) == 0, "a terminal pair");
	write(master, "one two  \027six\n", 14);
	check(read(slave, buf, sizeof(buf)) == 8 && memcmp(buf, "one six\n", 8) == 0, "VWERASE");
	write(master, "a\xd1\x96\177b\n", 6);
	check(read(slave, buf, sizeof(buf)) == 3 && memcmp(buf, "ab\n", 3) == 0, "VERASE takes a whole character");
	write(master, "\026\003\n", 3);
	check(read(slave, buf, sizeof(buf)) == 2 && buf[0] == 3, "VLNEXT");
	raw = cooked;
	cfmakeraw(&raw);
	raw.c_cc[VMIN] = 0;
	raw.c_cc[VTIME] = 1;
	check(tcsetattr(slave, TCSANOW, &raw) == 0, "set VTIME");
	clock_gettime(CLOCK_MONOTONIC, &start);
	check(read(slave, buf, sizeof(buf)) == 0 && elapsed_ms(&start) >= 100, "VTIME ends an empty read");
	write(master, "xy", 2);
	check(read(slave, buf, sizeof(buf)) == 2, "VTIME returns what is there");
	raw.c_cc[VMIN] = 5;
	tcsetattr(slave, TCSANOW, &raw);
	child = fork();
	if (child == 0) {
		usleep(150000);
		write(master, "abc", 3);
		_exit(0);
	}
	clock_gettime(CLOCK_MONOTONIC, &start);
	check(read(slave, buf, sizeof(buf)) == 3 && elapsed_ms(&start) >= 200, "VTIME ends a pause between bytes");
	waitpid(child, &status, 0);
	write(master, "12345", 5);
	check(read(slave, buf, sizeof(buf)) == 5, "VMIN bytes end the read");
	close(slave);
	close(master);
}

static char signal_stack[SIGSTKSZ];
static volatile sig_atomic_t handled_on_signal_stack;

static void note_signal_stack(int number)
{
	char here;
	stack_t current;

	(void)number;
	handled_on_signal_stack = &here >= signal_stack && &here < signal_stack + sizeof signal_stack &&
	    sigaltstack(NULL, &current) == 0 && current.ss_flags == SS_ONSTACK;
}

static int status_of(pid_t pid);

static atomic_int spinning_thread_hits;
static atomic_int spinning_thread_stops;
static pthread_t spinning_thread_handled;

static void note_spinning_thread(int signal)
{
	(void)signal;
	spinning_thread_handled = pthread_self();
	atomic_fetch_add(&spinning_thread_hits, 1);
}

static void *spin_until_stopped(void *ready)
{
	double kept = 1.5;

	atomic_store((atomic_int *)ready, 1);
	while (!atomic_load(&spinning_thread_stops))
		kept = kept * 1.0 + 0.0;
	return kept == 1.5 ? ready : NULL;
}

static void note_cancelled(void *cleaned)
{
	atomic_store((atomic_int *)cleaned, 1);
}

static void *spin_until_cancelled(void *argument)
{
	atomic_int *flags = argument;
	volatile unsigned long turns = 0;

	pthread_cleanup_push(note_cancelled, &flags[1]);
	pthread_setcanceltype(PTHREAD_CANCEL_ASYNCHRONOUS, NULL);
	atomic_store(&flags[0], 1);
	for (;;)
		turns++;
	pthread_cleanup_pop(0);
	return NULL;
}

static int wait_for_count(atomic_int *count, int wanted)
{
	for (int tries = 0; tries < 2000 && atomic_load(count) < wanted; tries++)
		usleep(1000);
	return atomic_load(count) >= wanted;
}

static void threads_are_interrupted(void)
{
	struct sigaction action = { .sa_handler = note_spinning_thread };
	struct sigaction before;
	atomic_int ready = 0;
	atomic_int flags[2] = { 0, 0 };
	pthread_t thread;
	void *result = NULL;

	check(sigaction(SIGUSR2, &action, &before) == 0, "handler for a computing thread");
	check(pthread_create(&thread, NULL, spin_until_stopped, &ready) == 0 && wait_for_count(&ready, 1),
	      "computing thread starts");
	for (int round = 1; round <= 50; round++)
		if (pthread_kill(thread, SIGUSR2) != 0 || !wait_for_count(&spinning_thread_hits, round))
			break;
	check(atomic_load(&spinning_thread_hits) == 50 && pthread_equal(spinning_thread_handled, thread),
	      "pthread_kill interrupts a computing thread");
	atomic_store(&spinning_thread_stops, 1);
	check(pthread_join(thread, &result) == 0 && result == &ready, "interrupted thread keeps its registers");
	check(sigaction(SIGUSR2, &before, NULL) == 0, "restore SIGUSR2");

	check(pthread_create(&thread, NULL, spin_until_cancelled, flags) == 0 && wait_for_count(&flags[0], 1),
	      "asynchronously cancellable thread starts");
	check(pthread_cancel(thread) == 0 && pthread_join(thread, &result) == 0 && result == PTHREAD_CANCELED &&
	          atomic_load(&flags[1]),
	      "asynchronous cancellation stops a computing thread");
}

static void daemon_without_descriptors(void)
{
	pid_t child = fork();

	if (child == 0) {
		int failed;

		while (dup(0) >= 0)
			;
		errno = 0;
		failed = daemon(1, 0) == -1 && errno == EMFILE;
		_exit(failed ? 0 : 1);
	}
	check(child > 0 && status_of(child) == 0, "daemon reports that /dev/null cannot be opened");
}

static void glibc_and_bsd_agree(void)
{
	char text[64];
	struct tm tm = { .tm_hour = 7 };
	int skipped = 1;

	const char *volatile signed_flags = "%+x|% u|%+o|%+d|% i";

	snprintf(text, sizeof text, signed_flags, 10u, 11u, 8u, 3, 4);
	check(strcmp(text, "a|11|10|+3| 4") == 0, "sign flags apply only to signed conversions");
	check(sscanf("63", "%*d %d", &skipped) == EOF && skipped == 1, "input failure after a suppressed conversion");
	check(strftime(text, sizeof text, "%k|%l|%P", &tm) == 8 && strcmp(text, " 7| 7|am") == 0, "strftime %k %l %P");

	struct tm parsed = { 0 };
	const char *clock_text = "3112";
	check(strptime(clock_text, "%H%M", &parsed) == clock_text + 3 && parsed.tm_hour == 3 && parsed.tm_min == 11,
	      "strptime stops a field before it leaves its range");
	check(strptime("2026 203", "%Y %j", &parsed) != NULL && parsed.tm_mon == 6 && parsed.tm_mday == 22,
	      "strptime takes the month and day from the day of the year");

	char *words[] = { "p", "-c", "-b", "--x", "file" };
	optind = 0;
	opterr = 0;
	check(getopt(5, words, "-ab:c::") == 'c' && optarg == NULL && getopt(5, words, "-ab:c::") == 'b' &&
	          strcmp(optarg, "--x") == 0 && getopt(5, words, "-ab:c::") == 1 && strcmp(optarg, "file") == 0 &&
	          getopt(5, words, "-ab:c::") == -1,
	      "getopt optional arguments are attached and a leading dash returns operands");

	iconv_t unknown = iconv_open("no-such-charset", "UTF-8");
	char *none = NULL;
	size_t left = 0;
	errno = 0;
	check(unknown == (iconv_t)-1 && iconv(unknown, &none, &left, &none, &left) == (size_t)-1 && errno == EBADF,
	      "iconv refuses a failed descriptor");
	iconv_t wide = iconv_open("UCS-4BE", "UTF-8");
	check(wide != (iconv_t)-1 && iconv_close(wide) == 0, "iconv knows UCS-4BE");

	FILE *ended = tmpfile();
	check(ended && fgetc(ended) == EOF && fseek(ended, -5, SEEK_SET) == -1 && feof(ended) && fclose(ended) == 0,
	      "a failed fseek keeps end of file");
}

static void conformance(void)
{
	stack_t stack = { .ss_sp = signal_stack, .ss_size = sizeof signal_stack };
	struct sigaction action = { .sa_handler = note_signal_stack, .sa_flags = SA_ONSTACK };
	struct sigaction before;
	struct tm tm = { 0 };
	char path[] = "/tmp/hxlibc-append-XXXXXX";
	char text[64];
	char *end;
	wchar_t wide[4];
	long pushed = 0;
	FILE *file;
	int fd;

	check(sigaltstack(&stack, NULL) == 0 && sigaction(SIGUSR1, &action, &before) == 0 && raise(SIGUSR1) == 0 &&
	          handled_on_signal_stack,
	      "a raised signal runs on the alternate stack");
	sigaction(SIGUSR1, &before, NULL);
	stack.ss_flags = SS_DISABLE;
	sigaltstack(&stack, NULL);

	check(fnmatch("[[:alpha:]]?[[:digit:]]", "a.7", 0) == 0 && fnmatch("[![:space:]]", " ", 0) == FNM_NOMATCH,
	      "fnmatch character classes");
	check(strptime("683078400", "%s", &tm) != NULL && tm.tm_year == 91 && strptime("-06", "%z", &tm) != NULL &&
	          tm.tm_gmtoff == -6 * 3600,
	      "strptime seconds and short zones");
	tm.tm_year = 10009 - 1900;
	tm.tm_mon = 0;
	tm.tm_mday = 5;
	check(strftime(text, sizeof text, "%Y %C %+4Y", &tm) != 0 && strcmp(text, "+10009 100 +10009") == 0,
	      "strftime long years");
	check(strtol("123", &end, 37) == 0 && errno == EINVAL && strcmp(end, "123") == 0, "strtol with a bad base");
	check(sscanf("10e", "%lf", &(double){ 0 }) == 0 && sscanf("abc", "%5c", text) <= 0,
	      "scanf matching failures");
	check(swprintf(wide, 4, L"%d", 123456) < 0 && wcscmp(wide, L"123") == 0 &&
	          swprintf(wide, 4, L"%.1s", "\xc3\x80!") == 1 && wide[0] == 0xc0,
	      "swprintf counts characters and truncates");

	file = fopen("/dev/null", "r");
	if (file != NULL) {
		while (pushed < 1000000 && ungetc('x', file) != EOF)
			pushed++;
		fclose(file);
	}
	check(pushed > 0 && pushed < 1000000, "ungetc has a limit");
	size_t huge = (size_t)64 << 30;
	char *reserved = mmap(NULL, huge, PROT_NONE, MAP_PRIVATE | MAP_ANON, -1, 0);
	check(reserved != MAP_FAILED && mprotect(reserved + huge / 2, 8192, PROT_READ | PROT_WRITE) == 0,
	      "a huge reservation with a usable part");
	if (reserved != MAP_FAILED) {
		reserved[huge / 2 + 8191] = 7;
		check(mprotect(reserved, huge, PROT_NONE) == 0 && mprotect(reserved + huge / 2 + 4096, 4096, PROT_READ) == 0 &&
		          reserved[huge / 2 + 8191] == 7,
		      "a protected part keeps its contents");
		check(munmap(reserved + 4096, huge - 8192) == 0 && mprotect(reserved, 4096, PROT_READ) == 0 &&
		          mprotect(reserved + 4096, 4096, PROT_READ) == -1 && munmap(reserved, huge) == 0,
		      "unmapping the middle of a reservation");
	}

	fd = mkstemp(path);
	check(fd >= 0 && write(fd, "abcd", 4) == 4 && close(fd) == 0, "a file to append to");
	file = fdopen(open(path, O_WRONLY), "a");
	check(file != NULL, "a stream that appends to a descriptor");
	check(file != NULL && fwrite("efg", 1, 3, file) == 3, "a write to it");
	check(file != NULL && ftello(file) == 7, "ftello of an append stream");
	if (file != NULL)
		fclose(file);
	unlink(path);
}

static void dynamic_program(void)
{
	char *arguments[] = { "dynamic-by-name", "one", "two words", NULL };
	int status = 0;
	pid_t child;

	setenv("HX_DYNAMIC", "1", 1);
	check(posix_spawn(&child, "/usr/lib/hxlibc-test/dynamic", NULL, NULL, arguments, environ) == 0 &&
	          waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 40,
	      "a dynamically linked program");
	check(posix_spawn(&child, "/usr/lib/hxlibc-test/lost", NULL, NULL, arguments, environ) == 0 &&
	          waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 127,
	      "a dynamically linked program without its library");
	unsetenv("HX_DYNAMIC");
}

static void word_expansion(void)
{
	wordexp_t words = {0};

	setenv("HX_WORDS", "red green", 1);
	unsetenv("HX_ABSENT");
	check(wordexp("one 'two three' \"$HX_WORDS\" $HX_WORDS ${HX_ABSENT:-none} a\\ b \"\"", &words, WRDE_NOCMD) == 0,
	      "wordexp");
	check(words.we_wordc == 8 && strcmp(words.we_wordv[1], "two three") == 0 &&
	          strcmp(words.we_wordv[2], "red green") == 0 && strcmp(words.we_wordv[4], "green") == 0 &&
	          strcmp(words.we_wordv[5], "none") == 0 && strcmp(words.we_wordv[6], "a b") == 0 &&
	          words.we_wordv[7][0] == 0 && words.we_wordv[8] == NULL,
	      "wordexp splits and quotes");
	check(wordexp("/etc/hxinit.c?nf /etc/no-such-*", &words, WRDE_APPEND) == 0 && words.we_wordc == 10 &&
	          strcmp(words.we_wordv[8], "/etc/hxinit.conf") == 0 && strcmp(words.we_wordv[9], "/etc/no-such-*") == 0,
	      "wordexp expands names");
	wordfree(&words);
	check(wordexp("$(echo no)", &words, WRDE_NOCMD) == WRDE_CMDSUB, "WRDE_NOCMD");
	check(wordexp("$HX_ABSENT", &words, WRDE_UNDEF) == WRDE_BADVAL, "WRDE_UNDEF");
	check(wordexp("a | b", &words, 0) == WRDE_BADCHAR && wordexp("'open", &words, 0) == WRDE_SYNTAX,
	      "wordexp refuses bad text");
	check(wordexp("$(echo from a shell)x", &words, 0) == 0 && words.we_wordc == 3 &&
	          strcmp(words.we_wordv[2], "shellx") == 0,
	      "wordexp runs a command");
	wordfree(&words);
}

static void decimal_text(void)
{
	char text[64];
	int point, sign;

	check(strcmp(ecvt(-123.456, 5, &point, &sign), "12346") == 0 && point == 3 && sign == 1, "ecvt");
	check(strcmp(fcvt(123.456, 2, &point, &sign), "12346") == 0 && point == 3 && sign == 0, "fcvt");
	check(strcmp(fcvt(0.00123, 5, &point, &sign), "123") == 0 && point == -2, "fcvt of a small number");
	check(strcmp(gcvt(0.5, 6, text), "0.5") == 0, "gcvt");
	check(strfromd(text, sizeof(text), "%.3f", 2.5) == 5 && strcmp(text, "2.500") == 0, "strfromd");
	check(strfromd(text, sizeof(text), "%d", 2.5) == -1, "strfromd refuses other formats");
	check(strfmon(text, sizeof(text), "[%n|%(n|%=*#6.2n|%-9.1n]", 1234.5, -1.25, 42.0, 7.0) > 0 &&
	          strcmp(text, "[1234.50|(1.25)| ****42.00|7.0      ]") == 0,
	      "strfmon");
	check(strfmon(text, 4, "%n", 1234.5) == -1 && errno == E2BIG, "strfmon in a small buffer");
	check(strtol_l("42x", NULL, 10, NULL) == 42 && strcasecmp_l("Abc", "aBC", NULL) == 0, "functions with a locale");
}

static void robust_mutexes(void)
{
	pthread_mutexattr_t attr;
	pthread_mutex_t *mutex = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANON, -1, 0);
	int robust = 0;
	pid_t child;

	pthread_mutexattr_init(&attr);
	check(pthread_mutexattr_setrobust(&attr, PTHREAD_MUTEX_ROBUST) == 0 &&
	          pthread_mutexattr_getrobust(&attr, &robust) == 0 && robust == PTHREAD_MUTEX_ROBUST,
	      "a robust attribute");
	pthread_mutexattr_setpshared(&attr, PTHREAD_PROCESS_SHARED);
	check(pthread_mutex_init(mutex, &attr) == 0, "a robust mutex");
	child = fork();
	if (child == 0) {
		pthread_mutex_lock(mutex);
		_exit(0);
	}
	check(waited_status(child) == 0 && pthread_mutex_lock(mutex) == EOWNERDEAD, "the owner died");
	check(pthread_mutex_consistent(mutex) == 0 && pthread_mutex_unlock(mutex) == 0 &&
	          pthread_mutex_lock(mutex) == 0 && pthread_mutex_unlock(mutex) == 0,
	      "a recovered mutex works on");
	child = fork();
	if (child == 0) {
		pthread_mutex_lock(mutex);
		kill(getpid(), SIGKILL);
	}
	waitpid(child, NULL, 0);
	check(pthread_mutex_trylock(mutex) == EOWNERDEAD && pthread_mutex_unlock(mutex) == 0 &&
	          pthread_mutex_lock(mutex) == ENOTRECOVERABLE,
	      "an abandoned mutex is lost");
	munmap(mutex, 4096);
}

static void *leave_locked(void *mutex)
{
	return (void *)(long)pthread_mutex_lock(mutex);
}

static void robust_threads(void)
{
	pthread_mutexattr_t attr;
	pthread_mutex_t mutex;
	pthread_t thread;

	pthread_mutexattr_init(&attr);
	pthread_mutexattr_setrobust(&attr, PTHREAD_MUTEX_ROBUST);
	pthread_mutex_init(&mutex, &attr);
	pthread_create(&thread, NULL, leave_locked, &mutex);
	pthread_join(thread, NULL);
	check(pthread_mutex_lock(&mutex) == EOWNERDEAD && pthread_mutex_consistent(&mutex) == 0 &&
	          pthread_mutex_unlock(&mutex) == 0 && pthread_mutex_destroy(&mutex) == 0,
	      "a thread left a robust mutex locked");
}

static volatile sig_atomic_t queue_notices;

static void count_notice(int number, siginfo_t *info, void *context)
{
	(void)number;
	(void)context;
	queue_notices += info->si_value.sival_int;
}

static void message_queues(void)
{
	struct mq_attr shape = {.mq_maxmsg = 3, .mq_msgsize = 32}, seen;
	struct sigevent event = {.sigev_notify = SIGEV_SIGNAL, .sigev_signo = SIGUSR2, .sigev_value.sival_int = 5};
	struct sigaction action = {.sa_flags = SA_SIGINFO, .sa_sigaction = count_notice}, old;
	struct timespec soon;
	char text[32];
	unsigned priority;
	mqd_t queue, same;
	pid_t child;

	mq_unlink("/hx-queue");
	check(mq_open("/hx-queue", O_RDWR) == (mqd_t)-1 && errno == ENOENT, "a missing queue");
	queue = mq_open("/hx-queue", O_RDWR | O_CREAT | O_EXCL, 0600, &shape);
	check(queue != (mqd_t)-1, "mq_open creates");
	if (queue == (mqd_t)-1)
		return;
	check(mq_open("/hx-queue", O_RDWR | O_CREAT | O_EXCL, 0600, &shape) == (mqd_t)-1 && errno == EEXIST, "O_EXCL");
	same = mq_open("/hx-queue", O_WRONLY | O_NONBLOCK);
	check(mq_send(same, "low", 4, 1) == 0 && mq_send(same, "high", 5, 9) == 0 && mq_send(same, "later", 6, 1) == 0,
	      "mq_send");
	check(mq_send(same, "x", 1, 0) == -1 && errno == EAGAIN, "a full queue");
	check(mq_getattr(queue, &seen) == 0 && seen.mq_curmsgs == 3 && seen.mq_maxmsg == 3 && seen.mq_msgsize == 32,
	      "mq_getattr");
	check(mq_receive(queue, text, sizeof(text), &priority) == 5 && strcmp(text, "high") == 0 && priority == 9 &&
	          mq_receive(queue, text, sizeof(text), &priority) == 4 && strcmp(text, "low") == 0 &&
	          mq_receive(queue, text, sizeof(text), NULL) == 6 && strcmp(text, "later") == 0,
	      "messages by priority, then by age");
	check(mq_receive(queue, text, 8, NULL) == -1 && errno == EMSGSIZE, "a short buffer");
	check(mq_receive(same, text, sizeof(text), NULL) == -1 && errno == EBADF, "a queue open for writing");
	clock_gettime(CLOCK_REALTIME, &soon);
	soon.tv_nsec += 50000000;
	if (soon.tv_nsec >= 1000000000) {
		soon.tv_sec++;
		soon.tv_nsec -= 1000000000;
	}
	check(mq_timedreceive(queue, text, sizeof(text), NULL, &soon) == -1 && errno == ETIMEDOUT, "mq_timedreceive");
	sigaction(SIGUSR2, &action, &old);
	check(mq_notify(queue, &event) == 0, "mq_notify");
	child = fork();
	if (child == 0)
		_exit(mq_send(same, "from a child", 13, 0) != 0);
	check(waited_status(child) == 0 && mq_receive(queue, text, sizeof(text), NULL) == 13 &&
	          strcmp(text, "from a child") == 0,
	      "a message from another process");
	for (int i = 0; i < 100 && queue_notices == 0; i++)
		usleep(10000);
	check(queue_notices == 5, "a notice of the first message");
	sigaction(SIGUSR2, &old, NULL);
	check(mq_close(same) == 0 && mq_close(queue) == 0 && mq_unlink("/hx-queue") == 0, "close the queue");
}

static int near_long(long double seen, long double wanted, long double room)
{
	return fabsl(seen - wanted) <= room * LDBL_EPSILON * fabsl(wanted);
}

static void long_mathematics(void)
{
	long double whole, tiny = ldexpl(1, -16440), root = sqrtl(2.0L), sine, cosine;
	volatile long double one = 1, third = one / 3;
	int power, quotient;

	check(near_long(root * root, 2, 2) && near_long(expl(one), 2.718281828459045235360287471352662498L, 2) &&
	          near_long(logl(10.0L), 2.302585092994045684017991454684364208L, 2),
	      "sqrtl, expl and logl");
	check(near_long(powl(2.5L, 100.5L), 9.83945109603340407905055204919235774506e39L, 4) && powl(-2.0L, 3.0L) == -8 && powl(2, 16000) == ldexpl(1, 16000),
	      "powl");
	check(near_long(sinl(one), 0.841470984807896506652502321630298999L, 2) &&
	          near_long(cosl(one), 0.540302305868139717400936607442976603L, 2) &&
	          near_long(atan2l(one, -one), 2.356194490192344928846982537459627163L, 2),
	      "sinl, cosl and atan2l");
	sincosl(1e30L, &sine, &cosine);
	check(near_long(sine * sine + cosine * cosine, 1, 4), "a large angle");
	check(floorl(-2.5L) == -3 && ceill(2.25L) == 3 && truncl(-2.75L) == -2 && roundl(2.5L) == 3 && rintl(2.5L) == 2 &&
	          lroundl(-3.5L) == -4 && llrintl(1e15L) == 1000000000000000LL,
	      "rounding of long doubles");
	check(frexpl(tiny, &power) == 0.5L && power == -16439 && modfl(-3.25L, &whole) == -0.25L && whole == -3 &&
	          ilogbl(tiny) == -16440 && logbl(1024) == 10,
	      "parts of long doubles");
	check(fmodl(7.5L, 2) == 1.5L && remainderl(7.5L, 2) == -0.5L && remquol(7.5L, 2, &quotient) == -0.5L && quotient == 4,
	      "remainders of long doubles");
	check(nextafterl(one, 2) - one == LDBL_EPSILON && nexttoward(1.0, 2.0L) - 1.0 == DBL_EPSILON &&
	          copysignl(third, -one) == -third && fmaxl(one, third) == one && isnan(nanl("")) && isinf(HUGE_VALL),
	      "neighbours of long doubles");
	check(fmal(third, 3, -one) != 0 && fabsl(fmal(third, 3, -one)) < LDBL_EPSILON, "fmal keeps the product exact");
	check(fabs(j0(1.0) - 0.7651976865579666) < 1e-15 && fabs(jn(3, 40.0) + 0.1261448155058208) < 1e-15 &&
	          fabs(y1(2.0) + 0.10703243154093755) < 1e-15,
	      "Bessel functions");
	check(remquo(-7.5, 2, &quotient) == 0.5 && quotient == -4 && roundeven(2.5) == 2 && nextup(1.0) > 1.0, "remquo");
}

#if LDBL_MANT_DIG == 64
#define TENTH "0.100000000000000000001355252715606880542509316"
#define FAR_POWER "9.999999999999999999965463873100e+3999"
#else
#define TENTH "0.100000000000000000000000000000000004814824861"
#define FAR_POWER "1.000000000000000000000000000000e+4000"
#endif

static long double random_long(unsigned long long *state)
{
	long double value = 0;
	int exponent;

	for (int i = 0; i < 4; i++) {
		*state = *state * 6364136223846793005ULL + 1442695040888963407ULL;
		value = ldexpl(value + (long double)(*state >> 32), -32);
	}
	exponent = (int)(*state >> 40) % 32000 - 16000;
	return ldexpl(*state & (1ULL << 39) ? -value : value, exponent);
}

static int survives(const char *format, long double value)
{
	char text[128];
	char *end;
	long double read = 0;

	snprintf(text, sizeof(text), format, value);
	return strtold(text, &end) == value && *end == '\0' && sscanf(text, "%Lf", &read) == 1 && read == value;
}

static void long_text(void)
{
	static char large[70100];
	unsigned long long state = 20261225;
	char text[128];
	wchar_t wide[64];
	long double read = 0;
	float narrow = 0;
	int whole = 0, kept = 0;

	check(snprintf(text, sizeof(text), "%.45Lf", 0.1L) == 47 && strcmp(text, TENTH) == 0, "a tenth in full");
	check(snprintf(text, sizeof(text), "%.30Le", strtold("1e4000", NULL)) == 38 && strcmp(text, FAR_POWER) == 0,
	      "a power beyond double");
	snprintf(text, sizeof(text), "%.40Le", ldexpl(1, -16440));
	check(strcmp(text, "1.1664638502023918728090898987582143412477e-4949") == 0, "a subnormal long double");
	snprintf(text, sizeof(text), "%.70Lf", ldexpl(1, -70));
	check(strcmp(text, "0.0000000000000000000008470329472543003390683225006796419620513916015625") == 0, "2^-70");
	snprintf(text, sizeof(text), "%d %.1Lf|%Lg|%08.2Lf|%+.0Lf|%d", 7, ldexpl(1, 100), 1e-5L, -2.5L, 2.5L, 8);
	check(strcmp(text, "7 1267650600228229401496703205376.0|1e-05|-0002.50|+2|8") == 0, "long doubles among others");
	snprintf(text, sizeof(text), "%Lg|%Le|%Lf|%.0Lf|%#.0Lf|%LG|%Lf", 0.0L, 0.0L, 99.9999999L, 0.5L, 9.5L, 1e20L,
	         -HUGE_VALL);
	check(strcmp(text, "0|0.000000e+00|100.000000|0|10.|1E+20|-inf") == 0, "rounding of long doubles in text");
	snprintf(text, sizeof(text), "%La|%.1La|%La|%.0LA", 1.0L, 1.96875L, 0.0L, -0.75L);
	check(strcmp(text, "0x1p+0|0x1.0p+1|0x0p+0|-0X1P+0") == 0 ||
	          strcmp(text, "0x1p+0|0x1.0p+1|0x0p+0|-0X2P-1") == 0,
	      "hexadecimal long doubles");
	check(swprintf(wide, 64, L"%.2Lf", 1.25L) == 4 && wcscmp(wide, L"1.25") == 0 &&
	          strfroml(text, sizeof(text), "%.3f", 2.5L) == 5 && strcmp(text, "2.500") == 0 &&
	          strfroml(text, 3, "%.3f", 2.5L) == 5 && strcmp(text, "2.") == 0,
	      "swprintf and strfroml of long doubles");
	check(strtold("0.1", NULL) == 0.1L && wcstold(L"0.1", NULL) == 0.1L && strtold("-1e-4940", NULL) == -1e-4940L,
	      "strtold is exact");
	check(sscanf("0.1 5", "%Lf %d", &read, &whole) == 2 && read == 0.1L && whole == 5, "scanf of a long double");
	check(sscanf("16777217.000000001", "%f", &narrow) == 1 && narrow == 16777218.0f, "scanf rounds a float once");
	check(strtold("0x1.8p-16400", NULL) == ldexpl(1.5L, -16400) && strtold("0x1p16383", NULL) == ldexpl(1, 16383),
	      "hexadecimal text of long doubles");
	errno = 0;
	check(isinf(strtold("1e5000", NULL)) && errno == ERANGE, "strtold overflows");
	errno = 0;
	check(strtold("1e-5000", NULL) == 0 && errno == ERANGE, "strtold underflows");
	for (int i = 0; i < 200; i++) {
		long double value = random_long(&state);

		kept += survives("%.36Le", value) && survives("%La", value);
	}
	check(kept == 200, "long doubles survive the way to text and back");
	check(snprintf(large, sizeof(large), "%.70000f", 0.5) == 70002 && large[2] == '5' && large[70001] == '0',
	      "a precision beyond 65535");
}

static volatile sig_atomic_t rings;

static void ring(int number)
{
	(void)number;
	rings++;
}

static void ring_after(int number, int flags, int milliseconds)
{
	struct sigaction action = {.sa_handler = ring, .sa_flags = flags};
	struct itimerval soon = {.it_value = {.tv_usec = milliseconds * 1000}};

	rings = 0;
	sigaction(number, &action, NULL);
	setitimer(ITIMER_REAL, &soon, NULL);
}

static void *read_until_interrupted(void *descriptor)
{
	char byte;
	ssize_t got = read(*(int *)descriptor, &byte, 1);

	return (void *)(intptr_t)(got == -1 ? errno : 0);
}

#ifdef __x86_64__
__attribute__((target("avx"))) static void ring_with_vectors(int number)
{
	(void)number;
	__asm__ volatile("vzeroall" ::: "ymm0", "ymm7", "ymm15");
	rings++;
}

__attribute__((target("avx"))) static int vectors_survive(void)
{
	static const double wanted[4] = {1.5, 2.5, 3.5, 4.5};
	double seen[4];

	ring_after(SIGALRM, 0, 20);
	signal(SIGALRM, ring_with_vectors);
	__asm__ volatile("vmovupd %1, %%ymm7\n"
	                 "1: cmpl $0, %2\n"
	                 "je 1b\n"
	                 "vmovupd %%ymm7, %0\n"
	                 "vzeroupper"
	                 : "=m"(seen)
	                 : "m"(wanted), "m"(rings)
	                 : "ymm7", "cc");
	return memcmp(seen, wanted, sizeof(seen)) == 0;
}
#endif

static void busy_machine(void)
{
	struct loadavg average = {{0}, 0};
	size_t length = sizeof(average);
	double load[3] = {-1, -1, -1};
	time_t end = time(NULL) + 11;
	pid_t busy = fork();

	if (busy == 0)
		for (;;)
			;
	while (time(NULL) < end)
		usleep(100000);
	kill(busy, SIGKILL);
	waitpid(busy, NULL, 0);
	check(getloadavg(load, 3) == 3 && load[0] > 0.07 && load[0] < 8 && load[2] > 0 && load[2] < load[0], "getloadavg");
	check(sysctlbyname("vm.loadavg", &average, &length, NULL, 0) == 0 && average.fscale == 2048 && average.ldavg[0] > 0,
	      "vm.loadavg");
}

static int mode_after(int way)
{
	const char *path = "/var/set-id-file";
	int file = open(path, O_RDWR | O_CREAT | O_TRUNC, 0600), status;
	struct stat about;
	pid_t child;

	check(ftruncate(file, 8192) == 0 && fchmod(file, 06777) == 0, "a set-uid file that anyone may write");
	child = fork();
	if (child == 0) {
		int own;
		void *page;

		if (way != 0 && setuid(1000) != 0)
			_exit(1);
		own = open(path, way == 3 ? O_RDWR | O_TRUNC : O_RDWR);
		if (way == 4) {
			page = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, own, 0);
			_exit(page == MAP_FAILED || (*(volatile char *)page = 1) != 1);
		}
		if (way == 2)
			_exit(pwrite(own, "x", 1, 5) != 1);
		_exit(way != 3 && write(own, "x", 1) != 1);
	}
	status = waited_status(child);
	check(status == 0 && fstat(file, &about) == 0, "change the set-uid file");
	close(file);
	unlink(path);
	return about.st_mode & 07777;
}

static void set_id_files(void)
{
	check(mode_after(0) == 06777, "root keeps the set-uid bits");
	check(mode_after(1) == 0777, "write drops the set-uid bits");
	check(mode_after(2) == 0777, "pwrite drops the set-uid bits");
	check(mode_after(3) == 0777, "O_TRUNC drops the set-uid bits");
	check(mode_after(4) == 0777, "a writable shared map drops the set-uid bits");
}

static void compressed_names(void)
{
	unsigned char message[128] = {0}, *names[8] = {message, NULL}, loop[4] = {0xc0, 0x00, 1, 'x'}, *at;
	unsigned value;
	char text[64];
	int first, second, third;

	first = dn_comp("www.Example.org", message + 12, 100, names, names + 8);
	second = dn_comp("mail.example.org.", message + 12 + first, 80, names, names + 8);
	third = dn_comp("example.org", message + 12 + first + second, 60, names, names + 8);
	check(first == 17 && second == 7 && third == 2, "encode domain names");
	check(dn_expand(message, message + 128, message + 12 + first, text, sizeof(text)) == second &&
	          strcasecmp(text, "mail.example.org") == 0,
	      "expand a domain name");
	check(dn_skipname(message + 12, message + 128) == first, "skip a domain name");
	check(dn_expand(loop, loop + 4, loop, text, sizeof(text)) == -1, "a name that points at itself");
	check(dn_expand(message, message + 128, message + 12, text, 4) == -1, "a name longer than the buffer");
	check(dn_comp("a..b", message, 100, NULL, NULL) == -1, "an empty label");
	check(dn_comp("a\\.b", message, 100, NULL, NULL) == 5 && message[0] == 3 && message[2] == '.', "an escaped dot");
	at = message;
	NS_PUT16(0x1234, at);
	at = message;
	NS_GET16(value, at);
	check(value == 0x1234 && at == message + 2 && message[0] == 0x12, "numbers in network order");
}

static int read_below(void *stack)
{
	fault_number = 0;
	if (sigsetjmp(fault_escape, 1) == 0)
		(void)*(volatile char *)stack;
	return fault_number;
}

static void *guarded_thread(void *unused)
{
	pthread_attr_t own;
	void *start;
	size_t size;

	(void)unused;
	pthread_getattr_np(pthread_self(), &own);
	pthread_attr_getstack(&own, &start, &size);
	return (void *)(long)(read_below((char *)start - 1) == SIGSEGV && read_below((char *)start - 65535) == SIGSEGV);
}

static int names_own_stack(void)
{
	pthread_attr_t own;
	void *start = NULL;
	size_t size = 0;
	char here;

	return pthread_getattr_np(pthread_self(), &own) == 0 && pthread_attr_getstack(&own, &start, &size) == 0 &&
	       (uintptr_t)&here - (uintptr_t)start < size;
}

static void *thread_names_own_stack(void *unused)
{
	(void)unused;
	return (void *)(long)names_own_stack();
}

static void stack_guards(void)
{
	struct sigaction action = {.sa_sigaction = escape_fault, .sa_flags = SA_SIGINFO}, old;
	pthread_attr_t attributes;
	pthread_t thread;
	void *guarded = NULL;
	size_t size = 0;

	check(names_own_stack(), "pthread_getattr_np of the main thread");
	check(pthread_create(&thread, NULL, thread_names_own_stack, NULL) == 0 && pthread_join(thread, &guarded) == 0 &&
	          guarded != NULL,
	      "pthread_getattr_np of another thread");
	pthread_attr_init(&attributes);
	check(pthread_attr_getguardsize(&attributes, &size) == 0 && size == 4096, "threads have a guard page");
	check(pthread_attr_setguardsize(&attributes, 65536) == 0 && pthread_attr_getguardsize(&attributes, &size) == 0 &&
	          size == 65536,
	      "a larger guard");
	sigaction(SIGSEGV, &action, &old);
	check(pthread_create(&thread, &attributes, guarded_thread, NULL) == 0 && pthread_join(thread, &guarded) == 0 &&
	          guarded == (void *)1,
	      "the guard catches a deep overflow");
	sigaction(SIGSEGV, &old, NULL);
}

static void utf8_units(void)
{
	static const char text[] = "\xf0\x9f\x98\x80";
	mbstate_t from = {0}, to = {0};
	unsigned char unit[4];
	char out[8] = "";

	setlocale(LC_CTYPE, "C.UTF-8");
	check(mbrtoc8(&unit[0], text, 4, &from) == 4, "the first UTF-8 unit");
	for (int i = 1; i < 4; i++)
		check(mbrtoc8(&unit[i], text, 4, &from) == (size_t)-3, "a stored UTF-8 unit");
	check(memcmp(unit, text, 4) == 0 && mbsinit(&from), "all UTF-8 units");
	for (int i = 0; i < 3; i++)
		check(c8rtomb(out, unit[i], &to) == 0, "an unfinished character");
	check(c8rtomb(out, unit[3], &to) == 4 && memcmp(out, text, 4) == 0, "a finished character");
	check(c8rtomb(out, 'a', NULL) == 1 && out[0] == 'a', "one byte is one character");
	check(c8rtomb(out, 0xff, &to) == (size_t)-1 && errno == EILSEQ, "a byte UTF-8 never uses");
	setlocale(LC_CTYPE, "C");
}

static void more_files_and_sorting(void)
{
	const unsigned char *words[] = {(const unsigned char *)"pear", (const unsigned char *)"apple",
	                                (const unsigned char *)"app", (const unsigned char *)"zoo"};
	struct timeval times[2] = {{1000, 0}, {2000, 0}};
	char directory[] = "/tmp/madeXXXXXX.d";
	struct dirent **found = NULL;
	struct stat about;
	int home, count;

	check(radixsort(words, 4, NULL, 0) == 0 && strcmp((const char *)words[0], "app") == 0 &&
	          strcmp((const char *)words[3], "zoo") == 0,
	      "radixsort");
	check(mkdtemps(directory, 2) == directory && strcmp(directory + 15, ".d") == 0, "mkdtemps");
	home = open(directory, O_RDONLY | O_DIRECTORY);
	close(openat(home, "one", O_CREAT | O_WRONLY, 0644));
	check(futimesat(home, "one", times) == 0 && fstatat(home, "one", &about, 0) == 0 && about.st_mtime == 2000,
	      "futimesat");
	count = scandirat(home, ".", &found, NULL, alphasort);
	check(count == 3 && strcmp(found[2]->d_name, "one") == 0, "scandirat");
	for (int i = 0; i < count; i++)
		free(found[i]);
	free(found);
	unlinkat(home, "one", 0);
	close(home);
	check(rmdir(directory) == 0, "remove the made directory");
}

static int can_open(const char *path, int flags)
{
	int fd = open(path, flags, 0644);

	if (fd < 0)
		return errno;
	close(fd);
	return 0;
}

static void in_new_root(int outside)
{
	char here[64];
	struct stat top, above;
	pid_t child;

	if (chroot("/tmp/cage") != 0)
		_exit(1);
	if (faccessat(outside, "hxlibc-test", F_OK, 0) != 0 || faccessat(outside, "../etc", F_OK, 0) == 0)
		_exit(2);
	if (chdir("/") != 0 || getcwd(here, sizeof(here)) == NULL || strcmp(here, "/") != 0)
		_exit(3);
	if (can_open("/file", O_RDONLY) != 0 || can_open("/etc/passwd", O_RDONLY) != ENOENT)
		_exit(4);
	if (can_open("../../../../etc/passwd", O_RDONLY) != ENOENT || can_open("/up", O_RDONLY) != ENOENT)
		_exit(5);
	if (stat("/", &top) != 0 || stat("/..", &above) != 0 || top.st_ino != above.st_ino || top.st_dev != above.st_dev)
		_exit(6);
	if (chdir("/deep") != 0 || getcwd(here, sizeof(here)) == NULL || strcmp(here, "/deep") != 0)
		_exit(7);
	child = fork();
	if (child == 0)
		_exit(can_open("/file", O_RDONLY) != 0 || can_open("/etc/passwd", O_RDONLY) != ENOENT);
	if (waited_status(child) != 0)
		_exit(8);
	child = fork();
	if (child == 0) {
		execl("/program", "program", "in-cage", (char *)NULL);
		_exit(9);
	}
	_exit(waited_status(child) != 0 ? 20 : 0);
}

static void changed_root(void)
{
	int outside, status;
	pid_t child;

	mkdir("/tmp/cage", 0755);
	mkdir("/tmp/cage/deep", 0755);
	close(open("/tmp/cage/file", O_CREAT | O_WRONLY, 0644));
	symlink("/etc/passwd", "/tmp/cage/up");
	check(copy_file("/bin/hxlibc-test", "/tmp/cage/program", 0755) == 0, "a program for the cage");
	outside = open("/bin", O_RDONLY | O_DIRECTORY);
	child = fork();
	if (child == 0)
		in_new_root(outside);
	status = waited_status(child);
	if (status != 0)
		say_number(status);
	check(status == 0, "chroot confines a process and its children");
	check(can_open("/etc/passwd", O_RDONLY) == 0, "the parent keeps its root");
	child = fork();
	if (child == 0)
		_exit(setuid(1000) != 0 || !fails_with(chroot("/tmp/cage"), EPERM));
	check(waited_status(child) == 0, "only root changes the root");
	close(outside);
	unlink("/tmp/cage/program");
	unlink("/tmp/cage/up");
	unlink("/tmp/cage/file");
	rmdir("/tmp/cage/deep");
	check(rmdir("/tmp/cage") == 0, "remove the cage");
}

static int in_cage(void)
{
	return can_open("/file", O_RDONLY) != 0 || can_open("/bin/hxlibc-test", O_RDONLY) != ENOENT ||
	       chdir("/..") != 0 || can_open("etc/passwd", O_RDONLY) != ENOENT;
}

static void behind_the_veil(void)
{
	struct stat about;
	pid_t child;

	if (unveil("/tmp/veil/shown", "r") != 0 || unveil("/tmp/veil/work", "rwc") != 0 ||
	    unveil("/tmp/veil/one", "rw") != 0 || unveil("/bin/true", "x") != 0)
		_exit(1);
	if (can_open("/tmp/veil/shown/a", O_RDONLY) != 0 || can_open("/tmp/veil/shown/a", O_RDWR) != EACCES)
		_exit(2);
	if (can_open("/tmp/veil/shown/new", O_WRONLY | O_CREAT) != EACCES || !fails_with(unlink("/tmp/veil/shown/a"), EACCES))
		_exit(3);
	if (can_open("/tmp/veil/hidden", O_RDONLY) != ENOENT || !fails_with(stat("/etc/passwd", &about), ENOENT))
		_exit(4);
	if (can_open("/tmp/veil/hidden/below", O_RDONLY) != ENOENT)
		_exit(5);
	if (can_open("/tmp/veil/one", O_RDWR) != 0 || !fails_with(unlink("/tmp/veil/one"), EACCES))
		_exit(6);
	if (can_open("/tmp/veil/work/new", O_RDWR | O_CREAT) != 0 || can_open("/tmp/veil/work/out", O_RDONLY) != ENOENT)
		_exit(7);
	if (!fails_with(link("/tmp/veil/shown/a", "/tmp/veil/work/a"), EACCES) || unlink("/tmp/veil/work/new") != 0)
		_exit(8);
	if (can_open("/tmp/veil/shown/../work/../hidden", O_RDONLY) != ENOENT)
		_exit(9);
	if (chdir("/tmp/veil/work") != 0 || can_open("../shown/a", O_RDONLY) != 0 || can_open("../hidden", O_RDONLY) != ENOENT)
		_exit(10);
	if (unveil(NULL, NULL) != 0 || !fails_with(unveil("/", "rwxc"), EPERM))
		_exit(11);
	child = fork();
	if (child == 0)
		_exit(can_open("/etc/passwd", O_RDONLY) != ENOENT);
	if (waited_status(child) != 0)
		_exit(12);
	child = fork();
	if (child == 0) {
		execl("/bin/true", "true", (char *)NULL);
		_exit(13);
	}
	_exit(waited_status(child) != 0 ? 20 : 0);
}

static void veiled_files(void)
{
	int status;
	pid_t child;

	mkdir("/tmp/veil", 0755);
	mkdir("/tmp/veil/shown", 0755);
	mkdir("/tmp/veil/work", 0755);
	close(open("/tmp/veil/shown/a", O_CREAT | O_WRONLY, 0644));
	close(open("/tmp/veil/one", O_CREAT | O_WRONLY, 0644));
	close(open("/tmp/veil/hidden", O_CREAT | O_WRONLY, 0644));
	symlink("/tmp/veil/hidden", "/tmp/veil/work/out");
	child = fork();
	if (child == 0)
		behind_the_veil();
	status = waited_status(child);
	if (status != 0)
		say_number(status);
	check(status == 0, "unveil hides everything else");
	check(fails_with(unveil("/tmp", "z"), EINVAL) && can_open("/etc/passwd", O_RDONLY) == 0, "the parent sees all");
	unlink("/tmp/veil/work/out");
	unlink("/tmp/veil/hidden");
	unlink("/tmp/veil/one");
	unlink("/tmp/veil/shown/a");
	rmdir("/tmp/veil/work");
	rmdir("/tmp/veil/shown");
	check(rmdir("/tmp/veil") == 0, "remove the veiled files");
}

static void local_stream(int family, const struct sockaddr *any, socklen_t size)
{
	static char sent[200000], got[200000];
	struct sockaddr_storage here, peer;
	socklen_t here_size = sizeof(here), peer_size = sizeof(peer);
	int listener = socket(family, SOCK_STREAM, 0), client, served;
	size_t at = 0;
	ssize_t part;
	pid_t child;

	for (size_t i = 0; i < sizeof(sent); i++)
		sent[i] = (char)(i * 31 + i / 256);
	check(bind(listener, any, size) == 0 && listen(listener, 4) == 0, "listen on a loopback address");
	check(getsockname(listener, (struct sockaddr *)&here, &here_size) == 0, "the port of the listener");
	child = fork();
	if (child == 0) {
		client = socket(family, SOCK_STREAM, 0);
		if (connect(client, (struct sockaddr *)&here, here_size) != 0)
			_exit(1);
		for (at = 0; at < sizeof(sent); at += (size_t)part)
			if ((part = write(client, sent + at, sizeof(sent) - at)) <= 0)
				_exit(2);
		shutdown(client, SHUT_WR);
		_exit(read(client, got, 4) != 4 || memcmp(got, "done", 4) != 0 ? 3 : 0);
	}
	served = accept(listener, (struct sockaddr *)&peer, &peer_size);
	check(served >= 0 && peer.ss_family == family, "accept a local connection");
	while (at < sizeof(got) && (part = read(served, got + at, sizeof(got) - at)) > 0)
		at += (size_t)part;
	check(at == sizeof(got) && memcmp(got, sent, at) == 0, "a local stream keeps its bytes");
	check(write(served, "done", 4) == 4 && waited_status(child) == 0, "answer a local client");
	close(served);
	close(listener);
	client = socket(family, SOCK_STREAM, 0);
	check(connect(client, (struct sockaddr *)&here, here_size) == -1 && errno == ECONNREFUSED, "a closed local port");
	close(client);
}

static int runs_without_traps(void)
{
	char model[64] = "";
	size_t len = sizeof(model);

	return sysctlbyname("hw.model", model, &len, NULL, 0) == 0 && strstr(model, "QEMU TCG") != NULL;
}

static void *read_own_cpus(void *mask)
{
	return (void *)(intptr_t)pthread_getaffinity_np(pthread_self(), sizeof(cpu_set_t), mask);
}

static void processor_sets(void)
{
	cpu_set_t all, one, seen;
	pthread_t thread;
	void *failed = &all;

	check(sched_getaffinity(0, sizeof(all), &all) == 0 && CPU_ISSET(0, &all), "sched_getaffinity");
	CPU_ZERO(&one);
	check(sched_setaffinity(0, sizeof(one), &one) == -1 && errno == EINVAL, "no processor at all");
	CPU_SET(CPU_COUNT(&all) - 1, &one);
	check(sched_setaffinity(0, sizeof(one), &one) == 0, "sched_setaffinity");
	check(sched_getaffinity(0, sizeof(seen), &seen) == 0 && memcmp(&seen, &one, sizeof(one)) == 0,
	      "the processor set is remembered");
	check(pthread_create(&thread, NULL, read_own_cpus, &seen) == 0 && pthread_join(thread, &failed) == 0 && failed == NULL &&
	      memcmp(&seen, &one, sizeof(one)) == 0, "a new thread inherits the processor set");
	for (volatile int i = 0; i < 1000000; i++)
		;
	check(pthread_setaffinity_np(pthread_self(), sizeof(all), &all) == 0 &&
	      pthread_getaffinity_np(pthread_self(), sizeof(seen), &seen) == 0 && memcmp(&seen, &all, sizeof(all)) == 0,
	      "pthread_setaffinity_np");
}

static void newer_standard(void)
{
	struct __wrusage usage;
	siginfo_t info;
	int status = 0, sum;
	pid_t child;

	check(stdc_leading_zeros((unsigned char)1) == 7 && stdc_leading_zeros(0u) == 32, "stdc_leading_zeros");
	check(stdc_first_trailing_one(8ul) == 4 && stdc_count_ones((unsigned short)0xff) == 8, "stdc_count_ones");
	check(stdc_bit_ceil(5u) == 8 && stdc_bit_floor(5u) == 4 && stdc_bit_width(5ull) == 3, "stdc_bit_ceil");
	check(stdc_bit_ceil((unsigned char)200) == 0 && stdc_has_single_bit(64u) && !stdc_has_single_bit(0u), "single bits");
	check(ckd_add(&sum, INT_MAX, 1) && !ckd_mul(&sum, 6, 7) && sum == 42, "checked arithmetic");
	check(signbit(fminimum(0.0, -0.0)) && !signbit(fmaximum(-0.0, 0.0)) && isnan(fmaximum(NAN, 1.0)), "fmaximum");
	check(fmaximum_num(NAN, 1.0) == 1.0 && fminimum_numf(2.0f, NAN) == 2.0f, "fmaximum_num");
	free_sized(malloc(40), 40);
	child = fork();
	if (child == 0)
		_exit(7);
	check(wait6(P_PID, child, &status, WEXITED, &usage, &info) == child && WIFEXITED(status) && WEXITSTATUS(status) == 7 &&
	      info.si_pid == child && info.si_status == 7, "wait6");
	check(wait6(P_ALL, 0, &status, 0, NULL, NULL) == -1 && errno == EINVAL, "wait6 without events");
}

static int socket_int(int fd, int level, int name)
{
	int value = -1;
	socklen_t size = sizeof(value);

	return getsockopt(fd, level, name, &value, &size) == 0 ? value : -1;
}

static int set_socket_int(int fd, int level, int name, int value)
{
	return setsockopt(fd, level, name, &value, sizeof(value));
}

static void socket_options(void)
{
	struct sockaddr_in here = {.sin_family = AF_INET, .sin_addr = {htonl(INADDR_LOOPBACK)}};
	struct sockaddr_in6 six = {.sin6_family = AF_INET6};
	struct linger linger = {1, 0};
	socklen_t size = sizeof(here);
	char byte;
	int listener = socket(AF_INET, SOCK_STREAM, 0), client = socket(AF_INET, SOCK_STREAM, 0);
	int other = socket(AF_INET6, SOCK_STREAM, 0), datagram = socket(AF_INET, SOCK_DGRAM, 0), served = -1;

	check(socket_int(listener, SOL_SOCKET, SO_REUSEADDR) == 0 && set_socket_int(listener, SOL_SOCKET, SO_REUSEADDR, 1) == 0 &&
	      socket_int(listener, SOL_SOCKET, SO_REUSEADDR) == 1, "SO_REUSEADDR is remembered");
	check(set_socket_int(listener, IPPROTO_TCP, TCP_KEEPINTVL, 5) == 0 &&
	      socket_int(listener, IPPROTO_TCP, TCP_KEEPINTVL) == 5, "TCP_KEEPINTVL");
	check(set_socket_int(listener, IPPROTO_TCP, TCP_KEEPCNT, 3) == 0 &&
	      socket_int(listener, IPPROTO_TCP, TCP_KEEPCNT) == 3, "TCP_KEEPCNT");
	check(set_socket_int(listener, IPPROTO_TCP, TCP_KEEPCNT, 0) == -1 && errno == EINVAL, "no probes at all");
	check(set_socket_int(datagram, IPPROTO_IP, IP_TTL, 9) == 0 && socket_int(datagram, IPPROTO_IP, IP_TTL) == 9, "IP_TTL");
	check(set_socket_int(datagram, IPPROTO_IP, IP_TTL, 0) == -1 && errno == EINVAL, "a zero IP_TTL");
	check(bind(listener, (struct sockaddr *)&here, size) == 0 && socket_int(listener, SOL_SOCKET, SO_ACCEPTCONN) == 0 &&
	      listen(listener, 4) == 0 && socket_int(listener, SOL_SOCKET, SO_ACCEPTCONN) == 1, "SO_ACCEPTCONN");
	getsockname(listener, (struct sockaddr *)&here, &size);
	check(bind(datagram, (struct sockaddr *)&here, size) == 0, "a datagram port next to the same stream port");
	six.sin6_port = here.sin_port;
	check(set_socket_int(other, IPPROTO_IPV6, IPV6_V6ONLY, 1) == 0 && bind(other, (struct sockaddr *)&six, sizeof(six)) == 0,
	      "the same port for IPv6");
	check(connect(client, (struct sockaddr *)&here, size) == 0 && (served = accept(listener, NULL, NULL)) >= 0,
	      "connect for a reset");
	check(setsockopt(client, SOL_SOCKET, SO_LINGER, &linger, sizeof(linger)) == 0, "SO_LINGER");
	linger.l_onoff = 0;
	size = sizeof(linger);
	check(getsockopt(client, SOL_SOCKET, SO_LINGER, &linger, &size) == 0 && linger.l_onoff == 1 && linger.l_linger == 0,
	      "SO_LINGER is remembered");
	close(client);
	check(read(served, &byte, 1) == -1 && errno == ECONNRESET, "a reset is not an end of file");
	check(read(served, &byte, 1) == 0, "the reset is reported once");
	close(served);
	close(listener);
	close(other);
	close(datagram);
}

static void abandoned_sockets(void)
{
	struct sockaddr_in here = {.sin_family = AF_INET, .sin_addr = {htonl(INADDR_LOOPBACK)}, .sin_port = htons(4096)};
	int status = 0, taken;

	for (int round = 0; round < 6 && status == 0; round++) {
		pid_t child = fork();

		if (child == 0) {
			for (int i = 0; i < 60; i++)
				if (socket(AF_INET, SOCK_DGRAM, 0) < 0)
					_exit(1);
			taken = socket(AF_INET, SOCK_STREAM, 0);
			_exit(bind(taken, (struct sockaddr *)&here, sizeof(here)) != 0 || listen(taken, 1) != 0);
		}
		status = waited_status(child);
	}
	check(status == 0, "sockets of ended processes are released");
}

static int sockets_in_state(int family, int type, int state, in_port_t port)
{
	static struct kinfo_socket all[256];
	size_t size = sizeof(all);
	int count = 0;

	if (sysctlbyname("net.sockets", all, &size, NULL, 0) != 0)
		return -1;
	for (size_t i = 0; i < size / sizeof(all[0]); i++)
		count += all[i].ks_family == family && all[i].ks_type == type && all[i].ks_state == state &&
			 ((struct sockaddr_in *)&all[i].ks_local)->sin_port == port;
	return count;
}

static void listed_sockets(void)
{
	struct sockaddr_in at = {.sin_family = AF_INET, .sin_addr = {htonl(INADDR_LOOPBACK)}};
	socklen_t size = sizeof(at);
	int heard = socket(AF_INET, SOCK_STREAM, 0), caller = socket(AF_INET, SOCK_STREAM, 0), taken = -1, plain;

	check(bind(heard, (struct sockaddr *)&at, size) == 0 && listen(heard, 2) == 0 &&
		      getsockname(heard, (struct sockaddr *)&at, &size) == 0,
	      "a listener to list");
	check(sockets_in_state(AF_INET, SOCK_STREAM, KS_LISTEN, at.sin_port) == 1, "a listed listener");
	check(connect(caller, (struct sockaddr *)&at, size) == 0 && (taken = accept(heard, NULL, NULL)) >= 0,
	      "a connection to list");
	check(sockets_in_state(AF_INET, SOCK_STREAM, KS_ESTABLISHED, at.sin_port) == 1, "a listed connection");
	close(taken);
	close(caller);
	close(heard);
	plain = socket(AF_INET, SOCK_DGRAM, 0);
	check(bind(plain, (struct sockaddr *)&at, size) == 0 &&
		      sockets_in_state(AF_INET, SOCK_DGRAM, KS_NONE, at.sin_port) == 1,
	      "a listed datagram socket");
	close(plain);
	check(sockets_in_state(AF_INET, SOCK_DGRAM, KS_NONE, at.sin_port) == 0, "a closed socket is not listed");
}

static void loopback_network(void)
{
	static char big[65536];
	struct sockaddr_in four = {.sin_family = AF_INET, .sin_addr = {htonl(INADDR_LOOPBACK)}}, from;
	struct sockaddr_in6 six = {.sin6_family = AF_INET6, .sin6_addr = IN6ADDR_LOOPBACK_INIT};
	struct ifaddrs *list = NULL;
	socklen_t size = sizeof(four);
	int one, two, found = 0;
	char text[32] = "";

	local_stream(AF_INET, (struct sockaddr *)&four, sizeof(four));
	local_stream(AF_INET6, (struct sockaddr *)&six, sizeof(six));
	one = socket(AF_INET, SOCK_DGRAM, 0);
	two = socket(AF_INET, SOCK_DGRAM, 0);
	check(bind(one, (struct sockaddr *)&four, sizeof(four)) == 0 &&
	          getsockname(one, (struct sockaddr *)&four, &size) == 0,
	      "a local datagram socket");
	check(sendto(two, "hello", 5, 0, (struct sockaddr *)&four, sizeof(four)) == 5, "send a local datagram");
	size = sizeof(from);
	check(recvfrom(one, text, sizeof(text), 0, (struct sockaddr *)&from, &size) == 5 && strcmp(text, "hello") == 0 &&
	          ntohl(from.sin_addr.s_addr) == INADDR_LOOPBACK,
	      "receive a local datagram");
	check(sendto(one, "back", 4, 0, (struct sockaddr *)&from, size) == 4 && recv(two, text, sizeof(text), 0) == 4,
	      "answer a local datagram");
	memset(big, 'b', sizeof(big));
	big[60000] = 'e';
	check(sendto(two, big, 65507, 0, (struct sockaddr *)&four, sizeof(four)) == 65507, "send the largest datagram");
	big[60000] = 0;
	check(recv(one, big, sizeof(big), 0) == 65507 && big[60000] == 'e' && big[65506] == 'b', "receive it whole");
	check(sendto(two, big, 65508, 0, (struct sockaddr *)&four, sizeof(four)) == -1 && errno == EMSGSIZE,
	      "a datagram too long for IP");
	close(one);
	close(two);
	socket_options();
	listed_sockets();
	abandoned_sockets();
	check(getifaddrs(&list) == 0, "getifaddrs");
	for (struct ifaddrs *at = list; at != NULL; at = at->ifa_next)
		found |= strcmp(at->ifa_name, "lo0") == 0 && (at->ifa_flags & (IFF_LOOPBACK | IFF_UP)) == (IFF_LOOPBACK | IFF_UP);
	freeifaddrs(list);
	check(found, "lo0 is listed");
}

static int by_first(const void *a, const void *b, void *order)
{
	int x = *(const int *)a, y = *(const int *)b;

	return ((x > y) - (x < y)) * *(int *)order;
}

static int by_text(const void *a, const void *b)
{
	return memcmp(a, b, 5);
}

static void sorted_data(void)
{
	enum { COUNT = 5000 };
	static int numbers[COUNT];
	static char texts[COUNT][5];
	int down = -1, up = 1, ordered = 1, key = 77, i, shape;
	long total = 0;

	for (shape = 0; shape < 5; shape++) {
		for (i = 0; i < COUNT; i++)
			numbers[i] = shape == 0 ? i * 7919 % COUNT : shape == 1 ? i : shape == 2 ? COUNT - 1 - i : shape == 3 ? i / 1000 : i % 2 * i;
		qsort_r(numbers, COUNT, sizeof(int), by_first, &up);
		for (i = 1; i < COUNT; i++)
			ordered &= numbers[i - 1] <= numbers[i];
	}
	check(ordered, "qsort_r orders every shape");
	for (i = 0; i < COUNT; i++)
		numbers[i] = i * 7919 % COUNT;
	check(qsort_s(numbers, COUNT, sizeof(int), by_first, &down) == 0 && numbers[0] == COUNT - 1 && numbers[COUNT - 1] == 0,
	      "qsort_s");
	for (i = 0; i < COUNT; i++)
		total += numbers[i];
	check(total == (long)COUNT * (COUNT - 1) / 2, "sorting keeps every element");
	check(*(int *)bsearch_s(&key, numbers, COUNT, sizeof(int), by_first, &down) == 77, "bsearch_s");
	for (i = 0; i < COUNT; i++) {
		texts[i][0] = 'a' + i * 31 % 26;
		texts[i][1] = 'a' + i * 17 % 26;
		texts[i][2] = 'a' + i % 26;
	}
	qsort(texts, COUNT, sizeof(texts[0]), by_text);
	for (i = 1, ordered = 1; i < COUNT; i++)
		ordered &= memcmp(texts[i - 1], texts[i], 5) <= 0;
	check(ordered, "qsort moves elements of an odd size");
}

static void databases(void)
{
	FILE *file = fopen("/tmp/databases", "w+");
	struct passwd *user = getpwuid(0);
	struct group *group;
	struct hostent host, *found;
	struct fstab *mount;
	char room[512], text[16];
	int problem = -1;
	struct in_addr address = {htonl(0x01020304)};

	check(file != NULL && putpwent(user, file) == 0, "putpwent");
	group = getgrgid(0);
	check(putgrent(group, file) == 0, "putgrent");
	rewind(file);
	user = fgetpwent(file);
	check(user != NULL && strcmp(user->pw_name, "root") == 0 && user->pw_uid == 0, "fgetpwent");
	rewind(file);
	group = fgetgrent(file);
	check(group != NULL && group->gr_gid == 0, "fgetgrent");
	fclose(file);
	unlink("/tmp/databases");
	check(gethostbyname_r("localhost", &host, room, sizeof(room), &found, &problem) == 0 && found == &host &&
	          host.h_length == 4 && host.h_addr_list[0][0] == 127 && problem == 0,
	      "gethostbyname_r");
	check(gethostbyname_r("localhost", &host, room, 8, &found, &problem) == ERANGE && found == NULL,
	      "gethostbyname_r without room");
	sethostent(1);
	check(gethostent() != NULL, "gethostent");
	endhostent();
	check(inet_ntoa_r(address, text, sizeof(text)) == text && strcmp(text, "1.2.3.4") == 0 &&
	          inet_ntoa_r(address, text, 4) == NULL,
	      "inet_ntoa_r");
	file = fopen("/etc/fstab", "r");
	if (file == NULL) {
		file = fopen("/etc/fstab", "w");
		fputs("# device mount type options dump pass\n/dev/disk0 /mnt hxfs rw,nosuid 1 2\nproc /proc procfs ro\n", file);
		fclose(file);
		mount = getfsfile("/mnt");
		check(mount != NULL && strcmp(mount->fs_spec, "/dev/disk0") == 0 && mount->fs_passno == 2 &&
		          strcmp(mount->fs_type, FSTAB_RW) == 0,
		      "getfsfile");
		check(setfsent() == 1 && getfsent() != NULL && (mount = getfsent()) != NULL &&
		          strcmp(mount->fs_type, FSTAB_RO) == 0 && getfsent() == NULL,
		      "getfsent");
		endfsent();
		unlink("/etc/fstab");
	} else {
		fclose(file);
	}
}

static void settable_clock(void)
{
	struct timeval before, set = {.tv_sec = 2000000000}, after;
	struct timespec now;
	pid_t child;
	int status = -1, ends[2];
	char byte;

	check(pipe(ends) == 0 && gettimeofday(&before, NULL) == 0, "the clock before");
	child = fork();
	if (child == 0) {
		time_t early = time(NULL);

		_exit(!(read(ends[0], &byte, 1) == 1 && time(NULL) >= 2000000000 && early < 2000000000 &&
		        setuid(1000) == 0 && settimeofday(&before, NULL) == -1 && errno == EPERM));
	}
	usleep(50000);
	check(settimeofday(&set, NULL) == 0 && gettimeofday(&after, NULL) == 0 && after.tv_sec - set.tv_sec < 5,
	      "settimeofday");
	check(write(ends[1], "t", 1) == 1 && (status = waited_status(child)) == 0, "a running process sees the new time");
	clock_gettime(CLOCK_REALTIME, &now);
	now.tv_sec += before.tv_sec - set.tv_sec;
	check(clock_settime(CLOCK_REALTIME, &now) == 0 && time(NULL) - before.tv_sec < 10, "clock_settime");
	check(clock_settime(CLOCK_MONOTONIC, &now) == -1 && errno == EINVAL, "the monotonic clock stays");
	close(ends[0]);
	close(ends[1]);
}

static void interrupted_calls(void)
{
	struct sockaddr_un name = {.sun_family = AF_UNIX, .sun_path = "/tmp/interrupted"};
	struct sockaddr_in inet = {.sin_family = AF_INET, .sin_addr = {htonl(INADDR_LOOPBACK)}};
	struct flock whole = {.l_type = F_WRLCK, .l_whence = SEEK_SET};
	int ends[2], held[2], listener, file;
	static char block[4096];
	pthread_t reader;
	void *result;
	pid_t child;
	char byte;

	check(pipe(ends) == 0 && pipe(held) == 0, "pipes for interruptions");
	ring_after(SIGALRM, 0, 40);
	check(read(ends[0], &byte, 1) == -1 && errno == EINTR && rings == 1, "a signal interrupts read");
	child = fork();
	if (child == 0) {
		usleep(150000);
		_exit(write(ends[1], "z", 1) != 1);
	}
	ring_after(SIGALRM, SA_RESTART, 40);
	check(read(ends[0], &byte, 1) == 1 && byte == 'z' && rings == 1, "SA_RESTART resumes read");
	check(waited_status(child) == 0, "a late writer");
	ring_after(SIGALRM, 0, 60);
	while (write(ends[1], block, sizeof(block)) > 0)
		;
	check(errno == EINTR && rings == 1, "a signal interrupts write");
	close(ends[0]);
	close(ends[1]);

	unlink(name.sun_path);
	listener = socket(AF_UNIX, SOCK_STREAM, 0);
	check(bind(listener, (struct sockaddr *)&name, sizeof(name)) == 0 && listen(listener, 1) == 0, "a quiet listener");
	ring_after(SIGALRM, 0, 40);
	check(accept(listener, NULL, NULL) == -1 && errno == EINTR, "a signal interrupts accept");
	close(listener);
	unlink(name.sun_path);
	listener = socket(AF_INET, SOCK_STREAM, 0);
	check(bind(listener, (struct sockaddr *)&inet, sizeof(inet)) == 0 && listen(listener, 1) == 0, "a TCP listener");
	ring_after(SIGALRM, 0, 40);
	check(accept(listener, NULL, NULL) == -1 && errno == EINTR, "a signal interrupts a TCP accept");
	close(listener);

	file = open("/tmp/interrupted-lock", O_RDWR | O_CREAT, 0600);
	child = fork();
	if (child == 0) {
		if (fcntl(file, F_SETLK, &whole) != 0 || write(held[1], "l", 1) != 1)
			_exit(1);
		usleep(400000);
		_exit(0);
	}
	check(read(held[0], &byte, 1) == 1, "the lock is taken");
	ring_after(SIGALRM, 0, 40);
	check(fcntl(file, F_SETLKW, &whole) == -1 && errno == EINTR, "a signal interrupts F_SETLKW");
	check(waited_status(child) == 0 && fcntl(file, F_SETLKW, &whole) == 0, "the lock is free again");
	close(file);
	unlink("/tmp/interrupted-lock");

	signal(SIGUSR1, ring);
	siginterrupt(SIGUSR1, 1);
	rings = 0;
	pthread_create(&reader, NULL, read_until_interrupted, &held[0]);
	usleep(30000);
	check(pthread_kill(reader, SIGUSR1) == 0 && pthread_join(reader, &result) == 0 &&
	          (intptr_t)result == EINTR && rings == 1,
	      "pthread_kill interrupts another thread");
	pthread_create(&reader, NULL, read_until_interrupted, &held[0]);
	usleep(30000);
	check(pthread_cancel(reader) == 0 && pthread_join(reader, &result) == 0 && result == PTHREAD_CANCELED,
	      "pthread_cancel ends a blocked read");
#ifdef __x86_64__
	unsigned int a, b, c = 0, d;

	if (__get_cpuid(1, &a, &b, &c, &d) && (c & (bit_AVX | bit_OSXSAVE)) == (bit_AVX | bit_OSXSAVE))
		check(vectors_survive(), "a handler keeps the vectors of the interrupted code");
#endif
	signal(SIGUSR1, SIG_DFL);
	signal(SIGALRM, SIG_DFL);
	close(held[0]);
	close(held[1]);
}

struct leaf {
	int key;
	RB_ENTRY(leaf) links;
};

RB_HEAD(grove, leaf);

static int compare_leaves(const struct leaf *a, const struct leaf *b)
{
	return (a->key > b->key) - (a->key < b->key);
}

RB_GENERATE_STATIC(grove, leaf, links, compare_leaves)

static void ordered_trees(void)
{
	struct grove trees = RB_INITIALIZER(&trees);
	struct leaf leaves[64], *at, wanted = {.key = 40};
	int last = -1, seen = 0;

	for (int i = 0; i < 64; i++) {
		leaves[i].key = i * 37 % 64;
		RB_INSERT(grove, &trees, &leaves[i]);
	}
	check(RB_FIND(grove, &trees, &wanted)->key == 40 && RB_MIN(grove, &trees)->key == 0, "RB_FIND");
	for (int i = 0; i < 64; i += 2)
		RB_REMOVE(grove, &trees, &leaves[i]);
	RB_FOREACH(at, grove, &trees) {
		seen += at->key > last;
		last = at->key;
	}
	check(seen == 32 && last == 63, "sys/tree.h keeps order");
}

__attribute__((noinline)) static int called_from(void **addresses, int room)
{
	int depth = backtrace(addresses, room);

	return depth;
}

static void system_details(void)
{
	struct statfs about, *mounts;
	struct utmpx record = {.ut_type = USER_PROCESS, .ut_id = "hx1", .ut_user = "tester", .ut_line = "pts/9"}, *found;
	char name[64], before[64], secret[8] = "secret";
	void *addresses[16];
	char **names;
	size_t length = sizeof(name);
	int count = getmntinfo(&mounts, MNT_NOWAIT), temporary = 0, depth;
	pid_t child;

	for (int i = 0; i < count; i++)
		temporary += strcmp(mounts[i].f_mntonname, "/tmp") == 0 && strcmp(mounts[i].f_fstypename, "tmpfs") == 0;
	check(count >= 4 && temporary == 1 && strcmp(mounts[0].f_mntonname, "/") == 0, "getmntinfo");
	check(getfsstat(NULL, 0, MNT_NOWAIT) == count, "getfsstat");
	check(statfs("/tmp/.", &about) == 0 && strcmp(about.f_mntonname, "/tmp") == 0 && about.f_blocks > 0 &&
	          (about.f_flags & MNT_NOSUID) != 0,
	      "statfs");
	check(gethostname(before, sizeof(before)) == 0 && sethostname("night", 5) == 0 &&
	          sysctlbyname("kern.hostname", name, &length, NULL, 0) == 0 && strcmp(name, "night") == 0,
	      "sethostname");
	check(sysctlbyname("kern.hostname", NULL, NULL, before, strlen(before)) == 0 &&
	          gethostname(name, sizeof(name)) == 0 && strcmp(name, before) == 0,
	      "sysctl changes the host name");
	child = fork();
	if (child == 0)
		_exit(!(setuid(1000) == 0 && sethostname("thief", 5) == -1 && errno == EPERM));
	check(waited_status(child) == 0, "only the superuser names the host");
	depth = called_from(addresses, 16);
	names = backtrace_symbols(addresses, (size_t)depth);
	check(depth >= 2 && names != NULL && strncmp(names[0], "0x", 2) == 0, "backtrace");
	free(names);
	check(memset_s(secret, sizeof(secret), 0, 4) == 0 && secret[0] == 0 && secret[4] == 'e' &&
	          memset_s(secret, 4, 0, 8) == ERANGE,
	      "memset_s");
	check(strcmp(strerrorname_np(ENOENT), "ENOENT") == 0 && strerrorname_np(9999) == NULL &&
	          strcmp(sigabbrev_np(SIGTERM), "TERM") == 0,
	      "names of errors and signals");
	check(strcmp(fmtcheck("%d of %s", "%d %s"), "%d of %s") == 0 && strcmp(fmtcheck("%s", "%d"), "%d") == 0, "fmtcheck");
	mkdir("/var/run", 0755);
	setutxent();
	found = pututxline(&record);
	check(found != NULL && strcmp(found->ut_user, "tester") == 0, "pututxline");
	setutxent();
	found = getutxline(&record);
	check(found != NULL && strcmp(found->ut_id, "hx1") == 0, "getutxline");
	record.ut_type = DEAD_PROCESS;
	check(pututxline(&record) != NULL, "a login that ended");
	check(setutxdb(UTXDB_LASTLOGIN, NULL) == 0, "the last logins");
	for (found = getutxent(); found != NULL && strcmp(found->ut_user, "tester") != 0;)
		found = getutxent();
	check(found != NULL && found->ut_type == USER_PROCESS, "the last login of a user");
	check(setutxdb(UTXDB_LOG, NULL) == 0, "the login history");
	for (found = getutxent(); found != NULL && found->ut_type != DEAD_PROCESS;)
		found = getutxent();
	check(found != NULL, "a logout in the history");
	check(setutxdb(9, NULL) == -1 && errno == EINVAL, "an unknown login database");
	endutxent();
}

static int readable_within(int fd, int patience)
{
	struct pollfd one = {.fd = fd, .events = POLLIN};

	return poll(&one, 1, patience) == 1 && (one.revents & POLLIN) != 0;
}

static void event_counters(void)
{
	int fd = eventfd(3, EFD_CLOEXEC | EFD_NONBLOCK), turns = eventfd(2, EFD_SEMAPHORE);
	eventfd_t value = 0;
	pid_t child;

	check(fd >= 0 && turns >= 0 && (fcntl(fd, F_GETFD) & FD_CLOEXEC) != 0, "eventfd");
	check(eventfd_write(fd, 4) == 0 && eventfd_read(fd, &value) == 0 && value == 7, "an event counter adds up");
	check(eventfd_read(fd, &value) == -1 && errno == EAGAIN && !readable_within(fd, 0), "an empty counter");
	check(read(fd, &value, 4) == -1 && errno == EINVAL, "a short read of a counter");
	check(eventfd_write(fd, UINT64_MAX) == -1 && errno == EINVAL, "a count out of range");
	check(eventfd_write(fd, UINT64_MAX - 1) == 0 && eventfd_write(fd, 1) == -1 && errno == EAGAIN, "a full counter");
	check(eventfd_read(turns, &value) == 0 && value == 1 && eventfd_read(turns, &value) == 0 && value == 1,
	      "a counter that works as a semaphore");
	child = fork();
	if (child == 0) {
		usleep(30000);
		_exit(eventfd_write(turns, 1) != 0);
	}
	check(readable_within(turns, 5000) && eventfd_read(turns, &value) == 0 && value == 1, "poll waits for a counter");
	check(waited_status(child) == 0, "a count from another process");
	child = fork();
	if (child == 0) {
		usleep(30000);
		_exit(eventfd_write(turns, 1) != 0);
	}
	check(eventfd_read(turns, &value) == 0 && value == 1 && waited_status(child) == 0, "a read waits for a counter");
	close(fd);
	close(turns);
}

static void timer_descriptors(void)
{
	struct itimerspec set = {.it_value.tv_nsec = 20000000, .it_interval.tv_nsec = 10000000}, seen;
	int fd = timerfd_create(CLOCK_MONOTONIC, TFD_CLOEXEC), wall = timerfd_create(CLOCK_REALTIME, TFD_NONBLOCK);
	uint64_t rounds = 0;

	check(fd >= 0 && wall >= 0, "timerfd_create");
	check(timerfd_create(9999, 0) == -1 && errno == EINVAL, "an unknown clock");
	check(!readable_within(fd, 0) && timerfd_gettime(fd, &seen) == 0 && seen.it_value.tv_nsec == 0, "a timer at rest");
	check(timerfd_settime(fd, 0, &set, NULL) == 0 && readable_within(fd, 5000), "poll waits for a timer");
	check(read(fd, &rounds, sizeof(rounds)) == sizeof(rounds) && rounds >= 1, "read its expirations");
	usleep(60000);
	check(read(fd, &rounds, sizeof(rounds)) == sizeof(rounds) && rounds >= 4, "missed periods add up");
	check(read(fd, &rounds, sizeof(rounds)) == sizeof(rounds) && rounds >= 1, "a read waits for a timer");
	check(timerfd_gettime(fd, &seen) == 0 && seen.it_interval.tv_nsec > 9000000 && seen.it_value.tv_nsec > 0,
	      "timerfd_gettime");
	set = (struct itimerspec){0};
	check(timerfd_settime(fd, 0, &set, &seen) == 0 && seen.it_interval.tv_nsec > 9000000 && !readable_within(fd, 30),
	      "stop a timer");
	check(write(fd, &rounds, sizeof(rounds)) == -1, "a timer cannot be written");
	clock_gettime(CLOCK_REALTIME, &set.it_value);
	set.it_value.tv_sec -= 5;
	check(read(wall, &rounds, sizeof(rounds)) == -1 && errno == EAGAIN, "a timer that does not wait");
	check(timerfd_settime(wall, TFD_TIMER_ABSTIME, &set, NULL) == 0 && readable_within(wall, 1000), "a time in the past");
	check(timerfd_settime(0, 0, &set, NULL) == -1 && errno == EINVAL, "not a timer");
	set = (struct itimerspec){.it_value.tv_nsec = 1, .it_interval.tv_nsec = 1};
	check(timerfd_settime(fd, 0, &set, NULL) == 0 && readable_within(fd, 1000) && access("/bin/sh", X_OK) == 0,
	      "the shortest period leaves the system alive");
	check(read(fd, &rounds, sizeof(rounds)) == sizeof(rounds) && rounds > 1 && readable_within(fd, 1000),
	      "the shortest period goes on after a read");
	close(fd);
	close(wall);
}

static void shared_segments(void)
{
	key_t key = ftok("/bin", 'h');
	struct shmid_ds about;
	int id, *numbers, *again;
	pid_t child;

	id = shmget(key, 0, 0);
	if (id != -1)
		shmctl(id, IPC_RMID, NULL);
	check(shmget(key, 8192, 0600) == -1 && errno == ENOENT, "a missing segment");
	id = shmget(key, 8192, IPC_CREAT | IPC_EXCL | 0600);
	check(id != -1 && shmget(key, 100, 0) == id, "shmget");
	check(shmget(key, 8192, IPC_CREAT | IPC_EXCL | 0600) == -1 && errno == EEXIST, "an exclusive segment");
	check(shmget(key, 100000, 0) == -1 && errno == EINVAL, "a segment that is too small");
	numbers = shmat(id, NULL, 0);
	again = shmat(id, NULL, SHM_RDONLY);
	check(numbers != (void *)-1 && again != (void *)-1 && numbers != again, "shmat");
	numbers[2000] = 77;
	check(again[2000] == 77 && again[0] == 0, "two views of a segment");
	child = fork();
	if (child == 0) {
		int alone = shmctl(id, IPC_STAT, &about) == 0 && about.shm_nattch == 4;
		numbers[1]++;
		_exit(!(alone && numbers[2000] == 77 && shmdt(numbers) == 0 && shmdt(numbers) == -1));
	}
	check(waited_status(child) == 0 && again[1] == 1, "a child inherits segments");
	check(shmctl(id, IPC_STAT, &about) == 0 && about.shm_nattch == 2 && about.shm_segsz == 8192 &&
	          about.shm_cpid == getpid() && about.shm_perm.mode == 0600 && about.shm_perm.key == key,
	      "IPC_STAT of a segment");
	about.shm_perm.mode = 0640;
	check(shmctl(id, IPC_SET, &about) == 0 && shmctl(id, IPC_STAT, &about) == 0 && about.shm_perm.mode == 0640,
	      "IPC_SET of a segment");
	check(shmctl(id, IPC_RMID, NULL) == 0 && shmget(key, 0, 0) == -1 && errno == ENOENT, "IPC_RMID of a segment");
	check(numbers[2000] == 77 && shmdt(numbers) == 0 && shmdt(again) == 0, "a removed segment lives while attached");
	check(shmat(id, NULL, 0) == (void *)-1 && errno == EINVAL, "attach a removed segment");
}

static void semaphore_sets(void)
{
	struct sembuf take = {.sem_num = 0, .sem_op = -1}, give = {.sem_num = 0, .sem_op = 1};
	struct sembuf both[2] = {{.sem_num = 0, .sem_op = -1}, {.sem_num = 1, .sem_op = -1, .sem_flg = IPC_NOWAIT}};
	struct sembuf zero = {.sem_num = 1, .sem_op = 0}, borrow = {.sem_num = 0, .sem_op = -2, .sem_flg = SEM_UNDO};
	struct timespec soon = {.tv_nsec = 30000000};
	unsigned short values[2] = {2, 0};
	struct semid_ds about;
	int id = semget(IPC_PRIVATE, 2, 0600);
	pid_t child;

	check(id != -1 && semctl(id, 0, SETALL, values) == 0 && semctl(id, 0, GETVAL) == 2, "semget");
	check(semop(id, both, 2) == -1 && errno == EAGAIN && semctl(id, 0, GETVAL) == 2, "operations apply together");
	check(semop(id, &zero, 1) == 0 && semop(id, &take, 1) == 0 && semop(id, &take, 1) == 0, "semop");
	check(semtimedop(id, &take, 1, &soon) == -1 && errno == EAGAIN, "semtimedop");
	child = fork();
	if (child == 0) {
		usleep(30000);
		_exit(semop(id, &give, 1) != 0);
	}
	check(semop(id, &take, 1) == 0 && waited_status(child) == 0 && semctl(id, 0, GETPID) == getpid(),
	      "wait for a semaphore");
	check(semctl(id, 0, SETVAL, 2) == 0 && semctl(id, 0, SETVAL, 40000) == -1 && errno == ERANGE, "SETVAL");
	child = fork();
	if (child == 0)
		_exit(semop(id, &borrow, 1) != 0 || semctl(id, 0, GETVAL) != 0);
	check(waited_status(child) == 0 && semctl(id, 0, GETVAL) == 2, "SEM_UNDO at exit");
	child = fork();
	if (child == 0) {
		semop(id, &borrow, 1);
		raise(SIGKILL);
	}
	waitpid(child, NULL, 0);
	check(semop(id, &take, 1) == 0 && semctl(id, 0, GETVAL) == 1, "SEM_UNDO of a killed process");
	check(semctl(id, 0, IPC_STAT, &about) == 0 && about.sem_nsems == 2 && about.sem_otime > 0, "IPC_STAT of a set");
	child = fork();
	if (child == 0) {
		take.sem_num = 1;
		_exit(!(semop(id, &take, 1) == -1 && errno == EIDRM));
	}
	for (int i = 0; i < 200 && semctl(id, 1, GETNCNT) == 0; i++)
		usleep(5000);
	check(semctl(id, 0, IPC_RMID) == 0 && waited_status(child) == 0, "remove a set while a process waits");
	check(semop(id, &give, 1) == -1 && errno == EINVAL, "a removed set");
}

static void typed_messages(void)
{
	struct {
		long type;
		char text[16];
	} message = {.type = 3, .text = "three"};
	struct msqid_ds about;
	int id = msgget(IPC_PRIVATE, 0600);
	pid_t child;

	check(id != -1 && msgsnd(id, &message, 6, 0) == 0, "msgsnd");
	message.type = 1;
	strcpy(message.text, "one");
	msgsnd(id, &message, 4, 0);
	message.type = 2;
	strcpy(message.text, "two");
	msgsnd(id, &message, 4, 0);
	check(msgctl(id, IPC_STAT, &about) == 0 && about.msg_qnum == 3 && about.msg_lspid == getpid(), "IPC_STAT of a queue");
	check(msgrcv(id, &message, 16, 2, 0) == 4 && message.type == 2 && strcmp(message.text, "two") == 0, "by type");
	check(msgrcv(id, &message, 16, -3, 0) == 4 && message.type == 1, "the lowest type");
	check(msgrcv(id, &message, 2, 0, 0) == -1 && errno == E2BIG, "a long message");
	check(msgrcv(id, &message, 2, 0, MSG_NOERROR) == 2 && message.type == 3, "MSG_NOERROR");
	check(msgrcv(id, &message, 16, 0, IPC_NOWAIT) == -1 && errno == ENOMSG, "an empty queue");
	message.type = 0;
	check(msgsnd(id, &message, 1, 0) == -1 && errno == EINVAL, "a type of zero");
	child = fork();
	if (child == 0) {
		usleep(30000);
		message.type = 9;
		_exit(msgsnd(id, &message, 0, 0) != 0);
	}
	check(msgrcv(id, &message, 16, 0, 0) == 0 && message.type == 9 && waited_status(child) == 0, "wait for a message");
	check(msgctl(id, IPC_RMID, NULL) == 0 && msgsnd(id, &message, 1, 0) == -1 && errno == EINVAL, "remove a queue");
}

static void known_services(void)
{
	struct servent *service;
	struct protoent *protocol;
	int services = 0, protocols = 0;

	setservent(0);
	while ((service = getservent()) != NULL)
		services += service->s_name[0] != 0 && service->s_port != 0;
	endservent();
	setprotoent(0);
	while ((protocol = getprotoent()) != NULL)
		protocols += strcmp(protocol->p_name, "tcp") == 0 && protocol->p_proto == IPPROTO_TCP;
	endprotoent();
	check(services > 1 && protocols == 1, "walk through services and protocols");
}

static void wide_memory(void)
{
	wchar_t *text = NULL, *line;
	char *joined;
	size_t length = 0, lines = 0;
	char *locale = strdup(setlocale(LC_CTYPE, NULL));
	FILE *stream = open_wmemstream(&text, &length);

	setlocale(LC_CTYPE, "C.UTF-8");
	check(stream != NULL && fputws(L"wide \x456\n", stream) >= 0 && fwprintf(stream, L"%d", 42) > 0 &&
	          fclose(stream) == 0,
	      "open_wmemstream");
	check(length == 9 && text != NULL && wcscmp(text, L"wide \x456\n42") == 0, "its text");
	free(text);
	setlocale(LC_CTYPE, locale);
	free(locale);
	stream = fmemopen((void *)"first \\\nhalf # comment\nsecond\n", 30, "r");
	joined = fparseln(stream, &length, &lines, NULL, 0);
	check(joined != NULL && strcmp(joined, "first half ") == 0 && length == 11 && lines == 2, "fparseln");
	free(joined);
	line = fgetwln(stream, &length);
	check(line != NULL && length == 7 && wmemcmp(line, L"second\n", 7) == 0, "fgetwln");
	fclose(stream);
}

static void appending(void)
{
	char text[8] = {0};
	int fd = open("/tmp/append", O_CREAT | O_TRUNC | O_RDWR, 0600);

	check(write(fd, "abc", 3) == 3 && lseek(fd, 0, SEEK_SET) == 0 && fcntl(fd, F_SETFL, O_APPEND) == 0 &&
	          (fcntl(fd, F_GETFL) & O_APPEND) != 0 && write(fd, "d", 1) == 1,
	      "turn O_APPEND on");
	check(lseek(fd, 0, SEEK_SET) == 0 && fcntl(fd, F_SETFL, 0) == 0 && write(fd, "x", 1) == 1 &&
	          pread(fd, text, 7, 0) == 4 && strcmp(text, "xbcd") == 0,
	      "turn O_APPEND off");
	close(fd);
	unlink("/tmp/append");
}

static void regular_expressions(void)
{
	regex_t re;
	regmatch_t m[3];

	check(regcomp(&re, "([a-z]+)@([a-z]+)\\.org", REG_EXTENDED) == 0, "regcomp extended");
	check(re.re_nsub == 2, "regcomp counts groups");
	check(regexec(&re, "mail: ann@hamix.org!", 3, m, 0) == 0, "regexec matches");
	check(m[0].rm_so == 6 && m[0].rm_eo == 19, "regexec whole match");
	check(m[1].rm_so == 6 && m[1].rm_eo == 9 && m[2].rm_so == 10 && m[2].rm_eo == 15, "regexec groups");
	check(regexec(&re, "nobody", 0, NULL, 0) == REG_NOMATCH, "regexec no match");
	regfree(&re);
	check(regcomp(&re, "\\(ab*\\)\\1$", 0) == 0, "regcomp basic with backreference");
	check(regexec(&re, "xabbabb", 0, NULL, 0) == 0 && regexec(&re, "xababab", 1, m, 0) == 0 && m[0].rm_so == 3,
	      "backreference leftmost match");
	regfree(&re);
	check(regcomp(&re, "^HELLO", REG_ICASE | REG_NEWLINE | REG_NOSUB) == 0, "regcomp icase newline");
	check(regexec(&re, "first\nhello", 0, NULL, 0) == 0, "newline anchors and case folding");
	check(regexec(&re, "hello", 0, NULL, REG_NOTBOL) == REG_NOMATCH, "REG_NOTBOL");
	regfree(&re);
	check(regcomp(&re, "a(b", REG_EXTENDED) == REG_EPAREN, "unbalanced parenthesis is an error");
	check(regcomp(&re, "[[:alpha:]]+", REG_EXTENDED) == 0, "character class");
	m[0].rm_so = 2;
	m[0].rm_eo = 7;
	check(regexec(&re, "12abc34", 1, m, REG_STARTEND) == 0 && m[0].rm_so == 2 && m[0].rm_eo == 5, "REG_STARTEND");
	char text[64];
	check(regerror(REG_EPAREN, &re, text, sizeof(text)) > 1 && text[0] != 0, "regerror");
	regfree(&re);
}

static void long_options(void)
{
	int verbose = 0;
	const struct option table[] = {
		{"verbose", no_argument, &verbose, 7},
		{"name", required_argument, NULL, 'n'},
		{"level", optional_argument, NULL, 'l'},
		{NULL, 0, NULL, 0},
	};
	char *argv[] = {"prog", "file1", "--verbose", "-n", "joe", "--level=3", "--nam", "ann", "file2", "--", "-x", NULL};
	int argc = 11, index = -1, c, seen = 0;
	const char *name = NULL, *level = NULL;

	optind = 0;
	opterr = 0;
	while ((c = getopt_long(argc, argv, "n:l::", table, &index)) != -1) {
		seen++;
		if (c == 'n')
			name = optarg;
		if (c == 'l')
			level = optarg;
	}
	check(seen == 4 && verbose == 7, "getopt_long flag options");
	check(name && strcmp(name, "ann") == 0 && level && strcmp(level, "3") == 0, "getopt_long arguments and prefixes");
	check(optind == 8 && strcmp(argv[8], "file1") == 0 && strcmp(argv[9], "file2") == 0 && strcmp(argv[10], "-x") == 0,
	      "getopt_long permutes operands");
	char *bad[] = {"prog", "--nope", NULL};
	optind = 0;
	check(getopt_long(2, bad, "", table, NULL) == '?', "getopt_long unknown option");
	char *only[] = {"prog", "-name", "x", NULL};
	optind = 0;
	check(getopt_long_only(3, only, "", table, NULL) == 'n' && strcmp(optarg, "x") == 0, "getopt_long_only");
	optind = 1;
	opterr = 1;
}

static void many_stars(void)
{
	const char *pattern = "*a*a*a*a*a*a*a*a*a*a*a*a*b";
	char name[201];

	memset(name, 'a', sizeof(name) - 1);
	name[sizeof(name) - 1] = '\0';
	check(fnmatch(pattern, name, 0) == FNM_NOMATCH, "many stars give up in time");
	name[sizeof(name) - 2] = 'b';
	check(fnmatch(pattern, name, 0) == 0, "many stars still match");
	check(fnmatch("a*/*b", "ax/yb", FNM_PATHNAME) == 0 && fnmatch("a*b", "a/b", FNM_PATHNAME) == FNM_NOMATCH &&
		      fnmatch("*ab", "aab", 0) == 0 && fnmatch("a*b*c", "abbbcbc", 0) == 0 &&
		      fnmatch("*/*", "a/.b", FNM_PATHNAME | FNM_PERIOD) == FNM_NOMATCH &&
		      fnmatch("*b", "abc/d", FNM_LEADING_DIR) == FNM_NOMATCH &&
		      fnmatch("*c", "abc/d", FNM_LEADING_DIR) == 0,
	      "stars going back");
}

static void globbing(void)
{
	glob_t g;

	check(glob("/etc/pass*", 0, NULL, &g) == 0 && g.gl_pathc == 1 && strcmp(g.gl_pathv[0], "/etc/passwd") == 0,
	      "glob single match");
	globfree(&g);
	check(glob("/etc/{group,hosts}", GLOB_BRACE, NULL, &g) == 0 && g.gl_pathc == 2 &&
		      strcmp(g.gl_pathv[0], "/etc/group") == 0 && strcmp(g.gl_pathv[1], "/etc/hosts") == 0,
	      "glob braces");
	check(glob("/e?c", GLOB_APPEND | GLOB_MARK, NULL, &g) == 0 && g.gl_pathc == 3 && strcmp(g.gl_pathv[2], "/etc/") == 0,
	      "glob append and mark");
	globfree(&g);
	check(glob("/nowhere/*", 0, NULL, &g) == GLOB_NOMATCH, "glob no match");
	check(glob("/nowhere/*", GLOB_NOCHECK, NULL, &g) == 0 && g.gl_pathc == 1 && strcmp(g.gl_pathv[0], "/nowhere/*") == 0,
	      "glob nocheck");
	globfree(&g);
}

static void hexadecimal_floats(void)
{
	char buf[64];

	snprintf(buf, sizeof(buf), "%a", 1.0);
	check(strcmp(buf, "0x1p+0") == 0, "%a of one");
	snprintf(buf, sizeof(buf), "%.2A", -3.0);
	check(strcmp(buf, "-0X1.80P+1") == 0, "%A with precision");
	snprintf(buf, sizeof(buf), "%a", 0.0);
	check(strcmp(buf, "0x0p+0") == 0, "%a of zero");
	snprintf(buf, sizeof(buf), "%.1a", 1.96875);
	check(strcmp(buf, "0x2.0p+0") == 0 || strcmp(buf, "0x1.0p+1") == 0, "%a rounding");
	check(strtod("0x1.8p+1", NULL) == 3.0, "hexadecimal float round trip");
}

static void waiting_for_signals(void)
{
	sigset_t set, old;
	siginfo_t info;
	struct timespec quick = {0, 20000000};
	int sig = 0;

	sigemptyset(&set);
	sigaddset(&set, SIGUSR2);
	pthread_sigmask(SIG_BLOCK, &set, &old);
	raise(SIGUSR2);
	check(sigwait(&set, &sig) == 0 && sig == SIGUSR2, "sigwait takes a pending signal");
	check(fails_with(sigtimedwait(&set, &info, &quick), EAGAIN), "sigtimedwait times out");
	raise(SIGUSR2);
	check(sigtimedwait(&set, &info, &quick) == SIGUSR2 && info.si_signo == SIGUSR2, "sigtimedwait returns a signal");
	sigset_t none;
	sigpending(&none);
	check(!sigismember(&none, SIGUSR2), "waited signal is no longer pending");
	pthread_sigmask(SIG_SETMASK, &old, NULL);
}

static void sound(void)
{
	int dsp = open("/dev/dsp", O_WRONLY);
	if (dsp < 0) {
		check(errno == ENODEV, "open /dev/dsp without a sound server");
		return;
	}
	check(fails_with(open("/dev/dsp", O_RDONLY), ENODEV), "no capture on /dev/dsp");
	int value = AFMT_S16_LE;
	check(ioctl(dsp, SNDCTL_DSP_SETFMT, &value) == 0 && value == AFMT_S16_LE, "SNDCTL_DSP_SETFMT");
	value = 2;
	check(ioctl(dsp, SNDCTL_DSP_CHANNELS, &value) == 0 && value == 2, "SNDCTL_DSP_CHANNELS");
	value = 22050;
	check(ioctl(dsp, SNDCTL_DSP_SPEED, &value) == 0 && value == 22050, "SNDCTL_DSP_SPEED");
	value = 1000000;
	check(ioctl(dsp, SNDCTL_DSP_SPEED, &value) == 0 && value == 192000, "the rate is clamped");
	value = 22050;
	check(ioctl(dsp, SNDCTL_DSP_SPEED, &value) == 0, "restore the rate");
	check(ioctl(dsp, SNDCTL_DSP_GETBLKSIZE, &value) == 0 && value == 882, "SNDCTL_DSP_GETBLKSIZE");
	value = 0x0002000b;
	check(ioctl(dsp, SNDCTL_DSP_SETFRAGMENT, &value) == 0 && value == 0x0002000b, "SNDCTL_DSP_SETFRAGMENT");
	audio_buf_info space;
	check(ioctl(dsp, SNDCTL_DSP_GETOSPACE, &space) == 0 && space.bytes > 0 && space.fragsize == 882,
	      "SNDCTL_DSP_GETOSPACE");
	int total = space.bytes;
	short quiet[256] = {0};
	check(write(dsp, quiet, sizeof(quiet)) == sizeof(quiet), "write silence");
	check(fcntl(dsp, F_SETFL, O_NONBLOCK) == 0, "non-blocking /dev/dsp");
	int written = 0;
	ssize_t n;
	while ((n = write(dsp, quiet, sizeof(quiet))) > 0)
		written += (int)n;
	check(n == -1 && errno == EAGAIN && written > 0, "a full stream would block");
	check(ioctl(dsp, SNDCTL_DSP_GETODELAY, &value) == 0 && value > total / 2, "SNDCTL_DSP_GETODELAY");
	struct pollfd watch = {.fd = dsp, .events = POLLOUT};
	check(poll(&watch, 1, 2000) == 1 && (watch.revents & POLLOUT), "poll waits for room");
	check(ioctl(dsp, SNDCTL_DSP_RESET) == 0, "SNDCTL_DSP_RESET");
	check(fcntl(dsp, F_SETFL, 0) == 0 && write(dsp, quiet, sizeof(quiet)) == sizeof(quiet), "write after reset");
	check(ioctl(dsp, SNDCTL_DSP_SYNC) == 0, "SNDCTL_DSP_SYNC");
	check(ioctl(dsp, SNDCTL_DSP_GETODELAY, &value) == 0 && value == 0, "nothing left after a sync");
	struct stat about;
	check(fstat(dsp, &about) == 0 && S_ISCHR(about.st_mode), "/dev/dsp is a character device");
	struct stat named;
	check(stat("/dev/dsp", &named) == 0 && S_ISCHR(named.st_mode) && named.st_rdev == about.st_rdev,
	      "stat names /dev/dsp as the same character device");
	check(fails_with(ioctl(0, SNDCTL_DSP_SYNC), ENOTTY) || !isatty(0), "audio ioctls need an audio fd");
	close(dsp);
	int mixer = open("/dev/mixer", O_RDWR);
	check(mixer >= 0, "open /dev/mixer");
	int saved = 0;
	check(ioctl(mixer, SOUND_MIXER_READ_VOLUME, &saved) == 0, "SOUND_MIXER_READ_VOLUME");
	value = 40 | 40 << 8;
	check(ioctl(mixer, SOUND_MIXER_WRITE_VOLUME, &value) == 0 && value == (40 | 40 << 8), "SOUND_MIXER_WRITE_VOLUME");
	check(ioctl(mixer, SOUND_MIXER_READ_VOLUME, &value) == 0 && value == (40 | 40 << 8), "the volume stuck");
	check(ioctl(mixer, SOUND_MIXER_WRITE_VOLUME, &saved) == 0, "restore the volume");
	check(fails_with(ioctl(mixer, SNDCTL_DSP_SYNC), EINVAL), "the mixer does not play");
	close(mixer);
}

static void stream_limit(void)
{
	int status, count = 0;
	pid_t child;

	int probe = open("/dev/dsp", O_WRONLY);

	if (probe < 0)
		return;
	close(probe);
	child = fork();
	if (child == 0) {
		while (count < 64 && open("/dev/dsp", O_WRONLY) >= 0)
			count++;
		_exit(count > 0 && errno == EBUSY ? count : 100);
	}
	check(child > 0 && waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 8,
	      "one process holds at most eight audio streams");
}

static int tone(int seconds)
{
	int dsp = open("/dev/dsp", O_WRONLY);
	if (dsp < 0) {
		printf("hxlibc-test: tone cannot open /dev/dsp: %s\n", strerror(errno));
		return 1;
	}
	int format = AFMT_S16_LE, channels = 1, rate = 44100;
	if (ioctl(dsp, SNDCTL_DSP_SETFMT, &format) || ioctl(dsp, SNDCTL_DSP_CHANNELS, &channels) ||
	    ioctl(dsp, SNDCTL_DSP_SPEED, &rate)) {
		printf("hxlibc-test: tone cannot configure: %s\n", strerror(errno));
		return 1;
	}
	int volume = 100 | 100 << 8;
	int mixer = open("/dev/mixer", O_RDWR);
	if (mixer >= 0) {
		ioctl(mixer, SOUND_MIXER_WRITE_VOLUME, &volume);
		close(mixer);
	}
	short block[441];
	long at = 0;
	for (int i = 0; i < seconds * 100; i++) {
		for (int j = 0; j < 441; j++, at++)
			block[j] = (short)(16000.0 * sin(2.0 * M_PI * 440.0 * (double)at / 44100.0));
		if (write(dsp, block, sizeof(block)) != sizeof(block)) {
			printf("hxlibc-test: tone write failed: %s\n", strerror(errno));
			return 1;
		}
	}
	ioctl(dsp, SNDCTL_DSP_SYNC);
	close(dsp);
	printf("hxlibc-test: tone played\n");
	return 0;
}

static void networking(void)
{
	unsigned char v6[16];
	struct in_addr v4;
	char text[INET6_ADDRSTRLEN];
	struct addrinfo hints, *list, *it;
	char host[NI_MAXHOST], service[NI_MAXSERV];

	check(inet_pton(AF_INET, "192.168.1.20", &v4) == 1 && ntohl(v4.s_addr) == 0xc0a80114, "inet_pton IPv4");
	check(inet_pton(AF_INET, "1.2.3", &v4) == 0, "inet_pton rejects short IPv4");
	check(inet_pton(AF_INET6, "fe80::1:2", v6) == 1 && v6[0] == 0xfe && v6[13] == 1 && v6[15] == 2, "inet_pton IPv6");
	check(inet_ntop(AF_INET6, v6, text, sizeof(text)) && strcmp(text, "fe80::1:2") == 0, "inet_ntop IPv6");
	check(inet_aton("10.1", &v4) == 1 && strcmp(inet_ntoa(v4), "10.0.0.1") == 0, "inet_aton legacy forms");
	check(htons(0x1234) == ntohs(0x1234) && ntohl(htonl(0xa1b2c3d4)) == 0xa1b2c3d4, "byte order");

	memset(&hints, 0, sizeof(hints));
	hints.ai_family = AF_INET;
	hints.ai_socktype = SOCK_STREAM;
	hints.ai_flags = AI_CANONNAME;
	check(getaddrinfo("localhost", "http", &hints, &list) == 0, "getaddrinfo localhost http");
	if (list) {
		struct sockaddr_in *sa = (struct sockaddr_in *)list->ai_addr;
		check(list->ai_family == AF_INET && ntohs(sa->sin_port) == 80 && ntohl(sa->sin_addr.s_addr) == INADDR_LOOPBACK,
		      "getaddrinfo fills the address");
		check(list->ai_canonname && strcmp(list->ai_canonname, "localhost") == 0, "getaddrinfo canonical name");
		check(getnameinfo(list->ai_addr, list->ai_addrlen, host, sizeof(host), service, sizeof(service), 0) == 0 &&
			      strcmp(host, "localhost") == 0 && strcmp(service, "http") == 0,
		      "getnameinfo names");
		freeaddrinfo(list);
	}
	memset(&hints, 0, sizeof(hints));
	check(getaddrinfo("::1", "8080", &hints, &list) == 0, "getaddrinfo numeric");
	int count = 0;
	for (it = list; it; it = it->ai_next)
		count++;
	check(count == 2 && list && list->ai_family == AF_INET6, "getaddrinfo both socket types");
	freeaddrinfo(list);
	hints.ai_flags = AI_NUMERICHOST;
	check(getaddrinfo("localhost", NULL, &hints, &list) == EAI_NONAME, "AI_NUMERICHOST refuses names");
	check(getaddrinfo("no.such.host.invalid", "80", NULL, &list) == EAI_NONAME, "unknown host");
	check(strlen(gai_strerror(EAI_NONAME)) > 0, "gai_strerror");
	struct servent *s = getservbyname("ssh", "tcp");
	check(s && ntohs(s->s_port) == 22, "getservbyname");
	struct protoent *p = getprotobyname("udp");
	check(p && p->p_proto == 17, "getprotobyname");
	struct hostent *h = gethostbyname("hamixos");
	check(h && h->h_length == 4 && (unsigned char)h->h_addr_list[0][2] == 1, "gethostbyname from hosts");
	struct ifaddrs *ifs = (struct ifaddrs *)1;
	check(getifaddrs(&ifs) == 0 && (ifs == NULL || strcmp(ifs->ifa_name, "net0") == 0), "getifaddrs");
	check(ifs == NULL || (ifs->ifa_data && ((struct if_data *)ifs->ifa_data)->ifi_ibytes > 0 &&
	                      ((struct if_data *)ifs->ifa_data)->ifi_obytes > 0),
	      "getifaddrs byte counters");
	check(ifs == NULL || if_nametoindex("net0") == 1, "if_nametoindex");
	freeifaddrs(ifs);
	int tcp = socket(AF_INET, SOCK_STREAM, 0);
	check(tcp >= 0 || errno == ENETDOWN, "socket AF_INET");
	if (tcp >= 0) {
		int kind = 0;
		socklen_t size = sizeof(kind);
		check(getsockopt(tcp, SOL_SOCKET, SO_TYPE, &kind, &size) == 0 && kind == SOCK_STREAM, "SO_TYPE");
		struct stat about;
		check(fstat(tcp, &about) == 0 && S_ISSOCK(about.st_mode), "fstat on an inet socket");
		int on = 1, idle = 45, got = 0;
		size = sizeof(got);
		check(setsockopt(tcp, IPPROTO_TCP, TCP_NODELAY, &on, sizeof(on)) == 0 &&
		          getsockopt(tcp, IPPROTO_TCP, TCP_NODELAY, &got, &size) == 0 && got == 1,
		      "TCP_NODELAY reads back");
		check(getsockopt(tcp, SOL_SOCKET, SO_KEEPALIVE, &got, &size) == 0 && got == 0, "keep-alive starts off");
		check(setsockopt(tcp, IPPROTO_TCP, TCP_KEEPIDLE, &idle, sizeof(idle)) == 0 &&
		          getsockopt(tcp, IPPROTO_TCP, TCP_KEEPIDLE, &got, &size) == 0 && got == 45 &&
		          getsockopt(tcp, SOL_SOCKET, SO_KEEPALIVE, &got, &size) == 0 && got == 1,
		      "TCP_KEEPIDLE reads back");
		close(tcp);
	}
	check(fails_with(socket(99, SOCK_STREAM, 0), EAFNOSUPPORT), "unknown family");
	check(fails_with(listen(0, 1), ENOTSOCK), "listen on a non-socket");
	check(fails_with(connect(99, NULL, 0), EBADF), "connect on a closed descriptor");
}

static void time_zones(void)
{
	struct tm tm;
	time_t summer = 1751371200;
	time_t winter = 1736942400;

	setenv("TZ", "EET-2EEST,M3.5.0/3,M10.5.0/4", 1);
	tzset();
	check(strcmp(tzname[0], "EET") == 0 && strcmp(tzname[1], "EEST") == 0 && timezone == -7200 && daylight == 1,
	      "tzset publishes the zone");
	check(localtime_r(&summer, &tm) && tm.tm_hour == 15 && tm.tm_isdst == 1 && tm.tm_gmtoff == 10800 &&
		      strcmp(tm.tm_zone, "EEST") == 0,
	      "localtime in summer");
	check(localtime_r(&winter, &tm) && tm.tm_hour == 14 && tm.tm_isdst == 0 && tm.tm_gmtoff == 7200, "localtime in winter");
	tm.tm_isdst = -1;
	check(mktime(&tm) == winter, "mktime inverts localtime");
	memset(&tm, 0, sizeof(tm));
	tm.tm_year = 125;
	tm.tm_mon = 6;
	tm.tm_mday = 1;
	tm.tm_hour = 15;
	tm.tm_isdst = -1;
	check(mktime(&tm) == summer && tm.tm_isdst == 1, "mktime in summer");
	char buf[32];
	strftime(buf, sizeof(buf), "%H:%M %Z %z", localtime(&summer));
	check(strcmp(buf, "15:00 EEST +0300") == 0, "strftime zone fields");
	setenv("TZ", "<+0530>-5:30", 1);
	check(localtime_r(&winter, &tm) && tm.tm_hour == 17 && tm.tm_min == 30, "quoted zone name and minutes");
	unsetenv("TZ");
	check(localtime_r(&winter, &tm) && tm.tm_hour == 12 && tm.tm_gmtoff == 0, "no TZ means UTC");
}

static void burn_cpu(void)
{
	struct timespec start;
	volatile unsigned long spin = 0;

	clock_gettime(CLOCK_MONOTONIC, &start);
	for (;;) {
		struct timespec now;

		for (int i = 0; i < 100000; i++)
			spin += (unsigned long)i;
		clock_gettime(CLOCK_MONOTONIC, &now);
		if ((now.tv_sec - start.tv_sec) * 1000000000L + now.tv_nsec - start.tv_nsec > 50000000L)
			break;
	}
}

static void processor_and_processes(int cpus)
{
	char model[64];
	size_t len = sizeof(model);
	long memory = 0;
	long times[64 * CPUSTATES];
	struct kinfo_proc *list;
	int found = 0;

	check(sysctlbyname("hw.model", model, &len, NULL, 0) == 0 && len > 1 && model[0] != 0, "sysctl hw.model");
	printf("hxlibc-test: processor %s\n", model);
	len = sizeof(memory);
	check(sysctlbyname("hw.physmem", &memory, &len, NULL, 0) == 0 && memory >= 16L << 20, "sysctl hw.physmem");
	len = sizeof(times);
	check(sysctlbyname("kern.cp_times", times, &len, NULL, 0) == 0 && len == (size_t)cpus * CPUSTATES * sizeof(long) &&
	              times[CP_USER] + times[CP_IDLE] > 0,
	      "sysctl kern.cp_times");
	burn_cpu();
	len = 0;
	check(sysctlbyname("kern.proc.all", NULL, &len, NULL, 0) == 0 && len >= 2 * sizeof(struct kinfo_proc),
	      "kern.proc.all size");
	len += 4 * sizeof(struct kinfo_proc);
	list = malloc(len);
	check(list && sysctlbyname("kern.proc.all", list, &len, NULL, 0) == 0, "kern.proc.all");
	for (size_t i = 0; list && i < len / sizeof(struct kinfo_proc); i++) {
		if (list[i].ki_pid == getpid())
			found = strcmp(list[i].ki_comm, "hxlibc-test") == 0 && list[i].ki_ppid == getppid() &&
			        list[i].ki_rssize > 0 && list[i].ki_runtime >= 10000 && list[i].ki_stat == SRUN;
	}
	check(found, "kern.proc.all lists this process with its memory and CPU time");
	free(list);
	{
		int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()};
		struct kinfo_proc self;
		size_t size = sizeof(self);

		check(sysctl(mib, 4, &self, &size, NULL, 0) == 0 && size == sizeof(self) && self.ki_pid == getpid() &&
		              self.ki_ppid == getppid(),
		      "KERN_PROC_PID");
		mib[3] = 999999;
		size = sizeof(self);
		check(fails_with(sysctl(mib, 4, &self, &size, NULL, 0), ESRCH), "KERN_PROC_PID of no process");
	}
}

static void system_queries(void)
{
	int mib[2] = {CTL_HW, HW_NCPU};
	int cpus = 0;
	size_t len = sizeof(cpus);
	char name[32];
	struct timeval boot;

	check(sysctl(mib, 2, &cpus, &len, NULL, 0) == 0 && cpus >= 1 && len == sizeof(int), "sysctl hw.ncpu");
	check(cpus == sysconf(_SC_NPROCESSORS_ONLN), "sysctl agrees with sysconf");
	len = sizeof(name);
	check(sysctlbyname("kern.ostype", name, &len, NULL, 0) == 0 && strcmp(name, "HamixOS") == 0, "sysctlbyname");
	len = 0;
	check(sysctlbyname("kern.ostype", NULL, &len, NULL, 0) == 0 && len == 8, "sysctl size query");
	len = sizeof(boot);
	check(sysctlbyname("kern.boottime", &boot, &len, NULL, 0) == 0 && boot.tv_sec > 0 && boot.tv_sec <= time(NULL),
	      "kern.boottime");
	check(fails_with(sysctlbyname("kern.nothing", name, &len, NULL, 0), ENOENT), "unknown sysctl");
	check(fails_with(sysctl(mib, 2, NULL, NULL, &cpus, sizeof(cpus)), EPERM), "sysctl is read-only");
	processor_and_processes(cpus);
}

static long microseconds_since(const struct timespec *start)
{
	struct timespec now;

	clock_gettime(CLOCK_MONOTONIC, &now);
	return (now.tv_sec - start->tv_sec) * 1000000L + (now.tv_nsec - start->tv_nsec) / 1000L;
}

static void report_cost(const char *what, long total, int rounds)
{
	say("hxlibc-test: cost of ");
	say(what);
	say(": ");
	say_number(total / rounds);
	say(" us\n");
}

static void spawn_cost(const char *what, const char *program, char *const argv[])
{
	enum { SPAWN_ROUNDS = 8 };
	struct timespec start;
	int status;
	pid_t pid;

	clock_gettime(CLOCK_MONOTONIC, &start);
	for (int i = 0; i < SPAWN_ROUNDS; i++) {
		if (posix_spawn(&pid, program, NULL, NULL, argv, environ) != 0 || waitpid(pid, &status, 0) != pid) {
			check(0, what);
			return;
		}
	}
	report_cost(what, microseconds_since(&start), SPAWN_ROUNDS);
}

static void fork_cost(void)
{
	enum { FORK_ROUNDS = 8 };
	struct timespec start;
	int status = -1;

	clock_gettime(CLOCK_MONOTONIC, &start);
	for (int i = 0; i < FORK_ROUNDS; i++) {
		pid_t child = fork();

		if (child == 0)
			_exit(0);
		if (child < 0 || waitpid(child, &status, 0) != child || status != 0) {
			check(0, "fork again and again");
			return;
		}
	}
	report_cost("fork", microseconds_since(&start), FORK_ROUNDS);
}

static void costs(void)
{
	fork_cost();
	enum { IO_ROUNDS = 256, IO_BLOCK = 4096 };
	static char block[IO_BLOCK];
	char *const small[] = { SELF, "exit", "0", NULL };
	char *const tool[] = { "true", NULL };
	struct timespec start;
	int p[2];
	int fd;
	int moved = 0;

	spawn_cost("spawning hxlibc-test", SELF, small);
	spawn_cost("spawning /bin/true", "/bin/true", tool);
	fd = open("/tmp/cost", O_RDWR | O_CREAT | O_TRUNC, 0600);
	check(fd >= 0, "cost file");
	if (fd < 0)
		return;
	clock_gettime(CLOCK_MONOTONIC, &start);
	for (int i = 0; i < IO_ROUNDS; i++)
		moved += write(fd, block, IO_BLOCK) == IO_BLOCK;
	report_cost("a 4 KiB write", microseconds_since(&start), IO_ROUNDS);
	check(moved == IO_ROUNDS, "cost write");
	moved = 0;
	clock_gettime(CLOCK_MONOTONIC, &start);
	for (int i = 0; i < IO_ROUNDS; i++)
		moved += pread(fd, block, IO_BLOCK, (off_t)i * IO_BLOCK) == IO_BLOCK;
	report_cost("a 4 KiB read", microseconds_since(&start), IO_ROUNDS);
	check(moved == IO_ROUNDS, "cost read");
	close(fd);
	unlink("/tmp/cost");
	check(pipe(p) == 0, "cost pipe");
	clock_gettime(CLOCK_MONOTONIC, &start);
	moved = 0;
	for (int i = 0; i < IO_ROUNDS; i++) {
		moved += write(p[1], block, 64) == 64;
		moved += read(p[0], block, 64) == 64;
	}
	report_cost("a 64-byte pipe round", microseconds_since(&start), IO_ROUNDS);
	check(moved == 2 * IO_ROUNDS, "cost pipe round");
	close(p[0]);
	close(p[1]);
	clock_gettime(CLOCK_MONOTONIC, &start);
	for (int i = 0; i < IO_ROUNDS; i++)
		getppid();
	report_cost("getppid", microseconds_since(&start), IO_ROUNDS);
}

static int network(const char *host, const char *port)
{
	struct addrinfo hints = {0}, *list = NULL;
	hints.ai_family = AF_INET;
	hints.ai_socktype = SOCK_STREAM;
	if (getaddrinfo(host, port, &hints, &list) != 0 || !list) {
		say("hxlibc-test: net cannot resolve\n");
		return 1;
	}
	int s = socket(AF_INET, SOCK_STREAM, 0);
	if (s < 0 || connect(s, list->ai_addr, list->ai_addrlen) != 0) {
		printf("hxlibc-test: net connect failed: %s\n", strerror(errno));
		return 1;
	}
	struct sockaddr_in local;
	socklen_t size = sizeof(local);
	char address[INET_ADDRSTRLEN];
	if (getsockname(s, (struct sockaddr *)&local, &size) == 0)
		printf("hxlibc-test: net local %s\n", inet_ntop(AF_INET, &local.sin_addr, address, sizeof(address)));
	const char *greeting = "ping from hamixos\n";
	if (write(s, greeting, strlen(greeting)) != (ssize_t)strlen(greeting)) {
		say("hxlibc-test: net write failed\n");
		return 1;
	}
	char reply[128] = {0};
	size_t got = 0;
	while (got < sizeof(reply) - 1) {
		ssize_t n = read(s, reply + got, sizeof(reply) - 1 - got);
		if (n <= 0)
			break;
		got += (size_t)n;
		if (memchr(reply, '\n', got))
			break;
	}
	printf("hxlibc-test: tcp got %s", reply);
	close(s);
	int u = socket(AF_INET, SOCK_DGRAM, 0);
	const char *datagram = "datagram from hamixos";
	if (u < 0 || sendto(u, datagram, strlen(datagram), 0, list->ai_addr, list->ai_addrlen) < 0) {
		printf("hxlibc-test: net sendto failed: %s\n", strerror(errno));
		return 1;
	}
	struct sockaddr_in from;
	size = sizeof(from);
	memset(reply, 0, sizeof(reply));
	ssize_t n = recvfrom(u, reply, sizeof(reply) - 1, 0, (struct sockaddr *)&from, &size);
	if (n < 0) {
		printf("hxlibc-test: net recvfrom failed: %s\n", strerror(errno));
		return 1;
	}
	printf("hxlibc-test: udp got %s from port %d\n", reply, ntohs(from.sin_port));
	static char sent[1472], echoed[1600];
	struct timeval patience = {.tv_sec = 5};
	for (size_t i = 0; i < sizeof(sent); i++)
		sent[i] = (char)(i * 11);
	setsockopt(u, SOL_SOCKET, SO_RCVTIMEO, &patience, sizeof(patience));
	if (connect(u, list->ai_addr, list->ai_addrlen) != 0 || write(u, sent, sizeof(sent)) != (ssize_t)sizeof(sent) ||
	    recv(u, echoed, sizeof(echoed), 0) != (ssize_t)sizeof(sent) || memcmp(sent, echoed, sizeof(sent)) != 0) {
		printf("hxlibc-test: net full datagram failed: %s\n", strerror(errno));
		return 1;
	}
	static char oversized[66000];
	if (send(u, oversized, sizeof(oversized), 0) != -1 || errno != EMSGSIZE) {
		printf("hxlibc-test: net oversized datagram was not refused\n");
		return 1;
	}
	close(u);
	freeaddrinfo(list);
	printf("hxlibc-test: net datagrams passed\n");
	return 0;
}

static int compare_numbers(const void *a, const void *b)
{
	return *(const int *)a - *(const int *)b;
}

static int walked_count, walked_last, walked_deepest;

static void walk_number(const void *node, VISIT order, int level)
{
	int value = **(int *const *)node;

	if (level > walked_deepest)
		walked_deepest = level;
	if (order != postorder && order != leaf)
		return;
	if (value > walked_last) {
		walked_last = value;
		walked_count++;
	}
}

static void ignore_key(void *key)
{
	walked_count -= key != NULL;
}

static void searching(void)
{
	static int numbers[1000];
	void *root = NULL;
	int i, found = 0, wanted = 500, table[8] = { 5, 3, 9 };
	size_t count = 3;
	ENTRY item = { "none", NULL };
	char names[200][8];

	for (i = 0; i < 1000; i++) {
		numbers[i] = i + 1;
		tsearch(&numbers[i], &root, compare_numbers);
	}
	walked_count = walked_last = walked_deepest = 0;
	twalk(root, walk_number);
	check(walked_count == 1000 && walked_deepest < 15, "tsearch keeps a sorted balanced tree");
	check(tfind(&wanted, &root, compare_numbers) != NULL, "tfind");
	for (i = 0; i < 1000; i += 2)
		found += tdelete(&numbers[i], &root, compare_numbers) != NULL;
	walked_count = walked_last = 0;
	twalk(root, walk_number);
	check(found == 500 && walked_count == 500, "tdelete keeps the order");
	tdestroy(root, ignore_key);
	check(walked_count == 0, "tdestroy visits every key");

	check(hcreate(10) == 1 && hsearch(item, FIND) == NULL && errno == ESRCH, "hsearch of a missing key");
	for (i = 0; i < 200; i++) {
		snprintf(names[i], sizeof names[i], "k%d", i);
		item.key = names[i];
		item.data = &numbers[i];
		found += hsearch(item, ENTER) != NULL;
	}
	item.key = "k199";
	check(found == 700 && hsearch(item, FIND) != NULL && hsearch(item, FIND)->data == &numbers[199],
	      "hsearch grows its table");
	hdestroy();

	wanted = 9;
	check(lfind(&wanted, table, &count, sizeof(int), compare_numbers) == &table[2], "lfind");
	wanted = 4;
	check(lsearch(&wanted, table, &count, sizeof(int), compare_numbers) == &table[3] && count == 4, "lsearch");
}

struct pair {
	int key;
	int order;
};

static void sorting_and_numbers(void)
{
	static struct pair pairs[500];
	const char *problem;
	char text[32], options[] = "ro,size=10,odd", *cursor = options, *value;
	char *const names[] = { "ro", "size", NULL };
	uint64_t expanded;
	int i, stable = 1, status;

	for (i = 0; i < 500; i++)
		pairs[i] = (struct pair){ (i * 7919) % 50, i };
	check(mergesort(pairs, 500, sizeof pairs[0], compare_numbers) == 0, "mergesort");
	for (i = 1; i < 500; i++)
		stable &= pairs[i - 1].key < pairs[i].key ||
			  (pairs[i - 1].key == pairs[i].key && pairs[i - 1].order < pairs[i].order);
	check(stable, "mergesort is stable");
	check(strtonum("42", 1, 100, &problem) == 42 && problem == NULL, "strtonum");
	check(strtonum("101", 1, 100, &problem) == 0 && strcmp(problem, "too large") == 0, "strtonum too large");
	check(strtonum("4x", 1, 100, &problem) == 0 && strcmp(problem, "invalid") == 0, "strtonum invalid");
	check(strtoi("300", NULL, 10, 0, 255, &status) == 255 && status == ERANGE, "strtoi clamps");
	check(expand_number("4k", &expanded) == 0 && expanded == 4096, "expand_number");
	humanize_number(text, 5, 1536 * 1024, "", HN_AUTOSCALE, HN_DECIMAL | HN_NOSPACE);
	check(strcmp(text, "1.5M") == 0, "humanize_number");
	check(a64l(l64a(123456789)) == 123456789, "a64l and l64a");
	check(getsubopt(&cursor, names, &value) == 0 && value == NULL, "getsubopt flag");
	check(getsubopt(&cursor, names, &value) == 1 && strcmp(value, "10") == 0, "getsubopt value");
	check(getsubopt(&cursor, names, &value) == -1 && strcmp(value, "odd") == 0, "getsubopt unknown");
	check(strverscmp("lib9", "lib10") < 0 && strverscmp("000", "00") < 0 && strverscmp("09", "0") < 0 &&
	      strverscmp("a", "a") == 0, "strverscmp");
	check(strnstr("abcdef", "de", 4) == NULL && strnstr("abcdef", "de", 5) != NULL, "strnstr");
	strmode(S_IFDIR | S_ISUID | 0755, text);
	check(strcmp(text, "drwsr-xr-x ") == 0, "strmode");
	check(timingsafe_memcmp("abd", "abc", 3) > 0 && timingsafe_memcmp("abc", "abd", 3) < 0 &&
	      timingsafe_bcmp("abc", "abc", 3) == 0, "timingsafe comparisons");
}

static ssize_t cookie_read(void *cookie, char *buf, size_t size)
{
	int *left = cookie;
	size_t n = size < (size_t)*left ? size : (size_t)*left;

	memset(buf, 'z', n);
	*left -= (int)n;
	return (ssize_t)n;
}

static int count_written(void *cookie, const char *buf, int size)
{
	(void)buf;
	*(int *)cookie += size;
	return size;
}

static void custom_streams(void)
{
	char area[32] = "first\nsecond\n", word[16], *line;
	wchar_t wide[16];
	size_t length;
	int left = 5, number = 0;
	cookie_io_functions_t functions = { .read = cookie_read };
	FILE *f = fmemopen(area, 13, "r");

	line = fgetln(f, &length);
	check(line != NULL && length == 6 && memcmp(line, "first\n", 6) == 0, "fgetln on fmemopen");
	check(fscanf(f, "%15s", word) == 1 && strcmp(word, "second") == 0, "fscanf on fmemopen");
	check(fseek(f, 0, SEEK_SET) == 0 && fgetc(f) == 'f' && ftell(f) == 1, "fseek on fmemopen");
	check(fileno(f) == -1 && errno == EBADF, "fmemopen has no descriptor");
	fclose(f);
	f = fmemopen(area, sizeof area, "w");
	fprintf(f, "%d", 77);
	fclose(f);
	check(strcmp(area, "77") == 0, "writing through fmemopen");
	f = fopencookie(&left, "r", functions);
	check(fread(word, 1, 9, f) == 5 && word[4] == 'z' && feof(f), "fopencookie");
	fclose(f);
	left = 0;
	f = funopen(&left, NULL, count_written, NULL, NULL);
	fputs("hello", f);
	check(__fpending(f) == 5 && fclose(f) == 0 && left == 5, "funopen");
	f = open_memstream(&line, &length);
	fputs("abcdef", f);
	fseek(f, 1, SEEK_SET);
	fputc('X', f);
	fclose(f);
	check(memcmp(line, "aXcdef", 6) == 0, "seeking in open_memstream");
	free(line);
	setlocale(LC_ALL, "C.UTF-8");
	f = tmpfile();
	check(fwprintf(f, L"%ls %d\n", L"їжак", 12) == 8, "fwprintf counts characters");
	rewind(f);
	check(fwscanf(f, L"%4ls %d", wide, &number) == 2 && wcscmp(wide, L"їжак") == 0 && number == 12, "fwscanf");
	fclose(f);
	check(swscanf(L"ґ 5", L"%1s %d", word, &number) == 2 && strcmp(word, "ґ") == 0 && number == 5, "swscanf");
	setlocale(LC_ALL, "C");
}

static int visited_files, visited_directories, visited_wrong;

static int visit_file(const char *path, const struct stat *status, int kind, struct FTW *place)
{
	visited_files += kind == FTW_F;
	visited_directories += kind == FTW_DP;
	visited_wrong += place->level != 0 && strchr(path + place->base, '/') != NULL;
	visited_wrong += kind == FTW_F && !S_ISREG(status->st_mode);
	return remove(path);
}

static int compare_names(const FTSENT *const *a, const FTSENT *const *b)
{
	return strcmp((*a)->fts_name, (*b)->fts_name);
}

static void walking_trees(void)
{
	char *paths[] = { "/tmp/walk", NULL }, order[128] = "";
	FTS *tree;
	FTSENT *entry;

	mkdir("/tmp/walk", 0755);
	mkdir("/tmp/walk/b", 0755);
	mkdir("/tmp/walk/c", 0755);
	close(open("/tmp/walk/a", O_CREAT | O_WRONLY, 0644));
	close(open("/tmp/walk/b/x", O_CREAT | O_WRONLY, 0644));
	close(open("/tmp/walk/c/y", O_CREAT | O_WRONLY, 0644));
	symlink("/tmp/walk", "/tmp/walk/d");
	tree = fts_open(paths, FTS_PHYSICAL | FTS_NOCHDIR, compare_names);
	while ((entry = fts_read(tree)) != NULL) {
		if (strcmp(entry->fts_name, "c") == 0 && entry->fts_info == FTS_D)
			fts_set(tree, entry, FTS_SKIP);
		snprintf(order + strlen(order), sizeof order - strlen(order), "%s%d ", entry->fts_name,
			 entry->fts_info);
	}
	check(errno == 0 && fts_close(tree) == 0, "fts ends without an error");
	check(strcmp(order, "walk1 a8 b1 x8 b6 c1 c6 d12 walk6 ") == 0, order);
	order[0] = 0;
	tree = fts_open(paths, FTS_LOGICAL, compare_names);
	while ((entry = fts_read(tree)) != NULL)
		if (entry->fts_info == FTS_DC)
			strcat(order, entry->fts_name);
	fts_close(tree);
	check(strcmp(order, "d") == 0, "fts finds a cycle");
	check(nftw("/tmp/walk", visit_file, 8, FTW_PHYS | FTW_DEPTH) == 0, "nftw removes a tree");
	check(visited_files == 3 && visited_directories == 3 && visited_wrong == 0, "nftw reports every entry");
	check(fails_with(access("/tmp/walk", F_OK), ENOENT), "the tree is gone");
}

struct meeting {
	pthread_mutex_t mutex;
	pthread_cond_t cond;
	pthread_rwlock_t rwlock;
	pthread_barrier_t barrier;
	sem_t semaphore;
	int counter;
	int turn;
};

enum { SHARERS = 3, SHARED_ROUNDS = 200, TURNS = 20 };

static void share_work(struct meeting *m, int self)
{
	int i;

	pthread_barrier_wait(&m->barrier);
	for (i = 0; i < SHARED_ROUNDS; i++) {
		pthread_mutex_lock(&m->mutex);
		int seen = m->counter;

		if (i % 50 == 0)
			sched_yield();
		m->counter = seen + 1;
		pthread_mutex_unlock(&m->mutex);
	}
	for (i = 0; i < TURNS; i++) {
		pthread_mutex_lock(&m->mutex);
		while (m->turn % SHARERS != self)
			pthread_cond_wait(&m->cond, &m->mutex);
		m->turn++;
		pthread_cond_broadcast(&m->cond);
		pthread_mutex_unlock(&m->mutex);
	}
	pthread_rwlock_wrlock(&m->rwlock);
	m->counter++;
	pthread_rwlock_unlock(&m->rwlock);
	sem_post(&m->semaphore);
}

static void prepare_meeting(struct meeting *m)
{
	pthread_mutexattr_t mutex;
	pthread_condattr_t cond;
	pthread_rwlockattr_t rwlock;
	pthread_barrierattr_t barrier;
	int shared = 0;

	pthread_mutexattr_init(&mutex);
	pthread_condattr_init(&cond);
	pthread_rwlockattr_init(&rwlock);
	pthread_barrierattr_init(&barrier);
	check(pthread_mutexattr_setpshared(&mutex, PTHREAD_PROCESS_SHARED) == 0, "a mutex may be shared");
	check(pthread_mutexattr_getpshared(&mutex, &shared) == 0 && shared == PTHREAD_PROCESS_SHARED, "getpshared");
	check(pthread_condattr_setpshared(&cond, PTHREAD_PROCESS_SHARED) == 0, "a condition may be shared");
	check(pthread_rwlockattr_setpshared(&rwlock, PTHREAD_PROCESS_SHARED) == 0, "a rwlock may be shared");
	check(pthread_barrierattr_setpshared(&barrier, PTHREAD_PROCESS_SHARED) == 0, "a barrier may be shared");
	check(pthread_mutex_init(&m->mutex, &mutex) == 0 && pthread_cond_init(&m->cond, &cond) == 0 &&
	      pthread_rwlock_init(&m->rwlock, &rwlock) == 0 &&
	      pthread_barrier_init(&m->barrier, &barrier, SHARERS) == 0 && sem_init(&m->semaphore, 1, 0) == 0,
	      "shared objects start");
}

static void sharing_between_processes(void)
{
	struct meeting *m = mmap(NULL, sizeof *m, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANON, -1, 0);
	struct timespec soon;
	pid_t children[SHARERS - 1];
	int i, status, clean = 1;

	check(m != MAP_FAILED, "shared anonymous memory");
	if (m == MAP_FAILED)
		return;
	prepare_meeting(m);
	for (i = 0; i < SHARERS - 1; i++) {
		children[i] = fork();
		if (children[i] == 0) {
			share_work(m, i + 1);
			_exit(0);
		}
	}
	share_work(m, 0);
	for (i = 0; i < SHARERS; i++)
		sem_wait(&m->semaphore);
	for (i = 0; i < SHARERS - 1; i++)
		clean &= waitpid(children[i], &status, 0) == children[i] && status == 0;
	check(clean, "sharing processes end cleanly");
	check(m->counter == SHARERS * SHARED_ROUNDS + SHARERS, "a shared mutex excludes other processes");
	check(m->turn == SHARERS * TURNS, "a shared condition wakes other processes");
	children[0] = fork();
	if (children[0] == 0) {
		pthread_mutex_lock(&m->mutex);
		sem_post(&m->semaphore);
		usleep(300000);
		pthread_mutex_unlock(&m->mutex);
		_exit(0);
	}
	sem_wait(&m->semaphore);
	check(pthread_mutex_unlock(&m->mutex) == EPERM, "another process does not own the mutex");
	clock_gettime(CLOCK_MONOTONIC, &soon);
	soon.tv_nsec += 50000000;
	if (soon.tv_nsec >= 1000000000) {
		soon.tv_nsec -= 1000000000;
		soon.tv_sec++;
	}
	check(pthread_mutex_clocklock(&m->mutex, CLOCK_MONOTONIC, &soon) == ETIMEDOUT, "a shared mutex times out");
	check(pthread_mutex_lock(&m->mutex) == 0, "a shared mutex is handed over");
	pthread_mutex_unlock(&m->mutex);
	waitpid(children[0], NULL, 0);
	munmap(m, sizeof *m);
}

static void named_semaphores(void)
{
	sem_t *a, *b;
	pid_t child;
	int value = -1;

	sem_unlink("/hxtest");
	check(sem_open("/hxtest", 0) == SEM_FAILED && errno == ENOENT, "a missing semaphore");
	a = sem_open("/hxtest", O_CREAT | O_EXCL, 0600, 2);
	check(a != SEM_FAILED, "sem_open creates");
	if (a == SEM_FAILED)
		return;
	check(sem_open("/hxtest", O_CREAT | O_EXCL, 0600, 2) == SEM_FAILED && errno == EEXIST, "sem_open O_EXCL");
	b = sem_open("/hxtest", O_CREAT, 0600, 9);
	check(a == b, "one address for one semaphore");
	check(sem_getvalue(a, &value) == 0 && value == 2, "the first value stays");
	sem_wait(a);
	sem_wait(a);
	child = fork();
	if (child == 0) {
		sem_t *own = sem_open("/hxtest", 0);

		usleep(50000);
		_exit(own == SEM_FAILED || sem_post(own) != 0);
	}
	check(sem_wait(a) == 0 && waited_status(child) == 0, "another process posts a named semaphore");
	check(sem_close(b) == 0 && sem_close(a) == 0 && fails_with(sem_close(a), EINVAL), "sem_close");
	check(sem_unlink("/hxtest") == 0 && fails_with(sem_unlink("/hxtest"), ENOENT), "sem_unlink");
}

static void child_reports(void)
{
	struct rusage usage;
	siginfo_t info;
	int status;
	pid_t child = fork();

	if (child == 0) {
		volatile unsigned long spin = 0;
		clock_t start = clock();

		while (clock() - start < 60000)
			spin++;
		_exit(7);
	}
	memset(&info, 0, sizeof info);
	check(waitid(P_PID, child, &info, WEXITED | WNOWAIT) == 0 && info.si_pid == child &&
	      info.si_status == 7 && info.si_code == CLD_EXITED && info.si_signo == SIGCHLD, "waitid WNOWAIT");
	check(wait4(child, &status, 0, &usage) == child && WEXITSTATUS(status) == 7, "wait4");
	check(usage.ru_utime.tv_sec * 1000000 + usage.ru_utime.tv_usec >= 40000, "wait4 reports CPU time");
	check(getrusage(RUSAGE_CHILDREN, &usage) == 0 &&
	      usage.ru_utime.tv_sec * 1000000 + usage.ru_utime.tv_usec >= 40000, "RUSAGE_CHILDREN");
	check(fails_with(waitid(P_ALL, 0, &info, WEXITED), ECHILD), "waitid without children");
	check(fails_with(waitid(P_ALL, 0, &info, WNOHANG), EINVAL), "waitid needs an event");
	child = fork();
	if (child == 0) {
		pause();
		_exit(0);
	}
	check(waitid(P_PID, child, &info, WEXITED | WNOHANG) == 0 && info.si_pid == 0, "waitid WNOHANG");
	kill(child, SIGSTOP);
	check(waitid(P_PID, child, &info, WSTOPPED) == 0 && info.si_code == CLD_STOPPED, "waitid WSTOPPED");
	kill(child, SIGKILL);
	check(waitid(P_PID, child, &info, WEXITED) == 0 && info.si_code == CLD_KILLED && info.si_status == SIGKILL,
	      "waitid of a killed child");
	signal(SIGCHLD, SIG_IGN);
	child = fork();
	if (child == 0)
		_exit(0);
	check(fails_with(waitpid(child, &status, 0), ECHILD), "ignoring SIGCHLD leaves no zombies");
	signal(SIGCHLD, SIG_DFL);
}

static void detached_processes(void)
{
	struct winsize size = { .ws_row = 30, .ws_col = 90 };
	char text[64] = "", name[64];
	int fds[2], master = -1, status;
	ssize_t n;
	pid_t child, sid = -1;

	for (int round = 0; round < 60; round++) {
		child = fork();
		if (child == 0) {
			child = fork();
			if (child < 0)
				_exit(errno);
			if (child == 0)
				_exit(setsid() == getpid() ? 0 : 100);
			waitpid(child, &status, 0);
			_exit(WEXITSTATUS(status));
		}
		status = waited_status(child);
		if (status != 0) {
			printf("  nested fork round %d ended with %d\n", round, status);
			break;
		}
	}
	check(status == 0, "a fresh child forks and starts a session");
	pipe(fds);
	child = fork();
	if (child == 0) {
		close(fds[0]);
		if (daemon(0, 0) != 0)
			_exit(errno);
		sid = getsid(0);
		getcwd(text, sizeof text);
		n = write(fds[1], &sid, sizeof sid) + write(fds[1], text, 2);
		_exit(n < 0);
	}
	close(fds[1]);
	check(waited_status(child) == 0, "daemon returns to the shell");
	check(read(fds[0], &sid, sizeof sid) == sizeof sid && sid > 0 && sid != getsid(0), "daemon leaves the session");
	check(read(fds[0], text, sizeof text) == 2 && strcmp(text, "/") == 0, "daemon leaves the directory");
	close(fds[0]);

	child = forkpty(&master, name, NULL, &size);
	if (child == 0) {
		struct winsize seen;

		ioctl(0, TIOCGWINSZ, &seen);
		printf("%d %d %d\n", seen.ws_row, seen.ws_col, tcgetsid(0) == getpid());
		fflush(stdout);
		pause();
		_exit(0);
	}
	n = read(master, text, sizeof text - 1);
	text[n > 0 ? n : 0] = 0;
	check(strncmp(text, "30 90 1", 7) == 0, "forkpty gives a controlling terminal");
	kill(child, SIGKILL);
	check(waitpid(child, &status, 0) == child, "the forkpty child ends");
	close(master);
}

static int complex_near(double _Complex a, double re, double im)
{
	return fabs(creal(a) - re) < 1e-12 && fabs(cimag(a) - im) < 1e-12;
}

static void complex_numbers(void)
{
	double _Complex z = CMPLX(1, 2);

	check(complex_near(csqrt(CMPLX(-4, 0)), 0, 2) && complex_near(csqrt(CMPLX(3, 4)), 2, 1), "csqrt");
	check(complex_near(cexp(CMPLX(0, M_PI)), -1, 0), "cexp");
	check(complex_near(clog(cexp(z)), 1, 2), "clog undoes cexp");
	check(complex_near(csin(z) * csin(z) + ccos(z) * ccos(z), 1, 0), "csin and ccos");
	check(complex_near(csin(casin(z)), 1, 2) && complex_near(ccos(cacos(z)), 1, 2) && complex_near(ctan(catan(z)), 1, 2),
	      "inverse circular functions");
	check(complex_near(csinh(casinh(z)), 1, 2) && complex_near(ccosh(cacosh(z)), 1, 2) && complex_near(ctanh(catanh(z)), 1, 2),
	      "inverse hyperbolic functions");
	check(complex_near(cpow(z, 2), -3, 4) && cabs(CMPLX(3, 4)) == 5 && complex_near(conj(z), 1, -2), "cpow, cabs, conj");
	check(cabsf(CMPLXF(3, 4)) == 5 && crealf(csqrtf(CMPLXF(3, 4))) == 2, "float complex functions");
}

static int complex_close(long double _Complex a, long double re, long double im)
{
	return fabsl(creall(a) - re) < 1e-17L && fabsl(cimagl(a) - im) < 1e-17L;
}

static void wide_complex_numbers(void)
{
	long double _Complex z = CMPLXL(1, 2);

	check(complex_close(csqrtl(CMPLXL(-4, 0)), 0, 2) && complex_close(csqrtl(CMPLXL(3, 4)), 2, 1), "csqrtl");
	check(complex_close(cexpl(clogl(z)), 1, 2) && complex_close(csinl(z) * csinl(z) + ccosl(z) * ccosl(z), 1, 0),
	      "cexpl, clogl, csinl, ccosl");
	check(complex_close(csinl(casinl(z)), 1, 2) && complex_close(ccosl(cacosl(z)), 1, 2) &&
	      complex_close(ctanl(catanl(z)), 1, 2), "casinl, cacosl, catanl");
	check(complex_close(csinhl(casinhl(z)), 1, 2) && complex_close(ccoshl(cacoshl(z)), 1, 2) &&
	      complex_close(ctanhl(catanhl(z)), 1, 2), "casinhl, cacoshl, catanhl");
	check(complex_close(cpowl(z, CMPLXL(2, 0)), -3, 4) && cabsl(CMPLXL(3, 4)) == 5 && complex_close(conjl(z), 1, -2),
	      "cpowl, cabsl, conjl");
	check(complex_close(CMPLXL(-3, 4) / z, 1, 2) && complex_close(z * CMPLXL(0, 1), -2, 1), "long double _Complex arithmetic");
	check(isinf(creall(z * CMPLXL(INFINITY, NAN))) && complex_close(z / CMPLXL(INFINITY, 1), 0, 0), "infinite complex numbers");
	check(isinf(creall(cprojl(CMPLXL(1, -INFINITY)))) && cargl(CMPLXL(0, 1)) > 1.5L, "cprojl and cargl");
}

static void more_mathematics(void)
{
	double nan_value = NAN, one = 1, two = 2, minus = -3, out;

	check(sinpi(1.0) == 0 && sinpi(0.5) == 1 && sinpi(-1.5) == 1 && fabs(sinpi(1.0 / 6) - 0.5) < 1e-15, "sinpi");
	check(cospi(0.5) == 0 && cospi(1.0) == -1 && cospi(1e300) == 1 && fabs(cospi(1.0 / 3) - 0.5) < 1e-15, "cospi");
	check(fabs(tanpi(0.25) - 1) < 1e-15 && isinf(tanpi(0.5)) && tanpif(0.0f) == 0 && isnan(sinpi(INFINITY)), "tanpi");
	check(nextupl(1.0L) > 1.0L && nextdownl(nextupl(1.0L)) == 1.0L && llogbl(8.0L) == 3, "nextupl and llogbl");
	check(isnan(fmaximuml(NAN, 1)) && fmaximum_numl(NAN, 1) == 1 && signbit(fminimuml(0.0L, -0.0L)), "fmaximuml");
	check(totalorder(&one, &two) && !totalorder(&two, &one) && totalorder(&two, &nan_value) && totalorder(&minus, &one) &&
	      !totalordermag(&minus, &one), "totalorder");
	check(canonicalize(&out, &two) == 0 && out == 2, "canonicalize");
}

static int listed(const char *entries, ssize_t length, const char *name)
{
	const struct posix_dent *entry;
	ssize_t at;

	for (at = 0; at < length; at += entry->d_reclen) {
		entry = (const struct posix_dent *)(entries + at);
		if (strcmp(entry->d_name, name) == 0)
			return entry->d_type == DT_REG && entry->d_ino != 0;
	}
	return 0;
}

static void raw_directories(void)
{
	char entries[128], name[32];
	int dir, fd, i, seen = 0;
	ssize_t got;

	check(mkdir("/tmp/dents", 0755) == 0 && (dir = open("/tmp/dents", O_RDONLY | O_DIRECTORY)) >= 0, "open for getdents");
	for (i = 0; i < 12; i++) {
		snprintf(name, sizeof name, "entry-%d", i);
		fd = openat(dir, name, O_CREAT | O_WRONLY, 0600);
		check(fd >= 0 && posix_close(fd, 0) == 0, "posix_close");
	}
	while ((got = posix_getdents(dir, entries, sizeof entries, 0)) > 0)
		for (i = 0; i < 12; i++) {
			snprintf(name, sizeof name, "entry-%d", i);
			seen += listed(entries, got, name);
		}
	check(got == 0 && seen == 12, "posix_getdents shows every entry once");
	check(lseek(dir, 0, SEEK_SET) == 0 && getdents(dir, entries, sizeof entries) > 0, "getdents after a rewind");
	check(lseek(dir, 0, SEEK_SET) == 0 && posix_getdents(dir, entries, 8, 0) == -1 && errno == EINVAL, "a buffer too small");
	check(posix_getdents(dir, entries, sizeof entries, 1) == -1 && errno == EINVAL, "unknown getdents flags");
	strcpy(name, "madeXXXXXX.txt");
	fd = mkostempsat(dir, name, 4, O_CLOEXEC);
	check(fd >= 0 && faccessat(dir, name, F_OK, 0) == 0 && close(fd) == 0 && unlinkat(dir, name, 0) == 0, "mkostempsat");
	strcpy(name, "dirXXXXXX");
	check(mkdtempat(dir, name) == name && unlinkat(dir, name, AT_REMOVEDIR) == 0, "mkdtempat");
	for (i = 0; i < 12; i++) {
		snprintf(name, sizeof name, "entry-%d", i);
		check(unlinkat(dir, name, 0) == 0, "unlinkat");
	}
	close(dir);
	check(rmdir("/tmp/dents") == 0, "remove the getdents directory");
}

static void count_visit(const void *node, VISIT order, void *context)
{
	(void)node;
	if (order == postorder || order == leaf)
		(*(int *)context)++;
}

static void reentrant_databases(void)
{
	struct passwd user, *found_user;
	struct group group, *found_group;
	struct servent service, *found_service;
	struct protoent protocol, *found_protocol;
	char buffer[512], small[2];
	unsigned long page = 0;
	int users = 0, visits = 0, code;
	void *tree = NULL;

	setpwent();
	check(getpwent_r(&user, small, sizeof small, &found_user) == ERANGE && !found_user, "getpwent_r without room");
	while ((code = getpwent_r(&user, buffer, sizeof buffer, &found_user)) == 0)
		users += found_user == &user && (users > 0 || strcmp(user.pw_name, "root") == 0);
	check(code == ENOENT && !found_user && users >= 2, "getpwent_r");
	setgrent();
	check(getgrent_r(&group, buffer, sizeof buffer, &found_group) == 0 && found_group == &group, "getgrent_r");
	check(getservbyname_r("ssh", "tcp", &service, buffer, sizeof buffer, &found_service) == 0 && found_service == &service &&
	      ntohs(service.s_port) == 22 && strcmp(service.s_proto, "tcp") == 0 && !service.s_aliases[0], "getservbyname_r");
	check(getservbyport_r(htons(22), "tcp", &service, buffer, sizeof buffer, &found_service) == 0 && found_service &&
	      strcmp(service.s_name, "ssh") == 0, "getservbyport_r");
	check(getservbyname_r("no-such-service", "tcp", &service, buffer, sizeof buffer, &found_service) == 0 && !found_service,
	      "getservbyname_r of nothing");
	check(getprotobyname_r("udp", &protocol, buffer, sizeof buffer, &found_protocol) == 0 && found_protocol &&
	      protocol.p_proto == 17, "getprotobyname_r");
	check(getprotobynumber_r(6, &protocol, small, sizeof small, &found_protocol) == ERANGE && !found_protocol,
	      "getprotobynumber_r without room");
	check(elf_aux_info(AT_PAGESZ, &page, sizeof page) == 0 && page == (unsigned long)getpagesize() &&
	      elf_aux_info(9999, &page, sizeof page) == ENOENT, "elf_aux_info");
	check(strcmp(__progname, getprogname()) == 0, "__progname");
	tsearch("a", &tree, (int (*)(const void *, const void *))strcmp);
	tsearch("b", &tree, (int (*)(const void *, const void *))strcmp);
	twalk_r(tree, count_visit, &visits);
	check(visits == 2, "twalk_r");
	tdelete("a", &tree, (int (*)(const void *, const void *))strcmp);
	tdelete("b", &tree, (int (*)(const void *, const void *))strcmp);
	code = kqueue1(O_CLOEXEC);
	check(code >= 0 && fcntl(code, F_GETFD) == FD_CLOEXEC && close(code) == 0, "kqueue1");
	code = kqueuex(0);
	check(code >= 0 && fcntl(code, F_GETFD) == 0 && close(code) == 0, "kqueuex");
}

static void *serve_names(void *context)
{
	static const unsigned char address[] = { 0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 10, 1, 2, 3 };
	int server = *(int *)context, round;
	unsigned char packet[600];
	struct sockaddr_in from;
	socklen_t size;
	ssize_t length;

	for (round = 0; round < 3; round++) {
		size = sizeof from;
		length = recvfrom(server, packet, 512, 0, (struct sockaddr *)&from, &size);
		if (length < NS_HFIXEDSZ)
			break;
		packet[0] ^= 0xff;
		packet[2] |= 0x80;
		sendto(server, packet, length, 0, (struct sockaddr *)&from, size);
		packet[0] ^= 0xff;
		if (packet[12] == 7) {
			packet[3] = ns_r_nxdomain;
		} else {
			packet[3] = 0;
			packet[7] = 1;
			memcpy(packet + length, address, sizeof address);
			length += sizeof address;
		}
		sendto(server, packet, length, 0, (struct sockaddr *)&from, size);
	}
	return NULL;
}

static void name_resolver(void)
{
	struct sockaddr_in here = { .sin_len = sizeof here, .sin_family = AF_INET };
	unsigned char answer[512];
	socklen_t size = sizeof here;
	pthread_t thread;
	ns_msg message;
	ns_rr record;
	int server, length;

	here.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	server = socket(AF_INET, SOCK_DGRAM, 0);
	check(server >= 0 && bind(server, (struct sockaddr *)&here, size) == 0 &&
	      getsockname(server, (struct sockaddr *)&here, &size) == 0, "a name server's socket");
	check(res_init() == 0, "res_init");
	_res.nsaddr_list[0] = here;
	_res.nscount = 1;
	_res.retry = 1;
	check(pthread_create(&thread, NULL, serve_names, &server) == 0, "start the name server");
	length = res_query("host.example", C_IN, T_A, answer, sizeof answer);
	check(length > 0 && ns_initparse(answer, length, &message) == 0 && ns_msg_count(message, ns_s_an) == 1 &&
	      ns_msg_getflag(message, ns_f_rcode) == ns_r_noerror && ns_msg_getflag(message, ns_f_qr) == 1, "res_query");
	check(ns_parserr(&message, ns_s_an, 0, &record) == 0 && strcmp(ns_rr_name(record), "host.example") == 0 &&
	      ns_rr_type(record) == ns_t_a && ns_rr_ttl(record) == 60 && ns_rr_rdlen(record) == 4 &&
	      memcmp(ns_rr_rdata(record), "\12\1\2\3", 4) == 0, "ns_parserr");
	check(ns_parserr(&message, ns_s_an, 1, &record) == -1, "ns_parserr past the end");
	check(ns_initparse(answer, length - 1, &message) == -1 && errno == EMSGSIZE, "a cut answer is refused");
	check(res_query("missing.example", C_IN, T_A, answer, sizeof answer) == -1 && h_errno == HOST_NOT_FOUND, "NXDOMAIN");
	check(res_search("dotted.example", C_IN, T_A, answer, sizeof answer) > 0, "res_search");
	pthread_join(thread, NULL);
	close(server);
}

static void *poll_forever(void *context)
{
	struct pollfd entry = { .fd = *(int *)context, .events = POLLIN };

	return (void *)(intptr_t)poll(&entry, 1, 5000);
}

static void shared_waiting(void)
{
	struct pollfd entry;
	pthread_t patient;
	void *result = NULL;
	int ends[2];

	check(pipe(ends) == 0 && pthread_create(&patient, NULL, poll_forever, &ends[0]) == 0, "a patient reader");
	usleep(50000);
	entry = (struct pollfd){ .fd = ends[0], .events = POLLIN };
	check(poll(&entry, 1, 30) == 0, "an impatient reader of the same descriptor");
	check(write(ends[1], "x", 1) == 1 && pthread_join(patient, &result) == 0 && (intptr_t)result == 1,
	      "the patient reader is still woken");
	close(ends[0]);
	close(ends[1]);
}

static int waiting_bytes(int fd)
{
	int count = -1;

	return ioctl(fd, FIONREAD, &count) == 0 ? count : -1;
}

static void counted_input(void)
{
	struct sockaddr_in here = { .sin_len = sizeof here, .sin_family = AF_INET };
	socklen_t size = sizeof here;
	struct kevent event;
	int ends[2], pair[2], kq, fd, listener, client;

	check(pipe(ends) == 0 && waiting_bytes(ends[0]) == 0 && write(ends[1], "hello", 5) == 5 &&
	      waiting_bytes(ends[0]) == 5, "FIONREAD on a pipe");
	check((kq = kqueue()) >= 0, "a queue for counted input");
	EV_SET(&event, ends[0], EVFILT_READ, EV_ADD, 0, 0, NULL);
	check(kevent(kq, &event, 1, &event, 1, NULL) == 1 && event.data == 5 && !(event.flags & EV_EOF), "EVFILT_READ data");
	close(ends[1]);
	check(kevent(kq, NULL, 0, &event, 1, NULL) == 1 && event.data == 5 && (event.flags & EV_EOF), "EVFILT_READ data at the end");
	close(ends[0]);
	check(pipe(ends) == 0 && write(ends[1], "z", 1) == 1 && kevent(kq, NULL, 0, &event, 1, &(struct timespec){ 0, 0 }) == 0,
	      "closing a descriptor removes its events");
	close(ends[0]);
	close(ends[1]);
	check(socketpair(AF_UNIX, SOCK_DGRAM, 0, pair) == 0 && send(pair[0], "abc", 3, 0) == 3 && send(pair[0], "defgh", 5, 0) == 5 &&
	      waiting_bytes(pair[1]) == 3, "FIONREAD on a datagram socket");
	close(pair[0]);
	close(pair[1]);
	fd = open("/tmp/counted", O_CREAT | O_RDWR | O_TRUNC, 0600);
	check(fd >= 0 && write(fd, "0123456789", 10) == 10 && lseek(fd, 4, SEEK_SET) == 4 && waiting_bytes(fd) == 6,
	      "FIONREAD on a file");
	close(fd);
	unlink("/tmp/counted");
	here.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	listener = socket(AF_INET, SOCK_STREAM, 0);
	check(bind(listener, (struct sockaddr *)&here, size) == 0 && listen(listener, 4) == 0 &&
	      getsockname(listener, (struct sockaddr *)&here, &size) == 0, "a listener for counted input");
	client = socket(AF_INET, SOCK_STREAM, 0);
	check(connect(client, (struct sockaddr *)&here, size) == 0, "connect for counted input");
	EV_SET(&event, listener, EVFILT_READ, EV_ADD | EV_ONESHOT, 0, 0, NULL);
	check(kevent(kq, &event, 1, &event, 1, NULL) == 1 && event.data == 1, "EVFILT_READ data of a listener");
	fd = accept(listener, NULL, NULL);
	check(fd >= 0 && write(client, "seven!!", 7) == 7, "write for counted input");
	EV_SET(&event, fd, EVFILT_READ, EV_ADD | EV_ONESHOT, 0, 0, NULL);
	check(kevent(kq, &event, 1, &event, 1, NULL) == 1 && event.data == 7 && waiting_bytes(fd) == 7, "FIONREAD on a TCP socket");
	close(fd);
	close(client);
	close(listener);
	close(kq);
}

static unsigned file_events(int kq, int milliseconds)
{
	struct timespec limit = { milliseconds / 1000, milliseconds % 1000 * 1000000L };
	struct kevent event;

	return kevent(kq, NULL, 0, &event, 1, &limit) == 1 ? event.fflags : 0;
}

static void *write_later(void *context)
{
	usleep(30000);
	return (void *)(intptr_t)write(*(int *)context, "later", 5);
}

static void watched_files(void)
{
	const unsigned every = NOTE_DELETE | NOTE_WRITE | NOTE_EXTEND | NOTE_ATTRIB | NOTE_LINK | NOTE_RENAME;
	struct kevent event;
	pthread_t writer;
	int kq = kqueue(), directory = -1, file, other, ends[2];

	check(mkdir("/tmp/seen", 0755) == 0 && (directory = open("/tmp/seen", O_RDONLY)) >= 0, "a directory to watch");
	file = open("/tmp/seen/a", O_CREAT | O_RDWR, 0600);
	EV_SET(&event, directory, EVFILT_VNODE, EV_ADD | EV_CLEAR, every, 0, NULL);
	check(file >= 0 && kevent(kq, &event, 1, NULL, 0, NULL) == 0 && file_events(kq, 0) == 0, "watch a directory");
	other = open("/tmp/seen/b", O_CREAT | O_RDWR, 0600);
	check(other >= 0 && file_events(kq, 0) == NOTE_WRITE && file_events(kq, 0) == 0, "a new file changes its directory");
	check(mkdir("/tmp/seen/d", 0700) == 0 && file_events(kq, 0) == (NOTE_WRITE | NOTE_LINK), "a new directory links its parent");
	check(rmdir("/tmp/seen/d") == 0 && file_events(kq, 0) == (NOTE_WRITE | NOTE_LINK), "a removed directory");
	EV_SET(&event, directory, EVFILT_VNODE, EV_DELETE, 0, 0, NULL);
	check(kevent(kq, &event, 1, NULL, 0, NULL) == 0, "stop watching a directory");
	EV_SET(&event, file, EVFILT_VNODE, EV_ADD | EV_CLEAR, every, 0, NULL);
	check(kevent(kq, &event, 1, NULL, 0, NULL) == 0, "watch a file");
	check(write(file, "ab", 2) == 2 && file_events(kq, 0) == (NOTE_WRITE | NOTE_EXTEND), "a longer file");
	check(pwrite(file, "c", 1, 0) == 1 && file_events(kq, 0) == NOTE_WRITE, "a changed file");
	check(fchmod(file, 0644) == 0 && file_events(kq, 0) == NOTE_ATTRIB, "changed attributes");
	check(link("/tmp/seen/a", "/tmp/seen/c") == 0 && file_events(kq, 0) == NOTE_LINK, "a new name");
	check(rename("/tmp/seen/a", "/tmp/seen/e") == 0 && file_events(kq, 0) == NOTE_RENAME, "a renamed file");
	check(pthread_create(&writer, NULL, write_later, &file) == 0 && file_events(kq, 5000) & NOTE_WRITE, "wait for a write");
	pthread_join(writer, NULL);
	file_events(kq, 0);
	check(rename("/tmp/seen/b", "/tmp/seen/e") == 0 && file_events(kq, 0) == NOTE_DELETE, "a replaced file");
	EV_SET(&event, file, EVFILT_VNODE, EV_ADD | EV_CLEAR, NOTE_DELETE, 0, NULL);
	check(kevent(kq, &event, 1, NULL, 0, NULL) == 0 && write(file, "x", 1) == 1 && file_events(kq, 20) == 0, "unwanted events");
	check(pipe(ends) == 0, "a pipe to refuse");
	EV_SET(&event, ends[0], EVFILT_VNODE, EV_ADD, NOTE_WRITE, 0, NULL);
	check(kevent(kq, &event, 1, NULL, 0, NULL) == -1 && errno == EINVAL, "a pipe has no file events");
	close(ends[0]);
	close(ends[1]);
	close(file);
	close(other);
	close(directory);
	close(kq);
	check(unlink("/tmp/seen/c") == 0 && unlink("/tmp/seen/e") == 0 && rmdir("/tmp/seen") == 0, "remove watched files");
}

static void nested_queues(void)
{
	struct pollfd entry;
	struct kevent event;
	pthread_t writer;
	int outer = kqueue(), inner = kqueue(), ends[2];

	check(outer >= 0 && inner >= 0 && pipe(ends) == 0, "nested queues");
	entry = (struct pollfd){ .fd = outer, .events = POLLIN };
	EV_SET(&event, inner, EVFILT_READ, EV_ADD, 0, 0, NULL);
	check(kevent(outer, &event, 1, NULL, 0, NULL) == 0 && poll(&entry, 1, 0) == 0, "an idle queue is not readable");
	EV_SET(&event, ends[0], EVFILT_READ, EV_ADD, 0, 0, NULL);
	check(kevent(inner, &event, 1, NULL, 0, NULL) == 0 && poll(&entry, 1, 20) == 0, "an idle nested queue");
	check(pthread_create(&writer, NULL, write_later, &ends[1]) == 0 && poll(&entry, 1, 5000) == 1 &&
	      entry.revents == POLLIN, "poll wakes for a nested queue");
	pthread_join(writer, NULL);
	check(kevent(outer, NULL, 0, &event, 1, NULL) == 1 && event.ident == (uintptr_t)inner &&
	      kevent(inner, NULL, 0, &event, 1, NULL) == 1 && event.ident == (uintptr_t)ends[0], "events of nested queues");
	EV_SET(&event, ends[0], EVFILT_READ, EV_DELETE, 0, 0, NULL);
	check(kevent(inner, &event, 1, NULL, 0, NULL) == 0, "empty the nested queue");
	EV_SET(&event, 1, EVFILT_TIMER, EV_ADD | EV_ONESHOT, 0, 30, NULL);
	check(kevent(inner, &event, 1, NULL, 0, NULL) == 0 && poll(&entry, 1, 5000) == 1, "poll wakes for a timer of a nested queue");
	close(outer);
	close(inner);
	close(ends[0]);
	close(ends[1]);
}

static volatile pthread_t signalled_thread;
static volatile int signalled_count;

static void note_thread(int number)
{
	(void)number;
	signalled_thread = pthread_self();
	signalled_count++;
}

static void *accept_signals(void *context)
{
	sigset_t only;
	struct pollfd none;
	struct timespec limit = { 5, 0 };

	sigemptyset(&only);
	sigaddset(&only, SIGUSR2);
	pthread_sigmask(SIG_UNBLOCK, &only, NULL);
	*(atomic_int *)context = 1;
	while (signalled_count == 0)
		if (poll(&none, 0, 5000) == 0)
			break;
	pthread_sigmask(SIG_BLOCK, &only, NULL);
	*(atomic_int *)context = 2;
	while (*(atomic_int *)context != 3)
		usleep(1000);
	sigpending(&only);
	if (!sigismember(&only, SIGUSR2))
		return "not pending";
	sigemptyset(&only);
	errno = 0;
	if (ppoll(&none, 0, &limit, &only) != -1 || errno != EINTR || signalled_count != 2)
		return "ppoll";
	*(atomic_int *)context = 4;
	if (sigsuspend(&only) != -1 || errno != EINTR || signalled_count != 3)
		return "sigsuspend";
	sigprocmask(SIG_BLOCK, NULL, &only);
	return sigismember(&only, SIGUSR2) ? NULL : "mask";
}

static void signals_for_any_thread(void)
{
	struct sigaction action = { .sa_handler = note_thread }, old;
	atomic_int stage = 0;
	sigset_t blocked, before, after;
	pthread_t worker;
	void *failure = "unfinished";

	sigemptyset(&blocked);
	sigaddset(&blocked, SIGUSR2);
	signalled_count = 0;
	check(sigaction(SIGUSR2, &action, &old) == 0 && pthread_sigmask(SIG_BLOCK, &blocked, &before) == 0, "block in the first thread");
	check(pthread_create(&worker, NULL, accept_signals, &stage) == 0, "a thread for signals");
	while (stage != 1)
		usleep(1000);
	check(kill(getpid(), SIGUSR2) == 0, "signal the process");
	while (stage != 2)
		usleep(1000);
	check(signalled_count == 1 && pthread_equal(signalled_thread, worker), "another thread takes a signal the first one blocks");
	check(kill(getpid(), SIGUSR2) == 0, "signal while every thread blocks");
	do
		sigpending(&after);
	while (!sigismember(&after, SIGUSR2));
	stage = 3;
	while (stage != 4)
		usleep(1000);
	usleep(20000);
	check(kill(getpid(), SIGUSR2) == 0 && pthread_join(worker, &failure) == 0, "signal a suspended thread");
	check(failure == NULL, failure ? failure : "masks of other threads");
	pthread_sigmask(SIG_SETMASK, NULL, &after);
	check(sigismember(&after, SIGUSR2) == 1 && signalled_count == 3, "the first thread keeps its mask");
	pthread_sigmask(SIG_SETMASK, &before, NULL);
	sigaction(SIGUSR2, &old, NULL);
}

static int bind_reserved(int port)
{
	struct sockaddr_in here = { .sin_len = sizeof here, .sin_family = AF_INET, .sin_port = htons(port) };
	int fd = socket(AF_INET, SOCK_STREAM, 0), failed;

	failed = fd < 0 ? 1000 : bind(fd, (struct sockaddr *)&here, sizeof here) == 0 ? 0 : errno;
	close(fd);
	return failed;
}

static void reserved_ports(void)
{
	int status = -1;
	pid_t child;

	if (geteuid() != 0)
		return;
	check(bind_reserved(911) == 0, "the superuser binds a reserved port");
	child = fork();
	if (child == 0) {
		if (seteuid(1000) != 0 || bind_reserved(912) != EACCES)
			_exit(1);
		if (seteuid(0) != 0 || bind_reserved(912) != 0)
			_exit(2);
		if (setgid(1000) != 0 || setuid(1000) != 0 || bind_reserved(912) != EACCES || bind_reserved(1912) != 0)
			_exit(3);
		child = fork();
		if (child == 0)
			_exit(bind_reserved(912) == EACCES ? 0 : 4);
		if (waitpid(child, &status, 0) != child)
			_exit(5);
		_exit(WEXITSTATUS(status));
	}
	check(waitpid(child, &status, 0) == child && WIFEXITED(status), "a child without privileges");
	check(WEXITSTATUS(status) == 0, "reserved ports follow the identity of a process");
}

static void limited_processes(void)
{
	struct rlimit limit;
	pid_t child, last;
	int status = -1;

	if (geteuid() != 0)
		return;
	child = fork();
	if (child == 0) {
		int started = 0;

		if (setgid(4242) != 0 || setuid(4242) != 0 || getrlimit(RLIMIT_NPROC, &limit) != 0 ||
		    (long)limit.rlim_cur != sysconf(_SC_CHILD_MAX))
			_exit(1);
		while ((last = fork()) > 0)
			started++;
		if (last == 0) {
			pause();
			_exit(0);
		}
		if (errno != EAGAIN && errno != ENOMEM)
			_exit(2);
		if (started == 0 || started >= (int)limit.rlim_cur)
			_exit(3);
		signal(SIGTERM, SIG_IGN);
		kill(-1, SIGTERM);
		while (wait(NULL) > 0)
			started--;
		_exit(started == 0 && (child = fork()) >= 0 ? 0 : 4);
	}
	check((last = fork()) >= 0, "the superuser still starts processes");
	if (last == 0)
		_exit(0);
	check(waitpid(last, NULL, 0) == last && waitpid(child, &status, 0) == child && WIFEXITED(status), "wait for a greedy user");
	check(WEXITSTATUS(status) == 0, "a user cannot start processes without an end");
}

static void echo_requests(void)
{
	struct sockaddr_in here = { .sin_len = sizeof here, .sin_family = AF_INET };
	struct sockaddr_in6 six = { .sin6_len = sizeof six, .sin6_family = AF_INET6, .sin6_addr = IN6ADDR_LOOPBACK_INIT };
	unsigned char request[24] = { 8, 0, 0, 0, 0, 0, 0, 7, 'p', 'i', 'n', 'g' }, reply[64];
	struct sockaddr_in from;
	socklen_t size = sizeof from;
	struct pollfd entry;
	int fd, value = 0, other;

	here.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
	fd = socket(AF_INET, SOCK_DGRAM, IPPROTO_ICMP);
	other = socket(AF_INET, SOCK_DGRAM, IPPROTO_ICMP);
	check(fd >= 0 && other >= 0, "echo sockets");
	size = sizeof value;
	check(getsockopt(fd, SOL_SOCKET, SO_TYPE, &value, &size) == 0 && value == SOCK_DGRAM, "type of an echo socket");
	check(sendto(fd, request, sizeof request, 0, (struct sockaddr *)&here, sizeof here) == sizeof request, "an echo request");
	entry = (struct pollfd){ .fd = fd, .events = POLLIN };
	check(poll(&entry, 1, 2000) == 1, "wait for an echo reply");
	size = sizeof from;
	check(recvfrom(fd, reply, sizeof reply, 0, (struct sockaddr *)&from, &size) == sizeof request && reply[0] == 0 &&
	      reply[7] == 7 && memcmp(reply + 8, "ping", 4) == 0 && from.sin_addr.s_addr == here.sin_addr.s_addr, "an echo reply");
	entry.fd = other;
	check(poll(&entry, 1, 0) == 0, "a reply reaches only its socket");
	request[0] = 13;
	check(sendto(fd, request, sizeof request, 0, (struct sockaddr *)&here, sizeof here) == -1 && errno == EINVAL,
	      "only echo requests");
	close(fd);
	close(other);
	fd = socket(AF_INET6, SOCK_DGRAM, IPPROTO_ICMPV6);
	request[0] = 128;
	check(fd >= 0 && connect(fd, (struct sockaddr *)&six, sizeof six) == 0 && send(fd, request, sizeof request, 0) == sizeof request &&
	      recv(fd, reply, sizeof reply, 0) == sizeof request && reply[0] == 129 && reply[7] == 7, "an echo over IPv6");
	close(fd);
}

static void network_interfaces(void)
{
	struct ifaddrs *all, *at;
	struct ifreq request;
	unsigned four = 0, six = 0, link = 0;
	int fd = socket(AF_INET, SOCK_DGRAM, 0);

	check(getifaddrs(&all) == 0 && all != NULL, "getifaddrs");
	for (at = all; at != NULL; at = at->ifa_next) {
		if (strcmp(at->ifa_name, "lo0") != 0 || at->ifa_addr == NULL)
			continue;
		four += at->ifa_addr->sa_family == AF_INET &&
			((struct sockaddr_in *)at->ifa_addr)->sin_addr.s_addr == htonl(INADDR_LOOPBACK);
		six += at->ifa_addr->sa_family == AF_INET6;
		link += at->ifa_addr->sa_family == AF_LINK && at->ifa_data != NULL &&
			((struct sockaddr_dl *)at->ifa_addr)->sdl_index == if_nametoindex("lo0");
	}
	freeifaddrs(all);
	check(four == 1 && six == 1 && link == 1, "addresses of the loopback interface");
	memset(&request, 0, sizeof request);
	strcpy(request.ifr_name, "lo0");
	check(sizeof request == 32 && ioctl(fd, SIOCGIFFLAGS, &request) == 0 && request.ifr_flags & IFF_LOOPBACK, "SIOCGIFFLAGS");
	check(ioctl(fd, SIOCGIFADDR, &request) == 0 &&
	      ((struct sockaddr_in *)&request.ifr_addr)->sin_addr.s_addr == htonl(INADDR_LOOPBACK), "SIOCGIFADDR");
	strcpy(request.ifr_name, "none0");
	check(ioctl(fd, SIOCGIFFLAGS, &request) == -1 && errno == ENXIO, "an unknown interface");
	close(fd);
}

static int pledged(void (*body)(void))
{
	int status;
	pid_t child = fork();

	check(child >= 0, "fork for a pledge");
	if (child == 0) {
		body();
		_exit(0);
	}
	check(waitpid(child, &status, 0) == child && WIFEXITED(status), "wait for a pledged child");
	return WEXITSTATUS(status);
}

static void expect(int right)
{
	static int step;

	step++;
	if (!right)
		_exit(step);
}

static void only_stdio(void)
{
	char byte;
	int fds[2], fd = open("/etc/passwd", O_RDONLY);

	expect(fd >= 0 && pledge("stdio", NULL) == 0);
	expect(hxseat_give(getuid()) == -1 && errno == EIO);
	expect(read(fd, &byte, 1) == 1 && close(fd) == 0);
	expect(pipe(fds) == 0 && write(fds[1], "a", 1) == 1 && read(fds[0], &byte, 1) == 1);
	expect(open("/etc/passwd", O_RDONLY) == -1 && errno == EPERM);
	expect(open("/tmp/pledge", O_WRONLY | O_CREAT, 0600) == -1 && errno == EPERM);
	expect(open("/dev/null", O_RDWR) >= 0);
	expect(unlink("/etc/passwd") == -1 && errno == EPERM);
	expect(socket(AF_INET, SOCK_DGRAM, 0) == -1);
	expect(socket(AF_UNIX, SOCK_STREAM, 0) == -1 && errno == EPERM);
	expect(fork() == -1 && errno == EPERM);
	expect(kill(getppid(), 0) == -1 && errno == EPERM);
	expect(setuid(getuid()) == -1 && errno == EPERM);
	expect(chroot("/tmp") == -1);
	expect(pledge("stdio rpath", NULL) == -1 && errno == EPERM);
	expect(malloc(1 << 20) != NULL);
}

static void readers(void)
{
	int status;
	pid_t child;

	expect(pledge("stdio rpath getpw proc", NULL) == 0);
	expect(open("/etc/passwd", O_RDONLY) >= 0 && open("/etc/passwd", O_RDWR) == -1 && errno == EPERM);
	child = fork();
	if (child == 0)
		_exit(open("/etc/passwd", O_WRONLY) == -1 && errno == EPERM ? 0 : 1);
	expect(waitpid(child, &status, 0) == child && status == 0);
	expect(execl("/bin/hxlibc-test", "hxlibc-test", "pledged", (char *)NULL) == -1 && errno == EPERM);
	expect(pledge("stdio getpw", NULL) == 0 && getpwuid(0) != NULL);
	expect(open("/etc/shells", O_RDONLY) == -1 && errno == EPERM);
	expect(pledge("nonsense", NULL) == -1 && errno == EINVAL);
}

static void limited_program(void)
{
	expect(pledge(NULL, "stdio") == 0 && open("/etc/passwd", O_RDONLY) >= 0);
	execl("/bin/hxlibc-test", "hxlibc-test", "pledged", (char *)NULL);
	expect(0);
}

static void names_only(void)
{
	struct addrinfo *found = NULL;
	int answer;

	expect(pledge("stdio dns", NULL) == 0);
	expect(socket(AF_INET, SOCK_STREAM, 0) == -1 && errno == EACCES);
	expect(socket(AF_INET, SOCK_DGRAM, 0) == -1 && errno == EACCES);
	answer = getaddrinfo("nowhere.invalid", NULL, NULL, &found);
	expect(answer == EAI_NONAME || answer == EAI_AGAIN);
}

static void syncing(void)
{
	int fd = open("/etc/passwd", O_RDONLY);
	struct stat about;

	expect(fd >= 0 && pledge("stdio rpath wpath", NULL) == 0);
	expect(stat("/dev/dsp", &about) == 0 && S_ISCHR(about.st_mode));
	expect(syncfs(fd) == 0);
	expect(pledge("stdio rpath", NULL) == 0);
	expect(syncfs(fd) == -1 && errno == EPERM);
}

static void pledges(void)
{
	int step = pledged(only_stdio);

	if (step != 0)
		printf("pledge step %d\n", step);
	check(step == 0, "a program pledged to stdio");
	step = pledged(readers);
	if (step != 0)
		printf("pledge step %d\n", step);
	check(step == 0, "a program pledged to read");
	check(pledged(limited_program) == 7, "a pledge for programs");
	step = pledged(names_only);
	if (step != 0)
		printf("pledge step %d\n", step);
	check(step == 0, "a program pledged to name lookups opens no socket");
	step = pledged(syncing);
	if (step != 0)
		printf("pledge step %d\n", step);
	check(step == 0, "only a program that may write flushes the disks");
}

static int constraint_error;

static void remember_constraint(const char *__restrict message, void *__restrict object, int error)
{
	constraint_error = message != NULL && object == NULL ? error : -1;
}

static void unvis_bytes(const char *text, char *out)
{
	int state = 0;

	for (; *text != '\0'; text++) {
	again:
		switch (unvis(out, (unsigned char)*text, &state, 0)) {
		case UNVIS_VALID:
			out++;
			break;
		case UNVIS_VALIDPUSH:
			out++;
			goto again;
		case UNVIS_SYNBAD:
			strcpy(out, "bad");
			return;
		}
	}
	if (unvis(out, 0, &state, UNVIS_END) == UNVIS_VALID)
		out++;
	*out = '\0';
}

static void adopted_helpers(void)
{
	char state[64], other[64], swapped[4];
	struct random_data first = { 0 }, second = { 0 };
	struct drand48_data tone;
	struct rlimit limit, same;
	int32_t one = 0, two = 1;
	unsigned before = error_message_count;
	double part;
	long number;
	void *page;
	int fd;

	check(initstate_r(7, state, sizeof state, &first) == 0 && initstate_r(7, other, sizeof other, &second) == 0,
	      "initstate_r");
	check(random_r(&first, &one) == 0 && random_r(&second, &two) == 0 && one == two, "random_r repeats a seed");
	check(srandom_r(8, &second) == 0 && random_r(&first, &one) == 0 && random_r(&second, &two) == 0 && one != two,
	      "srandom_r changes the sequence");
	srand48(42);
	srand48_r(42, &tone);
	check(drand48_r(&tone, &part) == 0 && part == drand48(), "drand48_r follows drand48");
	check(lrand48_r(&tone, &number) == 0 && number == lrand48(), "lrand48_r follows lrand48");
	check(mrand48_r(&tone, &number) == 0 && number == mrand48(), "mrand48_r follows mrand48");
	swab("abcd", swapped, 4);
	check(memcmp(swapped, "badc", 4) == 0, "swab");
	check(prlimit(0, RLIMIT_NOFILE, NULL, &limit) == 0 && getrlimit(RLIMIT_NOFILE, &same) == 0 &&
	      limit.rlim_cur == same.rlim_cur, "prlimit reads its own limits");
	check(prlimit(1, RLIMIT_NOFILE, NULL, &limit) == -1 && errno == EPERM, "prlimit of another process");
	page = pvalloc(1);
	check(page && (uintptr_t)page % getpagesize() == 0 && malloc_usable_size(page) >= (size_t)getpagesize(),
	      "pvalloc");
	free(page);
	fd = open("/tmp/adopted", O_RDWR | O_CREAT | O_TRUNC, 0600);
	check(fallocate(fd, 0, 0, 100) == 0 && lseek(fd, 0, SEEK_END) == 100, "fallocate");
	check(fallocate(fd, 1, 0, 100) == -1 && errno == EOPNOTSUPP, "fallocate refuses a mode");
	close(fd);
	unlink("/tmp/adopted");
	error(0, ENOENT, "a message for the test %d", 5);
	error_one_per_line = 1;
	error_at_line(0, 0, "file.c", 9, "a line for the test");
	error_at_line(0, 0, "file.c", 9, "a repeated line");
	error_one_per_line = 0;
	check(error_message_count == before + 2, "error counts its messages");
	check(strcmp(program_invocation_short_name, getprogname()) == 0, "program_invocation_short_name");
	check(bswap_32(0x01020304) == 0x04030201, "bswap_32");
}

static void familiar_helpers(void)
{
	StringList *list = sl_init();
	uuid_t one, two;
	uint32_t status;
	char text[128], *made, residency[2];
	unsigned char bytes[16];
	struct sockaddr_dl link;
	struct tm *date;
	FILE *templates;
	int i;

	for (i = 0; i < 50; i++) {
		snprintf(text, sizeof text, "entry %d", i);
		check(sl_add(list, strdup(text)) == 0, "sl_add");
	}
	check(strcmp(sl_find(list, "entry 37"), "entry 37") == 0 && sl_find(list, "none") == NULL &&
	      list->sl_cur == 50 && list->sl_str[50] == NULL, "a list of strings");
	sl_free(list, 1);

	uuid_create(&one, &status);
	check(status == uuid_s_ok && (one.time_hi_and_version >> 12) == 4, "uuid_create");
	uuid_to_string(&one, &made, &status);
	uuid_from_string(made, &two, &status);
	check(strlen(made) == 36 && status == uuid_s_ok && uuid_equal(&one, &two, NULL), "a UUID as text");
	free(made);
	uuid_enc_le(bytes, &one);
	uuid_dec_le(bytes, &two);
	check(uuid_compare(&one, &two, NULL) == 0, "a little-endian UUID");
	uuid_from_string("not a uuid", &two, &status);
	check(status == uuid_s_invalid_string_uuid, "a wrong UUID");
	uuid_from_string("00112233-4455-6677-8899-aabbccddeeff", &two, NULL);
	uuid_enc_be(bytes, &two);
	check(bytes[0] == 0 && bytes[4] == 0x44 && bytes[15] == 0xff && !uuid_is_nil(&two, NULL), "a big-endian UUID");

	check(b64_ntop((const unsigned char *)"hello", 5, text, sizeof text) == 8 && strcmp(text, "aGVsbG8=") == 0, "b64_ntop");
	check(b64_pton("aGVs\n bG8=", bytes, sizeof bytes) == 5 && memcmp(bytes, "hello", 5) == 0, "b64_pton");
	check(b64_pton("aGVsbG8", bytes, sizeof bytes) == -1 && b64_pton("aG=s", bytes, sizeof bytes) == -1 &&
	      b64_ntop(bytes, 5, text, 8) == -1, "wrong base64");
	check(inet_net_pton(AF_INET, "192.168.4/22", bytes, 4) == 22 && bytes[2] == 4 &&
	      strcmp(inet_net_ntop(AF_INET, bytes, 22, text, sizeof text), "192.168.4/22") == 0, "networks as text");
	check(inet_net_pton(AF_INET, "10.300/8", bytes, 4) == -1 && errno == ENOENT, "a wrong network");

	memset(&link, 0, sizeof link);
	link.sdl_len = sizeof link;
	link_addr("em0:0.1b.2c.3.4.ff", &link);
	check(link.sdl_nlen == 3 && link.sdl_alen == 6 && (unsigned char)LLADDR(&link)[5] == 0xff &&
	      strcmp(link_ntoa(&link), "em0:0.1b.2c.3.4.ff") == 0, "link addresses as text");

	set_constraint_handler_s(remember_constraint);
	check(memset_s(text, 4, 'x', 5) != 0 && constraint_error != 0 && text[3] == 'x', "a violated constraint");
	set_constraint_handler_s(NULL);
	check(strnlen_s(NULL, 5) == 0 && strnlen_s("abcdef", 3) == 3 && consttime_memequal("ab", "ab", 2), "Annex K");

	unvis_bytes("a\\tb\\M-a\\101\\1z\\^A\\\\", text);
	check(memcmp(text, "a\tb\341A\001z\001\\", 10) == 0, "unvis byte by byte");
	check(stravis(&made, "a b", VIS_SP | VIS_OCTAL) == 6 && strcmp(made, "a\\040b") == 0, "stravis");
	free(made);

	made = mmap(NULL, 2 * getpagesize(), PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
	check(mincore(made, 2 * getpagesize(), residency) == 0 && residency[1] != 0, "mincore");
	munmap(made, 2 * getpagesize());

	templates = fopen("/tmp/templates", "w");
	fputs("%m/%d/%Y %H:%M\n%H:%M\n%A\n%d %b %Y\n", templates);
	fclose(templates);
	unsetenv("DATEMSK");
	check(getdate("10:30") == NULL && getdate_err == 1, "getdate without templates");
	setenv("DATEMSK", "/tmp/templates", 1);
	date = getdate("02/03/2031 04:05");
	check(date != NULL && date->tm_year == 131 && date->tm_mon == 1 && date->tm_mday == 3 && date->tm_hour == 4 &&
	      date->tm_wday == 1, "getdate");
	date = getdate("Friday");
	check(date != NULL && date->tm_wday == 5, "a weekday for getdate");
	check(getdate("31 Feb 2030") == NULL && getdate_err == 8 && getdate("nonsense") == NULL && getdate_err == 7,
	      "wrong dates");
	unlink("/tmp/templates");
	made = canonicalize_file_name("/etc/../etc/passwd");
	check(made != NULL && strcmp(made, "/etc/passwd") == 0 && euidaccess(made, R_OK) == 0 && gethostid() == gethostid(),
	      "familiar names");
	free(made);
}

static const char *first_argument = "";

static int names_first_argument(const char *line, size_t bytes)
{
	size_t name = strlen(line) + 1;
	return name >= bytes ? *first_argument == 0 : strcmp(line + name, first_argument) == 0;
}

static void process_lines(void)
{
	int mine[] = { CTL_KERN, KERN_PROC, KERN_PROC_PATHNAME, -1 };
	int args[] = { CTL_KERN, KERN_PROC, KERN_PROC_ARGS, getpid() };
	char text[256];
	size_t size = sizeof text;

	check(sysctl(mine, 4, text, &size, NULL, 0) == 0 && strcmp(text, "/bin/hxlibc-test") == 0, "the path of a program");
	size = sizeof text;
	check(sysctl(args, 4, text, &size, NULL, 0) == 0 && names_first_argument(text, size),
	      "the arguments of a process");
	setproctitle("round %d", 7);
	size = sizeof text;
	check(sysctl(args, 4, text, &size, NULL, 0) == 0 && strcmp(text, "hxlibc-test: round 7") == 0, "setproctitle");
	setproctitle(NULL);
	size = sizeof text;
	check(sysctl(args, 4, text, &size, NULL, 0) == 0 && names_first_argument(text, size), "the original title");
	args[3] = 999999;
	check(sysctl(args, 4, text, &size, NULL, 0) == -1, "a missing process");
}

static void spin_on_first_cpu(int niceness, int ready)
{
	cpu_set_t first;
	char go;

	CPU_ZERO(&first);
	CPU_SET(0, &first);
	check(sched_setaffinity(0, sizeof(first), &first) == 0, "a child on the first processor");
	check(nice(niceness) == niceness && getpriority(PRIO_PROCESS, 0) == niceness, "nice");
	check(read(ready, &go, 1) == 0, "a start for both");
	for (;;)
		;
}

static long spent_us(pid_t child)
{
	struct rusage usage;

	check(kill(child, SIGKILL) == 0 && wait4(child, NULL, 0, &usage) == child, "a spinning child");
	return (usage.ru_utime.tv_sec * 1000000L + usage.ru_utime.tv_usec);
}

static int one_event(int queue, int timeout, struct epoll_event *found)
{
	memset(found, 0, sizeof *found);
	return epoll_wait(queue, found, 1, timeout);
}

static void *count_later(void *argument)
{
	usleep(30000);
	eventfd_write((int)(intptr_t)argument, 1);
	return NULL;
}

static void *signal_later(void *argument)
{
	(void)argument;
	usleep(30000);
	kill(getpid(), SIGUSR2);
	return NULL;
}

static void interest_lists(void)
{
	struct epoll_event event = { 0 }, found, many[4];
	struct signalfd_siginfo record;
	struct sigaction ignored = { .sa_handler = SIG_IGN }, before;
	struct kevent change, seen;
	struct timespec second = { 1, 0 };
	int queue, outer, ready[3], ends[2], file, signals, kernel, i, first;
	sigset_t set, old;
	pthread_t helper;
	char byte;

	check(epoll_create(0) == -1 && errno == EINVAL && epoll_create1(0x7) == -1 && errno == EINVAL, "wrong epolls");
	queue = epoll_create1(EPOLL_CLOEXEC);
	check(queue >= 0 && (fcntl(queue, F_GETFD) & FD_CLOEXEC) != 0, "epoll_create1");
	for (i = 0; i < 3; i++)
		check((ready[i] = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC)) >= 0, "an eventfd to watch");
	event.events = EPOLLIN;
	event.data.u64 = 0x1122334455667788;
	check(epoll_ctl(queue, EPOLL_CTL_MOD, ready[0], &event) == -1 && errno == ENOENT, "a change of nothing");
	check(epoll_ctl(queue, EPOLL_CTL_ADD, ready[0], &event) == 0, "EPOLL_CTL_ADD");
	check(epoll_ctl(queue, EPOLL_CTL_ADD, ready[0], &event) == -1 && errno == EEXIST, "a second EPOLL_CTL_ADD");
	check(epoll_ctl(ready[1], EPOLL_CTL_ADD, ready[0], &event) == -1 && errno == EINVAL, "not an epoll");
	check(epoll_ctl(queue, EPOLL_CTL_ADD, 199, &event) == -1 && errno == EBADF, "a closed descriptor");
	file = open("/etc/passwd", O_RDONLY);
	check(epoll_ctl(queue, EPOLL_CTL_ADD, file, &event) == -1 && errno == EPERM, "a file is always ready");
	close(file);
	check(one_event(queue, 0, &found) == 0 && one_event(queue, 20, &found) == 0, "nothing ready");
	check(pthread_create(&helper, NULL, count_later, (void *)(intptr_t)ready[0]) == 0, "a later writer");
	check(one_event(queue, 5000, &found) == 1 && found.events == EPOLLIN && found.data.u64 == 0x1122334455667788,
	      "a wakeup of epoll_wait");
	pthread_join(helper, NULL);
	check(one_event(queue, 0, &found) == 1, "a level stays ready");
	event.events = EPOLLIN | EPOLLOUT | EPOLLET;
	check(epoll_ctl(queue, EPOLL_CTL_MOD, ready[0], &event) == 0, "EPOLL_CTL_MOD");
	check(one_event(queue, 0, &found) == 1 && found.events == (EPOLLIN | EPOLLOUT), "both edges");
	check(one_event(queue, 0, &found) == 0, "an edge is reported once");
	check(eventfd_write(ready[0], 1) == 0 && one_event(queue, 0, &found) == 1 && (found.events & EPOLLIN) != 0,
	      "the next edge without a read");
	event.events = EPOLLIN | EPOLLONESHOT;
	check(epoll_ctl(queue, EPOLL_CTL_MOD, ready[0], &event) == 0 && one_event(queue, 0, &found) == 1 &&
	      one_event(queue, 0, &found) == 0, "EPOLLONESHOT");
	check(epoll_ctl(queue, EPOLL_CTL_MOD, ready[0], &event) == 0 && one_event(queue, 0, &found) == 1, "a rearmed one");
	check(epoll_ctl(queue, EPOLL_CTL_DEL, ready[0], NULL) == 0 &&
	      epoll_ctl(queue, EPOLL_CTL_DEL, ready[0], NULL) == -1 && errno == ENOENT, "EPOLL_CTL_DEL");

	for (i = 0; i < 3; i++) {
		event.events = EPOLLIN;
		event.data.fd = ready[i];
		check(eventfd_write(ready[i], 1) == 0 && epoll_ctl(queue, EPOLL_CTL_ADD, ready[i], &event) == 0, "three ready");
	}
	check(one_event(queue, 0, &found) == 1 && (first = found.data.fd) >= 0 && one_event(queue, 0, &found) == 1 &&
	      found.data.fd != first, "every descriptor has its turn");
	check(epoll_wait(queue, many, 4, 0) == 3, "all at once");
	outer = epoll_create1(0);
	event.data.u32 = 77;
	check(epoll_ctl(outer, EPOLL_CTL_ADD, queue, &event) == 0 && one_event(outer, 1000, &found) == 1 &&
	      found.data.u32 == 77, "an epoll within an epoll");
	for (i = 0; i < 3; i++)
		close(ready[i]);
	check(epoll_wait(queue, many, 4, 0) == 0 && one_event(outer, 0, &found) == 0, "closed descriptors are forgotten");
	close(outer);

	check(pipe(ends) == 0, "a pipe to watch");
	event.events = 0;
	event.data.fd = ends[0];
	check(epoll_ctl(queue, EPOLL_CTL_ADD, ends[0], &event) == 0 && close(ends[1]) == 0 &&
	      one_event(queue, 1000, &found) == 1 && found.events == EPOLLHUP, "EPOLLHUP without asking");
	close(ends[0]);

	sigemptyset(&set);
	sigaddset(&set, SIGUSR2);
	sigaddset(&set, SIGTERM);
	check(sigprocmask(SIG_BLOCK, &set, &old) == 0 && kill(getpid(), SIGTERM) == 0, "blocked signals");
	signals = signalfd(-1, &set, SFD_NONBLOCK | SFD_CLOEXEC);
	check(signals >= 0, "signalfd");
	check(read(signals, &record, sizeof record) == sizeof record && record.ssi_signo == SIGTERM &&
	      record.ssi_pid == (uint32_t)getpid(), "a signal from before");
	check(read(signals, &record, sizeof record) == -1 && errno == EAGAIN, "no more signals");
	event.events = EPOLLIN;
	event.data.fd = signals;
	check(epoll_ctl(queue, EPOLL_CTL_ADD, signals, &event) == 0, "a watched signalfd");
	check(pthread_create(&helper, NULL, signal_later, NULL) == 0, "a later signal");
	check(one_event(queue, 5000, &found) == 1 && found.data.fd == signals, "a signal as an event");
	pthread_join(helper, NULL);
	check(read(signals, &record, sizeof record) == sizeof record && record.ssi_signo == SIGUSR2, "the signal as a record");
	sigdelset(&set, SIGUSR2);
	check(signalfd(signals, &set, 0) == signals && kill(getpid(), SIGUSR2) == 0 &&
	      read(signals, &byte, 1) == -1 && errno == EAGAIN, "a smaller set");
	check(sigpending(&set) == 0 && sigismember(&set, SIGUSR2) == 1, "the other signal is still pending");
	close(signals);
	sigaction(SIGUSR2, &ignored, &before);
	kernel = kqueue();
	EV_SET(&change, SIGUSR2, EVFILT_SIGNAL, EV_ADD, 0, 0, NULL);
	check(kevent(kernel, &change, 1, NULL, 0, NULL) == 0, "EVFILT_SIGNAL");
	check(sigprocmask(SIG_SETMASK, &old, NULL) == 0, "no blocked signals");
	check(pthread_create(&helper, NULL, signal_later, NULL) == 0, "a later ignored signal");
	check(kevent(kernel, NULL, 0, &seen, 1, &(struct timespec){ 5, 0 }) == 1 && seen.ident == SIGUSR2 && seen.data >= 1,
	      "an ignored signal is an event");
	pthread_join(helper, NULL);
	sigaction(SIGUSR2, &before, NULL);
	close(kernel);
	check(epoll_pwait2(queue, &found, 0, &second, NULL) == -1 && errno == EINVAL, "no room for events");
	close(queue);
}

static void through_aliases(int slave)
{
	struct stat own, seen;
	char name[32];
	int again, terminal;

	check(open("/dev/tty", O_RDWR) == -1 && errno == ENXIO, "no controlling terminal yet");
	check(ioctl(slave, TIOCSCTTY, 0) == 0, "a controlling terminal");
	terminal = open("/dev/tty", O_RDWR);
	check(terminal >= 0 && isatty(terminal) && fstat(slave, &own) == 0 && fstat(terminal, &seen) == 0 &&
	      own.st_rdev == seen.st_rdev && own.st_ino == seen.st_ino, "/dev/tty");
	close(terminal);
	check(access("/dev/tty", R_OK) == 0 && setuid(1001) == 0, "another user of the terminal");
	terminal = open("/dev/tty", O_WRONLY);
	check(terminal >= 0 && write(terminal, "alias\n", 6) == 6, "/dev/tty of a session of another user");
	snprintf(name, sizeof name, "/dev/fd/%d", terminal);
	again = open(name, O_WRONLY | O_CLOEXEC);
	check(again >= 0 && again != terminal && (fcntl(again, F_GETFD) & FD_CLOEXEC) != 0, "/dev/fd");
	check(open(name, O_RDONLY) == -1 && errno == EACCES, "no reading through a write end");
	_exit(0);
}

static void device_aliases(void)
{
	struct stat by_name, by_number;
	int master, slave, status, full;
	char text[32] = { 0 };
	pid_t child;

	check(stat("/dev/stdout", &by_name) == 0 && fstat(1, &by_number) == 0 && by_name.st_ino == by_number.st_ino &&
	      by_name.st_dev == by_number.st_dev, "/dev/stdout");
	check(access("/dev/stderr", F_OK) == 0 && access("/dev/fd/177", F_OK) == -1 && errno == ENOENT, "/dev/stderr");
	full = open("/dev/full", O_RDWR);
	check(full >= 0 && write(full, "x", 1) == -1 && errno == ENOSPC && read(full, text, 4) == 4 && text[0] == 0,
	      "/dev/full");
	close(full);
	check(openpty(&master, &slave, NULL, NULL, NULL) == 0, "a terminal for a session");
	if ((child = fork()) == 0) {
		close(master);
		setsid();
		through_aliases(slave);
	}
	check(read(master, text, sizeof text) >= 5 && memcmp(text, "alias", 5) == 0, "text through /dev/tty");
	check(waitpid(child, &status, 0) == child && status == 0, "a session with /dev/tty");
	close(master);
	close(slave);
}

static sigjmp_buf trapped;

static void on_trap(int number)
{
	siglongjmp(trapped, number);
}

static void newest_functions(void)
{
	static volatile double zero;
	struct sched_param param = { 0 };
	posix_spawnattr_t attributes;
	pthread_mutexattr_t mutex;
	pid_t child;
	char *const arguments[] = { "true", NULL };
	int policy = 0, before, status;
	DIR *directory;

	check(acospi(-1) == 1 && asinpi(1) == 0.5 && atanpi(1) == 0.25 && atan2pi(-1, 0) == -0.5 && acospif(0) == 0.5f,
	      "arcs in half turns");
	check(exp2m1(3) == 7 && log2p1(7) == 3 && log10p1(99) == 2 && fabs(exp10m1(1e-10) - 2.302585093259e-10) < 1e-20 &&
	      logp1(0) == 0 && fabs(exp2m1(-0.5) + 0.29289321881345248) < 1e-15, "powers less one");
	check(pown(-2, 3) == -8 && pown(2, -1) == 0.5 && powr(4, 0.5) == 2 && isnan(powr(-1, 2)) && isnan(powr(0, 0)) &&
	      rootn(27, 3) == 3 && rootn(-32, 5) == -2 && isnan(rootn(-4, 2)) && rsqrt(4) == 0.5, "powers and roots");
	check(compoundn(0.5, 2) == 2.25 && fabs(compoundn(1e-9, 1000000000) - 2.718281827) < 1e-8 &&
	      isnan(compoundn(-2, 2)), "compoundn");
	check(fmaximum_mag(-3, 2) == -3 && fminimum_mag(-3, 2) == 2 && isnan(fmaximum_mag(NAN, 1)) &&
	      fmaximum_mag_num(NAN, 1) == 1 && fminimum_magf(-1, 1) == -1, "extremes by magnitude");

	before = fegetexcept();
	if (feenableexcept(FE_DIVBYZERO) != -1) {
		signal(SIGFPE, on_trap);
		check(before == 0 && fegetexcept() == FE_DIVBYZERO, "feenableexcept");
		status = sigsetjmp(trapped, 1);
		if (status == 0) {
			zero = 1 / zero;
			raise(SIGURG);
		}
		check(status == SIGFPE || runs_without_traps(), "a trapped division");
		signal(SIGFPE, SIG_DFL);
		check(fedisableexcept(FE_ALL_EXCEPT) != -1, "fedisableexcept");
		feclearexcept(FE_ALL_EXCEPT);
	}
	check(fegetexcept() == 0, "no traps");

	check(posix_spawnattr_init(&attributes) == 0 && posix_spawnattr_getschedpolicy(&attributes, &policy) == 0 &&
	      policy == SCHED_OTHER && posix_spawnattr_setschedparam(&attributes, &param) == 0 &&
	      posix_spawnattr_setflags(&attributes, POSIX_SPAWN_SETSCHEDULER | POSIX_SPAWN_SETSCHEDPARAM) == 0 &&
	      posix_spawn(&child, "/bin/true", NULL, &attributes, arguments, environ) == 0 &&
	      waitpid(child, &status, 0) == child && status == 0, "a program with usual scheduling");
	check(posix_spawnattr_setschedpolicy(&attributes, SCHED_FIFO) == 0 &&
	      posix_spawn(&child, "/bin/true", NULL, &attributes, arguments, environ) == EPERM, "real time is refused");
	check(pthread_mutexattr_init(&mutex) == 0 && pthread_mutexattr_setprioceiling(&mutex, 1) == EINVAL,
	      "no ceilings without a protocol");
	check(strcmp(sys_signame[SIGHUP], "HUP") == 0 && strcmp(sys_siglist[SIGKILL], strsignal(SIGKILL)) == 0,
	      "names of signals");
	directory = opendir("/etc");
	check(directory != NULL && (status = fdclosedir(directory)) >= 0 && fcntl(status, F_GETFD) != -1, "fdclosedir");
	close(status);
	check(fmtmsg(MM_PRINT, "hxlibc:test", MM_INFO, "a message", "read it", "hxlibc:1") == MM_OK &&
	      fmtmsg(MM_PRINT, NULL, 9, NULL, NULL, NULL) == MM_NOTOK, "fmtmsg");
}

static int started_from(int fd, char *const arguments[])
{
	int status;
	pid_t child = fork();

	if (child == 0) {
		fexecve(fd, arguments, environ);
		_exit(errno == EACCES ? 100 : 101);
	}
	return waitpid(child, &status, 0) == child && WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}

static void program_descriptors(void)
{
	static const char script[] = "#!/bin/sh\nexit 7\n";
	char name[] = "/tmp/program.XXXXXX";
	char *failing[] = { "false", NULL }, *running[] = { "script", NULL };
	struct stat found;
	int fd, directory;

	fd = open("/bin/false", O_EXEC | O_CLOEXEC);
	check(fd >= 0 && (fcntl(fd, F_GETFL) & O_EXEC) != 0 && read(fd, name, 1) == -1 && errno == EBADF, "O_EXEC");
	check(started_from(fd, failing) == 1, "fexecve");
	close(fd);
	fd = open("/bin/false", O_RDONLY);
	check(started_from(fd, failing) == 1, "fexecve of a file open for reading");
	close(fd);
	fd = mkstemp(name);
	check(fd >= 0 && write(fd, script, sizeof script - 1) == sizeof script - 1, "a script");
	check(started_from(fd, running) == 100, "not an executable file");
	check(open(name, O_EXEC) == -1 && errno == EACCES, "O_EXEC without a permission");
	check(fchmod(fd, 0700) == 0 && close(fd) == 0 && (fd = open(name, O_RDONLY)) >= 0 && unlink(name) == 0,
	      "an executable without a name");
	check(started_from(fd, running) == 7, "fexecve of a script");
	close(fd);
	check(started_from(fd, running) == 101, "fexecve of nothing");
	fd = open("/tmp/moving", O_CREAT | O_WRONLY, 0600);
	check(fd >= 0 && close(fd) == 0 && link("/tmp/moving", "/tmp/standing") == 0, "two names");
	check(renameat2(AT_FDCWD, "/tmp/moving", AT_FDCWD, "/tmp/standing", RENAME_NOREPLACE) == -1 && errno == EEXIST,
	      "RENAME_NOREPLACE keeps the target");
	check(unlink("/tmp/standing") == 0 &&
	      renameat2(AT_FDCWD, "/tmp/moving", AT_FDCWD, "/tmp/standing", RENAME_NOREPLACE) == 0 &&
	      unlink("/tmp/standing") == 0, "RENAME_NOREPLACE moves");
	check(renameat2(AT_FDCWD, "/tmp/x", AT_FDCWD, "/tmp/y", 0x80) == -1 && errno == EINVAL, "unknown flags");
	directory = open("/bin", O_SEARCH);
	check(directory >= 0 && fstatat(directory, "false", &found, 0) == 0 && S_ISREG(found.st_mode), "O_SEARCH");
	close(directory);
}

static void dead_readers(void)
{
	enum { READERS = 40 };
	int ends[2], i, status, born;
	pid_t readers[READERS];
	char seen[8] = "";

	check(pipe(ends) == 0, "a pipe with many readers");
	for (born = 0; born < READERS; born++) {
		readers[born] = fork();
		if (readers[born] == 0) {
			char byte;
			_exit(read(ends[0], &byte, 1) != 1);
		}
		if (readers[born] < 0)
			break;
	}
	check(born == READERS, "fork readers");
	usleep(200000);
	for (i = 0; i < born; i++)
		check(kill(readers[i], SIGKILL) == 0 && waitpid(readers[i], &status, 0) == readers[i] && WIFSIGNALED(status),
		      "kill the reader");
	check(write(ends[1], "alive", 5) == 5, "write for the living");
	check(read(ends[0], seen, 5) == 5 && strcmp(seen, "alive") == 0, "dead readers take nothing");
	close(ends[0]);
	close(ends[1]);
}

static void sealed_memory(void)
{
	int plain, sealed, page = getpagesize();
	char *shared, byte = 'x';

	plain = memfd_create("plain", MFD_CLOEXEC);
	check(plain >= 0 && fcntl(plain, F_GET_SEALS) == F_SEAL_SEAL && fcntl(plain, F_ADD_SEALS, F_SEAL_GROW) == -1 &&
	      errno == EPERM, "memory without seals");
	close(plain);
	sealed = memfd_create("sealed", MFD_CLOEXEC | MFD_ALLOW_SEALING);
	check(sealed >= 0 && fcntl(sealed, F_GET_SEALS) == 0 && ftruncate(sealed, 2 * page) == 0, "sealable memory");
	check(fcntl(sealed, F_ADD_SEALS, F_SEAL_SHRINK) == 0 && ftruncate(sealed, page) == -1 && errno == EPERM &&
	      ftruncate(sealed, 3 * page) == 0, "F_SEAL_SHRINK");
	check(fcntl(sealed, F_ADD_SEALS, F_SEAL_GROW) == 0 && ftruncate(sealed, 4 * page) == -1 && errno == EPERM &&
	      pwrite(sealed, &byte, 1, 3 * page) == -1 && errno == EPERM && pwrite(sealed, &byte, 1, 0) == 1, "F_SEAL_GROW");
	shared = mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_SHARED, sealed, 0);
	check(shared != MAP_FAILED && (shared[1] = 'y') == 'y', "a writable mapping");
	check(fcntl(sealed, F_ADD_SEALS, F_SEAL_WRITE) == -1 && errno == EBUSY, "memory somebody writes to");
	munmap(shared, page);
	check(fcntl(sealed, F_ADD_SEALS, F_SEAL_WRITE | F_SEAL_SEAL) == 0, "F_SEAL_WRITE");
	check(pwrite(sealed, &byte, 1, 0) == -1 && errno == EPERM &&
	      mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_SHARED, sealed, 0) == MAP_FAILED && errno == EPERM,
	      "no writes to sealed memory");
	shared = mmap(NULL, page, PROT_READ, MAP_SHARED, sealed, 0);
	check(shared != MAP_FAILED && shared[0] == 'x' && shared[1] == 'y', "sealed memory can be read");
	munmap(shared, page);
	check(fcntl(sealed, F_GET_SEALS) == (F_SEAL_SEAL | F_SEAL_SHRINK | F_SEAL_GROW | F_SEAL_WRITE), "F_GET_SEALS");
	close(sealed);
}

static void kindness(void)
{
	pid_t kind, plain, child;
	long kind_us, plain_us;
	int start[2], status;

	check(getpriority(PRIO_PROCESS, 0) == 0 && getpriority(PRIO_PGRP, 0) == 0, "usual niceness");
	check(setpriority(PRIO_PROCESS, 999999, 1) == -1 && errno == ESRCH, "niceness of nobody");
	if ((child = fork()) == 0) {
		check(setpriority(PRIO_PROCESS, 0, 7) == 0, "setpriority");
		if ((child = fork()) == 0)
			_exit(getpriority(PRIO_PROCESS, 0));
		check(waitpid(child, &status, 0) == child && WEXITSTATUS(status) == 7, "inherited niceness");
		check(setuid(1001) == 0 && nice(1) == 8, "a user can be kinder");
		check(setpriority(PRIO_PROCESS, 0, 2) == -1 && errno == EACCES, "a user cannot be less kind");
		check(nice(-1) == -1 && errno == EPERM, "a refused nice");
		check(setpriority(PRIO_PROCESS, 1, 5) == -1 && errno == EPERM, "niceness of another user");
		_exit(0);
	}
	check(waitpid(child, &status, 0) == child && status == 0, "changes of niceness");
	check(pipe(start) == 0, "pipe");
	if ((kind = fork()) == 0) {
		close(start[1]);
		spin_on_first_cpu(10, start[0]);
	}
	if ((plain = fork()) == 0) {
		close(start[1]);
		spin_on_first_cpu(0, start[0]);
	}
	close(start[0]);
	usleep(100000);
	close(start[1]);
	check(usleep(1000000) == 0, "a sleep of a whole second");
	kind_us = spent_us(kind);
	plain_us = spent_us(plain);
	printf("  niceness 10 got %ld us, niceness 0 got %ld us\n", kind_us, plain_us);
	check(kind_us > 0 && plain_us > kind_us * 3, "less time for the kind");
}

static void fair_shares(void)
{
	struct flock range = { .l_type = F_WRLCK, .l_whence = SEEK_SET, .l_len = 1 };
	int file, held = 0, terminals = 0, status;
	pid_t child;

	file = open("/tmp/hxlibc-shares", O_RDWR | O_CREAT | O_TRUNC, 0666);
	check(file >= 0, "a file for many locks");
	if ((child = fork()) == 0) {
		check(setuid(1001) == 0, "setuid");
		while (held < 4096) {
			range.l_start = held * 2;
			if (fcntl(file, F_SETLK, &range) == -1)
				break;
			held++;
		}
		check(held >= 256 && held < 4096 && errno == ENOLCK, "locks of one user");
		while (terminals < 64 && posix_openpt(O_RDWR | O_NOCTTY) >= 0)
			terminals++;
		check(terminals >= 8 && terminals < 64, "terminals of one user");
		check(kill(getppid(), 0) == -1 && errno == EPERM, "the parent belongs to root");
		raise(SIGSTOP);
		_exit(0);
	}
	check(waitpid(child, &status, WUNTRACED) == child && WIFSTOPPED(status), "a greedy user");
	range.l_start = 1000001;
	check(fcntl(file, F_SETLK, &range) == 0, "a lock for the superuser");
	status = posix_openpt(O_RDWR | O_NOCTTY);
	check(status >= 0 && close(status) == 0, "a terminal for the superuser");
	check(kill(child, SIGCONT) == 0 && waitpid(child, &status, 0) == child && status == 0, "the greedy user ends");
	close(file);
	unlink("/tmp/hxlibc-shares");
}

static void added_functions(void)
{
	process_lines();
	adopted_helpers();
	familiar_helpers();
	pledges();
	network_interfaces();
	echo_requests();
	limited_processes();
	reserved_ports();
	check(sysconf(_SC_CLK_TCK) == 100 && sysconf(_SC_HOST_NAME_MAX) == 255 && sysconf(_SC_VERSION) == _POSIX_VERSION &&
	      sysconf(_SC_NGROUPS_MAX) == NGROUPS_MAX && sysconf(_SC_THREAD_KEYS_MAX) == PTHREAD_KEYS_MAX, "sysconf");
	errno = 0;
	check(sysconf(_SC_RTSIG_MAX) == 0 && sysconf(_SC_AIO_MAX) == -1 && errno == 0, "sysconf without a limit");
	check(sysconf(9999) == -1 && errno == EINVAL, "sysconf of an unknown name");
	signals_for_any_thread();
	shared_waiting();
	counted_input();
	watched_files();
	nested_queues();
	wide_complex_numbers();
	more_mathematics();
	raw_directories();
	reentrant_databases();
	kindness();
	interest_lists();
	device_aliases();
	newest_functions();
	sealed_memory();
	dead_readers();
	program_descriptors();
	fair_shares();
	name_resolver();
}

static void small_additions(void)
{
	sigset_t a, b, both;
	char name[32], bytes[8] = "", *made;
	char16_t high = 0, low = 0;
	struct iovec parts[2] = { { name, 2 }, { name + 2, 3 } };
	int number = 0, dir, fd;

	check(sighold(SIGUSR1) == 0 && raise(SIGUSR1) == 0 && sigpending(&a) == 0 && sigismember(&a, SIGUSR1) == 1,
	      "sighold");
	check(sigignore(SIGUSR1) == 0 && sigrelse(SIGUSR1) == 0, "sigignore and sigrelse");
	check(sigset(SIGUSR1, SIG_DFL) == SIG_IGN, "sigset returns the old action");
	sigemptyset(&a);
	sigaddset(&a, SIGINT);
	sigaddset(&a, SIGHUP);
	sigemptyset(&b);
	check(sigisemptyset(&b) == 1, "sigisemptyset");
	sigaddset(&b, SIGHUP);
	check(sigandset(&both, &a, &b) == 0 && sigismember(&both, SIGHUP) == 1 && sigismember(&both, SIGINT) == 0,
	      "sigandset");
	check(sig2str(SIGTERM, name) == 0 && strcmp(name, "TERM") == 0 && str2sig("TERM", &number) == 0 &&
	      number == SIGTERM && str2sig("NONE", &number) == -1, "sig2str and str2sig");

	setlocale(LC_ALL, "C.UTF-8");
	mbstate_t state = { 0 };

	check(mbrtoc16(&high, "\xf0\x9f\x98\x80", 4, &state) == 4 && mbrtoc16(&low, "", 1, &state) == (size_t)-3 &&
	      high == 0xd83d && low == 0xde00, "mbrtoc16 splits a pair");
	check(c16rtomb(bytes, high, &state) == 0 && c16rtomb(bytes, low, &state) == 4 &&
	      strcmp(bytes, "\xf0\x9f\x98\x80") == 0, "c16rtomb joins a pair");
	setlocale(LC_ALL, "C");

	mkdir("/tmp/more", 0755);
	dir = open("/tmp/more", O_RDONLY | O_DIRECTORY);
	check(mkdirat(dir, "a", 0755) == 0 && renameat(dir, "a", dir, "b") == 0 && access("/tmp/more/b", F_OK) == 0,
	      "mkdirat and renameat");
	fd = openat(dir, "f", O_CREAT | O_RDWR, 0644);
	memcpy(name, "abcde", 5);
	check(pwritev(fd, parts, 2, 3) == 5 && lseek(fd, 0, SEEK_CUR) == 0, "pwritev");
	memset(name, 0, 5);
	check(preadv(fd, parts, 2, 3) == 5 && memcmp(name, "abcde", 5) == 0, "preadv");
	close(fd);
	unlinkat(dir, "f", 0);
	unlinkat(dir, "b", AT_REMOVEDIR);
	close(dir);
	rmdir("/tmp/more");
	made = tempnam(NULL, "hx");
	check(made != NULL && strncmp(made, "/tmp/hx", 7) == 0 && access(made, F_OK) != 0, "tempnam");
	free(made);
}

static int long_check(int argc, char **argv)
{
	const char *long_value = getenv("LONG");
	size_t total = 0;
	int i, status;
	pid_t child;

	for (i = 2; i < argc; i++)
		total += strspn(argv[i], "a");
	if (total != 150000 || long_value == NULL || strlen(long_value) != 40000)
		return 1;
	child = fork();
	if (child == 0)
		_exit(strlen(argv[2]) == 50000 && strlen(getenv("LONG")) == 40000 ? 0 : 1);
	return waitpid(child, &status, 0) != child || status != 0;
}

static int run_file(const char *path, char *const *argv, char *const *envp, char *out, size_t size)
{
	int fds[2], status;
	size_t used = 0;
	ssize_t n;
	pid_t child;

	pipe(fds);
	child = fork();
	if (child == 0) {
		dup2(fds[1], 1);
		close(fds[0]);
		close(fds[1]);
		if (envp != NULL)
			execve(path, argv, envp);
		else
			execvp(path, argv);
		_exit(100 + errno);
	}
	close(fds[1]);
	while (used < size - 1 && (n = read(fds[0], out + used, size - 1 - used)) > 0)
		used += (size_t)n;
	out[used] = 0;
	close(fds[0]);
	return waitpid(child, &status, 0) == child && WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}

static void put_script(const char *path, const char *text)
{
	int fd = open(path, O_CREAT | O_TRUNC | O_WRONLY, 0755);

	write(fd, text, strlen(text));
	close(fd);
}

static void very_long_paths(void)
{
	static char path[PATH_MAX + 64], moved[PATH_MAX], real[PATH_MAX], target[8];
	struct stat st;
	size_t base, i;
	char *argv[] = { "run", NULL }, *envp[] = { NULL }, out[16];

	check(PATH_MAX == 1024 && pathconf("/", _PC_PATH_MAX) == PATH_MAX, "PATH_MAX");
	strcpy(path, "/tmp/long");
	mkdir(path, 0755);
	base = strlen(path);
	for (i = 0; i < 18; i++) {
		strcat(path, "/");
		memset(path + strlen(path), 'a' + (int)i, 48);
		check(mkdir(path, 0755) == 0, "a deep directory");
	}
	strcat(path, "/file");
	put_script(path, "#!/bin/sh\necho far\n");
	check(stat(path, &st) == 0 && st.st_size == 19 && access(path, X_OK) == 0 && chmod(path, 0700) == 0, "a file with a very long path");
	check(run_file(path, argv, envp, out, sizeof out) == 0 && strcmp(out, "far\n") == 0, "a program with a very long path");
	strcpy(moved, path);
	strcat(moved, ".new");
	check(rename(path, moved) == 0 && link(moved, path) == 0 && unlink(moved) == 0, "rename and link very long paths");
	check(symlink("file", moved) == 0 && readlink(moved, target, sizeof target) == 4 && realpath(moved, real) != NULL &&
	      strcmp(real, path) == 0 && unlink(moved) == 0, "links with very long paths");
	unlink(path);
	path[strlen(path) - 5] = 0;
	check(chdir(path) == 0 && getcwd(real, sizeof real) != NULL && strcmp(real, path) == 0 && chdir("/") == 0,
	      "a very long working directory");
	while (strlen(path) > base) {
		check(rmdir(path) == 0, "remove a deep directory");
		*strrchr(path, '/') = 0;
	}
	rmdir(path);
	memset(path, 'x', sizeof path - 1);
	check(open(path, O_RDONLY) == -1 && errno == ENAMETOOLONG, "a path beyond PATH_MAX");
	path[300] = 0;
	check(open(path, O_RDONLY) == -1 && errno == ENAMETOOLONG, "a name beyond NAME_MAX");
}

static void starting_programs(void)
{
	static char argument[50001], variable[40006], huge[300000], out[256];
	char deep[256] = "/tmp/deep";
	char *long_argv[] = { "hxlibc-test", "long-check", argument, argument, argument, NULL };
	char *long_env[] = { variable, NULL };
	char *huge_argv[] = { "hxlibc-test", huge, NULL };
	char *script_argv[] = { "script", "one two", "\xff", NULL };
	int i;

	memset(argument, 'a', sizeof argument - 1);
	memset(variable, 'b', sizeof variable - 1);
	memcpy(variable, "LONG=", 5);
	memset(huge, 'c', sizeof huge - 1);
	check(sysconf(_SC_ARG_MAX) >= 200000, "ARG_MAX is large");
	check(run_file(SELF, long_argv, long_env, out, sizeof out) == 0, "150 kB of arguments reach a program");
	check(run_file(SELF, huge_argv, long_env, out, sizeof out) == 100 + E2BIG, "too many arguments are refused");

	put_script("/tmp/script", "#!/bin/sh -e\necho \"$0|$1|$#\"\n");
	check(run_file("/tmp/script", script_argv, long_env, out, sizeof out) == 0 &&
	      strcmp(out, "/tmp/script|one two|2\n") == 0, "execve runs a script through its interpreter");
	put_script("/tmp/script", "echo plain $#\n");
	check(run_file("/tmp/script", script_argv, long_env, out, sizeof out) == 100 + ENOEXEC,
	      "execve refuses text without an interpreter");
	check(run_file("/tmp/script", script_argv, NULL, out, sizeof out) == 0 && strcmp(out, "plain 2\n") == 0,
	      "execvp gives plain text to the shell");
	put_script("/tmp/script", "#!/tmp/script\n");
	check(run_file("/tmp/script", script_argv, long_env, out, sizeof out) == 100 + ENOEXEC,
	      "a script may not interpret itself");
	put_script("/tmp/script", "#!/bin/missing\n");
	check(run_file("/tmp/script", script_argv, long_env, out, sizeof out) == 100 + ENOENT, "a missing interpreter");
	unlink("/tmp/script");

	mkdir(deep, 0755);
	for (i = 0; i < 5; i++) {
		strcat(deep, "/a-long-directory-name-number-x");
		mkdir(deep, 0755);
	}
	strcat(deep, "/run");
	put_script(deep, "#!/bin/sh\necho deep\n");
	check(run_file(deep, script_argv, long_env, out, sizeof out) == 0 && strcmp(out, "deep\n") == 0,
	      "a program with a long path");
	very_long_paths();
	check(nftw("/tmp/deep", visit_file, 8, FTW_PHYS | FTW_DEPTH) == 0, "the deep tree is removed");
}

static ucontext_t main_context, side_context, last_context;
static int switched;

static void beside(int a, int b, int c, int d)
{
	double kept = a * 0.5;

	switched = a * 1000 + b * 100 + c * 10 + d;
	swapcontext(&side_context, &main_context);
	switched = kept == 0.5 ? 7 : 8;
}

static void switching_contexts(void)
{
	static char stack[65536] __attribute__((aligned(16)));
	volatile int passes = 0;
	sigset_t blocked, now;

	check(getcontext(&last_context) == 0, "getcontext succeeds");
	passes++;
	if (passes < 3)
		setcontext(&last_context);
	check(passes == 3, "setcontext returns to getcontext");

	getcontext(&side_context);
	side_context.uc_stack.ss_sp = stack;
	side_context.uc_stack.ss_size = sizeof stack;
	side_context.uc_link = &main_context;
	sigemptyset(&side_context.uc_sigmask);
	sigaddset(&side_context.uc_sigmask, SIGUSR2);
	makecontext(&side_context, (void (*)(void))beside, 4, 1, 2, 3, 4);
	check(swapcontext(&main_context, &side_context) == 0 && switched == 1234, "makecontext passes arguments");
	sigprocmask(SIG_BLOCK, NULL, &now);
	check(!sigismember(&now, SIGUSR2), "the mask belongs to a context");
	check(swapcontext(&main_context, &side_context) == 0 && switched == 7, "the link is followed at the end");
	makecontext(&side_context, (void (*)(void))beside, 100);
	check(setcontext(&side_context) == -1 && errno == EINVAL, "too many arguments");
	sigemptyset(&blocked);
	sigprocmask(SIG_SETMASK, &blocked, NULL);
}

static void system_additions(void)
{
	struct sched_param param = { 0 };
	struct timespec resolution;
	struct ether_addr *ether;
	struct if_nameindex *interfaces;
	struct in_addr address;
	struct pidfh *pidfile;
	char text[64], *header;
	void *modes;
	long block;
	int from, to, fds[2], length;
	pid_t other = 0;
	off_t sent = 0, at = 1;
	uid_t uid;
	gid_t gid;

	errno = 0;
	check(getpriority(PRIO_PROCESS, 0) == 0 && errno == 0 && setpriority(PRIO_PROCESS, 0, 0) == 0, "priority");
	check(getpriority(9, 0) == -1 && errno == EINVAL && setpriority(9, 0, 0) == -1 && errno == EINVAL,
	      "refused priorities");
	check(sched_getscheduler(0) == SCHED_OTHER && sched_getparam(0, &param) == 0 &&
	      sched_setscheduler(0, SCHED_FIFO, &param) == -1 && errno == EPERM, "scheduling policy");
	check(timespec_getres(&resolution, TIME_UTC) == TIME_UTC && resolution.tv_nsec > 0, "timespec_getres");

	check(strcmp(hstrerror(HOST_NOT_FOUND), "Unknown host") == 0, "hstrerror");
	check(inet_network("10.1") == 0x0a01 && inet_network("1.2.3.4.5") == INADDR_NONE, "inet_network");
	address = inet_makeaddr(0x7f, 1);
	check(strcmp(inet_ntoa(address), "127.0.0.1") == 0 && inet_netof(address) == 0x7f && inet_lnaof(address) == 1,
	      "address parts");
	ether = ether_aton("0:1b:C:d0:ff:9");
	check(ether != NULL && strcmp(ether_ntoa(ether), "00:1b:0c:d0:ff:09") == 0 && ether_aton("1:2:3") == NULL,
	      "ethernet addresses");
	interfaces = if_nameindex();
	check(interfaces != NULL, "if_nameindex");
	if_freenameindex(interfaces);

	modes = setmode("u=rwx,go=u-w,+t");
	check(modes != NULL && getmode(modes, 0) == 01755, "symbolic modes");
	freemode(modes);
	modes = setmode("a+X");
	check(getmode(modes, 0644) == 0644 && getmode(modes, 0744) == 0755 && getmode(modes, S_IFDIR | 0600) == (S_IFDIR | 0711),
	      "conditional execute");
	freemode(modes);
	modes = setmode("0640");
	check(getmode(modes, 0777) == 0640 && setmode("u?r") == NULL && errno == EINVAL, "octal modes");
	freemode(modes);
	setenv("BLOCKSIZE", "1K", 1);
	header = getbsize(&length, &block);
	check(strcmp(header, "1K-blocks") == 0 && length == 9 && block == 1024, "getbsize");
	unsetenv("BLOCKSIZE");

	check(strcmp(user_from_uid(0, 0), "root") == 0 && strcmp(user_from_uid(54321, 0), "54321") == 0 &&
	      user_from_uid(54321, 1) == NULL, "user_from_uid");
	check(uid_from_user("root", &uid) == 0 && uid == 0 && uid_from_user("nobody-here", &uid) == -1, "uid_from_user");
	check(group_from_gid(0, 0) != NULL && gid_from_group(group_from_gid(0, 0), &gid) == 0 && gid == 0, "group names");
	setusershell();
	header = getusershell();
	check(header != NULL && header[0] == '/', "getusershell");
	endusershell();

	pidfile = pidfile_open("/tmp/test.pid", 0600, &other);
	check(pidfile != NULL && pidfile_write(pidfile) == 0 && pidfile_open("/tmp/test.pid", 0600, &other) == NULL &&
	      errno == EEXIST && other == getpid(), "a pid file has one owner");
	check(pidfile_remove(pidfile) == 0 && access("/tmp/test.pid", F_OK) == -1, "the pid file is removed");

	from = open("/tmp/from", O_RDWR | O_CREAT | O_TRUNC, 0600);
	to = open("/tmp/to", O_RDWR | O_CREAT | O_TRUNC, 0600);
	write(from, "0123456789", 10);
	check(copy_file_range(from, &at, to, NULL, 4, 0) == 4 && at == 5 && pread(to, text, sizeof text, 0) == 4 &&
	      memcmp(text, "1234", 4) == 0, "copy_file_range");
	socketpair(AF_UNIX, SOCK_STREAM, 0, fds);
	check(sendfile(from, fds[0], 2, 0, NULL, &sent, 0) == 0 && sent == 8 && read(fds[1], text, sizeof text) == 8 &&
	      memcmp(text, "23456789", 8) == 0 && sockatmark(fds[1]) == 0, "sendfile");
	check(ftok("/tmp/from", 'A') == ftok("/tmp/from", 'A') && ftok("/tmp/from", 'A') != ftok("/tmp/to", 'A') &&
	      ftok("/tmp/none", 'A') == -1, "ftok");
	close(from);
	close(to);
	close(fds[0]);
	close(fds[1]);
	unlink("/tmp/from");
	unlink("/tmp/to");
	check(fabs(exp10(3) - 1000) < 1e-9 && significand(12) == 1.5 && finite(1) && !finite(INFINITY), "math names");
	check((char *)rawmemchr("abc", 'c') - (char *)rawmemchr("abc", 'c') == 0 && getdomainname(text, sizeof text) == 0 &&
	      text[0] == 0, "rawmemchr and getdomainname");
}

static void exit_events(void)
{
	struct timespec none = { 0, 0 }, long_time = { 10, 0 };
	struct kevent change, got;
	int kq = kqueue(), status;
	pid_t child = fork();

	if (child == 0) {
		usleep(50000);
		_exit(5);
	}
	EV_SET(&change, child, EVFILT_PROC, EV_ADD, NOTE_EXIT, 0, (void *)0x77);
	check(kevent(kq, &change, 1, &got, 1, &none) == 0, "the watched process still runs");
	check(kevent(kq, NULL, 0, &got, 1, &long_time) == 1 && got.filter == EVFILT_PROC && got.ident == (uintptr_t)child &&
	      (got.fflags & NOTE_EXIT) != 0 && got.udata == (void *)0x77 && WIFEXITED((int)got.data) &&
	      WEXITSTATUS((int)got.data) == 5, "kqueue reports the end of a process");
	check(kevent(kq, NULL, 0, &got, 1, &none) == 0, "the end is reported once");
	check(waitpid(child, &status, 0) == child && WEXITSTATUS(status) == 5, "the child is still there to wait for");
	check(kevent(kq, &change, 1, NULL, 0, NULL) == -1 && errno == ESRCH, "a missing process");
	close(kq);
}

static volatile sig_atomic_t queued_value, queued_code, queued_sender;

static void queued(int number, siginfo_t *info, void *context)
{
	(void)number;
	(void)context;
	queued_value = info->si_value.sival_int;
	queued_code = info->si_code;
	queued_sender = info->si_pid;
}

static void queued_signals(void)
{
	struct sigaction act = { .sa_sigaction = queued, .sa_flags = SA_SIGINFO }, old;
	union sigval value = { .sival_int = 4321 };
	pid_t child, parent = getpid();
	int status;

	sigaction(SIGUSR1, &act, &old);
	check(sigqueue(parent, SIGUSR1, value) == 0 && queued_value == 4321 && queued_code == SI_QUEUE &&
	      queued_sender == parent, "sigqueue to itself");
	queued_value = 0;
	child = fork();
	if (child == 0) {
		value.sival_int = 77;
		_exit(sigqueue(parent, SIGUSR1, value) == 0 ? 0 : 1);
	}
	while (waitpid(child, &status, 0) == -1 && errno == EINTR)
		;
	for (int i = 0; i < 100 && queued_value == 0; i++)
		usleep(10000);
	check(status == 0 && queued_value == 77 && queued_code == SI_QUEUE && queued_sender == child,
	      "sigqueue carries a value between processes");
	check(sigqueue(parent, 999, value) == -1 && errno == EINVAL, "sigqueue refuses bad signals");
	check(kill(-1, 0) == 0, "kill(-1) finds other processes");
	sigaction(SIGUSR1, &old, NULL);
}

static void quiet_alarm(int number)
{
	(void)number;
}

static once_flag c11_once = ONCE_FLAG_INIT;
static int c11_runs, c11_destroyed, c11_turns;
static mtx_t c11_mutex;
static cnd_t c11_cond;
static tss_t c11_key;

static void c11_first(void)
{
	c11_runs++;
}

static void c11_destroy(void *value)
{
	c11_destroyed += *(int *)value;
}

static int c11_worker(void *argument)
{
	static int weight = 5;

	call_once(&c11_once, c11_first);
	tss_set(c11_key, &weight);
	mtx_lock(&c11_mutex);
	c11_turns++;
	cnd_signal(&c11_cond);
	mtx_unlock(&c11_mutex);
	return *(int *)argument + 1;
}

static void c11_threads(void)
{
	struct timespec soon;
	thrd_t threads[3];
	mtx_t nested;
	int i, result, input = 40, good = 0;

	check(mtx_init(&c11_mutex, mtx_plain) == thrd_success && cnd_init(&c11_cond) == thrd_success &&
	      tss_create(&c11_key, c11_destroy) == thrd_success, "C11 objects");
	mtx_lock(&c11_mutex);
	check(mtx_trylock(&c11_mutex) == thrd_busy, "a held C11 mutex");
	for (i = 0; i < 3; i++)
		check(thrd_create(&threads[i], c11_worker, &input) == thrd_success, "thrd_create");
	while (c11_turns < 3)
		cnd_wait(&c11_cond, &c11_mutex);
	clock_gettime(CLOCK_REALTIME, &soon);
	soon.tv_nsec = (soon.tv_nsec + 20000000) % 1000000000;
	soon.tv_sec += soon.tv_nsec < 20000000;
	check(cnd_timedwait(&c11_cond, &c11_mutex, &soon) == thrd_timedout, "cnd_timedwait");
	mtx_unlock(&c11_mutex);
	for (i = 0; i < 3; i++)
		good += thrd_join(threads[i], &result) == thrd_success && result == 41;
	check(good == 3 && c11_runs == 1 && c11_destroyed == 15, "C11 threads, once and thread storage");
	check(mtx_init(&nested, mtx_plain | mtx_recursive) == thrd_success && mtx_lock(&nested) == thrd_success &&
	      mtx_lock(&nested) == thrd_success && mtx_unlock(&nested) == thrd_success &&
	      mtx_unlock(&nested) == thrd_success, "a recursive C11 mutex");
	check(thrd_sleep(&(struct timespec){ .tv_nsec = 1000000 }, NULL) == 0, "thrd_sleep");
	tss_delete(c11_key);
	cnd_destroy(&c11_cond);
	mtx_destroy(&c11_mutex);
}

static volatile sig_atomic_t aio_signal_value;
static atomic_int aio_called;

static void aio_done(int number, siginfo_t *info, void *context)
{
	(void)number;
	(void)context;
	aio_signal_value = info->si_value.sival_int;
}

static void aio_call(union sigval value)
{
	atomic_store(&aio_called, value.sival_int);
}

static void asynchronous_io(void)
{
	struct sigaction act = { .sa_sigaction = aio_done, .sa_flags = SA_SIGINFO }, old;
	struct timespec limit = { 5, 0 }, instant = { 0, 0 };
	char first[4] = "abc", second[4] = "def", got[7] = "";
	struct aiocb one = { 0 }, two = { 0 }, idle = { 0 };
	struct aiocb *list[] = { &one, NULL, &two };
	const struct aiocb *wait[] = { &one };
	int fd = open("/tmp/aio", O_CREAT | O_TRUNC | O_RDWR | O_SYNC, 0600), p[2], i;

	check(fd >= 0 && (fcntl(fd, F_GETFL) & O_SYNC) != 0, "O_SYNC is kept");
	one.aio_fildes = two.aio_fildes = fd;
	one.aio_buf = first;
	two.aio_buf = second;
	one.aio_nbytes = two.aio_nbytes = two.aio_offset = 3;
	one.aio_lio_opcode = two.aio_lio_opcode = LIO_WRITE;
	check(lio_listio(LIO_WAIT, list, 3, NULL) == 0 && aio_return(&one) == 3 && aio_return(&two) == 3,
	      "lio_listio writes");
	one.aio_offset = 0;
	one.aio_nbytes = 6;
	one.aio_buf = got;
	sigaction(SIGUSR2, &act, &old);
	one.aio_sigevent.sigev_notify = SIGEV_SIGNAL;
	one.aio_sigevent.sigev_signo = SIGUSR2;
	one.aio_sigevent.sigev_value.sival_int = 66;
	check(aio_read(&one) == 0, "aio_read");
	while (aio_error(&one) == EINPROGRESS)
		aio_suspend(wait, 1, &limit);
	check(aio_error(&one) == 0 && aio_return(&one) == 6 && strcmp(got, "abcdef") == 0, "aio_suspend and aio_return");
	for (i = 0; i < 200 && aio_signal_value == 0; i++)
		usleep(5000);
	check(aio_signal_value == 66, "a signal reports the end");
	sigaction(SIGUSR2, &old, NULL);
	two.aio_sigevent.sigev_notify = SIGEV_THREAD;
	two.aio_sigevent.sigev_notify_function = aio_call;
	two.aio_sigevent.sigev_value.sival_int = 88;
	check(aio_fsync(O_SYNC, &two) == 0, "aio_fsync");
	for (i = 0; i < 200 && atomic_load(&aio_called) == 0; i++)
		usleep(5000);
	check(atomic_load(&aio_called) == 88 && aio_error(&two) == 0, "a thread reports the end");
	check(aio_cancel(fd, NULL) == AIO_ALLDONE, "nothing left to cancel");

	one = (struct aiocb){ .aio_fildes = fd, .aio_buf = got, .aio_nbytes = 6, .aio_offset = -1 };
	check(aio_read(&one) == -1 && errno == EINVAL, "aio_read refuses a negative offset");
	idle.aio_fildes = 999;
	check(aio_read(&idle) == -1 && errno == EBADF, "aio_read refuses a closed descriptor");
	pipe(p);
	idle = (struct aiocb){ .aio_fildes = p[0], .aio_buf = got, .aio_nbytes = 1 };
	check(aio_read(&idle) == 0, "aio_read on a pipe is accepted");
	wait[0] = &idle;
	while (aio_error(&idle) == EINPROGRESS)
		aio_suspend(wait, 1, &instant);
	check(aio_error(&idle) == ESPIPE && aio_return(&idle) == -1 && errno == ESPIPE, "its failure is reported");
	close(p[0]);
	close(p[1]);
	close(fd);
	unlink("/tmp/aio");
}

static void put_word(unsigned char **at, unsigned value, int big)
{
	int i;

	for (i = 0; i < 4; i++)
		*(*at)++ = (unsigned char)(value >> 8 * (big ? 3 - i : i));
}

static void make_messages(const char *path, int big)
{
	static const struct {
		const char *text;
		size_t length;
	} texts[] = {
		{ "", 0 }, { "%d file\0%d files", 15 }, { "hello", 5 },
		{ "Content-Type: text/plain; charset=UTF-8\nPlural-Forms: nplurals=3; plural=n%10==1 && n%100!=11 ? 0 : "
		  "n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2;\n", 0 },
		{ "%d файл\0%d файли\0%d файлів", 0 }, { "привіт", 0 },
	};
	unsigned char data[1024], *at = data;
	size_t lengths[6], offset = 28 + 6 * 8, i;
	int fd = open(path, O_CREAT | O_TRUNC | O_WRONLY, 0644);

	for (i = 0; i < 6; i++)
		lengths[i] = i == 4 ? sizeof("%d файл\0%d файли\0%d файлів") - 1 : texts[i].length ? texts[i].length : strlen(texts[i].text);
	put_word(&at, 0x950412de, big);
	put_word(&at, 0, big);
	put_word(&at, 3, big);
	put_word(&at, 28, big);
	put_word(&at, 28 + 24, big);
	put_word(&at, 0, big);
	put_word(&at, 28 + 48, big);
	for (i = 0; i < 6; i++) {
		put_word(&at, (unsigned)lengths[i], big);
		put_word(&at, (unsigned)offset, big);
		offset += lengths[i] + 1;
	}
	for (i = 0; i < 6; i++) {
		memcpy(at, texts[i].text, lengths[i]);
		at += lengths[i];
		*at++ = 0;
	}
	write(fd, data, (size_t)(at - data));
	close(fd);
}

static void make_catalog(const char *path)
{
	unsigned char data[128], *at = data;
	int fd = open(path, O_CREAT | O_TRUNC | O_WRONLY, 0644);
	static const unsigned words[] = { 0xff88ff89, 1, 12 + 24 + 11, 12, 36, 2, 2, 0, 1, 5, 0, 7, 4, 6 };
	size_t i;

	for (i = 0; i < sizeof words / sizeof *words; i++)
		put_word(&at, words[i], 1);
	memcpy(at, "first\0last\0", 11);
	at += 11;
	write(fd, data, (size_t)(at - data));
	close(fd);
}

static void translated_messages(void)
{
	nl_catd catalog;

	mkdir("/tmp/nls", 0755);
	mkdir("/tmp/nls/uk", 0755);
	mkdir("/tmp/nls/uk/LC_MESSAGES", 0755);
	make_messages("/tmp/nls/uk/LC_MESSAGES/tool.mo", 0);
	make_messages("/tmp/nls/uk/LC_MESSAGES/other.mo", 1);
	check(strcmp(gettext("hello"), "hello") == 0, "gettext without a catalog");
	check(setlocale(LC_ALL, "uk_UA.UTF-8") != NULL, "a Ukrainian locale");
	check(strcmp(bindtextdomain("tool", "/tmp/nls"), "/tmp/nls") == 0 && bindtextdomain("other", "/tmp/nls") != NULL &&
	      strcmp(textdomain("tool"), "tool") == 0 && strcmp(textdomain(NULL), "tool") == 0, "text domains");
	check(strcmp(gettext("hello"), "привіт") == 0 && strcmp(dgettext("other", "hello"), "привіт") == 0,
	      "gettext translates");
	check(strcmp(gettext("missing"), "missing") == 0, "an untranslated message");
	check(strcmp(ngettext("%d file", "%d files", 21), "%d файл") == 0 &&
	      strcmp(ngettext("%d file", "%d files", 3), "%d файли") == 0 &&
	      strcmp(ngettext("%d file", "%d files", 11), "%d файлів") == 0 &&
	      strcmp(dngettext("absent", "one", "many", 1), "one") == 0 &&
	      strcmp(dngettext("absent", "one", "many", 2), "many") == 0, "plural forms");
	setlocale(LC_ALL, "C");
	check(strcmp(gettext("hello"), "hello") == 0, "the C locale is not translated");
	locale_t uk = newlocale(LC_ALL_MASK, "uk_UA.UTF-8", (locale_t)0);
	check(uk != (locale_t)0 && strcmp(gettext_l("hello", uk), "привіт") == 0 &&
	      strcmp(dgettext_l("other", "hello", uk), "привіт") == 0 &&
	      strcmp(ngettext_l("%d file", "%d files", 3, uk), "%d файли") == 0 &&
	      strcmp(gettext("hello"), "hello") == 0, "gettext with a locale");
	uselocale(uk);
	check(strcmp(gettext("hello"), "привіт") == 0, "gettext follows the locale of the thread");
	uselocale(LC_GLOBAL_LOCALE);
	locale_t mixed = newlocale(LC_MESSAGES_MASK, "C", uk);
	check(mixed != (locale_t)0 && strcmp(getlocalename_l(LC_MESSAGES, mixed), "C") == 0 &&
	      strcmp(getlocalename_l(LC_CTYPE, mixed), "uk_UA.UTF-8") == 0 &&
	      strcmp(getlocalename_l(LC_CTYPE, LC_GLOBAL_LOCALE), "C") == 0, "locale names");
	freelocale(mixed);
	freelocale(uk);
	textdomain("");

	make_catalog("/tmp/nls/tool.cat");
	catalog = catopen("/tmp/nls/tool.cat", NL_CAT_LOCALE);
	check(catalog != (nl_catd)-1 && strcmp(catgets(catalog, 2, 1, "?"), "first") == 0 &&
	      strcmp(catgets(catalog, 2, 7, "?"), "last") == 0 && strcmp(catgets(catalog, 2, 3, "?"), "?") == 0 &&
	      catclose(catalog) == 0, "a message catalog");
	setenv("NLSPATH", "/tmp/nls/%N.cat", 1);
	catalog = catopen("tool", NL_CAT_LOCALE);
	check(catalog != (nl_catd)-1 && catclose(catalog) == 0, "NLSPATH");
	unsetenv("NLSPATH");
	check(catopen("nowhere", 0) == (nl_catd)-1 && errno == ENOENT, "a missing catalog");
	unlink("/tmp/nls/tool.cat");
	unlink("/tmp/nls/uk/LC_MESSAGES/tool.mo");
	unlink("/tmp/nls/uk/LC_MESSAGES/other.mo");
	rmdir("/tmp/nls/uk/LC_MESSAGES");
	rmdir("/tmp/nls/uk");
	rmdir("/tmp/nls");
}

struct queued_item {
	int value;
	TAILQ_ENTRY(queued_item) both;
	LIST_ENTRY(queued_item) list;
	STAILQ_ENTRY(queued_item) tail;
	SLIST_ENTRY(queued_item) single;
};
TAILQ_HEAD(both_head, queued_item);
LIST_HEAD(list_head, queued_item);
STAILQ_HEAD(tail_head, queued_item);
SLIST_HEAD(single_head, queued_item);

static void queue_macros(void)
{
	struct both_head both = TAILQ_HEAD_INITIALIZER(both);
	struct list_head list = LIST_HEAD_INITIALIZER(list);
	struct tail_head tail = STAILQ_HEAD_INITIALIZER(tail);
	struct single_head single = SLIST_HEAD_INITIALIZER(single);
	struct queued_item items[4], *item, *next;
	int i, forward = 0, backward = 0, listed = 0, tailed = 0, singles = 0;

	for (i = 0; i < 4; i++) {
		items[i].value = i + 1;
		TAILQ_INSERT_TAIL(&both, &items[i], both);
		LIST_INSERT_HEAD(&list, &items[i], list);
		STAILQ_INSERT_TAIL(&tail, &items[i], tail);
		SLIST_INSERT_HEAD(&single, &items[i], single);
	}
	TAILQ_REMOVE(&both, &items[1], both);
	TAILQ_INSERT_BEFORE(&items[0], &items[1], both);
	LIST_REMOVE(&items[2], list);
	STAILQ_REMOVE(&tail, &items[3], queued_item, tail);
	STAILQ_INSERT_TAIL(&tail, &items[3], tail);
	SLIST_REMOVE(&single, &items[1], queued_item, single);
	TAILQ_FOREACH(item, &both, both)
		forward = forward * 10 + item->value;
	TAILQ_FOREACH_REVERSE(item, &both, both_head, both)
		backward = backward * 10 + item->value;
	LIST_FOREACH_SAFE(item, &list, list, next)
		listed = listed * 10 + item->value;
	STAILQ_FOREACH(item, &tail, tail)
		tailed = tailed * 10 + item->value;
	SLIST_FOREACH(item, &single, single)
		singles = singles * 10 + item->value;
	check(forward == 2134 && backward == 4312 && listed == 421 && tailed == 1234 && singles == 431 &&
	      STAILQ_LAST(&tail, queued_item, tail) == &items[3], "sys/queue.h");
}

static void visible_text(void)
{
	char out[64], back[64];

	check(strvis(out, "a\tb\n\001\\", VIS_WHITE | VIS_CSTYLE) == 11 && strcmp(out, "a\\tb\\n\\^A\\\\") == 0, "strvis");
	check(strunvis(back, out) == 6 && strcmp(back, "a\tb\n\001\\") == 0, "strunvis");
	check(strvis(out, "\377 x", VIS_OCTAL) == 6 && strcmp(out, "\\377 x") == 0, "octal strvis");
	check(strnvis(out, 4, "abcd", 0) == -1 && errno == ENOSPC && strunvis(back, "\\q") == -1, "vis refuses");
}

static void named_pipes(void)
{
	const char *path = "/tmp/fifo";
	struct pollfd entry;
	struct sigaction act = { .sa_handler = quiet_alarm }, old;
	struct stat st;
	char buf[8];
	int reader, writer, other, status;
	pid_t child;

	check(mkfifo(path, 0640) == 0 && stat(path, &st) == 0 && S_ISFIFO(st.st_mode) && (st.st_mode & 0777) == 0640,
	      "mkfifo makes a FIFO");
	check(mkfifo(path, 0600) == -1 && errno == EEXIST, "mkfifo refuses an existing name");
	check(open(path, O_WRONLY | O_NONBLOCK) == -1 && errno == ENXIO, "a writer without a reader");

	reader = open(path, O_RDONLY | O_NONBLOCK);
	check(reader >= 0 && read(reader, buf, sizeof buf) == 0, "a FIFO without writers is empty");
	entry = (struct pollfd){ .fd = reader, .events = POLLIN };
	check(poll(&entry, 1, 0) == 0, "no hangup before the first writer");
	writer = open(path, O_WRONLY | O_NONBLOCK);
	other = open(path, O_WRONLY);
	check(writer >= 0 && other >= 0 && read(reader, buf, sizeof buf) == -1 && errno == EAGAIN, "two writers open");
	check(write(writer, "one", 3) == 3 && close(writer) == 0 && read(reader, buf, sizeof buf) == 3, "data arrives");
	check(read(reader, buf, sizeof buf) == -1 && errno == EAGAIN, "one writer is left");
	check(fstat(other, &st) == 0 && S_ISFIFO(st.st_mode) && lseek(other, 0, SEEK_SET) == -1 && errno == ESPIPE,
	      "a FIFO is not seekable");
	close(other);
	check(poll(&entry, 1, 0) == 1 && (entry.revents & POLLHUP) != 0 && read(reader, buf, sizeof buf) == 0,
	      "the last writer hangs up");
	close(reader);

	child = fork();
	if (child == 0) {
		writer = open(path, O_WRONLY);
		_exit(writer >= 0 && write(writer, "hello", 5) == 5 ? 0 : 1);
	}
	reader = open(path, O_RDONLY);
	check(reader >= 0 && read(reader, buf, sizeof buf) == 5 && memcmp(buf, "hello", 5) == 0 &&
	      read(reader, buf, sizeof buf) == 0, "opening waits for the other side");
	check(waitpid(child, &status, 0) == child && status == 0, "the writer finished");
	close(reader);

	reader = open(path, O_RDWR);
	check(reader >= 0 && write(reader, "x", 1) == 1 && read(reader, buf, 1) == 1, "one descriptor for both ends");
	close(reader);

	sigaction(SIGALRM, &act, &old);
	alarm(1);
	check(open(path, O_RDONLY) == -1 && errno == EINTR, "a signal interrupts the wait");
	sigaction(SIGALRM, &old, NULL);
	check(unlink(path) == 0 && mknod(path, S_IFIFO | 0600, 0) == 0 && unlink(path) == 0, "mknod makes a FIFO");
	check(mknod(path, S_IFCHR | 0600, makedev(1, 3)) == -1 && errno == EPERM, "mknod refuses devices");
}

static int fork_steps;
static pthread_mutex_t fork_mutex = PTHREAD_MUTEX_INITIALIZER;

static void before_fork(void)
{
	pthread_mutex_lock(&fork_mutex);
	fork_steps = fork_steps * 10 + 1;
}

static void after_fork_in_parent(void)
{
	fork_steps = fork_steps * 10 + 2;
	pthread_mutex_unlock(&fork_mutex);
}

static void after_fork_in_child(void)
{
	fork_steps = fork_steps * 10 + 3;
	pthread_mutex_unlock(&fork_mutex);
}

static int status_of(pid_t pid)
{
	int status = -1;

	if (pid <= 0 || waitpid(pid, &status, 0) != pid)
		return -1;
	return WIFEXITED(status) ? WEXITSTATUS(status) : 1000 + WTERMSIG(status);
}

static void fork_isolates_memory(void)
{
	static int in_data = 41;
	int on_stack = 7;
	size_t size = 5 << 20;
	unsigned char *heap = malloc(size);
	int *shared = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANON, -1, 0);
	int *private = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
	pid_t pid;

	memset(heap, 0x5a, size);
	*private = 11;
	*shared = 1;
	pid = fork();
	if (pid == 0) {
		int intact = in_data == 41 && on_stack == 7 && *private == 11 && heap[0] == 0x5a && heap[size - 1] == 0x5a;
		char *fresh;

		in_data = 1;
		on_stack = 2;
		*private = 3;
		memset(heap, 0, size);
		*shared = 77;
		fresh = malloc(300000);
		memset(fresh, 1, 300000);
		free(fresh);
		free(heap);
		_exit(intact ? 42 : 1);
	}
	check(status_of(pid) == 42, "a forked child sees the memory of its parent");
	check(in_data == 41 && on_stack == 7 && *private == 11, "a forked child does not change its parent");
	check(heap[0] == 0x5a && heap[size - 1] == 0x5a, "the parent keeps its large allocation");
	check(*shared == 77, "a shared mapping stays shared after fork");
	munmap(shared, 4096);
	munmap(private, 4096);
	free(heap);
}

static void fork_shares_descriptors(void)
{
	char text[32];
	int p[2], file, status;
	pid_t pid, parent = getpid();

	check(pipe(p) == 0, "pipe for fork");
	pid = fork();
	if (pid == 0) {
		close(p[0]);
		dprintf(p[1], "%d", getppid() == parent && getpid() != parent);
		close(p[1]);
		_exit(0);
	}
	close(p[1]);
	memset(text, 0, sizeof text);
	check(read_all(p[0], text, sizeof text) == 1 && text[0] == '1', "a forked child writes to an inherited pipe");
	close(p[0]);
	check(status_of(pid) == 0, "the writer exits");

	file = open("/tmp/fork-offset", O_RDWR | O_CREAT | O_TRUNC, 0600);
	pid = fork();
	if (pid == 0) {
		status = write(file, "abc", 3) == 3 && close(file) == 0 ? 0 : 1;
		_exit(status);
	}
	check(status_of(pid) == 0, "a forked child writes to an inherited file");
	check(lseek(file, 0, SEEK_CUR) == 3, "a file offset is shared after fork");
	check(write(file, "d", 1) == 1, "the parent still owns its descriptor");
	close(file);
	unlink("/tmp/fork-offset");
}

static void fork_survives_a_parent(void)
{
	char text[32];
	int p[2];
	pid_t pid;

	check(pipe(p) == 0, "pipe for a daemon");
	pid = fork();
	if (pid == 0) {
		if (fork() != 0)
			_exit(0);
		usleep(50000);
		_exit(write(p[1], "alive", 5) == 5 ? 0 : 1);
	}
	close(p[1]);
	check(status_of(pid) == 0, "the middle process exits");
	memset(text, 0, sizeof text);
	check(read_all(p[0], text, sizeof text) == 5 && strcmp(text, "alive") == 0,
	      "a grandchild outlives its parent and keeps its files");
	close(p[0]);
}

static volatile sig_atomic_t fork_signals;

static void count_fork_signal(int number)
{
	(void)number;
	fork_signals++;
}

static void fork_keeps_signals(void)
{
	struct sigaction action = { .sa_handler = count_fork_signal }, old;
	sigset_t blocked, empty, before;
	pid_t pid;

	sigemptyset(&action.sa_mask);
	sigemptyset(&empty);
	sigemptyset(&blocked);
	sigaddset(&blocked, SIGUSR1);
	sigaction(SIGUSR1, &action, &old);
	sigprocmask(SIG_BLOCK, &blocked, &before);
	pid = fork();
	if (pid == 0) {
		alarm(5);
		while (fork_signals == 0)
			sigsuspend(&empty);
		_exit(9);
	}
	check(kill(pid, SIGUSR1) == 0, "signal a forked child");
	check(status_of(pid) == 9, "a forked child keeps handlers and the mask");
	sigprocmask(SIG_SETMASK, &before, NULL);
	pid = fork();
	if (pid == 0) {
		raise(SIGUSR1);
		_exit(fork_signals == 1 ? 8 : 1);
	}
	check(status_of(pid) == 8 && fork_signals == 0, "signals of a child stay in the child");
	sigaction(SIGUSR1, &old, NULL);
	pid = fork();
	if (pid == 0) {
		pause();
		_exit(1);
	}
	check(kill(pid, SIGTERM) == 0 && status_of(pid) == 1000 + SIGTERM, "a forked child dies from SIGTERM");
}

static pid_t forked_in_handler;

static void fork_in_handler(int number)
{
	(void)number;
	forked_in_handler = fork();
}

static void fork_works_in_a_handler(void)
{
	void (*old)(int) = signal(SIGUSR2, fork_in_handler);

	forked_in_handler = -1;
	kill(getpid(), SIGUSR2);
	if (forked_in_handler == 0)
		_exit(21);
	check(status_of(forked_in_handler) == 21, "fork in a signal handler");
	signal(SIGUSR2, old);
}

static void *fork_and_return(void *unused)
{
	pid_t pid = fork();

	(void)unused;
	return (void *)(long)(pid == 0 ? 0 : status_of(pid));
}

static void *allocate_forever(void *stop)
{
	while (!*(volatile int *)stop)
		free(malloc(64 + rand() % 5000));
	return NULL;
}

static int fork_depth;

static void *fork_nested(void *unused)
{
	pid_t pid;

	(void)unused;
	if (++fork_depth > 3)
		return (void *)4L;
	pid = fork();
	if (pid == 0)
		_exit((int)(long)fork_nested(NULL));
	if (pid == -1)
		printf("hxlibc-test: fork at depth %d: %s\n", fork_depth, strerror(errno));
	return (void *)(long)status_of(pid);
}

static int fork_watched;

static void fork_works_with_threads(void)
{
	pthread_t thread, busy[2];
	void *value = NULL;
	volatile int stop = 0;
	int i, good = 0;

	fork_steps = 0;
	if (!fork_watched)
		check(pthread_atfork(before_fork, after_fork_in_parent, after_fork_in_child) == 0, "pthread_atfork");
	fork_watched = 1;
	pthread_create(&thread, NULL, fork_and_return, NULL);
	pthread_join(thread, &value);
	check(value == (void *)0, "a child forked from a thread exits when the thread function returns");
	check(fork_steps == 12, "atfork handlers run in the parent");
	pthread_create(&busy[0], NULL, allocate_forever, (void *)&stop);
	pthread_create(&busy[1], NULL, allocate_forever, (void *)&stop);
	for (i = 0; i < 10; i++) {
		pid_t pid;

		fork_steps = 0;
		pid = fork();
		if (pid == 0) {
			void *memory = malloc(100000);

			_exit(memory != NULL && fork_steps == 13 ? 5 : 1);
		}
		good += status_of(pid) == 5;
	}
	check(good == 10, "fork while other threads allocate");
	stop = 1;
	pthread_join(busy[0], NULL);
	pthread_join(busy[1], NULL);
	check(fork_nested(NULL) == (void *)4L, "a forked child forks again");
}

static void fork_then_exec(void)
{
	char *argv[] = { SELF, "exit", "7", NULL };
	pid_t pid = vfork();

	if (pid == 0) {
		execve(SELF, argv, environ);
		_exit(127);
	}
	check(status_of(pid) == 7, "vfork and exec");
	fflush(stdout);
	pid = fork();
	if (pid == 0) {
		execl("/bin/none", "none", (char *)NULL);
		_exit(errno == ENOENT ? 127 : 1);
	}
	check(status_of(pid) == 127, "a failed exec returns to the forked child");
}

static void forking(void)
{
	fork_isolates_memory();
	fork_shares_descriptors();
	fork_survives_a_parent();
	fork_keeps_signals();
	fork_works_in_a_handler();
	fork_then_exec();
	fork_works_with_threads();
	check(fails_with(waitpid(-1, NULL, WNOHANG), ECHILD), "no forked children left");
}

static int only(const char *names, int rounds)
{
	static const struct {
		const char *name;
		void (*run)(void);
	} parts[] = {
		{"detached", detached_processes}, {"ends", ends_while_busy}, {"faults", fault_signals}, {"fork", forking},
		{"groups", groups}, {"signals", signals}, {"stops", stops_while_busy}, {"terminal", timed_terminal}, {"polling", polling}, {"alarms", alarms_and_stacks}, {"timers", posix_timers}, {"pty", pseudo_terminal}, {"sockets", unix_sockets}, {"events", event_queues}, {"loading", test_dynamic_loading}, {"contexts", switching_contexts}, {"aio", asynchronous_io}, {"interrupted", interrupted_calls},
		{"clock", settable_clock}, {"sorted", sorted_data}, {"set-id", set_id_files}, {"databases", databases},
		{"details", system_details}, {"longs", long_text}, {"mathematics", long_mathematics}, {"nonblocking", nonblocking}, {"load", busy_machine}, {"costs", costs}, {"loopback", loopback_network}, {"placement", processor_sets}, {"newer", newer_standard}, {"added", added_functions}, {"kindness", kindness}, {"epoll", interest_lists}, {"aliases", device_aliases}, {"newest", newest_functions}, {"seals", sealed_memory}, {"readers", dead_readers}, {"programs", program_descriptors}, {"shares", fair_shares}, {"chroot", changed_root}, {"unveil", veiled_files},
		{"names", compressed_names}, {"guards", stack_guards}, {"units", utf8_units}, {"files", more_files_and_sorting},
	};

	char wanted[256];
	int known = 1;

	announced = 1;
	snprintf(wanted, sizeof(wanted), "%s", names);
	for (char *rest = wanted, *name; (name = strsep(&rest, ",")) != NULL;) {
		size_t i = 0;

		while (i < sizeof parts / sizeof parts[0] && strcmp(parts[i].name, name) != 0)
			i++;
		if (i == sizeof parts / sizeof parts[0]) {
			known = 0;
			continue;
		}
		for (int round = 0; round < rounds && failures == 0; round++) {
			printf("hxlibc-test: %s round %d\n", name, round + 1);
			fflush(stdout);
			parts[i].run();
		}
	}
	return known ? failures != 0 : 2;
}

#define SWAP_WORDS (4096 / sizeof(uint64_t))
#define SWAP_NOISE (SWAP_WORDS / 4)
#define SWAP_THREADS 4
#define SWAP_PASSES 2

static uint64_t *swap_area;
static size_t swap_pages;

static uint64_t swap_mix(uint64_t x)
{
	x ^= x >> 30;
	x *= 0xbf58476d1ce4e5b9u;
	x ^= x >> 27;
	x *= 0x94d049bb133111ebu;
	return x ^ (x >> 31);
}

static uint64_t swap_word(size_t page, size_t word, unsigned pass)
{
	return word < SWAP_NOISE ? swap_mix(page * SWAP_WORDS + word + pass) : page + pass;
}

static void swap_fill(size_t page, unsigned pass)
{
	uint64_t *at = swap_area + page * SWAP_WORDS;
	for (size_t i = 0; i < SWAP_WORDS; i++)
		at[i] = swap_word(page, i, pass);
}

static int swap_holds(size_t page, unsigned pass)
{
	const uint64_t *at = swap_area + page * SWAP_WORDS;
	for (size_t i = 0; i < SWAP_WORDS; i++)
		if (at[i] != swap_word(page, i, pass))
			return 0;
	return 1;
}

static void *swap_worker(void *argument)
{
	size_t first = (size_t)argument;
	for (unsigned pass = 0; pass < SWAP_PASSES; pass++)
		for (size_t page = first; page < swap_pages; page += SWAP_THREADS) {
			if (!swap_holds(page, pass))
				return argument == NULL ? (void *)1 : argument;
			swap_fill(page, pass + 1);
		}
	return NULL;
}

static sigjmp_buf swap_escape;

static void swap_escaped(int number)
{
	siglongjmp(swap_escape, number);
}

static int swap_check(const char *what, int holds)
{
	if (!holds)
		printf("hxlibc-test: swap: %s failed\n", what);
	return holds;
}

static int swap_pressure(size_t mebibytes)
{
	pthread_t threads[SWAP_THREADS];
	struct hxswap_usage usage;
	struct sigaction action = { .sa_handler = swap_escaped };
	int status, good = 1;
	sigaction(SIGSEGV, &action, NULL);
	swap_pages = mebibytes * 256;
	swap_area = malloc(swap_pages * 4096);
	if (!swap_check("malloc", swap_area != NULL))
		return 1;
	for (size_t page = 0; page < swap_pages; page++)
		swap_fill(page, 0);
	good &= swap_check("usage", hxswap_usage(&usage) == 0 && usage.held > 0);
	printf("hxlibc-test: swap: %u MiB away in %u MiB\n", (unsigned)(usage.held >> 20),
	    (unsigned)((usage.memory_used + usage.disk_used) >> 20));
	for (size_t i = 0; i < SWAP_THREADS; i++)
		good &= swap_check("pthread_create", pthread_create(&threads[i], NULL, swap_worker, (void *)i) == 0);
	for (size_t i = 0; i < SWAP_THREADS && good; i++) {
		void *result;
		pthread_join(threads[i], &result);
		good &= swap_check("contents", result == NULL);
	}
	if (sigsetjmp(swap_escape, 1) == 0) {
		*(volatile int *)8 = 1;
		good = swap_check("a wild write", 0);
	}
	for (size_t page = 0; page < swap_pages && good; page += 257)
		good &= swap_check("contents after a signal", swap_holds(page, SWAP_PASSES));
	fflush(stdout);
	pid_t child = fork();
	if (child == 0)
		_exit(swap_holds(swap_pages - 1, SWAP_PASSES) ? 0 : 1);
	if (child > 0)
		good &= swap_check("the child", waitpid(child, &status, 0) == child && status == 0);
	else
		good &= swap_check("a refused fork", errno == ENOMEM || errno == EAGAIN);
	for (size_t page = 0; page < swap_pages && good; page += 129)
		good &= swap_check("contents after fork", swap_holds(page, SWAP_PASSES));
	puts(good ? "hxlibc-test: swap held" : "hxlibc-test: swap failed");
	return !good;
}

int main(int argc, char **argv)
{
	if (argc > 1)
		first_argument = argv[1];
	if (argc == 2 && strcmp(argv[1], "pledged") == 0)
		return open("/etc/passwd", O_RDONLY) == -1 && errno == EPERM ? 7 : 1;
	if (argc == 2 && strcmp(argv[1], "in-cage") == 0)
		return in_cage();
	if (argc == 4 && strcmp(argv[1], "only") == 0)
		return only(argv[2], atoi(argv[3]));
	if (argc >= 2 && strcmp(argv[1], "long-check") == 0)
		return long_check(argc, argv);
	if (argc == 3 && strcmp(argv[1], "tone") == 0)
		return tone(atoi(argv[2]));
	if (argc == 4 && strcmp(argv[1], "net") == 0)
		return network(argv[2], argv[3]);
	if (argc >= 3 && strcmp(argv[1], "exit") == 0)
		return argv[2][0] - '0';
	if (argc == 2 && strcmp(argv[1], "limited") == 0)
		return report_limits();
	if (argc >= 2 && strcmp(argv[1], "print") == 0)
		return print(argc, argv);
	if (argc == 2 && strcmp(argv[1], "upper") == 0)
		return shout();
	if (argc == 2 && strcmp(argv[1], "pwd") == 0)
		return print_directory();
	if (argc == 2 && strcmp(argv[1], "poll-key") == 0)
		return poll_key();
	if (argc == 2 && strcmp(argv[1], "raw") == 0)
		return raw_keys();
	if (argc == 2 && strcmp(argv[1], "catch") == 0)
		return catch_signal();
	if (argc == 2 && strcmp(argv[1], "pause") == 0)
		return await_signal();
	if (argc == 2 && strcmp(argv[1], "signal-parent") == 0)
		return signal_parent();
	if (argc == 2 && strcmp(argv[1], "busy-memory") == 0)
		return busy_with_memory();
	if (argc == 3 && strcmp(argv[1], "stops") == 0) {
		stop_busy_child(atoi(argv[2]));
		return failures != 0;
	}
	if (argc == 2 && strcmp(argv[1], "busy-timer") == 0)
		return busy_with_timer();
	if (argc == 2 && strcmp(argv[1], "abort") == 0)
		abort();
	if (argc == 2 && strcmp(argv[1], "percent-n") == 0)
		return print_count();
	if (argc == 2 && strcmp(argv[1], "probe-locks") == 0)
		return probe_locks();
	if (argc == 2 && strcmp(argv[1], "cross-locks") == 0)
		return cross_locks();
	if (argc == 4 && strcmp(argv[1], "bounded") == 0)
		return write_bounded(argv[2], (size_t)atoi(argv[3]));
	if (argc == 3 && strcmp(argv[1], "misuse-heap") == 0)
		return misuse_heap(argv[2]);
	if (argc == 3 && strcmp(argv[1], "smash") == 0)
		return smash_stack((size_t)atoi(argv[2]));
	if (argc == 3 && strcmp(argv[1], "env") == 0)
		return show_variable(argv[2]);
	if (argc >= 2 && strcmp(argv[1], "argc") == 0)
		return argc;
	if (argc == 2 && strcmp(argv[1], "ukrainian") == 0) {
		say("Привіт, HamixOS! Ґанок, їжак, Є.\n");
		return 0;
	}
	if (argc == 3 && strcmp(argv[1], "swap") == 0)
		return swap_pressure(strtoul(argv[2], NULL, 10));
	if (argc == 2 && strcmp(argv[1], "ids") == 0)
		return show_ids();
	if (argc == 2 && strcmp(argv[1], "drop") == 0)
		return drop_privileges();
	if (argc == 2 && strcmp(argv[1], "main-exit") == 0)
		return main_exits();
	if (argc == 2 && strcmp(argv[1], "spin") == 0)
		return spin();
	if (argc == 2 && strcmp(argv[1], "catch-interrupt") == 0)
		return catch_interrupt();
	if (argc == 2 && strcmp(argv[1], "pid") == 0)
		return print_pid();
	if (argc == 2 && strcmp(argv[1], "tick") == 0)
		return ticking_thread();
	if (argc == 3 && strcmp(argv[1], "exec") == 0 && strcmp(argv[2], "exit7") == 0) {
		execl(SELF, SELF, "exit", "7", (char *)NULL);
		return 3;
	}
	if (argc == 4 && strcmp(argv[1], "mark") == 0)
		return mark(atoi(argv[2]), argv[3]);
	if (argc == 2 && strcmp(argv[1], "inherited") == 0)
		return report_inherited();
	if (argc == 2 && strcmp(argv[1], "exec-inherited") == 0) {
		execl(SELF, SELF, "inherited", (char *)NULL);
		return 3;
	}
	if (argc == 2 && strcmp(argv[1], "exec-mark") == 0) {
		execl(SELF, SELF, "mark", "6", "e", (char *)NULL);
		return 3;
	}
	if (argc == 2 && strcmp(argv[1], "hangup") == 0)
		return hangup_after_stop();
	if (argc == 2 && strcmp(argv[1], "keeper") == 0)
		return keep_stopped_group();
	if (argc == 2 && strcmp(argv[1], "orphan-stop") == 0)
		return orphan_stop();
	if (argc == 2 && strcmp(argv[1], "bg-read") == 0)
		return background_read(0);
	if (argc == 2 && strcmp(argv[1], "bg-read-ignored") == 0)
		return background_read(1);
	if (argc == 2 && strcmp(argv[1], "bg-tcsetattr") == 0)
		return background_control(0);
	if (argc == 2 && strcmp(argv[1], "bg-tcsetattr-ignored") == 0)
		return background_control(1);
	if (argc == 2 && strcmp(argv[1], "bg-write") == 0)
		return background_write();
	if (argc == 3 && strcmp(argv[1], "exec") == 0)
		return replace_self(argv[2]);
	if (argc == 2 && strcmp(argv[1], "execvp") == 0)
		return search_and_replace();
	if (argc == 2 && strcmp(argv[1], "mapped-fault") == 0)
		return write_read_only_page();
	if (argc == 2 && strcmp(argv[1], "shm-writer") == 0)
		return write_shared_object();
	if (argc == 2 && strcmp(argv[1], "shm-truncated") == 0)
		return touch_truncated_object();
	say("hxlibc-test: pid ");
	say_number(getpid());
	say("\nhxlibc-test: errors\n");
	errors();
	say("hxlibc-test: files\n");
	files();
	large_reads();
	say("hxlibc-test: directories\n");
	directories();
	say("hxlibc-test: classes\n");
	classes();
	say("hxlibc-test: vectors\n");
	vectors();
	say("hxlibc-test: system\n");
	system_info();
	say("hxlibc-test: threads\n");
	threads();
	thread_endings();
	mutexes();
	conditions();
	other_locks();
	sorting();
	more_strings();
	options();
	selecting();
	masked_waits();
	say("hxlibc-test: polling\n");
	polling();
	say("hxlibc-test: nonblocking\n");
	nonblocking();
	say("hxlibc-test: spawn attributes\n");
	spawn_attributes();
	say("hxlibc-test: pipes\n");
	pipes();
	say("hxlibc-test: spawning\n");
	spawning();
	inheritance();
	say("hxlibc-test: inherited directories\n");
	inherited_directories();
	say("hxlibc-test: formatting\n");
	formatting();
	printf("hxlibc-test: memory\n");
	memory();
	memory_maps();
	shared_memory();
	printf("hxlibc-test: numbers\n");
	numbers();
	mathematics();
	float_parsing();
	jumps();
	event_queues();
	printf("hxlibc-test: streams\n");
	streams();
	edge_triggered_events();
	peer_identity();
	random_sources();
	link_times();
	memory_streams();
	printf("hxlibc-test: metadata\n");
	metadata();
	symbolic_links();
	printf("hxlibc-test: terminal\n");
	terminal();
	pseudo_terminal();
	writable_root();
	printf("hxlibc-test: time\n");
	times();
	printf("hxlibc-test: environment\n");
	environment();
	printf("hxlibc-test: users\n");
	users();
	printf("hxlibc-test: signals\n");
	signals();
	printf("hxlibc-test: alarms\n");
	alarms_and_stacks();
	printf("hxlibc-test: posix timers\n");
	posix_timers();
	printf("hxlibc-test: scanning\n");
	scanning();
	printf("hxlibc-test: wide text\n");
	wide_text();
	conversions();
	floating_environment();
	stack_protection();
	heap_protection();
	say("hxlibc-test: fortified calls\n");
	fortified_calls();
	say("hxlibc-test: file locks\n");
	file_locks();
	printf("hxlibc-test: portable files\n");
	portable_files();
	printf("hxlibc-test: searching, sorting and walking\n");
	searching();
	sorting_and_numbers();
	custom_streams();
	walking_trees();
	complex_numbers();
	small_additions();
	printf("hxlibc-test: children and shared memory\n");
	child_reports();
	detached_processes();
	sharing_between_processes();
	named_semaphores();
	printf("hxlibc-test: starting programs\n");
	starting_programs();
	printf("hxlibc-test: named pipes\n");
	named_pipes();
	puts("hxlibc-test: C11 threads, asynchronous files and messages");
	c11_threads();
	asynchronous_io();
	translated_messages();
	queue_macros();
	visible_text();
	printf("hxlibc-test: contexts and system functions\n");
	queued_signals();
	exit_events();
	switching_contexts();
	system_additions();
	printf("hxlibc-test: fork\n");
	forking();
	printf("hxlibc-test: resources\n");
	resources();
	printf("hxlibc-test: python support\n");
	python_support();
	printf("hxlibc-test: dynamic loading\n");
	test_dynamic_loading();
	graphics_support();
	cxx_and_mesa_support();
	say("hxlibc-test: local sockets\n");
	unix_sockets();
	message_sockets();
	appending();
	say("hxlibc-test: faults\n");
	fault_signals();
	say("hxlibc-test: timed terminal\n");
	timed_terminal();
	say("hxlibc-test: word expansion\n");
	word_expansion();
	decimal_text();
	say("hxlibc-test: robust locks\n");
	robust_mutexes();
	robust_threads();
	say("hxlibc-test: message queues\n");
	message_queues();
	long_mathematics();
	long_text();
	say("hxlibc-test: interrupted calls\n");
	interrupted_calls();
	say("hxlibc-test: settable clock\n");
	settable_clock();
	say("hxlibc-test: sorted data\n");
	sorted_data();
	say("hxlibc-test: loopback network\n");
	loopback_network();
	say("hxlibc-test: processor sets\n");
	processor_sets();
	newer_standard();
	say("hxlibc-test: added functions\n");
	added_functions();
	say("hxlibc-test: changed root\n");
	changed_root();
	veiled_files();
	compressed_names();
	say("hxlibc-test: stack guards\n");
	stack_guards();
	utf8_units();
	say("hxlibc-test: more files\n");
	more_files_and_sorting();
	say("hxlibc-test: set-id files\n");
	set_id_files();
	say("hxlibc-test: busy machine\n");
	busy_machine();
	say("hxlibc-test: databases\n");
	databases();
	ordered_trees();
	system_details();
	say("hxlibc-test: event counters\n");
	event_counters();
	timer_descriptors();
	shared_segments();
	semaphore_sets();
	typed_messages();
	known_services();
	wide_memory();
	printf("hxlibc-test: regular expressions\n");
	regular_expressions();
	long_options();
	many_stars();
	globbing();
	conformance();
	glibc_and_bsd_agree();
	threads_are_interrupted();
	daemon_without_descriptors();
	dynamic_program();
	hexadecimal_floats();
	printf("hxlibc-test: waiting for signals\n");
	waiting_for_signals();
	printf("hxlibc-test: sound\n");
	sound();
	stream_limit();
	printf("hxlibc-test: networking\n");
	networking();
	printf("hxlibc-test: time zones\n");
	time_zones();
	system_queries();
	fflush(stdout);
	costs();
	atexit(at_exit);
	printf("%s", failures == 0 ? "HXLIBC-TEST: PASS\n" : "HXLIBC-TEST: FAIL\n");
	fprintf(stderr, "hxlibc-test: %d failures\n", failures);
	exit(failures == 0 ? 0 : 1);
}
