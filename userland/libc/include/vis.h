#ifndef _VIS_H_
#define _VIS_H_

#include <sys/cdefs.h>
#include <stddef.h>

__BEGIN_DECLS

#define VIS_OCTAL 0x01
#define VIS_CSTYLE 0x02
#define VIS_SP 0x04
#define VIS_TAB 0x08
#define VIS_NL 0x10
#define VIS_WHITE (VIS_SP | VIS_TAB | VIS_NL)
#define VIS_SAFE 0x20
#define VIS_NOSLASH 0x40
#define VIS_GLOB 0x100
#define VIS_NOESCAPE 0x0400
#define VIS_DQ 0x8000

#define UNVIS_VALID 1
#define UNVIS_VALIDPUSH 2
#define UNVIS_NOCHAR 3
#define UNVIS_SYNBAD -1
#define UNVIS_ERROR -2
#define UNVIS_END 1

char *vis(char *out, int c, int flags, int next);
int strvis(char *out, const char *text, int flags);
int strnvis(char *out, size_t size, const char *text, int flags);
int strvisx(char *out, const char *text, size_t length, int flags);
int strnvisx(char *out, size_t size, const char *text, size_t length, int flags);
char *nvis(char *out, size_t size, int c, int flags, int next);
int stravis(char **out, const char *text, int flags);
int unvis(char *out, int c, int *state, int flag);
int strunvisx(char *out, const char *text, int flags);
int strunvis(char *out, const char *text);
int strnunvis(char *out, size_t size, const char *text);

__END_DECLS

#endif
