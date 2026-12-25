#ifndef _FNMATCH_H_
#define _FNMATCH_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

#define FNM_NOMATCH 1
#define FNM_NOESCAPE 0x01
#define FNM_PATHNAME 0x02
#define FNM_PERIOD 0x04
#define FNM_LEADING_DIR 0x08
#define FNM_CASEFOLD 0x10
#define FNM_IGNORECASE FNM_CASEFOLD
#define FNM_FILE_NAME FNM_PATHNAME

int fnmatch(const char *pattern, const char *name, int flags);

__END_DECLS

#endif
