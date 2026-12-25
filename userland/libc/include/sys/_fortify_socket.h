#ifndef _SYS__FORTIFY_SOCKET_H_
#define _SYS__FORTIFY_SOCKET_H_

#include <sys/_fortify.h>

#ifdef __FORTIFIED

__FORTIFY ssize_t recv(int fd, void *const data __MEMORY, size_t len, int flags)
{
	__REQUIRE(len <= __MEMORY_ROOM(data));
	return __UNCHECKED(recv)(fd, data, len, flags);
}

#endif

#endif
