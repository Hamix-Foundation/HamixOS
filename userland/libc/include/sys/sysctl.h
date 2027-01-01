#ifndef _SYS_SYSCTL_H_
#define _SYS_SYSCTL_H_

#include <sys/cdefs.h>
#include <stddef.h>
#include <sys/socket.h>

__BEGIN_DECLS

#define CTL_KERN 1
#define CTL_HW 6
#define KERN_OSTYPE 1
#define KERN_OSRELEASE 2
#define KERN_ARGMAX 8
#define KERN_HOSTNAME 10
#define KERN_BOOTTIME 21
#define KERN_ARND 37
#define HW_MACHINE 1
#define HW_NCPU 3
#define HW_PAGESIZE 7
#define HW_MODEL 2
#define HW_PHYSMEM 5
#define HW_USERMEM 6
#define HW_REALMEM 25
#define HW_GPU_NAMES 256
#define HW_GPU_LOADS 257
#define HW_ENERGY 258
#define CTL_VM 2
#define CTL_NET 4
#define NET_SOCKETS 256
#define KERN_PROC 14
#define KERN_PROC_ALL 0
#define KERN_PROC_PID 1
#define KERN_PROC_PROC 8
#define KERN_PROC_ARGS 7
#define KERN_PROC_PATHNAME 12
#define CPUSTATES 5
#define CP_USER 0
#define CP_NICE 1
#define CP_SYS 2
#define CP_INTR 3
#define CP_IDLE 4

struct kinfo_socket {
	int ks_family;
	int ks_type;
	int ks_state;
	unsigned ks_recvq;
	unsigned ks_sendq;
	struct sockaddr_storage ks_local;
	struct sockaddr_storage ks_remote;
};

#define KS_NONE 0
#define KS_LISTEN 1
#define KS_SYN_SENT 2
#define KS_SYN_RECEIVED 3
#define KS_ESTABLISHED 4
#define KS_CLOSE_WAIT 5
#define KS_FIN_WAIT_1 6
#define KS_CLOSING 7
#define KS_LAST_ACK 8
#define KS_FIN_WAIT_2 9
#define KS_TIME_WAIT 10
#define KS_CLOSED 11

int sysctl(const int *name, unsigned count, void *old, size_t *old_len, const void *new_value, size_t new_len);
int sysctlbyname(const char *name, void *old, size_t *old_len, const void *new_value, size_t new_len);
int sysctlnametomib(const char *name, int *mib, size_t *len);

__END_DECLS

#endif
