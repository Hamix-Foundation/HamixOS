#ifndef _NETINET_UDP_H_
#define _NETINET_UDP_H_

#include <sys/cdefs.h>
#include <stdint.h>

__BEGIN_DECLS

struct udphdr {
	uint16_t uh_sport;
	uint16_t uh_dport;
	uint16_t uh_ulen;
	uint16_t uh_sum;
};

__END_DECLS

#endif
