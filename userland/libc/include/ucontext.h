#ifndef _UCONTEXT_H
#define _UCONTEXT_H

#include <signal.h>

__BEGIN_DECLS

typedef struct {
	unsigned long __registers[26];
} mcontext_t;

typedef struct __ucontext {
	mcontext_t uc_mcontext;
	unsigned long __mask_saved;
	sigset_t uc_sigmask;
	unsigned long __spare[3];
	stack_t uc_stack;
	struct __ucontext *uc_link;
	int uc_flags;
	unsigned long __arguments[12];
} ucontext_t;

int getcontext(ucontext_t *context) __attribute__((returns_twice));
int setcontext(const ucontext_t *context);
void makecontext(ucontext_t *context, void (*function)(void), int count, ...);
int swapcontext(ucontext_t *__restrict current, const ucontext_t *__restrict next);

__END_DECLS

#endif
