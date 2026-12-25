#ifndef _STRINGS_H_
#define _STRINGS_H_

#include <sys/cdefs.h>
#include <stddef.h>
#include <sys/_locale_t.h>

__BEGIN_DECLS

int strcasecmp(const char *a, const char *b);
int strncasecmp(const char *a, const char *b, size_t limit);
int bcmp(const void *a, const void *b, size_t n);
void bcopy(const void *src, void *dst, size_t n);
void bzero(void *dst, size_t n);
void explicit_bzero(void *dst, size_t n);
int ffs(int n);
int ffsl(long n);
int ffsll(long long n);
int fls(int n);
int flsl(long n);
int flsll(long long n);
char *index(const char *text, int c);
char *rindex(const char *text, int c);

int strcasecmp_l(const char *a, const char *b, locale_t locale);
int strncasecmp_l(const char *a, const char *b, size_t count, locale_t locale);

__END_DECLS

#endif
