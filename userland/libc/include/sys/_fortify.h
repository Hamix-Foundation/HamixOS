#ifndef _SYS__FORTIFY_H_
#define _SYS__FORTIFY_H_

#include <sys/cdefs.h>
#include <stddef.h>

#if !defined(__cplusplus) && defined(__clang__) && defined(__OPTIMIZE__) && \
	(!defined(_FORTIFY_SOURCE) || _FORTIFY_SOURCE > 0)
#define __FORTIFIED 1

_Noreturn void __chk_fail(void);

#define __UNKNOWN_ROOM ((size_t)-1)
#define __FORTIFY static __inline__ __attribute__((__always_inline__, __overloadable__, __unused__))
#define __FORTIFY_VARIADIC static __inline__ __attribute__((__overloadable__, __unused__))
#define __MEMORY __attribute__((__pass_dynamic_object_size__(0)))
#define __TEXT __attribute__((__pass_dynamic_object_size__(1)))
#define __MEMORY_ROOM(p) __builtin_dynamic_object_size(p, 0)
#define __TEXT_ROOM(p) __builtin_dynamic_object_size(p, 1)
#define __UNCHECKED(function) (&function)
#define __REQUIRE(fits)                              \
	do {                                         \
		if (__builtin_expect(!(fits), 0))    \
			__chk_fail();                \
	} while (0)
#endif

#endif
