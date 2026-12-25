#ifndef _STDIO_H_
#define _STDIO_H_

#include <sys/cdefs.h>
#include <stdarg.h>
#include <sys/types.h>

__BEGIN_DECLS

typedef struct __sFILE FILE;

#define EOF (-1)
#define BUFSIZ 4096
#define _IOFBF 0
#define _IOLBF 1
#define _IONBF 2

#ifndef SEEK_SET
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
#endif

extern FILE *__stdinp;
extern FILE *__stdoutp;
extern FILE *__stderrp;
#define stdin __stdinp
#define stdout __stdoutp
#define stderr __stderrp

#define L_tmpnam 1024
#define FILENAME_MAX 1024
#define FOPEN_MAX 20
#define P_tmpdir "/tmp/"

typedef struct {
	off_t __offset;
} fpos_t;

FILE *fopen(const char *__restrict path, const char *__restrict mode);
FILE *freopen(const char *__restrict path, const char *__restrict mode, FILE *__restrict f);
FILE *tmpfile(void);
FILE *popen(const char *command, const char *mode);
int pclose(FILE *f);
int fgetpos(FILE *__restrict f, fpos_t *__restrict out);
int fsetpos(FILE *f, const fpos_t *at);
void setbuf(FILE *__restrict f, char *__restrict buf);
void setbuffer(FILE *f, char *buf, size_t size);
int setlinebuf(FILE *f);
void flockfile(FILE *f);
int ftrylockfile(FILE *f);
void funlockfile(FILE *f);
int getc_unlocked(FILE *f);
int getchar_unlocked(void);
int putc_unlocked(int c, FILE *f);
int putchar_unlocked(int c);
int scanf(const char *__restrict fmt, ...) __attribute__((format(scanf, 1, 2)));
int fscanf(FILE *__restrict f, const char *__restrict fmt, ...) __attribute__((format(scanf, 2, 3)));
int sscanf(const char *__restrict text, const char *__restrict fmt, ...) __attribute__((format(scanf, 2, 3)));
int vscanf(const char *__restrict fmt, va_list args);
int vfscanf(FILE *__restrict f, const char *__restrict fmt, va_list args);
int vsscanf(const char *__restrict text, const char *__restrict fmt, va_list args);
FILE *fdopen(int fd, const char *mode);
FILE *open_memstream(char **buffer, size_t *size);
int fclose(FILE *f);
int fflush(FILE *f);
int setvbuf(FILE *__restrict f, char *__restrict buf, int mode, size_t size);
size_t fread(void *__restrict data, size_t size, size_t count, FILE *__restrict f);
size_t fwrite(const void *__restrict data, size_t size, size_t count, FILE *__restrict f);
int fgetc(FILE *f);
int getc(FILE *f);
int getchar(void);
int ungetc(int c, FILE *f);
char *fgets(char *__restrict buf, int size, FILE *__restrict f);
ssize_t getdelim(char **__restrict line, size_t *__restrict capacity, int delimiter, FILE *__restrict f);
ssize_t getline(char **__restrict line, size_t *__restrict capacity, FILE *__restrict f);
int fputc(int c, FILE *f);
int putc(int c, FILE *f);
int putchar(int c);
int fputs(const char *__restrict text, FILE *__restrict f);
int puts(const char *text);
int feof(FILE *f);
int ferror(FILE *f);
void clearerr(FILE *f);
int fileno(FILE *f);
int fseek(FILE *f, long offset, int whence);
int fseeko(FILE *f, off_t offset, int whence);
long ftell(FILE *f);
off_t ftello(FILE *f);
void rewind(FILE *f);

int printf(const char *__restrict fmt, ...) __attribute__((format(printf, 1, 2)));
int fprintf(FILE *__restrict f, const char *__restrict fmt, ...) __attribute__((format(printf, 2, 3)));
int dprintf(int fd, const char *__restrict fmt, ...) __attribute__((format(printf, 2, 3)));
int sprintf(char *__restrict buf, const char *__restrict fmt, ...) __attribute__((format(printf, 2, 3)));
int snprintf(char *__restrict buf, size_t size, const char *__restrict fmt, ...) __attribute__((format(printf, 3, 4)));
int asprintf(char **__restrict out, const char *__restrict fmt, ...) __attribute__((format(printf, 2, 3)));
int vprintf(const char *__restrict fmt, va_list args);
int vfprintf(FILE *__restrict f, const char *__restrict fmt, va_list args);
int vdprintf(int fd, const char *__restrict fmt, va_list args);
int vsprintf(char *__restrict buf, const char *__restrict fmt, va_list args);
int vsnprintf(char *__restrict buf, size_t size, const char *__restrict fmt, va_list args);
int vasprintf(char **__restrict out, const char *__restrict fmt, va_list args);

typedef ssize_t cookie_read_function_t(void *cookie, char *buf, size_t size);
typedef ssize_t cookie_write_function_t(void *cookie, const char *buf, size_t size);
typedef int cookie_seek_function_t(void *cookie, off_t *offset, int whence);
typedef int cookie_close_function_t(void *cookie);

typedef struct {
	cookie_read_function_t *read;
	cookie_write_function_t *write;
	cookie_seek_function_t *seek;
	cookie_close_function_t *close;
} cookie_io_functions_t;

FILE *fmemopen(void *__restrict buf, size_t size, const char *__restrict mode);
FILE *fopencookie(void *cookie, const char *mode, cookie_io_functions_t functions);
FILE *funopen(const void *cookie, int (*read)(void *, char *, int), int (*write)(void *, const char *, int),
	      off_t (*seek)(void *, off_t, int), int (*close)(void *));
#define fropen(cookie, read) funopen(cookie, read, 0, 0, 0)
#define fwopen(cookie, write) funopen(cookie, 0, write, 0, 0)
char *fgetln(FILE *f, size_t *length);
int fpurge(FILE *f);
void __fpurge(FILE *f);
size_t __fpending(FILE *f);
int getw(FILE *f);
int putw(int word, FILE *f);
int feof_unlocked(FILE *f);
int ferror_unlocked(FILE *f);
void clearerr_unlocked(FILE *f);
int fileno_unlocked(FILE *f);
int fflush_unlocked(FILE *f);
int fgetc_unlocked(FILE *f);
int fputc_unlocked(int c, FILE *f);
char *fgets_unlocked(char *__restrict buf, int size, FILE *__restrict f);
int fputs_unlocked(const char *__restrict text, FILE *__restrict f);
size_t fread_unlocked(void *__restrict data, size_t size, size_t count, FILE *__restrict f);
size_t fwrite_unlocked(const void *__restrict data, size_t size, size_t count, FILE *__restrict f);

void perror(const char *prefix);
int remove(const char *path);
int rename(const char *from, const char *to);

#define L_ctermid 16
char *ctermid(char *out);
char *tmpnam(char *out);
char *tempnam(const char *directory, const char *prefix);
#define RENAME_NOREPLACE 0x1
int renameat(int from_dir, const char *from, int to_dir, const char *to);
int renameat2(int from_dir, const char *from, int to_dir, const char *to, unsigned int flags);

const char *fmtcheck(const char *suspect, const char *known) __attribute__((__format_arg__(2)));

size_t __fpending(FILE *stream);
void __fpurge(FILE *stream);
int __flbf(FILE *stream);
int __freading(FILE *stream);
int __fwriting(FILE *stream);
char *tmpnam_r(char *out);

__END_DECLS

#include <sys/_fortify_stdio.h>

#endif
