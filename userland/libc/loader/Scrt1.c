#include <stdlib.h>

__attribute__((visibility("hidden"))) void *__dso_handle = &__dso_handle;

int main(int argc, char **argv, char **envp);

void _start(int argc, char **argv, char **envp)
{
	exit(main(argc, argv, envp));
}
