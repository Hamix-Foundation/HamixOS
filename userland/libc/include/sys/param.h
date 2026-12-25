#ifndef _SYS_PARAM_H_
#define _SYS_PARAM_H_

#include <sys/cdefs.h>
#include <limits.h>
#include <sys/types.h>

__BEGIN_DECLS

#define MAXPATHLEN PATH_MAX
#define MAXHOSTNAMELEN (HOST_NAME_MAX + 1)
#define MAXLOGNAME LOGIN_NAME_MAX
#define NOFILE 256
#define NBBY 8
#define DEV_BSIZE 512

#define MIN(a, b) (((a) < (b)) ? (a) : (b))
#define MAX(a, b) (((a) > (b)) ? (a) : (b))
#define nitems(x) (sizeof((x)) / sizeof((x)[0]))
#define howmany(x, y) (((x) + ((y) - 1)) / (y))
#define roundup(x, y) ((((x) + ((y) - 1)) / (y)) * (y))
#define rounddown(x, y) (((x) / (y)) * (y))
#define powerof2(x) ((((x) - 1) & (x)) == 0)

#define BYTE_ORDER LITTLE_ENDIAN
#define LITTLE_ENDIAN 1234
#define BIG_ENDIAN 4321

__END_DECLS

#endif
