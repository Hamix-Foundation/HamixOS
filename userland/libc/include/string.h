#ifndef _STRING_H_
#define _STRING_H_

#include <sys/cdefs.h>
#include <sys/_locale_t.h>
#include <stddef.h>
#include <strings.h>

__BEGIN_DECLS

void *memcpy(void *__restrict dst, const void *__restrict src, size_t n);
void *memmove(void *dst, const void *src, size_t n);
void *memset(void *dst, int c, size_t n);
int memcmp(const void *a, const void *b, size_t n);
void *memchr(const void *s, int c, size_t n);
size_t strlen(const char *s);
size_t strnlen(const char *s, size_t limit);
int strcmp(const char *a, const char *b);
int strncmp(const char *a, const char *b, size_t limit);
char *strchr(const char *s, int c);
char *strrchr(const char *s, int c);
size_t strlcpy(char *__restrict dst, const char *__restrict src, size_t size);
size_t strlcat(char *__restrict dst, const char *__restrict src, size_t size);
char *strcpy(char *__restrict dst, const char *__restrict src);
char *strcat(char *__restrict dst, const char *__restrict src);
char *strdup(const char *s);
char *strndup(const char *s, size_t limit);
size_t strspn(const char *s, const char *set);
size_t strcspn(const char *s, const char *set);
char *strstr(const char *hay, const char *needle);
char *strerror(int e);
int strerror_r(int e, char *buf, size_t size);

char *strsignal(int sig);

char *stpcpy(char *__restrict dst, const char *__restrict src);
char *stpncpy(char *__restrict dst, const char *__restrict src, size_t limit);
char *strncpy(char *__restrict dst, const char *__restrict src, size_t limit);
char *strncat(char *__restrict dst, const char *__restrict src, size_t limit);
char *strpbrk(const char *s, const char *set);
char *strchrnul(const char *s, int c);
char *strsep(char **cursor, const char *delimiters);
char *strtok(char *__restrict s, const char *__restrict delimiters);
char *strtok_r(char *__restrict s, const char *__restrict delimiters, char **__restrict saved);
int strcoll(const char *a, const char *b);
size_t strxfrm(char *__restrict dst, const char *__restrict src, size_t size);
void *memrchr(const void *s, int c, size_t n);
char *strcasestr(const char *hay, const char *needle);
char *strcasestr_l(const char *hay, const char *needle, locale_t locale);
void *memccpy(void *__restrict dst, const void *__restrict src, int c, size_t n);
void explicit_bzero(void *dst, size_t n);
void *memmem(const void *hay, size_t hay_len, const void *needle, size_t needle_len);

int strcoll_l(const char *a, const char *b, locale_t locale);
size_t strxfrm_l(char *__restrict dst, const char *__restrict src, size_t size, locale_t locale);

char *strnstr(const char *text, const char *wanted, size_t limit);
char *strerror_l(int e, locale_t locale);
void *rawmemchr(const void *s, int c);
int strverscmp(const char *a, const char *b);
void strmode(int mode, char *out);
int timingsafe_bcmp(const void *a, const void *b, size_t n);
int timingsafe_memcmp(const void *a, const void *b, size_t n);
void *memset_explicit(void *dst, int value, size_t n);
void *mempcpy(void *__restrict dst, const void *__restrict src, size_t n);

int memset_s(void *out, size_t room, int byte, size_t count);
const char *strerrorname_np(int code);
const char *strerrordesc_np(int code);
const char *sigabbrev_np(int number);
const char *sigdescr_np(int number);

typedef void (*constraint_handler_t)(const char *__restrict message, void *__restrict object, int error);
constraint_handler_t set_constraint_handler_s(constraint_handler_t handler);
void abort_handler_s(const char *__restrict message, void *__restrict object, int error);
void ignore_handler_s(const char *__restrict message, void *__restrict object, int error);
size_t strnlen_s(const char *text, size_t most);
void *explicit_memset(void *out, int byte, size_t count);
int consttime_memequal(const void *a, const void *b, size_t count);

__END_DECLS

#include <sys/_fortify_string.h>

#endif
