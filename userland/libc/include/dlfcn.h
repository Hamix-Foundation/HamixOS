#ifndef _DLFCN_H_
#define _DLFCN_H_

#include <sys/cdefs.h>

__BEGIN_DECLS

#define RTLD_LAZY 0x1
#define RTLD_NOW 0x2
#define RTLD_GLOBAL 0x100
#define RTLD_LOCAL 0
#define RTLD_DEFAULT ((void *)-2)

typedef struct dl_info {
	const char *dli_fname;
	void *dli_fbase;
	const char *dli_sname;
	void *dli_saddr;
} Dl_info;

void *dlopen(const char *path, int mode);
void *dlsym(void *__restrict handle, const char *__restrict name);
int dlclose(void *handle);
char *dlerror(void);
int dladdr(const void *__restrict address, Dl_info *__restrict info);

typedef void (*dlfunc_t)(void);
dlfunc_t dlfunc(void *__restrict handle, const char *__restrict name);
void *dlvsym(void *__restrict handle, const char *__restrict name, const char *__restrict version);

__END_DECLS

#endif
