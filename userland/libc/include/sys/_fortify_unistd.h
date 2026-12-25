#ifndef _SYS__FORTIFY_UNISTD_H_
#define _SYS__FORTIFY_UNISTD_H_

#include <sys/_fortify.h>

#ifdef __FORTIFIED

__FORTIFY ssize_t read(int fd, void *const buf __MEMORY, size_t count)
{
	__REQUIRE(count <= __MEMORY_ROOM(buf));
	return __UNCHECKED(read)(fd, buf, count);
}

__FORTIFY ssize_t pread(int fd, void *const buf __MEMORY, size_t count, off_t offset)
{
	__REQUIRE(count <= __MEMORY_ROOM(buf));
	return __UNCHECKED(pread)(fd, buf, count, offset);
}

__FORTIFY char *getcwd(char *const buf __TEXT, size_t size)
{
	__REQUIRE(size <= __TEXT_ROOM(buf) || buf == NULL);
	return __UNCHECKED(getcwd)(buf, size);
}

__FORTIFY ssize_t readlink(const char *__restrict path, char *__restrict const buf __TEXT, size_t size)
{
	__REQUIRE(size <= __TEXT_ROOM(buf));
	return __UNCHECKED(readlink)(path, buf, size);
}

#endif

#endif
