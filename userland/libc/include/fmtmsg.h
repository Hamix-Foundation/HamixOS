#ifndef _FMTMSG_H_
#define _FMTMSG_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

#define MM_HARD 0x0001
#define MM_SOFT 0x0002
#define MM_FIRM 0x0004
#define MM_APPL 0x0008
#define MM_UTIL 0x0010
#define MM_OPSYS 0x0020
#define MM_RECOVER 0x0040
#define MM_NRECOV 0x0080
#define MM_PRINT 0x0100
#define MM_CONSOLE 0x0200

#define MM_NULLMC 0L
#define MM_NULLLBL ((char *)0)
#define MM_NULLTXT ((char *)0)
#define MM_NULLACT ((char *)0)
#define MM_NULLTAG ((char *)0)

#define MM_NOSEV 0
#define MM_HALT 1
#define MM_ERROR 2
#define MM_WARNING 3
#define MM_INFO 4
#define MM_NULLSEV MM_NOSEV

#define MM_OK 0
#define MM_NOTOK (-1)
#define MM_NOMSG 1
#define MM_NOCON 4

int fmtmsg(long classification, const char *label, int severity, const char *text, const char *action,
           const char *tag);

__END_DECLS

#endif
