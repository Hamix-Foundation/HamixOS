#ifndef _SETJMP_H_
#define _SETJMP_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

typedef long jmp_buf[32];
typedef long sigjmp_buf[32];

int setjmp(jmp_buf env) __attribute__((returns_twice));
int _setjmp(jmp_buf env) __attribute__((returns_twice));
int sigsetjmp(sigjmp_buf env, int savemask) __attribute__((returns_twice));
_Noreturn void longjmp(jmp_buf env, int value);
_Noreturn void _longjmp(jmp_buf env, int value);
_Noreturn void siglongjmp(sigjmp_buf env, int value);

__END_DECLS

#endif
