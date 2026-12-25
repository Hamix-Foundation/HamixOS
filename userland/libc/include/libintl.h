#ifndef _LIBINTL_H_
#define _LIBINTL_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

#define __FORMAT_ARG(n) __attribute__((__format_arg__(n)))

char *gettext(const char *text) __FORMAT_ARG(1);
char *dgettext(const char *domain, const char *text) __FORMAT_ARG(2);
char *dcgettext(const char *domain, const char *text, int category) __FORMAT_ARG(2);
char *ngettext(const char *one, const char *many, unsigned long n) __FORMAT_ARG(1) __FORMAT_ARG(2);
char *dngettext(const char *domain, const char *one, const char *many, unsigned long n) __FORMAT_ARG(2) __FORMAT_ARG(3);
char *dcngettext(const char *domain, const char *one, const char *many, unsigned long n, int category) __FORMAT_ARG(2) __FORMAT_ARG(3);
char *textdomain(const char *domain);
char *bindtextdomain(const char *domain, const char *directory);
char *bind_textdomain_codeset(const char *domain, const char *codeset);

__END_DECLS

#endif
