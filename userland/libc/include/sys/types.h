#ifndef _SYS_TYPES_H_
#define _SYS_TYPES_H_

#include <sys/_pthreadtypes.h>
#include <sys/cdefs.h>
#include <stddef.h>
#include <stdint.h>

__BEGIN_DECLS

typedef long ssize_t;
typedef int64_t off_t;
typedef int pid_t;
typedef uint16_t mode_t;
typedef uint32_t uid_t;
typedef uint32_t gid_t;
typedef uint64_t dev_t;
typedef long key_t;
typedef uint64_t ino_t;
typedef uint64_t nlink_t;
typedef int64_t blkcnt_t;
typedef int32_t blksize_t;
typedef int64_t time_t;
typedef int64_t id_t;
typedef unsigned int u_int;
typedef unsigned long u_long;
typedef unsigned short u_short;
typedef unsigned char u_char;
typedef unsigned short ushort;
typedef unsigned int uint;
typedef uint8_t u_int8_t;
typedef uint16_t u_int16_t;
typedef uint32_t u_int32_t;
typedef uint64_t u_int64_t;
typedef int64_t quad_t;
typedef uint64_t u_quad_t;
typedef char *caddr_t;
typedef const char *c_caddr_t;
typedef int64_t daddr_t;
typedef int lwpid_t;
typedef long register_t;
typedef long clock_t;
typedef int clockid_t;
typedef struct __timer *timer_t;
typedef unsigned int useconds_t;
typedef long suseconds_t;
typedef uint64_t fsblkcnt_t;
typedef uint64_t fsfilcnt_t;

#define major(d) ((int)(((d) >> 32) & 0xffffffff))
#define minor(d) ((int)((d) & 0xffffffff))
#define makedev(a, b) ((dev_t)(((uint64_t)(a) << 32) | (uint32_t)(b)))

__END_DECLS

#endif
