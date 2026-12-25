#ifndef _WORDEXP_H_
#define _WORDEXP_H_

#include <sys/cdefs.h>
#include <stddef.h>

__BEGIN_DECLS

#define WRDE_APPEND 0x1
#define WRDE_DOOFFS 0x2
#define WRDE_NOCMD 0x4
#define WRDE_REUSE 0x8
#define WRDE_SHOWERR 0x10
#define WRDE_UNDEF 0x20

#define WRDE_BADCHAR 1
#define WRDE_BADVAL 2
#define WRDE_CMDSUB 3
#define WRDE_NOSPACE 4
#define WRDE_NOSYS 5
#define WRDE_SYNTAX 6

typedef struct {
    size_t we_wordc;
    char **we_wordv;
    size_t we_offs;
} wordexp_t;

int wordexp(const char *__restrict text, wordexp_t *__restrict out, int flags);
void wordfree(wordexp_t *out);

__END_DECLS

#endif
