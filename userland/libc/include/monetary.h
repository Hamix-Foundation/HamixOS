#ifndef _MONETARY_H_
#define _MONETARY_H_

#include <sys/cdefs.h>
#include <sys/types.h>
#include <sys/_locale_t.h>

__BEGIN_DECLS

ssize_t strfmon(char *__restrict out, size_t size, const char *__restrict format, ...);
ssize_t strfmon_l(char *__restrict out, size_t size, locale_t locale, const char *__restrict format, ...);

__END_DECLS

#endif
