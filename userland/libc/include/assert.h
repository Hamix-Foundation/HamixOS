#undef assert

#ifdef NDEBUG
#define assert(e) ((void)0)
#else
#define assert(e) ((e) ? (void)0 : __assert(__func__, __FILE__, __LINE__, #e))
#endif

#ifndef _ASSERT_H_
#define _ASSERT_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

#if __STDC_VERSION__ >= 201112L && !defined(__cplusplus)
#define static_assert _Static_assert
#endif

__attribute__((__noreturn__)) void __assert(const char *function, const char *file, int line, const char *expression);

__END_DECLS

#endif
