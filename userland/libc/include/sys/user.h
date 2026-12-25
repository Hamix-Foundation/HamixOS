#ifndef _SYS_USER_H_
#define _SYS_USER_H_

#include <sys/cdefs.h>
#include <sys/types.h>

__BEGIN_DECLS

#define COMMLEN 19
#define SRUN 2
#define SSTOP 4
#define SZOMB 5
#define P_SYSTEM 0x00200

struct kinfo_proc {
	int ki_structsize;
	pid_t ki_pid;
	pid_t ki_ppid;
	pid_t ki_pgid;
	pid_t ki_sid;
	uid_t ki_uid;
	uid_t ki_ruid;
	gid_t ki_rgid;
	char ki_stat;
	long ki_rssize;
	unsigned long long ki_runtime;
	char ki_comm[COMMLEN + 1];
	int ki_flag;
};

__END_DECLS

#endif
