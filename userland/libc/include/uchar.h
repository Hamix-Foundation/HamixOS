#ifndef _UCHAR_H_
#define _UCHAR_H_

#include <sys/cdefs.h>
#include <stddef.h>
#include <wchar.h>

#ifndef __cpp_char8_t
typedef unsigned char char8_t;
#endif
#ifndef __cplusplus
typedef __CHAR16_TYPE__ char16_t;
typedef __CHAR32_TYPE__ char32_t;
#endif

__BEGIN_DECLS

size_t mbrtoc8(char8_t *__restrict out, const char *__restrict text, size_t n, mbstate_t *__restrict state);
size_t c8rtomb(char *__restrict out, char8_t unit, mbstate_t *__restrict state);
size_t mbrtoc16(char16_t *__restrict out, const char *__restrict text, size_t n, mbstate_t *__restrict state);
size_t c16rtomb(char *__restrict out, char16_t unit, mbstate_t *__restrict state);
size_t mbrtoc32(char32_t *__restrict out, const char *__restrict text, size_t n, mbstate_t *__restrict state);
size_t c32rtomb(char *__restrict out, char32_t c, mbstate_t *__restrict state);

__END_DECLS

#endif
