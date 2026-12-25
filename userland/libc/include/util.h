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

pid_t forkpty(int *master, char *name, const struct termios *attributes, const struct winsize *size);

#define FPARSELN_UNESCESC 0x01
#define FPARSELN_UNESCCONT 0x02
#define FPARSELN_UNESCCOMM 0x04
#define FPARSELN_UNESCREST 0x08
#define FPARSELN_UNESCALL 0x0f

char *fparseln(FILE *stream, size_t *length, size_t *lines, const char marks[3], int flags);

__END_DECLS

#endif
