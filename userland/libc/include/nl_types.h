#ifndef _NL_TYPES_H_
#define _NL_TYPES_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

#define NL_SETD 1
#define NL_CAT_LOCALE 1

typedef struct __nl_catalog *nl_catd;
typedef int nl_item;

nl_catd catopen(const char *name, int flag);
char *catgets(nl_catd catalog, int set, int number, const char *fallback) __attribute__((__format_arg__(4)));
int catclose(nl_catd catalog);

__END_DECLS

#endif
