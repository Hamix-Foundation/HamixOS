#include <pthread.h>
#include <stdlib.h>
#include <string.h>

int hxdynamic_data = 41;
static __thread int thread_value = 7;
static int constructed;

__attribute__((constructor)) static void construct(void)
{
	constructed = 1;
}

int hxdynamic_constructed(void)
{
	return constructed;
}

int hxdynamic_thread_value(void)
{
	return thread_value;
}

void hxdynamic_set_thread_value(int value)
{
	thread_value = value;
}

int hxdynamic_bump(void)
{
	return ++thread_value;
}

char *hxdynamic_copy(const char *text)
{
	return strdup(text);
}
