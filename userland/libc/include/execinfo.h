#ifndef _EXECINFO_H_
#define _EXECINFO_H_

#include <sys/cdefs.h>
#include <stddef.h>

__BEGIN_DECLS

int backtrace(void **addresses, int room);
char **backtrace_symbols(void *const *addresses, size_t count);
int backtrace_symbols_fd(void *const *addresses, size_t count, int fd);

__END_DECLS

#endif
