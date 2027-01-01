#ifndef _ERROR_H_
#define _ERROR_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

extern unsigned error_message_count;
extern _Bool error_one_per_line;
extern void (*error_print_progname)(void);

void error(int status, int code, const char *fmt, ...) __attribute__((format(printf, 3, 4)));
void error_at_line(int status, int code, const char *file, unsigned line, const char *fmt, ...)
	__attribute__((format(printf, 5, 6)));

__END_DECLS

#endif
