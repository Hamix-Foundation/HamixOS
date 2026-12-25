#ifndef _SYS_STATVFS_H_
#define _SYS_STATVFS_H_

#include <sys/cdefs.h>
#include <sys/types.h>

__BEGIN_DECLS

typedef uint64_t fsblkcnt_t;
typedef uint64_t fsfilcnt_t;

#define ST_RDONLY 0x1
#define ST_NOSUID 0x2

struct statvfs {
	fsblkcnt_t f_bavail;
	fsblkcnt_t f_bfree;
	fsblkcnt_t f_blocks;
	fsfilcnt_t f_favail;
	fsfilcnt_t f_ffree;
	fsfilcnt_t f_files;
	unsigned long f_bsize;
	unsigned long f_flag;
	unsigned long f_frsize;
	unsigned long f_fsid;
	unsigned long f_namemax;
};

int statvfs(const char *__restrict path, struct statvfs *__restrict out);
int fstatvfs(int fd, struct statvfs *out);

__END_DECLS

#endif
