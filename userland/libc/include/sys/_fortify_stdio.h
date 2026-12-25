#ifndef _SYS__FORTIFY_STDIO_H_
#define _SYS__FORTIFY_STDIO_H_

#include <sys/_fortify.h>

#ifdef __FORTIFIED

__FORTIFY __attribute__((__format__(__printf__, 3, 0))) int
vsnprintf(char *__restrict const buf __TEXT, size_t size, const char *__restrict fmt, __builtin_va_list args)
{
	__REQUIRE(size <= __TEXT_ROOM(buf));
	return __UNCHECKED(vsnprintf)(buf, size, fmt, args);
}

__FORTIFY __attribute__((__format__(__printf__, 2, 0))) int
vsprintf(char *__restrict const buf __TEXT, const char *__restrict fmt, __builtin_va_list args)
{
	int length;

	if (__TEXT_ROOM(buf) == __UNKNOWN_ROOM)
		return __UNCHECKED(vsprintf)(buf, fmt, args);
	length = __UNCHECKED(vsnprintf)(buf, __TEXT_ROOM(buf), fmt, args);
	__REQUIRE(length < 0 || (size_t)length < __TEXT_ROOM(buf));
	return length;
}

__FORTIFY_VARIADIC __attribute__((__format__(__printf__, 3, 4))) int
snprintf(char *__restrict const buf __TEXT, size_t size, const char *__restrict fmt, ...)
{
	__builtin_va_list args;
	int length;

	__REQUIRE(size <= __TEXT_ROOM(buf));
	__builtin_va_start(args, fmt);
	length = __UNCHECKED(vsnprintf)(buf, size, fmt, args);
	__builtin_va_end(args);
	return length;
}

__FORTIFY_VARIADIC __attribute__((__format__(__printf__, 2, 3))) int
sprintf(char *__restrict const buf __TEXT, const char *__restrict fmt, ...)
{
	__builtin_va_list args;
	int length;

	__builtin_va_start(args, fmt);
	length = vsprintf(buf, fmt, args);
	__builtin_va_end(args);
	return length;
}

__FORTIFY char *fgets(char *__restrict const buf __TEXT, int size, FILE *__restrict f)
{
	__REQUIRE(size <= 0 || (size_t)size <= __TEXT_ROOM(buf));
	return __UNCHECKED(fgets)(buf, size, f);
}

__FORTIFY size_t fread(void *__restrict const data __MEMORY, size_t size, size_t count, FILE *__restrict f)
{
	size_t total;

	__REQUIRE(__MEMORY_ROOM(data) == __UNKNOWN_ROOM ||
		  (!__builtin_mul_overflow(size, count, &total) && total <= __MEMORY_ROOM(data)));
	return __UNCHECKED(fread)(data, size, count, f);
}

#endif

#endif
