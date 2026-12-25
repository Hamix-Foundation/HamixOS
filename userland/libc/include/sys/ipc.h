#ifndef _SYS_IPC_H_
#define _SYS_IPC_H_

#include <sys/cdefs.h>
#include <sys/types.h>

__BEGIN_DECLS

#define IPC_CREAT 01000
#define IPC_EXCL 02000
#define IPC_NOWAIT 04000
#define IPC_PRIVATE ((key_t)0)
#define IPC_RMID 0
#define IPC_SET 1
#define IPC_STAT 2

struct ipc_perm {
	uid_t cuid;
	gid_t cgid;
	uid_t uid;
	gid_t gid;
	mode_t mode;
	unsigned short seq;
	key_t key;
};

key_t ftok(const char *path, int project);

__END_DECLS

#endif
