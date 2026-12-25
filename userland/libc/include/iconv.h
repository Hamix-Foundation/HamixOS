#ifndef _ICONV_H_
#define _ICONV_H_

#include <sys/cdefs.h>
#include <stddef.h>

__BEGIN_DECLS

typedef void *iconv_t;

iconv_t iconv_open(const char *to, const char *from);
size_t iconv(iconv_t cd, char **__restrict in, size_t *__restrict in_left, char **__restrict out,
             size_t *__restrict out_left);
int iconv_close(iconv_t cd);

__END_DECLS

#endif
