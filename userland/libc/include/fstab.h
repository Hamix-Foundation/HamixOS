#ifndef _FSTAB_H_
#define _FSTAB_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

#define _PATH_FSTAB "/etc/fstab"
#define FSTAB _PATH_FSTAB
#define FSTAB_RW "rw"
#define FSTAB_RQ "rq"
#define FSTAB_RO "ro"
#define FSTAB_SW "sw"
#define FSTAB_XX "xx"

struct fstab {
	char *fs_spec;
	char *fs_file;
	char *fs_vfstype;
	char *fs_mntops;
	const char *fs_type;
	int fs_freq;
	int fs_passno;
};

int setfsent(void);
void endfsent(void);
struct fstab *getfsent(void);
struct fstab *getfsspec(const char *spec);
struct fstab *getfsfile(const char *file);

__END_DECLS

#endif
