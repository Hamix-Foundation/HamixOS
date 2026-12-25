#ifndef _GLOB_H_
#define _GLOB_H_

#include <sys/cdefs.h>
#include <stddef.h>

__BEGIN_DECLS

typedef struct {
	size_t gl_pathc;
	size_t gl_matchc;
	size_t gl_offs;
	int gl_flags;
	char **gl_pathv;
	int (*gl_errfunc)(const char *path, int error);
} glob_t;

#define GLOB_APPEND 0x0001
#define GLOB_DOOFFS 0x0002
#define GLOB_ERR 0x0004
#define GLOB_MARK 0x0008
#define GLOB_NOCHECK 0x0010
#define GLOB_NOSORT 0x0020
#define GLOB_BRACE 0x0080
#define GLOB_MAGCHAR 0x0100
#define GLOB_NOMAGIC 0x0200
#define GLOB_TILDE 0x0800
#define GLOB_NOESCAPE 0x2000

#define GLOB_NOSPACE (-1)
#define GLOB_ABORTED (-2)
#define GLOB_NOMATCH (-3)
#define GLOB_NOSYS (-4)

int glob(const char *__restrict pattern, int flags, int (*errfunc)(const char *path, int error), glob_t *__restrict out);
void globfree(glob_t *out);

__END_DECLS

#endif
