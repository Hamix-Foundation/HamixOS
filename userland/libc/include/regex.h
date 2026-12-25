#ifndef _REGEX_H_
#define _REGEX_H_

#include <sys/cdefs.h>
#include <stddef.h>
#include <stdint.h>

__BEGIN_DECLS

typedef int64_t regoff_t;

typedef struct {
	size_t re_nsub;
	void *__compiled;
	int __flags;
} regex_t;

typedef struct {
	regoff_t rm_so;
	regoff_t rm_eo;
} regmatch_t;

#define REG_BASIC 0
#define REG_EXTENDED 0001
#define REG_ICASE 0002
#define REG_NOSUB 0004
#define REG_NEWLINE 0010
#define REG_NOSPEC 0020

#define REG_NOTBOL 00001
#define REG_NOTEOL 00002
#define REG_STARTEND 00004

#define REG_NOMATCH 1
#define REG_BADPAT 2
#define REG_ECOLLATE 3
#define REG_ECTYPE 4
#define REG_EESCAPE 5
#define REG_ESUBREG 6
#define REG_EBRACK 7
#define REG_EPAREN 8
#define REG_EBRACE 9
#define REG_BADBR 10
#define REG_ERANGE 11
#define REG_ESPACE 12
#define REG_BADRPT 13

int regcomp(regex_t *__restrict preg, const char *__restrict pattern, int flags);
int regexec(const regex_t *__restrict preg, const char *__restrict text, size_t count, regmatch_t *__restrict matches, int flags);
void regfree(regex_t *preg);
size_t regerror(int error, const regex_t *__restrict preg, char *__restrict out, size_t size);

__END_DECLS

#endif
