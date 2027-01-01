#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define STATIC_TLS_BYTES 8192

extern char **environ;
extern _Thread_local char hx_static_tls[STATIC_TLS_BYTES];
const void *__ld_hamix_load(const char *path, char *reserve, size_t bytes);
char *dlerror(void);

typedef void (*program_start)(int, char **, char **);

int main(int argc, char **argv)
{
	char *name = NULL;
	int first = 1;

	if (argc > 2 && strcmp(argv[1], "--argv0") == 0) {
		name = argv[2];
		first = 3;
	}
	if (first >= argc) {
		fputs("usage: ld-hamix [--argv0 name] program [argument ...]\n", stderr);
		return 127;
	}
	const char *path = argv[first];
	if (name != NULL)
		argv[first] = name;
	setprogname(argv[first]);
	const void *entry = __ld_hamix_load(path, hx_static_tls, STATIC_TLS_BYTES);
	if (entry == NULL) {
		fprintf(stderr, "ld-hamix: %s\n", dlerror());
		return 127;
	}
	((program_start)entry)(argc - first, argv + first, environ);
	return 127;
}
