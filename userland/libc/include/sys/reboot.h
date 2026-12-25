#ifndef _SYS_REBOOT_H_
#define _SYS_REBOOT_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

#define RB_AUTOBOOT 0
#define RB_NOSYNC 0x4
#define RB_HALT 0x8
#define RB_POWEROFF 0x4000

int reboot(int howto);

__END_DECLS

#endif
