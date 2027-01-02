#ifndef _UTIL_H_
#define _UTIL_H_

#include <sys/cdefs.h>
#include <stdint.h>
#include <stdio.h>
#include <termios.h>

__BEGIN_DECLS

int openpty(int *master, int *slave, char *name, const struct termios *attributes, const struct winsize *size);
int login_tty(int fd);

#define HN_DECIMAL 0x01
#define HN_NOSPACE 0x02
#define HN_B 0x04
#define HN_DIVISOR_1000 0x08
#define HN_IEC_PREFIXES 0x10
#define HN_GETSCALE 0x10
#define HN_AUTOSCALE 0x20

struct pidfh;

int flopen(const char *path, int flags, ...);
int flopenat(int directory, const char *path, int flags, ...);
struct pidfh *pidfile_open(const char *path, mode_t mode, pid_t *other);
int pidfile_write(struct pidfh *file);
int pidfile_close(struct pidfh *file);
int pidfile_remove(struct pidfh *file);
int pidfile_fileno(const struct pidfh *file);
int humanize_number(char *out, size_t size, int64_t number, const char *unit, int scale, int flags);
int expand_number(const char *text, uint64_t *out);

int hxseat_give(uid_t user);
int hxseat_shell(pid_t process);

#define HXSLOT_MENU 0
#define HXSLOT_KERNEL 1
#define HXSLOT_INITRD 2

int hxslot_active(void);
int hxslot_switch(void);
int64_t hxslot_capacity(int part);
ssize_t hxslot_read(int part, void *out, size_t size, off_t offset);
ssize_t hxslot_write(int part, const void *data, size_t size, off_t offset);
int hxslot_finish(int part, off_t length);
ssize_t hxslot_lock_read(int keyhole, void *out, size_t size);
int hxslot_lock_write(int keyhole, const void *lock, size_t size);
int hxslot_lock_forget(void);

struct hxswap_usage {
	uint64_t held;
	uint64_t memory_used;
	uint64_t memory_limit;
	uint64_t disk_used;
	uint64_t disk_limit;
};

int hxswap_usage(struct hxswap_usage *out);
int hxswap_create(uint64_t mebibytes);
int64_t hxswap_room(void);

pid_t forkpty(int *master, char *name, const struct termios *attributes, const struct winsize *size);

#define FPARSELN_UNESCESC 0x01
#define FPARSELN_UNESCCONT 0x02
#define FPARSELN_UNESCCOMM 0x04
#define FPARSELN_UNESCREST 0x08
#define FPARSELN_UNESCALL 0x0f

char *fparseln(FILE *stream, size_t *length, size_t *lines, const char marks[3], int flags);

__END_DECLS

#endif
