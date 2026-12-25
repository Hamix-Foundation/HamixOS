#ifndef _WCHAR_H_
#define _WCHAR_H_

#include <sys/cdefs.h>
#include <sys/_locale_t.h>
#include <stdarg.h>
#include <stddef.h>
#include <sys/types.h>

__BEGIN_DECLS

typedef __WINT_TYPE__ wint_t;

typedef struct {
	unsigned int __partial;
	unsigned int __progress;
} mbstate_t;

#ifndef WEOF
#define WEOF ((wint_t)-1)
#endif
#define WCHAR_MIN __WCHAR_MIN__
#define WCHAR_MAX __WCHAR_MAX__

struct tm;
typedef struct __sFILE FILE;

size_t wcslen(const wchar_t *text);
size_t wcsnlen(const wchar_t *text, size_t limit);
wchar_t *wcscpy(wchar_t *__restrict dst, const wchar_t *__restrict src);
wchar_t *wcpcpy(wchar_t *__restrict dst, const wchar_t *__restrict src);
wchar_t *wcsncpy(wchar_t *__restrict dst, const wchar_t *__restrict src, size_t n);
wchar_t *wcscat(wchar_t *__restrict dst, const wchar_t *__restrict src);
wchar_t *wcsncat(wchar_t *__restrict dst, const wchar_t *__restrict src, size_t n);
size_t wcslcpy(wchar_t *dst, const wchar_t *src, size_t size);
size_t wcslcat(wchar_t *dst, const wchar_t *src, size_t size);
int wcscmp(const wchar_t *a, const wchar_t *b);
int wcsncmp(const wchar_t *a, const wchar_t *b, size_t n);
int wcscasecmp(const wchar_t *a, const wchar_t *b);
int wcsncasecmp(const wchar_t *a, const wchar_t *b, size_t n);
int wcscoll(const wchar_t *a, const wchar_t *b);
size_t wcsxfrm(wchar_t *__restrict dst, const wchar_t *__restrict src, size_t n);
wchar_t *wcschr(const wchar_t *text, wchar_t c);
wchar_t *wcsrchr(const wchar_t *text, wchar_t c);
size_t wcsspn(const wchar_t *text, const wchar_t *set);
size_t wcscspn(const wchar_t *text, const wchar_t *set);
wchar_t *wcspbrk(const wchar_t *text, const wchar_t *set);
wchar_t *wcsstr(const wchar_t *__restrict text, const wchar_t *__restrict needle);
wchar_t *wcstok(wchar_t *__restrict text, const wchar_t *__restrict separators, wchar_t **__restrict saved);
wchar_t *wcsdup(const wchar_t *text);
wchar_t *wmemcpy(wchar_t *__restrict dst, const wchar_t *__restrict src, size_t n);
wchar_t *wmemmove(wchar_t *dst, const wchar_t *src, size_t n);
wchar_t *wmemset(wchar_t *dst, wchar_t c, size_t n);
wchar_t *wmemchr(const wchar_t *text, wchar_t c, size_t n);
int wmemcmp(const wchar_t *a, const wchar_t *b, size_t n);

long wcstol(const wchar_t *__restrict text, wchar_t **__restrict end, int base);
unsigned long wcstoul(const wchar_t *__restrict text, wchar_t **__restrict end, int base);
long long wcstoll(const wchar_t *__restrict text, wchar_t **__restrict end, int base);
unsigned long long wcstoull(const wchar_t *__restrict text, wchar_t **__restrict end, int base);
double wcstod(const wchar_t *__restrict text, wchar_t **__restrict end);
float wcstof(const wchar_t *__restrict text, wchar_t **__restrict end);
size_t wcsftime(wchar_t *__restrict out, size_t size, const wchar_t *__restrict format, const struct tm *__restrict tm);

wint_t btowc(int c);
int wctob(wint_t c);
int mbsinit(const mbstate_t *state);
size_t mbrlen(const char *__restrict text, size_t n, mbstate_t *__restrict state);
size_t mbrtowc(wchar_t *__restrict out, const char *__restrict text, size_t n, mbstate_t *__restrict state);
size_t wcrtomb(char *__restrict out, wchar_t c, mbstate_t *__restrict state);
size_t mbsrtowcs(wchar_t *__restrict out, const char **__restrict source, size_t limit, mbstate_t *__restrict state);
size_t mbsnrtowcs(wchar_t *__restrict out, const char **__restrict source, size_t bytes, size_t limit,
                  mbstate_t *__restrict state);
size_t wcsrtombs(char *__restrict out, const wchar_t **__restrict source, size_t limit, mbstate_t *__restrict state);
size_t wcsnrtombs(char *__restrict out, const wchar_t **__restrict source, size_t wides, size_t limit,
                  mbstate_t *__restrict state);
int wcwidth(wchar_t c);
int wcswidth(const wchar_t *text, size_t n);

wint_t fgetwc(FILE *f);
wint_t getwc(FILE *f);
wint_t getwchar(void);
wint_t getwc_unlocked(FILE *stream);
wint_t getwchar_unlocked(void);
wint_t putwc_unlocked(wchar_t c, FILE *stream);
wint_t putwchar_unlocked(wchar_t c);
wint_t fputwc(wchar_t c, FILE *f);
wint_t putwc(wchar_t c, FILE *f);
wint_t putwchar(wchar_t c);
wint_t ungetwc(wint_t c, FILE *f);
wchar_t *fgetws(wchar_t *__restrict buf, int size, FILE *__restrict f);
int fputws(const wchar_t *__restrict text, FILE *__restrict f);
int fwide(FILE *f, int mode);

int wcscoll_l(const wchar_t *a, const wchar_t *b, locale_t locale);
size_t wcsxfrm_l(wchar_t *__restrict dst, const wchar_t *__restrict src, size_t size, locale_t locale);
long double wcstold(const wchar_t *__restrict text, wchar_t **__restrict end);
int swprintf(wchar_t *__restrict out, size_t size, const wchar_t *__restrict format, ...);
int vswprintf(wchar_t *__restrict out, size_t size, const wchar_t *__restrict format, va_list args);

int wprintf(const wchar_t *__restrict format, ...);
int fwprintf(FILE *__restrict f, const wchar_t *__restrict format, ...);
int vwprintf(const wchar_t *__restrict format, va_list args);
int vfwprintf(FILE *__restrict f, const wchar_t *__restrict format, va_list args);
int wscanf(const wchar_t *__restrict format, ...);
int fwscanf(FILE *__restrict f, const wchar_t *__restrict format, ...);
int swscanf(const wchar_t *__restrict text, const wchar_t *__restrict format, ...);
int vwscanf(const wchar_t *__restrict format, va_list args);
int vfwscanf(FILE *__restrict f, const wchar_t *__restrict format, va_list args);
int vswscanf(const wchar_t *__restrict text, const wchar_t *__restrict format, va_list args);

wchar_t *wcpncpy(wchar_t *__restrict dst, const wchar_t *__restrict src, size_t n);

wchar_t *fgetwln(FILE *__restrict stream, size_t *__restrict length);
FILE *open_wmemstream(wchar_t **buffer, size_t *size);

wchar_t *wmempcpy(wchar_t *__restrict out, const wchar_t *__restrict from, size_t count);

long long wcstoq(const wchar_t *__restrict text, wchar_t **__restrict end, int base);
unsigned long long wcstouq(const wchar_t *__restrict text, wchar_t **__restrict end, int base);
wchar_t *wcswcs(const wchar_t *text, const wchar_t *needle);

__END_DECLS

#endif
