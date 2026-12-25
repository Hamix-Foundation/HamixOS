#ifndef _ERR_H_
#define _ERR_H_

#include <sys/cdefs.h>
#include <stdarg.h>

__BEGIN_DECLS

_Noreturn void err(int status, const char *fmt, ...) __attribute__((format(printf, 2, 3)));
_Noreturn void errx(int status, const char *fmt, ...) __attribute__((format(printf, 2, 3)));
_Noreturn void errc(int status, int code, const char *fmt, ...) __attribute__((format(printf, 3, 4)));
_Noreturn void verr(int status, const char *fmt, va_list args);
_Noreturn void verrx(int status, const char *fmt, va_list args);
_Noreturn void verrc(int status, int code, const char *fmt, va_list args);
void warn(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
void warnx(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
void warnc(int code, const char *fmt, ...) __attribute__((format(printf, 2, 3)));
void vwarn(const char *fmt, va_list args);
void vwarnx(const char *fmt, va_list args);
void vwarnc(int code, const char *fmt, va_list args);

__END_DECLS

#endif
