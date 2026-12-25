#ifndef _SYS_MOUNT_H_
#define _SYS_MOUNT_H_

#include <sys/cdefs.h>
#include <sys/types.h>

__BEGIN_DECLS

#define MNT_RDONLY 0x1
#define MNT_NOEXEC 0x4
#define MNT_NOSUID 0x8
#define MNT_LOCAL 0x1000
#define MNT_ROOTFS 0x4000
#define MNT_WAIT 1
#define MNT_NOWAIT 2
#define MFSNAMELEN 16
#define MNAMELEN 1024
#define STATFS_VERSION 0x20140518

typedef struct fsid {
	int32_t val[2];
} fsid_t;

struct statfs {
	uint32_t f_version;
	uint32_t f_type;
	uint64_t f_flags;
	uint64_t f_bsize;
	uint64_t f_iosize;
	uint64_t f_blocks;
	uint64_t f_bfree;
	int64_t f_bavail;
	uint64_t f_files;
	int64_t f_ffree;
	uint32_t f_namemax;
	uid_t f_owner;
	fsid_t f_fsid;
	char f_fstypename[MFSNAMELEN];
	char f_mntfromname[MNAMELEN];
	char f_mntonname[MNAMELEN];
};

int statfs(const char *path, struct statfs *out);
int fstatfs(int fd, struct statfs *out);
int getfsstat(struct statfs *out, long bytes, int mode);
int getmntinfo(struct statfs **out, int mode);

__END_DECLS

#endif
