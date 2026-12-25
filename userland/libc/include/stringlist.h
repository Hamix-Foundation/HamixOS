#ifndef _STRINGLIST_H_
#define _STRINGLIST_H_

#include <sys/cdefs.h>
#include <stddef.h>

__BEGIN_DECLS

typedef struct _stringlist {
	char **sl_str;
	size_t sl_max;
	size_t sl_cur;
} StringList;

StringList *sl_init(void);
int sl_add(StringList *list, char *text);
char *sl_find(StringList *list, const char *text);
void sl_free(StringList *list, int each);

__END_DECLS

#endif
