#ifndef _NET_IF_DL_H_
#define _NET_IF_DL_H_

#include <sys/cdefs.h>
#include <sys/types.h>

struct sockaddr_dl {
	unsigned char sdl_len;
	unsigned char sdl_family;
	unsigned short sdl_index;
	unsigned char sdl_type;
	unsigned char sdl_nlen;
	unsigned char sdl_alen;
	unsigned char sdl_slen;
	char sdl_data[46];
};

#define LLADDR(s) ((caddr_t)((s)->sdl_data + (s)->sdl_nlen))

__BEGIN_DECLS

void link_addr(const char *text, struct sockaddr_dl *out);
char *link_ntoa(const struct sockaddr_dl *address);

__END_DECLS

#endif
