#ifndef _SYS_AUXV_H_
#define _SYS_AUXV_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

#define AT_PHDR 3
#define AT_PHENT 4
#define AT_PHNUM 5
#define AT_PAGESZ 6
#define AT_BASE 7
#define AT_ENTRY 9
#define AT_HWCAP 16
#define AT_HWCAP2 26

unsigned long getauxval(unsigned long type);
int elf_aux_info(int type, void *out, int size);

__END_DECLS

#endif
