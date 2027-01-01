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

#ifdef __aarch64__
#define HWCAP_FP (1 << 0)
#define HWCAP_ASIMD (1 << 1)
#define HWCAP_AES (1 << 3)
#define HWCAP_PMULL (1 << 4)
#define HWCAP_SHA1 (1 << 5)
#define HWCAP_SHA2 (1 << 6)
#define HWCAP_CRC32 (1 << 7)
#define HWCAP_ATOMICS (1 << 8)
#define HWCAP_SHA3 (1 << 17)
#define HWCAP_SHA512 (1 << 21)
#endif

unsigned long getauxval(unsigned long type);
int elf_aux_info(int type, void *out, int size);

__END_DECLS

#endif
