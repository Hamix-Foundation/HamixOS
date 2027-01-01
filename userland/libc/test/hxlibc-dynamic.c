#include <errno.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;
extern int hxdynamic_data;
int hxdynamic_thread_value(void);
void hxdynamic_set_thread_value(int value);
int hxdynamic_constructed(void);
int hxdynamic_bump(void);
char *hxdynamic_copy(const char *text);

static __thread int own_value = 3;
static __thread char own_block[5000];
static __thread const char *own_text = "initial";
static int constructed;
static int failures;

static void check(int holds, const char *what)
{
	if (holds)
		return;
	failures++;
	printf("hxlibc-dynamic: %s failed\n", what);
}

__attribute__((constructor)) static void construct(void)
{
	constructed = 1;
}

static int ascending(const void *a, const void *b)
{
	return *(const int *)a - *(const int *)b;
}

static void *in_thread(void *unused)
{
	(void)unused;
	check(own_value == 3 && own_block[4999] == 0 && strcmp(own_text, "initial") == 0, "a new thread gets the program's initial thread data");
	check(hxdynamic_thread_value() == 7 && hxdynamic_bump() == 8 && hxdynamic_thread_value() == 8,
	      "a new thread gets the library's initial thread data");
	own_value = 5;
	errno = ERANGE;
	return NULL;
}

int main(int argc, char **argv, char **envp)
{
	pthread_t thread;
	int numbers[] = { 3, 1, 2 };

	check(argc == 3 && strcmp(argv[1], "one") == 0 && strcmp(argv[2], "two words") == 0 && argv[3] == NULL,
	      "arguments");
	check(envp != NULL && environ == envp && getenv("HX_DYNAMIC") != NULL, "environment");
	check(constructed && hxdynamic_constructed(), "constructors");
	check(hxdynamic_data == 41, "data of the library");
	hxdynamic_data++;
	check(hxdynamic_data == 42, "data of the library is shared");
	own_value = 4;
	own_block[4999] = 1;
	own_text = "changed";
	hxdynamic_set_thread_value(9);
	check(strcmp(own_text, "changed") == 0, "own thread data is writable");
	errno = 0;
	check(pthread_create(&thread, NULL, in_thread, NULL) == 0 && pthread_join(thread, NULL) == 0, "a thread");
	check(own_value == 4 && hxdynamic_thread_value() == 9 && errno == 0, "thread data stays with its thread");
	qsort(numbers, 3, sizeof *numbers, ascending);
	check(numbers[0] == 1 && numbers[2] == 3, "a callback into the program");
	char *copy = hxdynamic_copy("shared heap");
	check(copy != NULL && strcmp(copy, "shared heap") == 0, "one heap for the program and libraries");
	free(copy);
	fflush(stdout);
	int status = 0;
	pid_t child = fork();
	if (child == 0)
		_exit(hxdynamic_bump() == 10 && own_value == 4 ? 0 : 1);
	check(child > 0 && waitpid(child, &status, 0) == child && status == 0, "fork with a loaded library");
	printf("hxlibc-dynamic: %s %s\n", argv[0], failures == 0 ? "PASS" : "FAIL");
	return failures == 0 ? 40 : 1;
}
