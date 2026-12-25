#ifndef _SYS__FORTIFY_STRING_H_
#define _SYS__FORTIFY_STRING_H_

#include <sys/_fortify.h>

#ifdef __FORTIFIED

__FORTIFY void *memcpy(void *__restrict const dst __MEMORY, const void *__restrict src, size_t n)
{
	__REQUIRE(n <= __MEMORY_ROOM(dst));
	return __builtin_memcpy(dst, src, n);
}

__FORTIFY void *memmove(void *const dst __MEMORY, const void *src, size_t n)
{
	__REQUIRE(n <= __MEMORY_ROOM(dst));
	return __builtin_memmove(dst, src, n);
}

__FORTIFY void *memset(void *const dst __MEMORY, int c, size_t n)
{
	__REQUIRE(n <= __MEMORY_ROOM(dst));
	return __builtin_memset(dst, c, n);
}

__FORTIFY char *strcpy(char *__restrict const dst __TEXT, const char *__restrict src)
{
	if (__TEXT_ROOM(dst) == __UNKNOWN_ROOM)
		return __builtin_strcpy(dst, src);
	__REQUIRE(__UNCHECKED(strlcpy)(dst, src, __TEXT_ROOM(dst)) < __TEXT_ROOM(dst));
	return dst;
}

__FORTIFY char *stpcpy(char *__restrict const dst __TEXT, const char *__restrict src)
{
	size_t length;

	if (__TEXT_ROOM(dst) == __UNKNOWN_ROOM)
		return __builtin_stpcpy(dst, src);
	length = __UNCHECKED(strlcpy)(dst, src, __TEXT_ROOM(dst));
	__REQUIRE(length < __TEXT_ROOM(dst));
	return dst + length;
}

__FORTIFY char *strcat(char *__restrict const dst __TEXT, const char *__restrict src)
{
	if (__TEXT_ROOM(dst) == __UNKNOWN_ROOM)
		return __builtin_strcat(dst, src);
	__REQUIRE(__UNCHECKED(strlcat)(dst, src, __TEXT_ROOM(dst)) < __TEXT_ROOM(dst));
	return dst;
}

__FORTIFY char *strncpy(char *__restrict const dst __TEXT, const char *__restrict src, size_t limit)
{
	__REQUIRE(limit <= __TEXT_ROOM(dst));
	return __builtin_strncpy(dst, src, limit);
}

__FORTIFY char *stpncpy(char *__restrict const dst __TEXT, const char *__restrict src, size_t limit)
{
	__REQUIRE(limit <= __TEXT_ROOM(dst));
	return __builtin_stpncpy(dst, src, limit);
}

__FORTIFY char *strncat(char *__restrict const dst __TEXT, const char *__restrict src, size_t limit)
{
	if (__TEXT_ROOM(dst) != __UNKNOWN_ROOM) {
		size_t used = strnlen(dst, __TEXT_ROOM(dst));

		__REQUIRE(used < __TEXT_ROOM(dst) && strnlen(src, limit) < __TEXT_ROOM(dst) - used);
	}
	return __builtin_strncat(dst, src, limit);
}

__FORTIFY size_t strlcpy(char *__restrict const dst __TEXT, const char *__restrict src, size_t size)
{
	__REQUIRE(size <= __TEXT_ROOM(dst));
	return __UNCHECKED(strlcpy)(dst, src, size);
}

__FORTIFY size_t strlcat(char *__restrict const dst __TEXT, const char *__restrict src, size_t size)
{
	__REQUIRE(size <= __TEXT_ROOM(dst));
	return __UNCHECKED(strlcat)(dst, src, size);
}

#endif

#endif
