#ifndef _CRYPT_H
#define _CRYPT_H

#include <sys/cdefs.h>
#include <stddef.h>

__BEGIN_DECLS
char *crypt(const char *key, const char *setting);
__END_DECLS

#endif
