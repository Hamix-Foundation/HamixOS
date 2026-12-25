#include <stdio.h>
#include <string.h>

extern int hxlibc_test_host_value;

extern _Thread_local int hxlibc_test_thread_value;

_Thread_local int plugin_thread_value = 7;
static _Thread_local char plugin_thread_buffer[300];
static _Thread_local _Alignas(64) long plugin_thread_aligned = 5;

int plugin_ready;
static int counter;
static const char *const greeting = "plugin data";

__attribute__((constructor)) static void start(void)
{
	plugin_ready = 42;
}

int plugin_counter(void)
{
	return ++counter;
}

size_t plugin_length(const char *text)
{
	return strlen(text);
}

int plugin_host_value(void)
{
	return hxlibc_test_host_value;
}

int plugin_format(char *out, size_t size, int value)
{
	return snprintf(out, size, "%s %d", greeting, value);
}

int plugin_thread_step(void)
{
	plugin_thread_buffer[299]++;
	plugin_thread_aligned++;
	return ++plugin_thread_value * 100 + plugin_thread_buffer[299] * 10 + (int)plugin_thread_aligned;
}

int plugin_thread_aligned_well(void)
{
	return ((unsigned long)&plugin_thread_aligned & 63) == 0;
}

int plugin_thread_host(int value)
{
	int old = hxlibc_test_thread_value;
	hxlibc_test_thread_value = value;
	return old;
}
